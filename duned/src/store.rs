//! Device registry + durable state. SQLite (WAL) under `$DUNE_HOME/bridge.db`.
//!
//! Deliberately the *only* durable state this service owns: devices and their refresh tokens.
//! Bots, sessions and transcripts belong to the engine, so an engine swap cannot touch pairing.

use crate::pairing::now;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

#[derive(Clone, Debug, Serialize)]
pub struct Device {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub created_at: f64,
    pub last_seen_at: Option<f64>,
    pub revoked: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Attachment {
    pub attachment_id: String,
    pub device_id: String,
    pub name: String,
    pub size: i64,
    pub sha256: String,
    pub created_at: f64,
}

/// One file in the host's own store (`docs/FILES.md`): the bytes are at
/// `<home>/files/<bot>/<name>`, and this row is what names them, so a restart does not turn a
/// download link into a directory scan that guesses the content type.
#[derive(Clone, Debug, Serialize)]
pub struct HostFile {
    pub bot: String,
    pub name: String,
    pub size: i64,
    pub sha256: String,
    pub content_type: String,
    /// Unix seconds as a float, matching every other timestamp in this store.
    pub created_at: f64,
}

pub struct Store {
    conn: Mutex<Connection>,
}

/// One row of a harness transcript (`harness_messages`), as any reader of this bot's conversation
/// sees it.
///
/// `kind` is `chat` for everything a person or the agent said, and `bot-message` for one bot
/// speaking to another. A bot-message row carries its participants (`bot_from`/`bot_to`), which
/// way it travelled (`bot_direction`, `in` on the receiver's transcript and `out` on the sender's)
/// and — on the sender's row, once the target has answered — the reply's own words in `bot_reply`.
/// The row's `content` stays the labelled sentence the agent reads (`Assistant (cody) → Ops: …`),
/// so nothing that consumes a transcript as a prompt has to learn a second shape.
#[derive(Clone, Debug, Serialize)]
pub struct HarnessRow {
    pub id: i64,
    pub session_id: String,
    pub turn_id: String,
    pub role: String,
    pub content: String,
    pub timestamp: f64,
    pub kind: String,
    pub bot_from: Option<String>,
    pub bot_to: Option<String>,
    pub bot_direction: Option<String>,
    /// The bare words, with no label: what the human-facing row draws.
    pub bot_text: Option<String>,
    pub bot_reply: Option<String>,
}

/// One search hit: the row and the bot whose conversation it belongs to. The transcript row itself has
/// no bot column because every existing reader asks for one bot; a cross-bot search needs both facts.
#[derive(Clone, Debug, Serialize)]
pub struct HarnessHit {
    pub bot: String,
    pub row: HarnessRow,
}

/// One conversation of one bot — the thing `POST …/conversation/reset` ends and
/// `POST …/conversation` renames. Dunebot is one endless conversation per bot, so exactly one row per
/// bot is `archived = 0` at a time (a partial unique index enforces it) and every row older than that
/// is history the archive route lists.
///
/// The title and the hidden flag live **here**, beside the conversation, never in the transcript: a
/// rename must not write a message, and the transcript's rows are the words that were said.
///
/// `resume_id` is the ACP session id a load-capable driver offered to reopen (`session/load`). A
/// reset sets it to `None`, which is what makes the next turn start `session/new` instead of
/// resuming the conversation the owner just ended.
///
/// `base_context` is the compacted summary a `…/conversation/compress` produced. It replaces the
/// folded transcript rows as the context a new session is injected with; the rows themselves stay.
#[derive(Clone, Debug, Serialize)]
pub struct Conversation {
    pub id: String,
    pub bot: String,
    pub title: Option<String>,
    pub hidden: bool,
    pub archived: bool,
    pub resume_id: Option<String>,
    pub base_context: Option<String>,
    pub created_at: f64,
    pub updated_at: f64,
    pub archived_at: Option<f64>,
}

/// One archived conversation, as `GET …/conversation/archived` lists it: the title, how much was
/// said, and when it started and last moved. The rows are counted, never returned — the transcript
/// route pages the current conversation, and history is read from the same table by conversation id.
#[derive(Clone, Debug, Serialize)]
pub struct ArchivedConversation {
    pub session_id: String,
    pub title: Option<String>,
    pub hidden: bool,
    pub messages: i64,
    pub first_at: Option<f64>,
    pub last_at: Option<f64>,
    pub created_at: f64,
    pub archived_at: Option<f64>,
}

/// How many recent rows a compaction leaves unfolded. Four is about a turn: the last question and
/// answer stay verbatim, so the bot can answer a follow-up ("do that again") without consulting the
/// summary.
pub const COMPRESS_KEEP_RECENT: i64 = 4;

/// What one bot, one conversation, or the whole host has spent in harness turns.
///
/// `cost_usd` is a sum over the turns that named a cost (`priced_turns`), because a driver that
/// reports none must not make the total look free. `None` — not `0` — when no turn was priced at
/// all, so a reader can tell "nothing was priced" from "it cost nothing".
#[derive(Clone, Debug, Default, Serialize)]
pub struct UsageTotals {
    pub turns: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub total_tokens: i64,
    pub cost_usd: Option<f64>,
    pub priced_turns: i64,
}

impl UsageTotals {
    /// The shape every usage route answers with, so the bot, conversation and host totals cannot
    /// drift into three slightly different objects.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "turns": self.turns,
            "input_tokens": self.input_tokens,
            "output_tokens": self.output_tokens,
            "total_tokens": self.total_tokens,
            "cost_usd": self.cost_usd,
            "priced_turns": self.priced_turns,
        })
    }
}

/// What one compaction did, for the route's response and its test.
#[derive(Clone, Debug, Serialize)]
pub struct CompressReport {
    /// Rows in the conversation, folded or not.
    pub total: i64,
    /// Rows this call folded into the summary.
    pub folded: i64,
    /// Rows still verbatim in the context (never fewer than [`COMPRESS_KEEP_RECENT`] when there was
    /// that much to keep).
    pub kept: i64,
}

/// One card's JSON, capped at the card contract's own ceiling (32 KB).
const CARD_SNAPSHOT_MAX_BYTES: u64 = 32 * 1024;

/// Six months. Long enough that "reopen the thread next week" is never a 404, short enough that
/// the table is bounded by recent conversation rather than by all of it.
const CARD_SNAPSHOT_RETENTION_SECONDS: f64 = 180.0 * 86_400.0;

/// The schema ladder, written down as a number rather than inferred from which tables happen to
/// exist. `PRAGMA user_version` carries it: a `bridge.db` written before accounts existed reports
/// 0, and every step is `CREATE TABLE IF NOT EXISTS`, so an old state directory upgrades in place on
/// the next boot instead of needing a migration command, a wiped database or an operator's memory.
///
/// 1 — devices, attachments, documents, bot/pet session pointers, push targets and watch, card
///     snapshots, harness transcripts. Everything the host owned before 2026-11-30.
/// 2 — `users` and `sessions`: the username + password sign-in (`docs/ACCOUNTS.md`).
/// 3 — `conversations`, and the two columns on `harness_messages` that hang a row off one
///     (`docs/CONVERSATIONS.md`): a row now belongs to a conversation, and a row folded into a
///     compaction's summary is marked rather than deleted.
/// 4 — `turn_usage`: what one harness turn cost, per turn, so the composer's counter and
///     `GET /v1/bots/{bot}/usage` can answer from a fact rather than a running estimate. One row
///     per turn id; a turn whose driver reported no usage has no row and is counted nowhere.
/// 5 — `rooms` and `room_events`: group chats this host owns itself. An engine host keeps its
///     rooms on the engine (`groups.*`); a host with no engine had no group chat at all, because
///     the translator in `rooms.rs` asked a socket that was not there.
/// 6 — `room_conversations`: which conversation a member answers in for one room. A room turn used
///     to speak in the bot's own chat conversation, so a line written in a group chat turned up in
///     that bot's direct chat.
/// 7 — `host_files`: the files a bot saved to the data volume and the owner downloaded from a signed
///     link (`docs/FILES.md`). The bytes are on disk; this is the one row that knows what a name
///     means, so a listing and a download agree after a restart.
/// 8 — the bot-message kind on `harness_messages`: `kind`, the two participants, the direction and
///     the reply. One bot speaking to another is a row in *both* transcripts (`bot_message.rs`), and
///     five nullable columns are the whole shape; the labelled sentence stays in `content`.
pub(crate) const SCHEMA_VERSION: i32 = 9;

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL;\n PRAGMA foreign_keys=ON;")?;
        let from: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        // `from` is a number this file wrote, never text from a request; the comparisons are the
        // ladder. A database at 0 may already have the v1 tables (that is what "old state dir"
        // means), which is why every statement below is IF NOT EXISTS rather than a bare CREATE.
        if from < 1 {
            conn.execute_batch(SCHEMA_V1)?;
        }
        if from < 2 {
            conn.execute_batch(SCHEMA_V2)?;
        }
        if from < 3 {
            conn.execute_batch(SCHEMA_V3)?;
        }
        if from < 4 {
            conn.execute_batch(SCHEMA_V4)?;
        }
        if from < 5 {
            conn.execute_batch(SCHEMA_V5)?;
        }
        if from < 6 {
            conn.execute_batch(SCHEMA_V6)?;
        }
        if from < 7 {
            conn.execute_batch(SCHEMA_V7)?;
        }
        if from < 8 {
            conn.execute_batch(SCHEMA_V8)?;
        }
        if from < 9 {
            conn.execute_batch(SCHEMA_V9)?;
        }
        if from < SCHEMA_VERSION {
            // A const integer formatted into a pragma: there is no bound-parameter form for this one.
            conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))?;
        }
        Self::migrate_legacy_rows(&conn)?;
        restrict_db_permissions(path);
        Ok(Self { conn: Mutex::new(conn) })
    }
}

/// Schema 1 — everything the host owned before accounts. Kept verbatim so a database written by an
/// older release (which never set `user_version`) can be re-opened by this one: each statement is
/// IF NOT EXISTS, so running it against the tables it already has changes nothing.
const SCHEMA_V1: &str = "
             CREATE TABLE IF NOT EXISTS devices (
                 device_id   TEXT PRIMARY KEY,
                 name        TEXT NOT NULL,
                 platform    TEXT NOT NULL,
                 public_key  TEXT NOT NULL,
                 refresh_hash TEXT NOT NULL,
                 created_at  REAL NOT NULL,
                 last_seen_at REAL,
                 revoked     INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS idx_devices_revoked ON devices(revoked);
             CREATE TABLE IF NOT EXISTS attachments (
                 attachment_id TEXT PRIMARY KEY,
                 device_id     TEXT NOT NULL,
                 name          TEXT NOT NULL,
                 size          INTEGER NOT NULL,
                 sha256        TEXT NOT NULL,
                 created_at    REAL NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_attachments_device ON attachments(device_id);
             CREATE TABLE IF NOT EXISTS documents (
                 key        TEXT PRIMARY KEY,
                 json       TEXT NOT NULL,
                 updated_at REAL NOT NULL
             );
             -- The shared session pointer, one row per bot profile. A pointer, not a transcript:
             -- two paired devices read it to agree on which conversation is open for a bot.
             CREATE TABLE IF NOT EXISTS bot_sessions (
                 profile           TEXT PRIMARY KEY,
                 stored_session_id TEXT NOT NULL,
                 updated_at        REAL NOT NULL
             );
             -- The desktop pet's OWN conversation, one row per bot profile. Separate from
             -- `bot_sessions` on purpose: a balloon question is answered in a small bounded
             -- session, while the pointer above is the endless transcript the app opens.
             CREATE TABLE IF NOT EXISTS pet_sessions (
                 profile           TEXT PRIMARY KEY,
                 stored_session_id TEXT NOT NULL,
                 updated_at        REAL NOT NULL
             );
             -- Bark relay targets, one row per device: where this device's banners go. The key is a
             -- credential (`http://host:port/<KEY>`), so the database file itself is 0600 — see
             -- `restrict_db_permissions` — and nothing here is ever logged or echoed.
             CREATE TABLE IF NOT EXISTS push_targets (
                 device_id    TEXT PRIMARY KEY,
                 provider     TEXT NOT NULL,
                 endpoint     TEXT NOT NULL,
                 key          TEXT NOT NULL,
                 preset_bot   TEXT,
                 updated_at   REAL NOT NULL
             );
             -- The newest bot message already announced, per profile. One row is the whole guard: it
             -- deduplicates a restart and throttles a chatty bot to one banner per interval.
             CREATE TABLE IF NOT EXISTS push_watch (
                 profile      TEXT PRIMARY KEY,
                 last_at      REAL NOT NULL
             );
             -- Who last put a prompt into a bot: `human` means the reply is the answer to something
             -- the owner just asked, which is not news worth a banner.
             CREATE TABLE IF NOT EXISTS push_prompts (
                 profile      TEXT PRIMARY KEY,
                 at           REAL NOT NULL,
                 source       TEXT NOT NULL
             );
             -- Per-message snapshots of an agent card (`/v1/cards/{id}`). The file the marker names
             -- lives in the bot's working directory and can be cleaned up or rewritten by a later
             -- turn, so the first successful read is kept here and a reopened thread draws it.
             -- Message-addressed on purpose: two messages naming the same file never collide, and a
             -- later rewrite cannot change what an earlier message showed. `json` is capped at the
             -- card contract's 32 KB by the writer.
             CREATE TABLE IF NOT EXISTS card_snapshots (
                 session_id TEXT NOT NULL,
                 message_id TEXT NOT NULL,
                 card_id    TEXT NOT NULL,
                 json       TEXT NOT NULL,
                 mtime      TEXT NOT NULL,
                 updated_at REAL NOT NULL,
                 PRIMARY KEY (session_id, message_id, card_id)
             );
             CREATE INDEX IF NOT EXISTS idx_card_snapshots_updated
                 ON card_snapshots(updated_at);
             -- A harness-backed bot's transcript, owned by *this* service: the harness child holds
             -- no database, so history, paging, search previews and unread counts read this table
             -- (`harness_turn.rs`, `previews.rs`). Same five fields the engine's own `messages`
             -- table carries, minus the display bookkeeping a transcript nobody compacts does not
             -- need. One row per half of a turn, in the order it was written.
             CREATE TABLE IF NOT EXISTS harness_messages (
                 id         INTEGER PRIMARY KEY AUTOINCREMENT,
                 bot        TEXT NOT NULL,
                 session_id TEXT NOT NULL,
                 turn_id    TEXT NOT NULL,
                 role       TEXT NOT NULL,
                 content    TEXT NOT NULL,
                 timestamp  REAL NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_harness_messages_bot
                 ON harness_messages(bot, id);";

/// Schema 2 — username + password sign-in (`docs/ACCOUNTS.md`). Two tables and nothing else:
///
/// * `users` — one row per person. `username` is unique case-insensitively (`COLLATE NOCASE`, which
///   is ASCII-only; `docs/ACCOUNTS.md` says so rather than pretending otherwise). `pw_hash` is a
///   full argon2id PHC string, salt included; `pw_params` is the same parameters in a readable form
///   so a future change can tell which rows predate it without parsing every hash. `disabled_at`
///   is a tombstone: a disabled user keeps its row (and its audit trail) but cannot sign in.
/// * `sessions` — one row per device that can act. Only the SHA-256 of the bearer token is stored,
///   never the token. `user_id` is NULL for a session minted by a pairing code (a device, not a
///   person); every session is revoked the same way regardless.
const SCHEMA_V2: &str = "
    CREATE TABLE IF NOT EXISTS users (
        id          TEXT PRIMARY KEY,
        username    TEXT NOT NULL COLLATE NOCASE UNIQUE,
        pw_hash     TEXT NOT NULL,
        pw_params   TEXT NOT NULL,
        created_at  REAL NOT NULL,
        disabled_at REAL
    );
    CREATE TABLE IF NOT EXISTS sessions (
        id           TEXT PRIMARY KEY,
        user_id      TEXT,
        token_hash   TEXT NOT NULL UNIQUE,
        created_at   REAL NOT NULL,
        last_used_at REAL NOT NULL,
        expires_at   REAL NOT NULL,
        revoked_at   REAL,
        label        TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions(user_id);
    CREATE INDEX IF NOT EXISTS idx_sessions_expiry ON sessions(expires_at);
";

/// Schema 3 — conversations. One row per conversation a bot has had, and two columns on
/// `harness_messages` so a row belongs to one.
///
/// * `conversations` — the endless conversation per bot is the row with `archived = 0`; the partial
///   unique index is what makes that a fact rather than a convention. A reset/archive marks the row
///   `archived = 1` (rows untouched) and starts a new one, so history is never deleted. `title` and
///   `hidden` are the owner's labels for it — beside the conversation, never a transcript row.
/// * `harness_messages.conversation_id` — which conversation the words belong to. Existing rows are
///   given `<bot>`'s original bucket (`harness-<bot>`, the id the transcript route has always
///   reported), so an upgrade reads exactly the conversation it read before.
/// * `harness_messages.folded` — set when a compaction folded the row into `conversations.base_context`.
///   The row stays: the UI never loses history, it only stops being replayed as context.
///
/// Every step is idempotent-by-version rather than `IF NOT EXISTS` (SQLite has no `ADD COLUMN IF NOT
/// EXISTS`), which is why the ladder above gates it on `user_version`.
const SCHEMA_V3: &str = "
    CREATE TABLE IF NOT EXISTS conversations (
        id           TEXT PRIMARY KEY,
        bot          TEXT NOT NULL,
        title        TEXT,
        hidden       INTEGER NOT NULL DEFAULT 0,
        archived     INTEGER NOT NULL DEFAULT 0,
        resume_id    TEXT,
        base_context TEXT,
        created_at   REAL NOT NULL,
        updated_at   REAL NOT NULL,
        archived_at  REAL
    );
    CREATE INDEX IF NOT EXISTS idx_conversations_bot ON conversations(bot, archived);
    -- One current conversation per bot. A second `archived = 0` row would make \"which conversation
    -- is this\" ambiguous, so the database refuses it rather than a reader guessing.
    CREATE UNIQUE INDEX IF NOT EXISTS idx_conversations_one_current
        ON conversations(bot) WHERE archived = 0;
    ALTER TABLE harness_messages ADD COLUMN conversation_id TEXT NOT NULL DEFAULT '';
    ALTER TABLE harness_messages ADD COLUMN folded INTEGER NOT NULL DEFAULT 0;
    UPDATE harness_messages SET conversation_id = 'harness-' || bot WHERE conversation_id = '';
    CREATE INDEX IF NOT EXISTS idx_harness_messages_conversation
        ON harness_messages(conversation_id, id);
    INSERT OR IGNORE INTO conversations
        (id, bot, title, hidden, archived, resume_id, base_context, created_at, updated_at, archived_at)
    SELECT conversation_id, bot, NULL, 0, 0, NULL, NULL,
           MIN(timestamp), MAX(timestamp), NULL
    FROM harness_messages
    GROUP BY bot, conversation_id;
";

/// Schema 4 — what a turn cost. One row per turn id, written once when the turn ends.
///
/// The numbers are exactly what the driver reported (`harness::TurnUsage`): input and output
/// tokens, the total it stated or the sum, and a cost when it named one. `source` says where the
/// numbers came from (`acp`, `driver`, or `none` when the row exists but carried nothing), so a
/// reader can tell "the driver said zero" from "the driver said nothing". A turn with no usage is
/// simply absent — the counter shows no number rather than a zero it invented.
///
/// `conversation_id` is the conversation the turn spoke in, so both totals the composer draws —
/// this turn, and this conversation — come from one table. The host total is the same table with
/// no filter, which is why there is no second ledger to drift from this one.
const SCHEMA_V4: &str = "
    CREATE TABLE IF NOT EXISTS turn_usage (
        turn_id         TEXT PRIMARY KEY,
        bot             TEXT NOT NULL,
        conversation_id TEXT NOT NULL DEFAULT '',
        model           TEXT,
        input_tokens    INTEGER NOT NULL DEFAULT 0,
        output_tokens   INTEGER NOT NULL DEFAULT 0,
        total_tokens    INTEGER NOT NULL DEFAULT 0,
        cost_usd        REAL,
        source          TEXT NOT NULL DEFAULT 'acp',
        recorded_at     REAL NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_turn_usage_bot ON turn_usage(bot);
    CREATE INDEX IF NOT EXISTS idx_turn_usage_conversation
        ON turn_usage(conversation_id);
";

/// Schema 5 — rooms this host owns. Two tables, because a room is a roster plus an append-only
/// transcript and the two change at different rates.
///
/// * `rooms` — one row per group chat. `members` is the frozen roster as JSON (`[{profile, handle,
///   display_name}]`): membership is decided at creation and never edited, which is what lets the
///   list draw faces without a join and keeps "who answers this send" a property of the room rather
///   than of the send. `latest_seq` is the high-water mark the app polls from; `updated_at` moves on
///   every line. `disbanded_at` hides the room from the list without deleting its log.
/// * `room_events` — the transcript, one row per line, `seq` dense from 1 per room. `kind` is
///   `message.user`, `message.member` or `message.system`; `speaker` is the bot's profile for a
///   member line and NULL for the owner's; `label` is what a reader shows (`you` is derived from
///   the kind, so a label is always the bot's name). `seq` is the primary key with `room_id`, so a
///   room cannot have two lines at one position.
///
/// The log is kept, not mirrored: an engine host never writes these tables (its rooms live on the
/// engine), and this host never invents a second copy of an engine's room.
const SCHEMA_V5: &str = "
    CREATE TABLE IF NOT EXISTS rooms (
        room_id      TEXT PRIMARY KEY,
        name         TEXT NOT NULL,
        members      TEXT NOT NULL,
        created_at   REAL NOT NULL,
        updated_at   REAL NOT NULL,
        latest_seq   INTEGER NOT NULL DEFAULT 0,
        disbanded_at REAL
    );
    CREATE INDEX IF NOT EXISTS idx_rooms_created ON rooms(created_at DESC);
    CREATE TABLE IF NOT EXISTS room_events (
        room_id     TEXT NOT NULL,
        seq         INTEGER NOT NULL,
        event_id    TEXT NOT NULL,
        kind        TEXT NOT NULL,
        speaker     TEXT,
        label       TEXT NOT NULL,
        text        TEXT NOT NULL,
        at          REAL NOT NULL,
        in_reply_to TEXT,
        PRIMARY KEY (room_id, seq)
    );
    CREATE INDEX IF NOT EXISTS idx_room_events_room ON room_events(room_id, seq);
";

/// Schema 6 — the conversation a room's member answers in.
///
/// A room turn used to speak in the bot's own chat conversation (`conversation_ensure`), which is
/// the transcript every app opens: the bot's line in a group chat appeared in its direct chat as
/// well. One conversation per `(room, member)` fixes that, and the mapping is a table rather than a
/// name convention because a room id and a bot id are both opaque strings a reader would otherwise
/// have to join by hand.
///
/// The conversations it points at are written `archived = 1` (`Store::room_conversation_ensure`),
/// which is what makes the fix hold: the partial unique index on `archived = 0` means such a row can
/// never take the bot's current slot, and every transcript reader joins `conversations` on
/// `archived = 0`, so a room's words never page into the chat. `room_events` stays the room's own log;
/// this table only says where a member's thinking happened.
const SCHEMA_V6: &str = "
    CREATE TABLE IF NOT EXISTS room_conversations (
        room_id         TEXT NOT NULL,
        bot             TEXT NOT NULL,
        conversation_id TEXT NOT NULL,
        created_at      REAL NOT NULL,
        PRIMARY KEY (room_id, bot)
    );
    CREATE INDEX IF NOT EXISTS idx_room_conversations_conversation
        ON room_conversations(conversation_id);
";

/// Schema 7 — the bot-to-owner file store. `(bot, name)` is the identity because the name on disk is
/// the name in the link; the sha256 is both the `ETag` and the sentence a script can compare.
const SCHEMA_V7: &str = "
    CREATE TABLE IF NOT EXISTS host_files (
        bot          TEXT NOT NULL,
        name         TEXT NOT NULL,
        size         INTEGER NOT NULL,
        sha256       TEXT NOT NULL,
        content_type TEXT NOT NULL,
        created_at   REAL NOT NULL,
        PRIMARY KEY (bot, name)
    );
    CREATE INDEX IF NOT EXISTS idx_host_files_created ON host_files(created_at DESC);
";

/// Schema 8 — one bot's words in another bot's transcript.
///
/// Five columns on the transcript table rather than a table beside it: a bot message *is* a
/// transcript row, it belongs in the same ordering, paging, search and archive as everything else,
/// and a reader that joins it in from a second table would have to re-sort the conversation to
/// place it. The participant columns are null on every row a person or the agent wrote, which is
/// why `kind` defaults to `chat`: an older reader sees an ordinary user row and nothing breaks.
const SCHEMA_V8: &str = "
    ALTER TABLE harness_messages ADD COLUMN kind TEXT NOT NULL DEFAULT 'chat';
    ALTER TABLE harness_messages ADD COLUMN bot_from TEXT;
    ALTER TABLE harness_messages ADD COLUMN bot_to TEXT;
    ALTER TABLE harness_messages ADD COLUMN bot_direction TEXT;
    ALTER TABLE harness_messages ADD COLUMN bot_text TEXT;
    ALTER TABLE harness_messages ADD COLUMN bot_reply TEXT;
    CREATE INDEX IF NOT EXISTS idx_harness_messages_kind ON harness_messages(bot, kind);
";

/// Schema 9 — room attachments and idempotent send ledger.
const SCHEMA_V9: &str = "
    CREATE TABLE IF NOT EXISTS room_attachments (
        attachment_id TEXT PRIMARY KEY,
        room_id       TEXT NOT NULL,
        upload_id     TEXT NOT NULL,
        name          TEXT NOT NULL,
        media_type    TEXT NOT NULL,
        byte_count    INTEGER NOT NULL,
        sha256        TEXT NOT NULL,
        kind          TEXT NOT NULL,
        storage_name  TEXT NOT NULL,
        status        TEXT NOT NULL,
        created_at    REAL NOT NULL,
        expires_at    REAL NOT NULL,
        event_id      TEXT,
        position      INTEGER NOT NULL DEFAULT 0,
        UNIQUE(room_id, upload_id)
    );
    CREATE INDEX IF NOT EXISTS idx_room_attachments_event
        ON room_attachments(room_id, event_id, position);
    CREATE TABLE IF NOT EXISTS room_sends (
        room_id     TEXT NOT NULL,
        event_id    TEXT NOT NULL,
        fingerprint TEXT NOT NULL,
        status      TEXT NOT NULL,
        owner_seq   INTEGER,
        created_at  REAL NOT NULL,
        updated_at  REAL NOT NULL,
        PRIMARY KEY (room_id, event_id)
    );
    CREATE TABLE IF NOT EXISTS room_send_members (
        room_id    TEXT NOT NULL,
        event_id   TEXT NOT NULL,
        bot        TEXT NOT NULL,
        status     TEXT NOT NULL,
        detail     TEXT,
        updated_at REAL NOT NULL,
        PRIMARY KEY (room_id, event_id, bot)
    );
";

/// The `kind` on every transcript row a person or the agent wrote: the column's default, so a row
/// from an older release and a row from this one read the same.
pub const KIND_CHAT: &str = "chat";

/// The `kind` on a row one bot addressed to another. The participants and the direction ride in
/// the columns beside it; see `Store::append_bot_message`.
pub const KIND_BOT_MESSAGE: &str = "bot-message";

/// The `kind` on a routine's prompt row. A routine fires its prompt as the turn's words, but the
/// prompt is the bot's own long instruction text, not something the owner said: the transcript
/// draws the report and leaves the prompt behind the `routine` kind (`prompt_hidden` in the route
/// shape) so the chat shows what the bot did, not the instructions it was given.
pub const KIND_ROUTINE: &str = "routine";
/// The `kind` on a card action's prompt row. A card tap is a control, not a chat message: its
/// action text (`APPROVE c-…`) reaches the agent as the turn's words, but the row is hidden from
/// every shown transcript the same way a routine's prompt is.
pub const KIND_CARD: &str = "card";

/// The columns every `HarnessRow` reader selects, in the order `harness_row_from` reads them.
/// One list, so the paged transcript, the single-row read and the search cannot disagree about
/// which column is which when one of them gains a field.
const HARNESS_COLUMNS: &str = "m.id, m.session_id, m.turn_id, m.role, m.content, m.timestamp, \
                               m.kind, m.bot_from, m.bot_to, m.bot_direction, m.bot_text, m.bot_reply";

/// Read one `HarnessRow` from `HARNESS_COLUMNS`, starting at `base` — 0 for a plain select, 1 when
/// a caller (the search) put `m.bot` in front of them.
fn harness_row_from(r: &rusqlite::Row<'_>, base: usize) -> rusqlite::Result<HarnessRow> {
    Ok(HarnessRow {
        id: r.get(base)?,
        session_id: r.get(base + 1)?,
        turn_id: r.get(base + 2)?,
        role: r.get(base + 3)?,
        content: r.get(base + 4)?,
        timestamp: r.get(base + 5)?,
        kind: r.get(base + 6)?,
        bot_from: r.get(base + 7)?,
        bot_to: r.get(base + 8)?,
        bot_direction: r.get(base + 9)?,
        bot_text: r.get(base + 10)?,
        bot_reply: r.get(base + 11)?,
    })
}

/// One `host_files` row. Shared by the single-row read and the listing, so the two cannot disagree
/// about which column is the content type.
fn host_file_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<HostFile> {
    Ok(HostFile {
        bot: row.get(0)?,
        name: row.get(1)?,
        size: row.get(2)?,
        sha256: row.get(3)?,
        content_type: row.get(4)?,
        created_at: row.get(5)?,
    })
}

/// One `conversations` row by id, scoped to its bot, on a connection the caller already holds. The
/// single place a `Conversation` is selected, so the chat route and a room's mapping cannot disagree
/// about which columns make one.
fn conversation_by_id(conn: &Connection, bot: &str, id: &str) -> Option<Conversation> {
    conn.query_row(
        "SELECT id, bot, title, hidden, archived, resume_id, base_context,
                created_at, updated_at, archived_at
         FROM conversations WHERE bot = ?1 AND id = ?2",
        params![bot, id],
        conversation_row,
    )
    .optional()
    .ok()
    .flatten()
}

/// The mapped room conversation for a `(room, member)` pair, when the mapping and the conversation
/// both still exist.
fn room_conversation_row(conn: &Connection, room_id: &str, bot: &str) -> Option<Conversation> {
    let id: Option<String> = conn
        .query_row(
            "SELECT conversation_id FROM room_conversations WHERE room_id = ?1 AND bot = ?2",
            params![room_id, bot],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    id.and_then(|id| conversation_by_id(conn, bot, &id))
}

/// Map one `conversations` row, selected in the order every reader above asks for it.
fn conversation_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Conversation> {
    Ok(Conversation {
        id: r.get(0)?,
        bot: r.get(1)?,
        title: r.get(2)?,
        hidden: r.get::<_, i64>(3)? != 0,
        archived: r.get::<_, i64>(4)? != 0,
        resume_id: r.get(5)?,
        base_context: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        archived_at: r.get(9)?,
    })
}

impl Store {
    /// Backfill, not a migration: before accounts, a `devices` row was the only record of a paired
    /// device. The device list the account routes answer comes from `sessions`, so a device paired
    /// by an older release has to have a row there too — otherwise "revoke it like any other" would
    /// be a list that silently omits the oldest devices. `token_hash` gets a value that can never be
    /// a SHA-256 (`legacy:` prefix), so it authenticates nothing: the credential stays the refresh
    /// token in `devices`, exactly as before.
    ///
    /// Runs on every open and is idempotent, so a device paired by a release that forgot to write the
    /// session is repaired on the next boot rather than becoming invisible.
    fn migrate_legacy_rows(conn: &Connection) -> rusqlite::Result<()> {
        let ts = now();
        conn.execute(
            "INSERT OR IGNORE INTO sessions
                 (id, user_id, token_hash, created_at, last_used_at, expires_at, revoked_at, label)
             SELECT d.device_id,
                    NULL,
                    'legacy:' || d.device_id,
                    d.created_at,
                    COALESCE(d.last_seen_at, d.created_at),
                    ?1 + ?2,
                    CASE WHEN d.revoked = 1 THEN d.created_at END,
                    d.name || ' (' || d.platform || ')'
             FROM devices d
             WHERE NOT EXISTS (SELECT 1 FROM sessions s WHERE s.id = d.device_id)",
            params![ts, crate::accounts::SESSION_ABSOLUTE_SECONDS],
        )?;
        Ok(())
    }

    /// Whether a device may still act (exists and was not revoked). Card sessions check this on
    /// every read, so revoking a device ends its boards immediately rather than in two minutes.
    pub fn device_active(&self, device_id: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT revoked FROM devices WHERE device_id = ?1",
            params![device_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .ok()
        .flatten()
        .map(|revoked| revoked == 0)
        .unwrap_or(false)
    }

    pub fn count_active(&self) -> i64 {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT COUNT(*) FROM devices WHERE revoked = 0", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
    }

    pub fn add_device(
        &self,
        device_id: &str,
        name: &str,
        platform: &str,
        public_key: &str,
        refresh_hash: &str,
    ) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO devices (device_id, name, platform, public_key, refresh_hash, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![device_id, name, platform, public_key, refresh_hash, now()],
        );
    }

    /// Verify a refresh token for a device id. Returns None for unknown, revoked or mismatched.
    pub fn verify_refresh(&self, device_id: &str, refresh_hash: &str) -> Option<Device> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT device_id, name, platform, created_at, last_seen_at, revoked, refresh_hash
                 FROM devices WHERE device_id = ?1",
                params![device_id],
                |r| {
                    Ok((
                        Device {
                            device_id: r.get(0)?,
                            name: r.get(1)?,
                            platform: r.get(2)?,
                            created_at: r.get(3)?,
                            last_seen_at: r.get(4)?,
                            revoked: r.get::<_, i64>(5)? != 0,
                        },
                        r.get::<_, String>(6)?,
                    ))
                },
            )
            .optional()
            .ok()
            .flatten()?;

        let (device, stored_hash) = row;
        if device.revoked || !constant_time_eq(stored_hash.as_bytes(), refresh_hash.as_bytes()) {
            return None;
        }
        Some(device)
    }

    pub fn touch(&self, device_id: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE devices SET last_seen_at = ?2 WHERE device_id = ?1",
            params![device_id, now()],
        );
    }

    pub fn list(&self) -> Vec<Device> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = match conn.prepare(
            "SELECT device_id, name, platform, created_at, last_seen_at, revoked
             FROM devices ORDER BY created_at DESC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map([], |r| {
            Ok(Device {
                device_id: r.get(0)?,
                name: r.get(1)?,
                platform: r.get(2)?,
                created_at: r.get(3)?,
                last_seen_at: r.get(4)?,
                revoked: r.get::<_, i64>(5)? != 0,
            })
        });
        match rows {
            Ok(iter) => iter.filter_map(|r| r.ok()).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Revoke and null the refresh hash in the same statement, so a revoke lands even if a request
    /// was already in flight with a valid token.
    pub fn revoke(&self, device_id: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE devices SET revoked = 1, refresh_hash = '' WHERE device_id = ?1 AND revoked = 0",
            params![device_id],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// `Some(true)` when this host has a revoked `devices` row for the id, `Some(false)` when the
    /// row is live, and `None` when there is no `devices` row at all — an account sign-in has only
    /// a `sessions` row.
    ///
    /// The three answers are what let a route say "I do not know this id" instead of the cheerful
    /// `revoked: false` this host used to return for a typo, and what lets a purge refusal be
    /// about the *device* rather than about a missing table.
    pub fn device_revoked(&self, device_id: &str) -> Option<bool> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT revoked FROM devices WHERE device_id = ?1",
            params![device_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .ok()
        .flatten()
        .map(|revoked| revoked != 0)
    }

    /// Is this id anything at all on this host — a `devices` row, a `sessions` row, or both?
    ///
    /// A paired device has both, a password sign-in only a session, and a stale id from an app's
    /// list neither. `require_device` cannot answer this: it accepts the local CLI principal, which
    /// is not a row, and it answers 401 (a credential question) where a delete route needs 404 (an
    /// address question).
    pub fn knows(&self, id: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        let found = conn
            .query_row("SELECT 1 FROM devices WHERE device_id = ?1", params![id], |_| Ok(()))
            .optional()
            .ok()
            .flatten()
            .is_some();
        if found {
            return true;
        }
        conn.query_row("SELECT 1 FROM sessions WHERE id = ?1", params![id], |_| Ok(()))
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    /// The attachment files (`<id>-<name>`, as `upload_attachment` wrote them) a device uploaded.
    ///
    /// Read **before** [`Store::purge`]: the `attachments` rows are the only index to the bytes, so
    /// a caller that wants to delete both has to hold the names first or leave files behind that
    /// nothing can ever name again.
    pub fn attachment_files(&self, device_id: &str) -> Vec<String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = match conn.prepare(
            "SELECT attachment_id || '-' || name FROM attachments WHERE device_id = ?1",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map(params![device_id], |r| r.get::<_, String>(0));
        match rows {
            Ok(iter) => iter.filter_map(|r| r.ok()).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Forget a revoked id, in one transaction: the `devices` row, its `sessions` row, the
    /// attachments it uploaded and its banner target. One of four words comes back:
    ///
    /// * `"removed"` — nothing on this host answers to that id any more;
    /// * `"live"` — the id still has access, so there is nothing to forget. Revoking is the step
    ///   that cuts a device off, and this function must not be a second way to do it: a removal
    ///   that also revokes would let a mis-tap on a live row lock a device out and erase the
    ///   evidence in one go;
    /// * `"missing"` — no row anywhere, so the caller holds an id this host never had (a stale
    ///   list, or their typo). That is a 404, not a success;
    /// * `"failed"` — the write was refused, which the route reports as a 500 rather than as any
    ///   of the three above.
    ///
    /// One transaction because a half-purged device is worse than none: a `devices` row gone with
    /// its session left standing would leave a bearer working against a record that no screen can
    /// show.
    pub fn purge(&self, id: &str) -> &'static str {
        let mut conn = self.conn.lock().unwrap();
        let tx = match conn.transaction() {
            Ok(tx) => tx,
            Err(_) => return "failed",
        };
        let device: Option<i64> = tx
            .query_row("SELECT revoked FROM devices WHERE device_id = ?1", params![id], |r| r.get(0))
            .optional()
            .ok()
            .flatten();
        let session: Option<Option<f64>> = tx
            .query_row("SELECT revoked_at FROM sessions WHERE id = ?1", params![id], |r| r.get(0))
            .optional()
            .ok()
            .flatten();
        if device.is_none() && session.is_none() {
            return "missing";
        }
        let device_live = device == Some(0);
        let session_live = matches!(session, Some(None));
        if device_live || session_live {
            return "live";
        }
        let _ = tx.execute("DELETE FROM devices WHERE device_id = ?1", params![id]);
        let _ = tx.execute("DELETE FROM sessions WHERE id = ?1", params![id]);
        let _ = tx.execute("DELETE FROM attachments WHERE device_id = ?1", params![id]);
        let _ = tx.execute("DELETE FROM push_targets WHERE device_id = ?1", params![id]);
        match tx.commit() {
            Ok(_) => "removed",
            Err(_) => "failed",
        }
    }

    pub fn add_attachment(&self, a: &Attachment) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO attachments (attachment_id, device_id, name, size, sha256, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![a.attachment_id, a.device_id, a.name, a.size, a.sha256, a.created_at],
        );
    }

    pub fn get_attachment(&self, attachment_id: &str) -> Option<Attachment> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT attachment_id, device_id, name, size, sha256, created_at
             FROM attachments WHERE attachment_id = ?1",
            params![attachment_id],
            |r| {
                Ok(Attachment {
                    attachment_id: r.get(0)?,
                    device_id: r.get(1)?,
                    name: r.get(2)?,
                    size: r.get(3)?,
                    sha256: r.get(4)?,
                    created_at: r.get(5)?,
                })
            },
        )
        .optional()
        .ok()
        .flatten()
    }

    /// Owner-scoped delete: a device can only remove what it uploaded.
    pub fn delete_attachment(&self, attachment_id: &str, device_id: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM attachments WHERE attachment_id = ?1 AND device_id = ?2",
            params![attachment_id, device_id],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    // ---- the host's own file store (`files.rs`, `docs/FILES.md`) -----------------------------

    /// Record a saved file. `INSERT OR REPLACE` because the same `(bot, name)` is only ever written
    /// again by the migration that re-reads a store, and the last write is the truth then.
    pub fn put_host_file(&self, file: &HostFile) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT OR REPLACE INTO host_files (bot, name, size, sha256, content_type, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![file.bot, file.name, file.size, file.sha256, file.content_type, file.created_at],
        );
    }

    pub fn host_file(&self, bot: &str, name: &str) -> Option<HostFile> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT bot, name, size, sha256, content_type, created_at
             FROM host_files WHERE bot = ?1 AND name = ?2",
            params![bot, name],
            host_file_row,
        )
        .optional()
        .ok()
        .flatten()
    }

    /// Newest first. `None` is every bot's files (the web page draws one list); `Some(bot)` is one
    /// bot's, which is what a bot's own script asks for.
    pub fn host_files(&self, bot: Option<&str>) -> Vec<HostFile> {
        let conn = self.conn.lock().unwrap();
        let sql = match bot {
            Some(_) => {
                "SELECT bot, name, size, sha256, content_type, created_at
                 FROM host_files WHERE bot = ?1
                 ORDER BY created_at DESC, name ASC"
            }
            None => {
                "SELECT bot, name, size, sha256, content_type, created_at
                 FROM host_files ORDER BY created_at DESC, name ASC"
            }
        };
        let mut statement = match conn.prepare(sql) {
            Ok(statement) => statement,
            Err(_) => return Vec::new(),
        };
        let rows = match bot {
            Some(bot) => statement.query_map(params![bot], host_file_row),
            None => statement.query_map([], host_file_row),
        };
        match rows {
            Ok(rows) => rows.filter_map(Result::ok).collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn delete_host_file(&self, bot: &str, name: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM host_files WHERE bot = ?1 AND name = ?2",
            params![bot, name],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    // ---- bridge-owned documents -------------------------------------------------
    // Categories, defaults, icons, disabled bots and approvals are *ours*: the engine has no opinion
    // on them and they must survive an engine swap. One JSON document per key, in SQLite.

    pub fn doc_or(&self, key: &str, default: serde_json::Value) -> serde_json::Value {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT json FROM documents WHERE key = ?1", params![key], |r| {
            r.get::<_, String>(0)
        })
        .optional()
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(default)
    }

    pub fn set_doc(&self, key: &str, value: &serde_json::Value) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO documents (key, json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET json = ?2, updated_at = ?3",
            params![key, value.to_string(), now()],
        );
    }

    // ---- shared session pointers -----------------------------------------------
    // One row per bot profile: which conversation the paired devices should open. Keyed by profile
    // alone (every paired device is the same owner), upserted on write so the last write wins.

    pub fn get_bot_session(&self, profile: &str) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT stored_session_id FROM bot_sessions WHERE profile = ?1",
            params![profile],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn set_bot_session(&self, profile: &str, stored_session_id: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO bot_sessions (profile, stored_session_id, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(profile) DO UPDATE SET stored_session_id = ?2, updated_at = ?3",
            params![profile, stored_session_id, now()],
        );
    }

    /// The desktop pet's own session for one bot, or `None` when it has not been minted yet.
    ///
    /// Deliberately a different table from `bot_sessions`: that pointer is the conversation the
    /// app opens, and a balloon question must not be answered in it.
    pub fn get_bot_pet_session(&self, profile: &str) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT stored_session_id FROM pet_sessions WHERE profile = ?1",
            params![profile],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    /// Point the pet at a session — the mint, and again whenever the window is rotated.
    pub fn set_bot_pet_session(&self, profile: &str, stored_session_id: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO pet_sessions (profile, stored_session_id, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(profile) DO UPDATE SET stored_session_id = ?2, updated_at = ?3",
            params![profile, stored_session_id, now()],
        );
    }

    // ---- conversations -----------------------------------------------------------
    // One endless conversation per bot, plus the archived ones its owner put away. The rows live in
    // `harness_messages`, tagged with `conversation_id`; nothing here ever deletes a message.

    /// The conversation this bot is having now: the single `archived = 0` row, or `None` when the bot
    /// has never said anything (and its first turn has not started yet).
    pub fn conversation_current(&self, bot: &str) -> Option<Conversation> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, bot, title, hidden, archived, resume_id, base_context,
                    created_at, updated_at, archived_at
             FROM conversations WHERE bot = ?1 AND archived = 0
             ORDER BY created_at DESC LIMIT 1",
            params![bot],
            conversation_row,
        )
        .optional()
        .ok()
        .flatten()
    }

    /// The current conversation, creating the bot's first one when it has none.
    ///
    /// The first id is `harness-<bot>`, the bucket the transcript route has always reported and the
    /// id an upgraded database's rows were migrated under; every later one is `conversation-<token>`,
    /// because the first id belongs to the conversation that was archived.
    pub fn conversation_ensure(&self, bot: &str) -> Conversation {
        if let Some(current) = self.conversation_current(bot) {
            return current;
        }
        self.conversation_start(bot)
    }

    /// One conversation by id, scoped to its bot — an id that belongs to another bot is not found.
    pub fn conversation_get(&self, bot: &str, id: &str) -> Option<Conversation> {
        let conn = self.conn.lock().unwrap();
        conversation_by_id(&conn, bot, id)
    }

    /// The bot that owns a conversation id, whichever id it is — `harness-<bot>` for the first one,
    /// `conversation-<token>` after a reset.
    ///
    /// The card route is handed only the `session` its client sent, and a direct host's session ids
    /// are conversation ids in *this* database (`harness_turn.rs` mints them), not engine session
    /// rows. Reading the owner back is what lets that route find a harness bot's directories at
    /// all; without it every card on a direct host answered `no_such_card` before it looked.
    pub fn conversation_bot(&self, id: &str) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT bot FROM conversations WHERE id = ?1",
            params![id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    /// The conversation this member answers in for one room, or `None` when the pair has not spoken
    /// yet (and no conversation has been minted for it).
    ///
    /// A mapping whose conversation is gone reads as `None`, so the caller mints a fresh one rather
    /// than writing rows under an id no reader can find.
    pub fn room_conversation(&self, room_id: &str, bot: &str) -> Option<Conversation> {
        let conn = self.conn.lock().unwrap();
        room_conversation_row(&conn, room_id, bot)
    }

    /// The room-scoped conversation for `(room_id, bot)`, minted on first use: `room-<token>`,
    /// `archived = 1`, `hidden = 1`.
    ///
    /// A new function rather than [`Store::conversation_start`] because that one writes
    /// `archived = 0` — the row the apps open. On a bot with no conversation yet it would take the
    /// current slot, which is the owner's direct chat silently switching to a group chat; on one with
    /// a conversation the partial unique index would refuse the insert outright. Archived is what
    /// makes a room turn unable to touch either: the index excludes it, and every transcript reader
    /// (`harness_page`, `harness_recent`, `harness_preview`, search) joins on `archived = 0`.
    ///
    /// `None` means the rows could not be stored. The caller must refuse the turn: falling back to
    /// the bot's chat is the bug this function exists to prevent.
    pub fn room_conversation_ensure(&self, room_id: &str, bot: &str) -> Option<Conversation> {
        let conn = self.conn.lock().unwrap();
        if let Some(existing) = room_conversation_row(&conn, room_id, bot) {
            return Some(existing);
        }
        let at = now();
        let id = format!("room-{}", crate::auth::random_token(12));
        // Both rows or neither: a mapping with no conversation would answer `None` for ever, and a
        // conversation with no mapping would be an archived row in nobody's history.
        let tx = conn.unchecked_transaction().ok()?;
        let wrote = tx
            .execute(
                "INSERT INTO conversations
                    (id, bot, title, hidden, archived, resume_id, base_context,
                     created_at, updated_at, archived_at)
                 VALUES (?1, ?2, NULL, 1, 1, NULL, NULL, ?3, ?3, ?3)",
                params![id, bot, at],
            )
            .unwrap_or(0);
        // `DO UPDATE` rather than `OR IGNORE`: a mapping can survive its conversation (a bot deleted
        // and re-created under the same name), and a mapping that was never refreshed would refuse
        // that bot's room turns for ever.
        let mapped = wrote == 1
            && tx
                .execute(
                    "INSERT INTO room_conversations (room_id, bot, conversation_id, created_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(room_id, bot)
                     DO UPDATE SET conversation_id = excluded.conversation_id,
                                   created_at = excluded.created_at",
                    params![room_id, bot, id, at],
                )
                .unwrap_or(0)
                == 1;
        if !mapped || tx.commit().is_err() {
            return None;
        }
        conversation_by_id(&conn, bot, &id)
    }

    /// Start an empty conversation for a bot. The caller archives the previous one first; the partial
    /// unique index would refuse a second current row anyway.
    ///
    /// `harness-<bot>` is used only when no conversation with that id exists yet, so a reset can never
    /// collide with the conversation it just archived.
    pub fn conversation_start(&self, bot: &str) -> Conversation {
        let conn = self.conn.lock().unwrap();
        let taken: bool = conn
            .query_row(
                "SELECT 1 FROM conversations WHERE id = ?1",
                params![format!("harness-{bot}")],
                |_| Ok(true),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or(false);
        let id = if taken {
            format!("conversation-{}", crate::auth::random_token(9))
        } else {
            format!("harness-{bot}")
        };
        let at = now();
        let _ = conn.execute(
            "INSERT INTO conversations
                (id, bot, title, hidden, archived, resume_id, base_context,
                 created_at, updated_at, archived_at)
             VALUES (?1, ?2, NULL, 0, 0, NULL, NULL, ?3, ?3, NULL)",
            params![id, bot, at],
        );
        Conversation {
            id,
            bot: bot.to_string(),
            title: None,
            hidden: false,
            archived: false,
            resume_id: None,
            base_context: None,
            created_at: at,
            updated_at: at,
            archived_at: None,
        }
    }

    /// Rename and/or hide a conversation. `title: Some(None)` clears it; `None` leaves it alone — the
    /// same absent-vs-explicit-`null` rule `PATCH /v1/bots/{bot}` uses. `false` when no such row.
    pub fn conversation_set_meta(
        &self,
        bot: &str,
        id: &str,
        title: Option<Option<String>>,
        hidden: Option<bool>,
    ) -> bool {
        let conn = self.conn.lock().unwrap();
        let mut changed = 0usize;
        if let Some(title) = title {
            changed = changed.max(
                conn.execute(
                    "UPDATE conversations SET title = ?3, updated_at = ?4
                     WHERE bot = ?1 AND id = ?2",
                    params![bot, id, title, now()],
                )
                .unwrap_or(0),
            );
        }
        if let Some(hidden) = hidden {
            changed = changed.max(
                conn.execute(
                    "UPDATE conversations SET hidden = ?3, updated_at = ?4
                     WHERE bot = ?1 AND id = ?2",
                    params![bot, id, hidden as i32, now()],
                )
                .unwrap_or(0),
            );
        }
        changed > 0
    }

    /// End the current conversation and start an empty one, in one step under one lock: from any
    /// reader's point of view the previous conversation is archived and the new one exists.
    ///
    /// Returns `(archived, current)`. The archived value is the conversation that was current, with
    /// its message count, so the route can report what was kept; `None` when the bot had nothing.
    pub fn conversation_reset(&self, bot: &str) -> (Option<Conversation>, Conversation) {
        let archived = self.conversation_current(bot).and_then(|conversation| {
            if self.conversation_total(bot, &conversation.id) == 0 {
                // Nothing was said: there is nothing to keep, and an empty archived conversation is
                // noise in the list. Clearing the resume id is still the meaningful part of a reset.
                self.conversation_set_resume(bot, &conversation.id, None);
                self.conversation_set_base_context(bot, &conversation.id, None);
                return None;
            }
            let at = now();
            let conn = self.conn.lock().unwrap();
            let moved = conn
                .execute(
                    "UPDATE conversations SET archived = 1, archived_at = ?3, updated_at = ?3,
                            resume_id = NULL
                     WHERE bot = ?1 AND id = ?2 AND archived = 0",
                    params![bot, conversation.id, at],
                )
                .unwrap_or(0);
            if moved == 0 {
                return None;
            }
            Some(Conversation { archived: true, archived_at: Some(at), resume_id: None, ..conversation })
        });
        (archived, self.conversation_start(bot))
    }

    /// Every conversation of this bot that is archived, newest first, with what it holds.
    ///
    /// A room's conversation is archived too — that is how it stays out of the current slot — but it
    /// is not part of the owner's chat history: it is the context one member answers in for one
    /// group chat, and the room's own log is where those words are read. The mapping table is the
    /// authority for the exclusion, so no second flag can drift from it.
    pub fn conversation_archived(&self, bot: &str) -> Vec<ArchivedConversation> {
        let conn = self.conn.lock().unwrap();
        let sql = "SELECT c.id, c.title, c.hidden, c.created_at, c.archived_at,
                          COUNT(m.id), MIN(m.timestamp), MAX(m.timestamp)
                   FROM conversations c
                   LEFT JOIN harness_messages m
                          ON m.conversation_id = c.id AND m.bot = c.bot
                         AND length(trim(m.content)) > 0
                   WHERE c.bot = ?1 AND c.archived = 1
                     AND NOT EXISTS (SELECT 1 FROM room_conversations rc
                                      WHERE rc.bot = c.bot AND rc.conversation_id = c.id)
                   GROUP BY c.id
                   ORDER BY c.archived_at DESC, c.created_at DESC";
        conn.prepare(sql)
            .and_then(|mut stmt| {
                let rows = stmt
                    .query_map(params![bot], |r| {
                        Ok(ArchivedConversation {
                            session_id: r.get(0)?,
                            title: r.get(1)?,
                            hidden: r.get::<_, i64>(2)? != 0,
                            created_at: r.get(3)?,
                            archived_at: r.get(4)?,
                            messages: r.get(5)?,
                            first_at: r.get(6)?,
                            last_at: r.get(7)?,
                        })
                    })?
                    .filter_map(|r| r.ok())
                    .collect();
                Ok(rows)
            })
            .unwrap_or_default()
    }

    /// How many non-empty rows one conversation holds.
    pub fn conversation_total(&self, bot: &str, id: &str) -> i64 {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT COUNT(*) FROM harness_messages
             WHERE bot = ?1 AND conversation_id = ?2 AND length(trim(content)) > 0",
            params![bot, id],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
    }

    /// The ACP session id to offer `session/load`, when the driver can resume one.
    pub fn conversation_resume(&self, bot: &str) -> Option<String> {
        self.conversation_current(bot)
            .and_then(|c| c.resume_id)
            .filter(|id| !id.is_empty())
    }

    pub fn conversation_set_resume(&self, bot: &str, id: &str, resume: Option<&str>) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE conversations SET resume_id = ?3, updated_at = ?4 WHERE bot = ?1 AND id = ?2",
            params![bot, id, resume, now()],
        );
    }

    /// The compacted summary that stands in for the folded rows. `None` clears it.
    pub fn conversation_set_base_context(&self, bot: &str, id: &str, text: Option<&str>) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE conversations SET base_context = ?3, updated_at = ?4
             WHERE bot = ?1 AND id = ?2",
            params![bot, id, text, now()],
        );
    }

    /// Fold everything older than this conversation's newest [`COMPRESS_KEEP_RECENT`] rows into the
    /// summary the caller is about to store. Rows are marked (`folded = 1`), never removed: the
    /// transcript keeps every word, and only the *context* a new session is injected with shrinks.
    pub fn conversation_fold(&self, bot: &str, id: &str) -> CompressReport {
        let conn = self.conn.lock().unwrap();
        let total: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM harness_messages
                 WHERE bot = ?1 AND conversation_id = ?2 AND length(trim(content)) > 0",
                params![bot, id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if total == 0 {
            return CompressReport { total: 0, folded: 0, kept: 0 };
        }
        // The cut is the id of the oldest row that is being kept: everything strictly below it folds.
        // Fewer rows than the keep window means one row stays verbatim, so a one-row conversation
        // folds that row (there is no follow-up it could answer on its own).
        let keep = if total > COMPRESS_KEEP_RECENT { COMPRESS_KEEP_RECENT } else { total - 1 };
        let cut: Option<i64> = if keep <= 0 {
            None
        } else {
            conn.query_row(
                "SELECT MIN(id) FROM (
                     SELECT id FROM harness_messages
                     WHERE bot = ?1 AND conversation_id = ?2 AND length(trim(content)) > 0
                     ORDER BY id DESC LIMIT ?3)",
                params![bot, id, keep],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
        };
        let folded = match cut {
            Some(cut) => conn
                .execute(
                    "UPDATE harness_messages SET folded = 1
                     WHERE bot = ?1 AND conversation_id = ?2 AND folded = 0 AND id < ?3",
                    params![bot, id, cut],
                )
                .unwrap_or(0) as i64,
            None => conn
                .execute(
                    "UPDATE harness_messages SET folded = 1
                     WHERE bot = ?1 AND conversation_id = ?2 AND folded = 0",
                    params![bot, id],
                )
                .unwrap_or(0) as i64,
        };
        CompressReport { total, folded, kept: total - folded }
    }

    /// The rows a compaction would summarise: everything not yet folded, oldest first — which is
    /// exactly the part of the transcript the summary has to stand in for.
    pub fn conversation_unfolded(&self, bot: &str, id: &str) -> Vec<HarnessRow> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "SELECT {HARNESS_COLUMNS} FROM harness_messages m
             WHERE m.bot = ?1 AND m.conversation_id = ?2 AND m.folded = 0
               AND length(trim(m.content)) > 0
             ORDER BY m.id ASC"
        );
        conn.prepare(&sql)
            .and_then(|mut stmt| {
                let rows = stmt
                    .query_map(params![bot, id], |r| harness_row_from(r, 0))?
                    .filter_map(|r| r.ok())
                    .collect();
                Ok(rows)
            })
            .unwrap_or_default()
    }

    // ---- harness transcripts ----------------------------------------------------
    // A harness-backed bot's conversation, written by the turn pipeline and read by history, the
    // previews route and context injection. The harness child holds no database of its own, so
    // this table is the only place the words live.

    /// One row, in the order the turn produced it. `content` may be empty: an assistant row is
    /// inserted at the start of a turn so its id is known while deltas still stream, and filled in
    /// (`finish_harness_message`) when the turn ends.
    ///
    /// The row belongs to the bot's **current** conversation, resolved here rather than by the caller:
    /// a turn that started before a reset must not write into the conversation that replaced it, and
    /// one place deciding that is what keeps the two from disagreeing.
    ///
    /// The turn pipeline uses the explicit form ([`Store::append_harness_message_to`]) because it also
    /// knows *which* conversation it is speaking in; this one is for callers that mean "now" — tests that
    /// seed a transcript, and anything else that has no conversation id to name.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn append_harness_message(
        &self,
        bot: &str,
        session_id: &str,
        turn_id: &str,
        role: &str,
        content: &str,
    ) -> i64 {
        let conversation = self.conversation_ensure(bot);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO harness_messages
                (bot, session_id, turn_id, role, content, timestamp, conversation_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![bot, session_id, turn_id, role, content, now(), conversation.id],
        )
        .ok();
        conn.last_insert_rowid()
    }

    /// One bot's words in another bot's transcript — the row `bot_message.rs` writes after a
    /// delivery, and the one both apps draw without the label.
    ///
    /// `direction` is `in` on the receiver's transcript and `out` on the sender's, so a reader never
    /// has to work out which side it is looking at from the names: the same exchange is two rows,
    /// each saying who spoke to whom and which end of it this chat holds. `content` is the labelled
    /// sentence the agent reads (`Assistant (cody) → Ops: …`) — the human-facing row ignores it and
    /// draws the bare words from the participant columns.
    ///
    /// The role is the honest one per side: a message that arrived is a `user` row in the
    /// receiver's transcript (that is what the receiver's agent saw), and one that left is an
    /// `assistant` row in the sender's. Nothing else about the row differs from a chat row, which
    /// is what keeps paging, search and the archive working without a second query.
    pub fn append_bot_message(
        &self,
        bot: &str,
        session_id: &str,
        from: &str,
        to: &str,
        direction: &str,
        content: &str,
        text: &str,
        reply: Option<&str>,
    ) -> i64 {
        let conversation = self.conversation_ensure(bot);
        let role = if direction == "out" { "assistant" } else { "user" };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO harness_messages
                (bot, session_id, turn_id, role, content, timestamp, conversation_id,
                 kind, bot_from, bot_to, bot_direction, bot_text, bot_reply)
             VALUES (?1, ?2, '', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                bot,
                session_id,
                role,
                content,
                now(),
                conversation.id,
                KIND_BOT_MESSAGE,
                from,
                to,
                direction,
                text,
                reply
            ],
        )
        .ok();
        conn.last_insert_rowid()
    }

    /// One row by its id, in the same shape `harness_page` answers — what a bot-message write
    /// hands the event stream so an open chat draws the row it just stored.
    pub fn harness_row(&self, bot: &str, id: i64) -> Option<HarnessRow> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            &format!("SELECT {HARNESS_COLUMNS} FROM harness_messages m WHERE m.bot = ?1 AND m.id = ?2"),
            params![bot, id],
            |r| harness_row_from(r, 0),
        )
        .ok()
    }

    /// Append a row to a **named** conversation, for the one caller that knows which one it means: a
    /// steer, which must land in the conversation its turn is speaking in even if a reset happened
    /// while the turn was running.
    pub fn append_harness_message_to(
        &self,
        bot: &str,
        conversation_id: &str,
        session_id: &str,
        turn_id: &str,
        role: &str,
        content: &str,
    ) -> i64 {
        self.append_harness_message_kind(
            bot,
            conversation_id,
            session_id,
            turn_id,
            role,
            content,
            KIND_CHAT,
        )
    }

    /// The same insert as [`Store::append_harness_message_to`], with the row's `kind` set.
    ///
    /// A routine's prompt row is written with [`KIND_ROUTINE`]: it is a `user` row so the agent's
    /// transcript and the marker ("the user's current request") agree, but the prompt is the
    /// bot's own instructions rather than the owner's words, and the reader hides it.
    pub fn append_harness_message_kind(
        &self,
        bot: &str,
        conversation_id: &str,
        session_id: &str,
        turn_id: &str,
        role: &str,
        content: &str,
        kind: &str,
    ) -> i64 {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO harness_messages
                (bot, session_id, turn_id, role, content, timestamp, conversation_id, kind)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![bot, session_id, turn_id, role, content, now(), conversation_id, kind],
        )
        .ok();
        conn.last_insert_rowid()
    }

    /// Write the finished text of an assistant row that was inserted empty.
    pub fn finish_harness_message(&self, bot: &str, id: i64, content: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE harness_messages SET content = ?3 WHERE bot = ?1 AND id = ?2",
            params![bot, id, content],
        );
    }

    /// Take an opened-but-empty assistant row back out: a turn that failed before it said anything
    /// must not leave a blank row in the conversation.
    pub fn remove_harness_message(&self, bot: &str, id: i64) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "DELETE FROM harness_messages WHERE bot = ?1 AND id = ?2 AND content = ''",
            params![bot, id],
        );
    }

    /// Move a row to the turn that actually answered it.
    ///
    /// A message the owner sent while a turn was running on a driver that cannot take one mid-turn
    /// is written as a row **at once**, under the turn it interrupted. When the queue fires it, its
    /// words are spoken as the next turn — so the row must belong to that turn, or the transcript
    /// would show a message filed under one turn answered by another. The words and the timestamp
    /// never change; only the turn that claims them. The row already exists, so nothing is written
    /// twice.
    pub fn restamp_harness_message(&self, bot: &str, id: i64, turn_id: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE harness_messages SET turn_id = ?3 WHERE bot = ?1 AND id = ?2",
            params![bot, id, turn_id],
        );
    }

    /// A page of one bot's transcript, oldest first, bounded to a limit and (optionally) to rows
    /// older than `before_id` — the same cursor arithmetic `session.history` uses, so a client that
    /// pages one can page the other.
    ///
    /// Only the **current** conversation's rows: an archived conversation is still in the table (the
    /// archive route counts it), but the transcript the app opens is the one the bot is having now.
    pub fn harness_page(
        &self,
        bot: &str,
        before_id: Option<i64>,
        limit: i64,
    ) -> Vec<HarnessRow> {
        let conn = self.conn.lock().unwrap();
        let limit = limit.clamp(1, 200);
        // One column list, one mapper: the paged read, the single-row read and the search all ask
        // for a `HarnessRow`, and three copies of eleven indices is three places to forget a column.
        // A routine's prompt row stays in the table (context injection and compaction read it),
        // but it is the bot's own instructions, not words anyone in the chat said: every reader
        // that pages the *shown* transcript — both apps, the browser page and the preview — leaves
        // it out here, once.
        let sql = match before_id {
            Some(_) => format!(
                "SELECT {HARNESS_COLUMNS} FROM harness_messages m
                 JOIN conversations c
                   ON c.id = m.conversation_id AND c.bot = m.bot AND c.archived = 0
                 WHERE m.bot = ?1 AND m.id < ?2 AND m.kind NOT IN ('{KIND_ROUTINE}', '{KIND_CARD}')
                 ORDER BY m.id DESC LIMIT ?3"
            ),
            None => format!(
                "SELECT {HARNESS_COLUMNS} FROM harness_messages m
                 JOIN conversations c
                   ON c.id = m.conversation_id AND c.bot = m.bot AND c.archived = 0
                 WHERE m.bot = ?1 AND m.kind NOT IN ('{KIND_ROUTINE}', '{KIND_CARD}')
                 ORDER BY m.id DESC LIMIT ?2"
            ),
        };
        let rows = || -> rusqlite::Result<Vec<HarnessRow>> {
            let mut stmt = conn.prepare(&sql)?;
            let map = |r: &rusqlite::Row<'_>| -> rusqlite::Result<HarnessRow> { harness_row_from(r, 0) };
            let mut rows: Vec<HarnessRow> = match before_id {
                Some(before) => stmt.query_map(params![bot, before, limit], map)?.filter_map(|r| r.ok()).collect(),
                None => stmt.query_map(params![bot, limit], map)?.filter_map(|r| r.ok()).collect(),
            };
            rows.reverse(); // newest-first fetch, oldest-first page
            Ok(rows)
        }();
        rows.unwrap_or_default()
    }

    /// Every bot's current transcript, searched the way `GET /v1/search` searches an engine's store:
    /// case-insensitive `LIKE`, current conversations only, newest first.
    ///
    /// One reader, one query — the web search page and any later caller ask this instead of opening
    /// `harness_messages` themselves, so "what a search finds" cannot drift from "what a search
    /// reads". `needle` is escaped so a literal `%` or `_` matches itself, and the per-bot cap is the
    /// caller's global limit: the page groups what it is given.
    pub fn search_harness(&self, needle: &str, limit: i64) -> Vec<HarnessHit> {
        let conn = self.conn.lock().unwrap();
        let escaped = needle
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pattern = format!("%{escaped}%");
        let sql = format!(
            "SELECT m.bot, {HARNESS_COLUMNS}
             FROM harness_messages m
             JOIN conversations c
               ON c.id = m.conversation_id AND c.bot = m.bot AND c.archived = 0
             WHERE m.role IN ('user', 'assistant')
               AND m.kind NOT IN ('{KIND_ROUTINE}', '{KIND_CARD}')
               AND m.content IS NOT NULL AND length(trim(m.content)) > 0
               AND m.content LIKE ?1 ESCAPE '\\'
             ORDER BY m.timestamp DESC, m.id DESC LIMIT ?2"
        );
        conn.prepare(&sql)
            .and_then(|mut stmt| {
                let rows = stmt
                    .query_map(params![pattern, limit.clamp(1, 200)], |r| {
                        Ok(HarnessHit {
                            bot: r.get(0)?,
                            row: harness_row_from(r, 1)?,
                        })
                    })?
                    .filter_map(|r| r.ok())
                    .collect();
                Ok(rows)
            })
            .unwrap_or_default()
    }

    /// Whether one conversation holds a routine's prompt row — the marker the transcript route
    /// reports as `prompt_hidden`, since `harness_page` leaves those rows out.
    pub fn has_routine_prompt(&self, bot: &str, conversation_id: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM harness_messages
                           WHERE bot = ?1 AND conversation_id = ?2 AND kind = ?3)",
            params![bot, conversation_id, KIND_ROUTINE],
            |r| r.get::<_, i64>(0),
        )
        .map(|found| found != 0)
        .unwrap_or(false)
    }

    /// How much transcript this bot has, so a client can stop paging before it asks.
    pub fn harness_total(&self, bot: &str) -> i64 {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT COUNT(*) FROM harness_messages m
             JOIN conversations c
               ON c.id = m.conversation_id AND c.bot = m.bot AND c.archived = 0
             WHERE m.bot = ?1 AND length(trim(m.content)) > 0",
            params![bot],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
    }

    /// The newest non-empty rows of the bot's **current** conversation, oldest first — the context a
    /// fresh ACP session is injected with.
    ///
    /// A thin wrapper over [`Store::harness_recent_in`] so the chat keeps meaning "the conversation
    /// the apps open". A room's turn asks the explicit form with its own conversation id: injecting
    /// the direct chat's rows into a group chat would be the same leak the other way round.
    pub fn harness_recent(&self, bot: &str, count: i64) -> Vec<HarnessRow> {
        match self.conversation_current(bot) {
            Some(conversation) => self.harness_recent_in(bot, &conversation.id, count),
            None => Vec::new(),
        }
    }

    /// The newest non-empty rows of one conversation, oldest first.
    ///
    /// Rows a compaction folded are skipped: the summary stands in for them, and replaying both would
    /// send the same conversation to the model twice.
    pub fn harness_recent_in(
        &self,
        bot: &str,
        conversation_id: &str,
        count: i64,
    ) -> Vec<HarnessRow> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            // The inner list is `HARNESS_COLUMNS` itself, not a copy: the copy this replaced had
            // lost `bot_text`, and `filter_map(|r| r.ok())` below turned that into an empty answer
            // rather than an error — a bot with a full transcript was injected with no context.
            "SELECT {HARNESS_COLUMNS}
             FROM (SELECT {HARNESS_COLUMNS}
                   FROM harness_messages m
                   JOIN conversations c
                     ON c.id = m.conversation_id AND c.bot = m.bot
                   WHERE m.bot = ?1 AND m.conversation_id = ?2 AND m.folded = 0
                     AND length(trim(m.content)) > 0
                   ORDER BY m.id DESC LIMIT ?3) m
             ORDER BY m.id ASC"
        );
        conn.prepare(&sql)
            .and_then(|mut stmt| {
                let rows = stmt
                    .query_map(params![bot, conversation_id, count.clamp(0, 64)], |r| {
                        harness_row_from(r, 0)
                    })?
                    .filter_map(|r| r.ok())
                    .collect();
                Ok(rows)
            })
            .unwrap_or_default()
    }

    /// How many turns this bot answered after `since` (epoch seconds) — the unread count for a
    /// harness-backed bot, the same rule `previews::unread_count` applies to the engine's rows.
    pub fn harness_unread(&self, bot: &str, since: f64) -> i64 {
        if !(since > 0.0) {
            return 0;
        }
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT COUNT(*) FROM harness_messages m
             JOIN conversations c
               ON c.id = m.conversation_id AND c.bot = m.bot AND c.archived = 0
             WHERE m.bot = ?1 AND m.role = 'assistant' AND m.timestamp > ?2
               AND length(trim(m.content)) > 0",
            params![bot, since],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
    }

    /// The newest conversation row of one harness-backed bot: what the list row shows. `None` after a
    /// reset or an archive — the fresh conversation has said nothing yet, and a preview must not be
    /// the conversation the owner just put away.
    pub fn harness_preview(&self, bot: &str) -> Option<HarnessRow> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "SELECT {HARNESS_COLUMNS}
             FROM harness_messages m
             JOIN conversations c
               ON c.id = m.conversation_id AND c.bot = m.bot AND c.archived = 0
             WHERE m.bot = ?1 AND length(trim(m.content)) > 0
               AND m.role IN ('user','assistant')
               AND m.kind NOT IN ('{KIND_ROUTINE}', '{KIND_CARD}')
             ORDER BY m.id DESC LIMIT 1"
        );
        conn.query_row(&sql, params![bot], |r| harness_row_from(r, 0))
            .ok()
    }

    /// The bot whose transcript was written to most recently — the bot the owner last spoke to.
    ///
    /// Used by the roster's one-shot pre-warm: after a daemon restart, the bot that is most likely
    /// to be opened is the one that was open. `None` on a host that has never had a harness turn —
    /// there is nothing to warm yet, and guessing a bot would spawn a child for nobody.
    pub fn harness_last_bot(&self) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT bot FROM harness_messages WHERE length(trim(content)) > 0
             ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
    }

    // ---- what a turn cost ------------------------------------------------------
    // One row per turn (`turn_usage`, schema 4). The writers are the two turn pipelines
    // (`harness_turn::drive_turn` and `web::turn::run`); the readers are the totals below, which
    // serve `GET /v1/bots/{bot}/usage` and the per-conversation line the composer draws.

    /// Record one turn's usage. Idempotent by turn id: a retried write replaces the row rather than
    /// counting the turn twice, which is what makes the totals safe to recompute.
    pub fn record_turn_usage(
        &self,
        bot: &str,
        conversation_id: &str,
        turn_id: &str,
        model: Option<&str>,
        input_tokens: i64,
        output_tokens: i64,
        total_tokens: i64,
        cost_usd: Option<f64>,
        source: &str,
    ) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO turn_usage
                (turn_id, bot, conversation_id, model, input_tokens, output_tokens,
                 total_tokens, cost_usd, source, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(turn_id) DO UPDATE SET
                input_tokens = excluded.input_tokens,
                output_tokens = excluded.output_tokens,
                total_tokens = excluded.total_tokens,
                cost_usd = excluded.cost_usd,
                model = excluded.model,
                source = excluded.source,
                recorded_at = excluded.recorded_at",
            params![
                turn_id,
                bot,
                conversation_id,
                model,
                input_tokens,
                output_tokens,
                total_tokens,
                cost_usd,
                source,
                now(),
            ],
        );
    }

    /// The totals over one `WHERE` clause, so bot, conversation and host totals are one query shape.
    fn usage_where(&self, clause: &str, arg: &str) -> UsageTotals {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "SELECT COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0),
                    COALESCE(SUM(total_tokens), 0), SUM(cost_usd), COUNT(cost_usd)
             FROM turn_usage WHERE {clause}"
        );
        conn.query_row(&sql, params![arg], |r| {
            Ok(UsageTotals {
                turns: r.get(0)?,
                input_tokens: r.get(1)?,
                output_tokens: r.get(2)?,
                total_tokens: r.get(3)?,
                cost_usd: r.get(4)?,
                priced_turns: r.get(5)?,
            })
        })
        .unwrap_or_default()
    }

    /// Every turn this bot has run, in every conversation it has had.
    pub fn usage_for_bot(&self, bot: &str) -> UsageTotals {
        self.usage_where("bot = ?1", bot)
    }

    /// One conversation of one bot — what the composer's session counter shows.
    pub fn usage_for_conversation(&self, conversation_id: &str) -> UsageTotals {
        self.usage_where("conversation_id = ?1", conversation_id)
    }

    /// Daily token and cost totals since `since` (a unix timestamp), oldest day first. Days with
    /// no turns are simply absent; the page draws zeros for them.
    pub fn usage_daily(&self, since: f64) -> Vec<serde_json::Value> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = match conn.prepare(
            "SELECT strftime('%Y-%m-%d', recorded_at, 'unixepoch') AS day,
                    COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0),
                    COALESCE(SUM(total_tokens), 0), SUM(cost_usd), COUNT(cost_usd)
             FROM turn_usage WHERE recorded_at >= ?1
             GROUP BY day ORDER BY day ASC",
        ) {
            Ok(stmt) => stmt,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map(params![since], |r| {
            Ok(serde_json::json!({
                "day": r.get::<_, String>(0)?,
                "turns": r.get::<_, i64>(1)?,
                "input_tokens": r.get::<_, i64>(2)?,
                "output_tokens": r.get::<_, i64>(3)?,
                "total_tokens": r.get::<_, i64>(4)?,
                "cost_usd": r.get::<_, Option<f64>>(5)?,
                "priced_turns": r.get::<_, i64>(6)?,
            }))
        });
        rows.map(|iter| iter.flatten().collect()).unwrap_or_default()
    }

    /// All-time totals split by model name (`unknown` when a turn named none), biggest first.
    pub fn usage_by_model(&self) -> Vec<serde_json::Value> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = match conn.prepare(
            "SELECT COALESCE(NULLIF(model, ''), 'unknown'), COUNT(*),
                    COALESCE(SUM(total_tokens), 0), SUM(cost_usd), COUNT(cost_usd)
             FROM turn_usage GROUP BY 1 ORDER BY 3 DESC, 1 ASC",
        ) {
            Ok(stmt) => stmt,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map([], |r| {
            Ok(serde_json::json!({
                "model": r.get::<_, String>(0)?,
                "turns": r.get::<_, i64>(1)?,
                "total_tokens": r.get::<_, i64>(2)?,
                "cost_usd": r.get::<_, Option<f64>>(3)?,
                "priced_turns": r.get::<_, i64>(4)?,
            }))
        });
        rows.map(|iter| iter.flatten().collect()).unwrap_or_default()
    }

    /// Remove a user row that was cancelled before it ever reached the model.
    pub fn delete_queued_message(&self, bot: &str, id: i64) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "DELETE FROM harness_messages WHERE bot = ?1 AND id = ?2 AND role = 'user'",
            params![bot, id],
        );
    }

    /// The whole host, split by bot, newest spend first. Ties break on the bot name so the order is
    /// stable across two reads of the same data.
    pub fn usage_by_bot(&self) -> Vec<(String, UsageTotals)> {
        let bots: Vec<String> = {
            let conn = self.conn.lock().unwrap();
            let mut stmt = match conn.prepare("SELECT DISTINCT bot FROM turn_usage ORDER BY bot") {
                Ok(stmt) => stmt,
                Err(_) => return Vec::new(),
            };
            stmt.query_map([], |r| r.get::<_, String>(0))
                .map(|rows| rows.flatten().collect())
                .unwrap_or_default()
        };
        let mut out: Vec<(String, UsageTotals)> =
            bots.into_iter().map(|bot| {
                let totals = self.usage_for_bot(&bot);
                (bot, totals)
            }).collect();
        out.sort_by(|a, b| b.1.total_tokens.cmp(&a.1.total_tokens).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// One turn's own row, as the turn record a caller can read back.
    pub fn usage_for_turn(&self, turn_id: &str) -> Option<serde_json::Value> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT bot, conversation_id, model, input_tokens, output_tokens, total_tokens,
                    cost_usd, source, recorded_at
             FROM turn_usage WHERE turn_id = ?1",
            params![turn_id],
            |r| {
                let model: Option<String> = r.get(2)?;
                let cost: Option<f64> = r.get(6)?;
                Ok(serde_json::json!({
                    "turn_id": turn_id,
                    "bot": r.get::<_, String>(0)?,
                    "conversation_id": r.get::<_, String>(1)?,
                    "model": model,
                    "input_tokens": r.get::<_, i64>(3)?,
                    "output_tokens": r.get::<_, i64>(4)?,
                    "total_tokens": r.get::<_, i64>(5)?,
                    "cost_usd": cost,
                    "source": r.get::<_, String>(7)?,
                    "recorded_at": r.get::<_, f64>(8)?,
                }))
            },
        )
        .ok()
    }

    /// The newest turn this bot has, optionally narrowed to one conversation. `None` when it has
    /// run no turns (or none in that conversation), which is what makes `"last"` answer null.
    pub fn latest_turn_usage(&self, bot: &str, conversation_id: Option<&str>) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        match conversation_id {
            Some(conversation) => conn
                .query_row(
                    "SELECT turn_id FROM turn_usage
                     WHERE bot = ?1 AND conversation_id = ?2
                     ORDER BY recorded_at DESC, rowid DESC LIMIT 1",
                    params![bot, conversation],
                    |r| r.get::<_, String>(0),
                )
                .ok(),
            None => conn
                .query_row(
                    "SELECT turn_id FROM turn_usage WHERE bot = ?1
                     ORDER BY recorded_at DESC, rowid DESC LIMIT 1",
                    params![bot],
                    |r| r.get::<_, String>(0),
                )
                .ok(),
        }
    }

    /// Delete every row this daemon's store holds per bot: the transcript, the shared session
    /// pointer, the pet's own session, the push bookkeeping. Returns the number of transcript rows
    /// removed, because that is what a delete destroys that a directory listing cannot show.
    ///
    /// Card snapshots and the stored ACP session id are keyed by a session id rather than by the
    /// bot; `harness_turn::forget_transcript` owns those keys and removes them.
    pub fn forget_bot(&self, bot: &str) -> i64 {
        let conn = self.conn.lock().unwrap();
        let messages = conn
            .execute("DELETE FROM harness_messages WHERE bot = ?1", params![bot])
            .unwrap_or(0) as i64;
        // The conversations themselves go with the transcript: a bot re-created under the same name
        // must not inherit the old one's titles, archive or resume id.
        let _ = conn.execute("DELETE FROM conversations WHERE bot = ?1", params![bot]);
        // And the rooms it answered in: the mapping would otherwise outlive the conversation it
        // points at, and a bot re-created under the same name must answer its rooms in fresh ones.
        let _ = conn.execute("DELETE FROM room_conversations WHERE bot = ?1", params![bot]);
        let _ = conn.execute("DELETE FROM bot_sessions WHERE profile = ?1", params![bot]);
        let _ = conn.execute("DELETE FROM pet_sessions WHERE profile = ?1", params![bot]);
        let _ = conn.execute("DELETE FROM push_watch WHERE profile = ?1", params![bot]);
        let _ = conn.execute("DELETE FROM push_prompts WHERE profile = ?1", params![bot]);
        // A deleted bot leaves no spend behind: a later bot with the same name starts at zero.
        let _ = conn.execute("DELETE FROM turn_usage WHERE bot = ?1", params![bot]);
        messages
    }

    /// Drop one `documents` row. A missing key is not an error: the row is the thing being removed.
    pub fn forget_doc(&self, key: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute("DELETE FROM documents WHERE key = ?1", params![key]);
    }

    /// Drop the card snapshots recorded under one transcript session. Message-addressed rows would
    /// otherwise outlive the conversation they belong to.
    pub fn forget_cards(&self, session_id: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "DELETE FROM card_snapshots WHERE session_id = ?1",
            params![session_id],
        );
    }

    // ---- push -------------------------------------------------------------------
    // The Bark relay: where a device's banners go, what has already been announced, and who asked
    // for the last prompt. `key` is a credential: it lives here and nowhere else — not in a log
    // line, not in a response body.

    /// Register (or replace) one device's relay. `preset_bot` is left alone on replace: it is the
    /// device's "I am reading this bot" claim, not part of the target.
    pub fn set_push_target(&self, device_id: &str, provider: &str, endpoint: &str, key: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO push_targets (device_id, provider, endpoint, key, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(device_id) DO UPDATE SET provider = excluded.provider,
                 endpoint = excluded.endpoint, key = excluded.key, updated_at = excluded.updated_at",
            params![device_id, provider, endpoint, key, now()],
        );
    }

    pub fn push_target(&self, device_id: &str) -> Option<PushTarget> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT device_id, provider, endpoint, key, preset_bot, updated_at
             FROM push_targets WHERE device_id = ?1",
            params![device_id],
            row_to_target,
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn push_targets(&self) -> Vec<PushTarget> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = match conn.prepare(
            "SELECT device_id, provider, endpoint, key, preset_bot, updated_at FROM push_targets",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map([], row_to_target);
        match rows {
            Ok(iter) => iter.filter_map(|r| r.ok()).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// The bot this device says it is looking at, stamped so a phone that slept mid-chat cannot
    /// silence a bot forever.
    pub fn set_push_presence(&self, device_id: &str, bot: Option<&str>) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE push_targets SET preset_bot = ?2, updated_at = ?3 WHERE device_id = ?1",
            params![device_id, bot, now()],
        );
    }

    pub fn push_watch(&self, profile: &str) -> Option<f64> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT last_at FROM push_watch WHERE profile = ?1",
            params![profile],
            |r| r.get::<_, f64>(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn set_push_watch(&self, profile: &str, last_at: f64) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO push_watch (profile, last_at) VALUES (?1, ?2)
             ON CONFLICT(profile) DO UPDATE SET last_at = excluded.last_at",
            params![profile, last_at],
        );
    }

    pub fn push_prompt(&self, profile: &str) -> Option<(f64, String)> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT at, source FROM push_prompts WHERE profile = ?1",
            params![profile],
            |r| Ok((r.get::<_, f64>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .ok()
        .flatten()
    }

    // ---- card snapshots ----------------------------------------------------------
    // One row per `(session, message, card)`: what that message showed the last time the card was
    // readable. See `cards.rs` for the route that writes and reads these.

    /// The last state a reader of this message saw, or `None` when no read has succeeded yet.
    pub fn card_snapshot(&self, session: &str, message: &str, card_id: &str) -> Option<(String, String)> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT json, mtime FROM card_snapshots
             WHERE session_id = ?1 AND message_id = ?2 AND card_id = ?3",
            params![session, message, card_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .ok()
        .flatten()
    }

    /// Insert the first read, then move it forward on every poll. A card larger than the contract's
    /// 32 KB is not stored at all — the route refuses it before reaching here, and this is the
    /// belt-and-braces cap on what the table can grow to.
    pub fn put_card_snapshot(
        &self,
        session: &str,
        message: &str,
        card_id: &str,
        json: &str,
        mtime: &str,
    ) {
        if json.len() as u64 > CARD_SNAPSHOT_MAX_BYTES {
            return;
        }
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO card_snapshots (session_id, message_id, card_id, json, mtime, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(session_id, message_id, card_id) DO UPDATE SET
                 json = excluded.json, mtime = excluded.mtime, updated_at = excluded.updated_at",
            params![session, message, card_id, json, mtime, now()],
        );
        // Retention, not a quota: a week-old thread still draws its cards, a season-old one may
        // not. Without this the table is the one piece of state that only ever grows.
        let _ = conn.execute(
            "DELETE FROM card_snapshots WHERE updated_at < ?1",
            params![now() - CARD_SNAPSHOT_RETENTION_SECONDS],
        );
    }

    /// Written by whatever knows a prompt came from a human. Nothing in this service does yet —
    /// the app's own turn goes straight to the engine over the spliced socket, and parsing every
    /// relay frame to guess is worse than the row simply being absent (an absent row means "do not
    /// suppress", which is the safe direction). The reader is live, so imported rows from a host
    /// that did stamp prompts keep working.
    #[allow(dead_code)]
    pub fn set_push_prompt(&self, profile: &str, source: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO push_prompts (profile, at, source) VALUES (?1, ?2, ?3)
             ON CONFLICT(profile) DO UPDATE SET at = excluded.at, source = excluded.source",
            params![profile, now(), source],
        );
    }

    // ---- accounts: users and sessions ---------------------------------------------------------
    // Storage only. The policy (argon2 parameters, expiries, throttling, what a failure answers)
    // lives in `crate::accounts`; nothing here hashes, compares or decides.

    pub fn count_users(&self) -> i64 {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
    }

    /// A user by name, case-insensitively (`COLLATE NOCASE` on the column, so this is an index
    /// seek, not a scan).
    pub fn user_by_username(&self, username: &str) -> Option<User> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, username, pw_hash, pw_params, created_at, disabled_at
             FROM users WHERE username = ?1",
            params![username],
            |r| {
                Ok(User {
                    id: r.get(0)?,
                    username: r.get(1)?,
                    pw_hash: r.get(2)?,
                    pw_params: r.get(3)?,
                    created_at: r.get(4)?,
                    disabled_at: r.get(5)?,
                })
            },
        )
        .optional()
        .ok()
        .flatten()
    }

    /// Insert a user, or refuse because the name is taken (`false`). The UNIQUE index is the
    /// arbiter, so two concurrent first-run creations cannot both win.
    pub fn create_user(&self, id: &str, username: &str, pw_hash: &str, pw_params: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO users (id, username, pw_hash, pw_params, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, username, pw_hash, pw_params, now()],
        )
        .is_ok()
    }

    /// Replace a user's password. `false` when there is no such user, so `reset` can say so.
    pub fn set_user_password(&self, username: &str, pw_hash: &str, pw_params: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE users SET pw_hash = ?2, pw_params = ?3 WHERE username = ?1",
            params![username, pw_hash, pw_params],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// Every user, oldest first. `pw_params` and `created_at` are for the operator: the former says
    /// which rows predate a parameter change, the latter when the account was made. Neither is
    /// returned by a route — the device list answers usernames, never a hash or its parameters.
    pub fn list_users(&self) -> Vec<User> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = match conn.prepare(
            "SELECT id, username, pw_hash, pw_params, created_at, disabled_at
             FROM users ORDER BY created_at ASC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map([], |r| {
            Ok(User {
                id: r.get(0)?,
                username: r.get(1)?,
                pw_hash: r.get(2)?,
                pw_params: r.get(3)?,
                created_at: r.get(4)?,
                disabled_at: r.get(5)?,
            })
        });
        match rows {
            Ok(iter) => iter.filter_map(|r| r.ok()).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// The only user, when there is exactly one. A device paired by a code is attributed to that
    /// person so the device list can say whose it is; with zero or several users there is no single
    /// answer, and NULL is the honest one.
    pub fn sole_user_id(&self) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id FROM users LIMIT 2").ok()?;
        let ids: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .ok()?
            .filter_map(|r| r.ok())
            .collect();
        match ids.len() {
            1 => ids.into_iter().next(),
            _ => None,
        }
    }

    /// Record a session. Only the hash of the bearer is handed in — the token itself never reaches
    /// this file. Expired tombstones are swept here (cheap, bounded) so the table cannot grow by a
    /// revoked row per sign-in forever.
    pub fn add_session(
        &self,
        id: &str,
        user_id: Option<&str>,
        token_hash: &str,
        label: &str,
        expires_at: f64,
    ) -> bool {
        let conn = self.conn.lock().unwrap();
        let ts = now();
        let _ = conn.execute(
            "DELETE FROM sessions WHERE expires_at < ?1",
            params![ts - 7.0 * 86_400.0],
        );
        conn.execute(
            "INSERT INTO sessions
                 (id, user_id, token_hash, created_at, last_used_at, expires_at, label)
             VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6)",
            params![id, user_id, token_hash, ts, expires_at, label],
        )
        .is_ok()
    }

    pub fn session_by_token_hash(&self, token_hash: &str) -> Option<SessionRow> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            &format!("{SESSION_SELECT} WHERE s.token_hash = ?1"),
            params![token_hash],
            row_to_session,
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn session_by_id(&self, id: &str) -> Option<SessionRow> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            &format!("{SESSION_SELECT} WHERE s.id = ?1"),
            params![id],
            row_to_session,
        )
        .optional()
        .ok()
        .flatten()
    }

    /// Move the idle clock forward. Called on every authenticated request, so it is one small
    /// UPDATE against a primary key.
    pub fn touch_session(&self, id: &str, at: f64) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE sessions SET last_used_at = ?2 WHERE id = ?1",
            params![id, at],
        );
    }

    /// Idempotent: revoking twice is the second call answering `false`, which the route reports as
    /// "not revoked" rather than pretending it did something.
    pub fn revoke_session(&self, id: &str, at: f64) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sessions SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
            params![id, at],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// Every live session of one user. This is what `duned user reset` is for: a password that may
    /// have leaked cannot be trusted, and neither can anything signed in with it.
    pub fn revoke_all_sessions(&self, user_id: &str, at: f64) -> usize {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE sessions SET revoked_at = ?2 WHERE user_id = ?1 AND revoked_at IS NULL",
            params![user_id, at],
        )
        .unwrap_or(0)
    }

    /// The device list. Every session, newest first, with the username (NULL for a device with no
    /// owner) and whether a `devices` row stands behind it — that pair is what "paired with a code"
    /// means to the reader, without a column that can disagree with `devices`.
    pub fn list_sessions(&self) -> Vec<SessionRow> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = match conn.prepare(&format!("{SESSION_SELECT} ORDER BY s.created_at DESC")) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map([], row_to_session);
        match rows {
            Ok(iter) => iter.filter_map(|r| r.ok()).collect(),
            Err(_) => Vec::new(),
        }
    }
}

/// One staged or claimed room file. Bytes live outside the database under an opaque
/// server-generated storage name; the display name never becomes a path.
#[derive(Clone, Debug)]
pub struct RoomAttachmentRow {
    pub attachment_id: String,
    pub room_id: String,
    pub upload_id: String,
    pub name: String,
    pub media_type: String,
    pub byte_count: i64,
    pub sha256: String,
    pub kind: String,
    pub storage_name: String,
    pub status: String,
    pub created_at: f64,
    pub expires_at: f64,
    pub event_id: Option<String>,
    pub position: i64,
}

/// One row of the idempotency ledger for an owner send.
#[derive(Clone, Debug)]
pub struct RoomSendRow {
    pub room_id: String,
    pub event_id: String,
    pub fingerprint: String,
    pub status: String,
    pub owner_seq: Option<i64>,
    pub created_at: f64,
    pub updated_at: f64,
}

#[derive(Clone, Debug)]
pub struct RoomSendMemberRow {
    pub bot: String,
    pub status: String,
    pub detail: Option<String>,
    pub updated_at: f64,
}

/// Outcome of atomically reserving a staging upload row under quota.
#[derive(Debug)]
pub enum RoomAttachmentInsert {
    Inserted,
    Existing(RoomAttachmentRow),
    Conflict,
    Full,
    Failed,
}

/// Outcome of atomically claiming one owner send.
#[derive(Debug)]
pub enum RoomSendClaim {
    Created {
        owner_seq: i64,
        send: RoomSendRow,
        attachments: Vec<RoomAttachmentRow>,
        members: Vec<String>,
    },
    Existing {
        send: RoomSendRow,
        attachments: Vec<RoomAttachmentRow>,
        members: Vec<RoomSendMemberRow>,
    },
    Conflict,
    Rejected(String),
}

/// One row of `rooms` — a group chat this host owns.
#[derive(Clone, Debug)]
pub struct Room {
    pub room_id: String,
    pub name: String,
    /// The frozen roster, as the JSON array `[{profile, handle, display_name}]`. Stored verbatim
    /// because it is written once at creation and read whole; there is no query that joins it.
    pub members: String,
    pub created_at: f64,
    pub updated_at: f64,
    pub latest_seq: i64,
    pub disbanded_at: Option<f64>,
}

/// One line of a room's transcript.
#[derive(Clone, Debug)]
pub struct RoomEvent {
    pub seq: i64,
    pub event_id: String,
    /// `message.user`, `message.member` or `message.system`.
    pub kind: String,
    /// The bot's profile for a member line, NULL for the owner's or a system line.
    pub speaker: Option<String>,
    /// What the transcript shows beside the line: the bot's name, or `Room` for a system line.
    pub label: String,
    pub text: String,
    pub at: f64,
    pub in_reply_to: Option<String>,
}

/// The columns `row_to_room` reads, in the order it reads them — one definition, so the list and a
/// single lookup cannot drift apart.
const ROOM_SELECT: &str =
    "SELECT room_id, name, members, created_at, updated_at, latest_seq, disbanded_at FROM rooms";

fn row_to_room(r: &rusqlite::Row<'_>) -> rusqlite::Result<Room> {
    Ok(Room {
        room_id: r.get(0)?,
        name: r.get(1)?,
        members: r.get(2)?,
        created_at: r.get(3)?,
        updated_at: r.get(4)?,
        latest_seq: r.get(5)?,
        disbanded_at: r.get(6)?,
    })
}

fn row_to_room_event(r: &rusqlite::Row<'_>) -> rusqlite::Result<RoomEvent> {
    Ok(RoomEvent {
        seq: r.get(0)?,
        event_id: r.get(1)?,
        kind: r.get(2)?,
        speaker: r.get(3)?,
        label: r.get(4)?,
        text: r.get(5)?,
        at: r.get(6)?,
        in_reply_to: r.get(7)?,
    })
}

impl Store {
    // ---- rooms this host owns ---------------------------------------------------
    // The engine keeps its own rooms (`groups.*`); these methods are the other half of that
    // bargain, used only when no engine owns the host (`rooms_host.rs`). One writer — the daemon —
    // so the max(seq)+1 insert is safe under the connection mutex.

    /// Create one room. `false` means the id is already taken; the caller mints another rather
    /// than reopening a room the owner did not ask for.
    pub fn room_create(&self, room_id: &str, name: &str, members: &str, at: f64) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO rooms
                 (room_id, name, members, created_at, updated_at, latest_seq, disbanded_at)
             VALUES (?1, ?2, ?3, ?4, ?4, 0, NULL)",
            params![room_id, name, members, at],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// The owner's rooms, newest first, disbanded ones left out. A disbanded room keeps its row (and
    /// its log) but is no longer part of the list the roster draws.
    pub fn room_list(&self, limit: i64) -> Vec<Room> {
        let conn = self.conn.lock().unwrap();
        let sql = format!(
            "{ROOM_SELECT} WHERE disbanded_at IS NULL ORDER BY created_at DESC, room_id DESC LIMIT ?1"
        );
        conn.prepare(&sql)
            .and_then(|mut stmt| {
                let rows = stmt.query_map(params![limit.clamp(1, 200)], row_to_room)?;
                Ok(rows.filter_map(|r| r.ok()).collect())
            })
            .unwrap_or_default()
    }

    /// One room by id, disbanded or not: the log route still answers for a room the owner hid, so a
    /// device that had it open is not told it never existed.
    pub fn room_get(&self, room_id: &str) -> Option<Room> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(&format!("{ROOM_SELECT} WHERE room_id = ?1"), params![room_id], row_to_room)
            .optional()
            .ok()
            .flatten()
    }

    /// A new name for a room the owner can still see. `false` means no such room, or it is
    /// disbanded — a hidden room is not renamed back into sight.
    pub fn room_rename(&self, room_id: &str, name: &str, at: f64) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE rooms SET name = ?2, updated_at = ?3
             WHERE room_id = ?1 AND disbanded_at IS NULL",
            params![room_id, name, at],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// Hide a room. The row and every line stay: a disband removes a chat from the list, it does not
    /// shred what was said, and the log route still answers for the id. `false` means there was
    /// nothing to disband (unknown, or already gone).
    pub fn room_disband(&self, room_id: &str, at: f64) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE rooms SET disbanded_at = ?2, updated_at = ?2
             WHERE room_id = ?1 AND disbanded_at IS NULL",
            params![room_id, at],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// Append one line and move the room's high-water mark with it. `None` means the room does not
    /// exist. The insert and the update happen under one lock, so `seq` is dense and a reader that
    /// polls `latest_seq` can never see a number that has no row.
    pub fn room_append(
        &self,
        room_id: &str,
        event_id: &str,
        kind: &str,
        speaker: Option<&str>,
        label: &str,
        text: &str,
        at: f64,
        in_reply_to: Option<&str>,
    ) -> Option<i64> {
        let conn = self.conn.lock().unwrap();
        let seq: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM room_events WHERE room_id = ?1",
                params![room_id],
                |r| r.get(0),
            )
            .ok()?;
        let inserted = conn
            .execute(
                "INSERT INTO room_events
                     (room_id, seq, event_id, kind, speaker, label, text, at, in_reply_to)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![room_id, seq, event_id, kind, speaker, label, text, at, in_reply_to],
            )
            .ok()?;
        if inserted == 0 {
            return None;
        }
        conn.execute(
            "UPDATE rooms SET latest_seq = ?2, updated_at = ?3 WHERE room_id = ?1",
            params![room_id, seq, at],
        )
        .ok()?;
        Some(seq)
    }

    /// One page of a room's transcript, **oldest first**.
    ///
    /// * `since` — only lines after that sequence (what the app polls with);
    /// * `before` — the newest `limit` lines older than that sequence (paging back);
    /// * neither — the newest `limit` lines, so reopening a long room draws its tail rather than
    ///   its first page.
    ///
    /// `latest_seq` is answered separately by [`Store::room_latest_seq`] so a page that is empty
    /// still tells the reader where the room has got to.
    pub fn room_events(
        &self,
        room_id: &str,
        since: Option<i64>,
        before: Option<i64>,
        limit: i64,
    ) -> Vec<RoomEvent> {
        let conn = self.conn.lock().unwrap();
        let limit = limit.clamp(1, 200);
        let columns = "SELECT seq, event_id, kind, speaker, label, text, at, in_reply_to
                       FROM room_events";
        let (sql, ascending) = match (since, before) {
            (Some(_), _) => (
                format!("{columns} WHERE room_id = ?1 AND seq > ?2 ORDER BY seq ASC LIMIT ?3"),
                true,
            ),
            (None, Some(_)) => (
                format!("{columns} WHERE room_id = ?1 AND seq < ?2 ORDER BY seq DESC LIMIT ?3"),
                false,
            ),
            (None, None) => (
                format!("{columns} WHERE room_id = ?1 ORDER BY seq DESC LIMIT ?2"),
                false,
            ),
        };
        let mut rows: Vec<RoomEvent> = conn
            .prepare(&sql)
            .and_then(|mut stmt| {
                let collected = match (since, before) {
                    (Some(since), _) => stmt
                        .query_map(params![room_id, since, limit], row_to_room_event)?
                        .filter_map(|r| r.ok())
                        .collect(),
                    (None, Some(before)) => stmt
                        .query_map(params![room_id, before, limit], row_to_room_event)?
                        .filter_map(|r| r.ok())
                        .collect(),
                    (None, None) => stmt
                        .query_map(params![room_id, limit], row_to_room_event)?
                        .filter_map(|r| r.ok())
                        .collect(),
                };
                Ok(collected)
            })
            .unwrap_or_default();
        if !ascending {
            rows.reverse();
        }
        rows
    }

    /// The room's high-water mark: the sequence of its newest line, 0 for an empty (or unknown)
    /// room. Read on its own so a poll answered with no lines still moves the caller's cursor to
    /// where the room actually is.
    pub fn room_latest_seq(&self, room_id: &str) -> i64 {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM room_events WHERE room_id = ?1",
            params![room_id],
            |r| r.get(0),
        )
        .unwrap_or(0)
    }

    /// The newest line in a room, for the roster's one-line preview.
    pub fn room_last_event(&self, room_id: &str) -> Option<RoomEvent> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT seq, event_id, kind, speaker, label, text, at, in_reply_to
             FROM room_events WHERE room_id = ?1 ORDER BY seq DESC LIMIT 1",
            params![room_id],
            row_to_room_event,
        )
        .optional()
        .ok()
        .flatten()
    }

    // MARK: Room attachments and send ledger (schema 9)

    fn attachment_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RoomAttachmentRow> {
        Ok(RoomAttachmentRow {
            attachment_id: r.get(0)?, room_id: r.get(1)?, upload_id: r.get(2)?,
            name: r.get(3)?, media_type: r.get(4)?, byte_count: r.get(5)?,
            sha256: r.get(6)?, kind: r.get(7)?, storage_name: r.get(8)?,
            status: r.get(9)?, created_at: r.get(10)?, expires_at: r.get(11)?,
            event_id: r.get(12)?, position: r.get(13)?,
        })
    }

    const ATTACHMENT_SELECT: &'static str = "SELECT attachment_id, room_id, upload_id, name, media_type, byte_count, sha256, kind, storage_name, status, created_at, expires_at, event_id, position FROM room_attachments";

    pub fn room_attachment_get(&self, room_id: &str, attachment_id: &str) -> Option<RoomAttachmentRow> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            &format!("{} WHERE room_id = ?1 AND attachment_id = ?2", Self::ATTACHMENT_SELECT),
            params![room_id, attachment_id], Self::attachment_row,
        ).optional().ok().flatten()
    }

    pub fn room_attachment_by_upload(&self, room_id: &str, upload_id: &str) -> Option<RoomAttachmentRow> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            &format!("{} WHERE room_id = ?1 AND upload_id = ?2", Self::ATTACHMENT_SELECT),
            params![room_id, upload_id], Self::attachment_row,
        ).optional().ok().flatten()
    }

    pub fn room_attachments_staged(&self, room_id: &str, now: f64) -> Vec<RoomAttachmentRow> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare(&format!(
            "{} WHERE room_id = ?1 AND status = 'staged' AND expires_at > ?2 ORDER BY position, created_at",
            Self::ATTACHMENT_SELECT
        )) else { return Vec::new() };
        stmt.query_map(params![room_id, now], Self::attachment_row)
            .map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
    }

    pub fn room_attachment_insert(&self, row: &RoomAttachmentRow) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO room_attachments
                (attachment_id, room_id, upload_id, name, media_type, byte_count, sha256, kind,
                 storage_name, status, created_at, expires_at, event_id, position)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![row.attachment_id, row.room_id, row.upload_id, row.name, row.media_type,
                    row.byte_count, row.sha256, row.kind, row.storage_name, row.status,
                    row.created_at, row.expires_at, row.event_id, row.position],
        ).map(|n| n > 0).unwrap_or(false)
    }

    /// Remove an uncommitted staged upload. Returns its storage name when removed.
    pub fn room_attachment_delete_staged(&self, room_id: &str, attachment_id: &str) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        let row = conn.query_row(
            &format!("{} WHERE room_id = ?1 AND attachment_id = ?2 AND status = 'staged'", Self::ATTACHMENT_SELECT),
            params![room_id, attachment_id], Self::attachment_row,
        ).optional().ok().flatten()?;
        let changed = conn.execute(
            "DELETE FROM room_attachments WHERE room_id = ?1 AND attachment_id = ?2 AND status = 'staged'",
            params![room_id, attachment_id],
        ).unwrap_or(0);
        if changed > 0 { Some(row.storage_name) } else { None }
    }

    /// Remove expired staged rows and return their storage names for file cleanup.
    pub fn room_attachments_expire(&self, room_id: &str, now: f64) -> Vec<String> {
        let conn = self.conn.lock().unwrap();
        let rows: Vec<RoomAttachmentRow> = conn.prepare(&format!(
            "{} WHERE room_id = ?1 AND status = 'staged' AND expires_at <= ?2", Self::ATTACHMENT_SELECT
        )).and_then(|mut stmt| stmt.query_map(params![room_id, now], Self::attachment_row)
            .map(|it| it.filter_map(|r| r.ok()).collect())).unwrap_or_default();
        let _ = conn.execute(
            "DELETE FROM room_attachments WHERE room_id = ?1 AND status = 'staged' AND expires_at <= ?2",
            params![room_id, now],
        );
        rows.into_iter().map(|r| r.storage_name).collect()
    }

    pub fn room_attachments_for_event(&self, room_id: &str, event_id: &str) -> Vec<RoomAttachmentRow> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare(&format!(
            "{} WHERE room_id = ?1 AND event_id = ?2 AND status = 'claimed' ORDER BY position",
            Self::ATTACHMENT_SELECT
        )) else { return Vec::new() };
        stmt.query_map(params![room_id, event_id], Self::attachment_row)
            .map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
    }

    /// All claimed attachments for a room grouped by event id, for one log page.
    pub fn room_attachments_map(&self, room_id: &str, event_ids: &[String]) -> std::collections::HashMap<String, Vec<RoomAttachmentRow>> {
        let mut out: std::collections::HashMap<String, Vec<RoomAttachmentRow>> = std::collections::HashMap::new();
        if event_ids.is_empty() { return out; }
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare(&format!(
            "{} WHERE room_id = ?1 AND status = 'claimed' ORDER BY position", Self::ATTACHMENT_SELECT
        )) else { return out };
        let wanted: std::collections::HashSet<&str> = event_ids.iter().map(String::as_str).collect();
        if let Ok(rows) = stmt.query_map(params![room_id], Self::attachment_row) {
            for row in rows.filter_map(|r| r.ok()) {
                if let Some(event_id) = row.event_id.as_deref() {
                    if wanted.contains(event_id) {
                        out.entry(event_id.to_string()).or_default().push(row);
                    }
                }
            }
        }
        out
    }

    pub fn room_send_get(&self, room_id: &str, event_id: &str) -> Option<RoomSendRow> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT room_id, event_id, fingerprint, status, owner_seq, created_at, updated_at
             FROM room_sends WHERE room_id = ?1 AND event_id = ?2",
            params![room_id, event_id],
            |r| Ok(RoomSendRow { room_id: r.get(0)?, event_id: r.get(1)?, fingerprint: r.get(2)?,
                status: r.get(3)?, owner_seq: r.get(4)?, created_at: r.get(5)?, updated_at: r.get(6)? }),
        ).optional().ok().flatten()
    }

    pub fn room_send_members(&self, room_id: &str, event_id: &str) -> Vec<RoomSendMemberRow> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare(
            "SELECT bot, status, detail, updated_at FROM room_send_members
             WHERE room_id = ?1 AND event_id = ?2 ORDER BY rowid"
        ) else { return Vec::new() };
        stmt.query_map(params![room_id, event_id], |r| Ok(RoomSendMemberRow {
            bot: r.get(0)?, status: r.get(1)?, detail: r.get(2)?, updated_at: r.get(3)?,
        })).map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
    }

    /// Atomically claim a send: idempotent by (room_id,event_id) with a payload fingerprint,
    /// claim staged attachments, append the owner event, and write member work intents.
    pub fn room_send_claim(
        &self,
        room_id: &str,
        event_id: &str,
        fingerprint: &str,
        text: &str,
        attachment_ids: &[String],
        members: &[String],
        at: f64,
    ) -> RoomSendClaim {
        let mut conn = self.conn.lock().unwrap();
        let Ok(tx) = conn.transaction() else { return RoomSendClaim::Rejected("database busy".into()) };
        if let Some(existing) = tx.query_row(
            "SELECT room_id, event_id, fingerprint, status, owner_seq, created_at, updated_at
             FROM room_sends WHERE room_id = ?1 AND event_id = ?2",
            params![room_id, event_id],
            |r| Ok(RoomSendRow { room_id: r.get(0)?, event_id: r.get(1)?, fingerprint: r.get(2)?,
                status: r.get(3)?, owner_seq: r.get(4)?, created_at: r.get(5)?, updated_at: r.get(6)? }),
        ).optional().ok().flatten() {
            if existing.fingerprint != fingerprint {
                return RoomSendClaim::Conflict;
            }
            let attachments: Vec<RoomAttachmentRow> = tx.prepare(&format!(
                "{} WHERE room_id = ?1 AND event_id = ?2 AND status = 'claimed' ORDER BY position",
                Self::ATTACHMENT_SELECT
            )).and_then(|mut stmt| stmt.query_map(params![room_id, event_id], Self::attachment_row)
                .map(|it| it.filter_map(|r| r.ok()).collect())).unwrap_or_default();
            let member_rows: Vec<RoomSendMemberRow> = tx.prepare(
                "SELECT bot, status, detail, updated_at FROM room_send_members
                 WHERE room_id = ?1 AND event_id = ?2 ORDER BY rowid"
            ).and_then(|mut stmt| stmt.query_map(params![room_id, event_id], |r| Ok(RoomSendMemberRow {
                bot: r.get(0)?, status: r.get(1)?, detail: r.get(2)?, updated_at: r.get(3)?,
            })).map(|it| it.filter_map(|r| r.ok()).collect())).unwrap_or_default();
            let _ = tx.commit();
            return RoomSendClaim::Existing { send: existing, attachments, members: member_rows };
        }
        if attachment_ids.len() > 4 {
            return RoomSendClaim::Rejected("at most 4 attachments may be sent in one group message".into());
        }
        let mut seen = std::collections::HashSet::new();
        for id in attachment_ids {
            if !seen.insert(id.as_str()) {
                return RoomSendClaim::Rejected("an attachment id appears twice".into());
            }
        }
        let mut claimed: Vec<RoomAttachmentRow> = Vec::new();
        let mut total_bytes: i64 = 0;
        for (position, id) in attachment_ids.iter().enumerate() {
            let row = tx.query_row(
                &format!("{} WHERE room_id = ?1 AND attachment_id = ?2", Self::ATTACHMENT_SELECT),
                params![room_id, id], Self::attachment_row,
            ).optional().ok().flatten();
            let Some(row) = row else { return RoomSendClaim::Rejected(format!("attachment `{id}` is not in this room")) };
            if row.status != "staged" || row.expires_at <= at {
                return RoomSendClaim::Rejected(format!("attachment `{id}` is not ready or has expired"));
            }
            total_bytes += row.byte_count;
            if total_bytes > 24 * 1024 * 1024 {
                return RoomSendClaim::Rejected("attachments exceed the 24 MB message limit".into());
            }
            let mut row = row;
            row.position = position as i64;
            claimed.push(row);
        }
        let seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM room_events WHERE room_id = ?1",
            params![room_id], |r| r.get(0),
        ).unwrap_or(1);
        if tx.execute(
            "INSERT INTO room_events (room_id, seq, event_id, kind, speaker, label, text, at, in_reply_to)
             VALUES (?1, ?2, ?3, 'message.user', NULL, 'you', ?4, ?5, NULL)",
            params![room_id, seq, event_id, text, at],
        ).is_err() {
            return RoomSendClaim::Rejected("the owner message could not be stored".into());
        }
        if tx.execute(
            "UPDATE rooms SET latest_seq = ?2, updated_at = ?3 WHERE room_id = ?1",
            params![room_id, seq, at],
        ).is_err() {
            return RoomSendClaim::Rejected("the room could not be updated".into());
        }
        if tx.execute(
            "INSERT INTO room_sends (room_id, event_id, fingerprint, status, owner_seq, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'accepted', ?4, ?5, ?5)",
            params![room_id, event_id, fingerprint, seq, at],
        ).is_err() {
            return RoomSendClaim::Rejected("this send identity is already in use".into());
        }
        for bot in members {
            let _ = tx.execute(
                "INSERT OR IGNORE INTO room_send_members (room_id, event_id, bot, status, updated_at)
                 VALUES (?1, ?2, ?3, 'pending', ?4)",
                params![room_id, event_id, bot, at],
            );
        }
        for row in &claimed {
            if tx.execute(
                "UPDATE room_attachments SET status = 'claimed', event_id = ?3, position = ?4
                 WHERE room_id = ?1 AND attachment_id = ?2 AND status = 'staged'",
                params![room_id, row.attachment_id, event_id, row.position],
            ).map(|n| n == 0).unwrap_or(false) {
                return RoomSendClaim::Rejected("an attachment was claimed by another send".into());
            }
        }
        if tx.commit().is_err() {
            return RoomSendClaim::Rejected("the send could not be committed".into());
        }
        RoomSendClaim::Created {
            owner_seq: seq,
            send: RoomSendRow { room_id: room_id.to_string(), event_id: event_id.to_string(),
                fingerprint: fingerprint.to_string(), status: "accepted".into(), owner_seq: Some(seq),
                created_at: at, updated_at: at },
            attachments: claimed,
            members: members.to_vec(),
        }
    }

    pub fn room_send_update(&self, room_id: &str, event_id: &str, status: &str, at: f64) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE room_sends SET status = ?3, updated_at = ?4 WHERE room_id = ?1 AND event_id = ?2",
            params![room_id, event_id, status, at],
        );
    }

    pub fn room_send_member_update(&self, room_id: &str, event_id: &str, bot: &str, status: &str, detail: Option<&str>, at: f64) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO room_send_members (room_id, event_id, bot, status, detail, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(room_id, event_id, bot) DO UPDATE SET status = excluded.status,
                detail = excluded.detail, updated_at = excluded.updated_at",
            params![room_id, event_id, bot, status, detail, at],
        );
    }

    /// One worker may claim a member work intent. Claims only from `pending`; a restart or a
    /// duplicate worker can never execute the same member turn twice.
    pub fn room_send_member_claim(&self, room_id: &str, event_id: &str, bot: &str, at: f64) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE room_send_members SET status = 'responding', updated_at = ?4
             WHERE room_id = ?1 AND event_id = ?2 AND bot = ?3 AND status = 'pending'",
            params![room_id, event_id, bot, at],
        ).map(|n| n == 1).unwrap_or(false)
    }

    /// Sends left accepted/responding by a previous process. On startup these become interrupted;
    /// work that may already have run is never blindly re-executed.
    pub fn room_sends_nonterminal(&self) -> Vec<RoomSendRow> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut stmt) = conn.prepare(
            "SELECT room_id, event_id, fingerprint, status, owner_seq, created_at, updated_at
             FROM room_sends WHERE status IN ('accepted', 'responding') ORDER BY created_at"
        ) else { return Vec::new() };
        stmt.query_map([], |r| Ok(RoomSendRow {
            room_id: r.get(0)?, event_id: r.get(1)?, fingerprint: r.get(2)?, status: r.get(3)?,
            owner_seq: r.get(4)?, created_at: r.get(5)?, updated_at: r.get(6)?,
        })).map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
    }

    pub fn room_send_interrupt(&self, room_id: &str, event_id: &str, at: f64) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE room_send_members SET status = 'interrupted', detail = 'host restarted', updated_at = ?3
             WHERE room_id = ?1 AND event_id = ?2 AND status IN ('pending', 'responding')",
            params![room_id, event_id, at],
        );
        let _ = conn.execute(
            "UPDATE room_sends SET status = 'interrupted', updated_at = ?3
             WHERE room_id = ?1 AND event_id = ?2 AND status IN ('accepted', 'responding')",
            params![room_id, event_id, at],
        );
    }

    /// Atomically reserve a staging row if the room's active staged quota allows it. A concurrent
    /// duplicate upload_id returns Existing (same row) so the caller can compare digest/size.
    pub fn room_attachment_insert_checked(
        &self, row: &RoomAttachmentRow, max_count: usize, max_bytes: i64, now: f64,
    ) -> RoomAttachmentInsert {
        let mut conn = self.conn.lock().unwrap();
        let Ok(tx) = conn.transaction() else { return RoomAttachmentInsert::Failed };
        if let Some(existing) = tx.query_row(
            &format!("{} WHERE room_id = ?1 AND upload_id = ?2", Self::ATTACHMENT_SELECT),
            params![row.room_id, row.upload_id], Self::attachment_row,
        ).optional().ok().flatten() {
            let _ = tx.commit();
            return RoomAttachmentInsert::Existing(existing);
        }
        let count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM room_attachments WHERE room_id = ?1 AND status = 'staged' AND expires_at > ?2",
            params![row.room_id, now], |r| r.get(0),
        ).unwrap_or(0);
        let bytes: i64 = tx.query_row(
            "SELECT COALESCE(SUM(byte_count), 0) FROM room_attachments
             WHERE room_id = ?1 AND status = 'staged' AND expires_at > ?2",
            params![row.room_id, now], |r| r.get(0),
        ).unwrap_or(0);
        if count as usize >= max_count || bytes + row.byte_count > max_bytes {
            return RoomAttachmentInsert::Full;
        }
        if tx.execute(
            "INSERT INTO room_attachments
                (attachment_id, room_id, upload_id, name, media_type, byte_count, sha256, kind,
                 storage_name, status, created_at, expires_at, event_id, position)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![row.attachment_id, row.room_id, row.upload_id, row.name, row.media_type,
                    row.byte_count, row.sha256, row.kind, row.storage_name, row.status,
                    row.created_at, row.expires_at, row.event_id, row.position],
        ).is_err() {
            let _ = tx.rollback();
            return RoomAttachmentInsert::Failed;
        }
        if tx.commit().is_err() { return RoomAttachmentInsert::Failed; }
        RoomAttachmentInsert::Inserted
    }

    /// Refresh an expired/corrupt unclaimed staging object under its existing upload id/hash.
    pub fn room_attachment_refresh_staged(
        &self, room_id: &str, attachment_id: &str, storage_name: &str, expires_at: f64,
    ) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE room_attachments SET storage_name = ?3, created_at = ?4, expires_at = ?4, status = 'staged', event_id = NULL
             WHERE room_id = ?1 AND attachment_id = ?2 AND status = 'staged'",
            params![room_id, attachment_id, storage_name, expires_at],
        ).map(|n| n == 1).unwrap_or(false)
    }
}

/// One row of `users`. `pw_hash` is a PHC string: never logged, never returned by a route.
#[derive(Clone, Debug)]
pub struct User {
    pub id: String,
    pub username: String,
    pub pw_hash: String,
    pub pw_params: String,
    pub created_at: f64,
    pub disabled_at: Option<f64>,
}

/// One row of `sessions`, as the device list and the session-info route see it.
#[derive(Clone, Debug, Serialize)]
pub struct SessionRow {
    pub id: String,
    /// NULL for a session a pairing code minted: a device, not a person.
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub created_at: f64,
    pub last_used_at: f64,
    pub expires_at: f64,
    pub revoked_at: Option<f64>,
    pub label: String,
    /// A `devices` row with this id exists, i.e. this session came from a pairing code.
    pub paired: bool,
}

/// The columns `row_to_session` reads, in the order it reads them — one definition, so a single
/// lookup and the device list cannot drift apart.
const SESSION_SELECT: &str = "SELECT s.id, s.user_id, u.username, s.created_at, s.last_used_at,
        s.expires_at, s.revoked_at, s.label, (d.device_id IS NOT NULL)
     FROM sessions s
     LEFT JOIN users u ON u.id = s.user_id
     LEFT JOIN devices d ON d.device_id = s.id";

fn row_to_session(r: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRow> {
    Ok(SessionRow {
        id: r.get(0)?,
        user_id: r.get(1)?,
        username: r.get(2)?,
        created_at: r.get(3)?,
        last_used_at: r.get(4)?,
        expires_at: r.get(5)?,
        revoked_at: r.get(6)?,
        label: r.get(7)?,
        paired: r.get::<_, i64>(8)? != 0,
    })
}


#[derive(Clone, Debug)]
pub struct PushTarget {
    pub device_id: String,
    pub provider: String,
    pub endpoint: String,
    /// The Bark device key. A credential: never log it, never return it.
    pub key: String,
    pub preset_bot: Option<String>,
    pub updated_at: f64,
}

fn row_to_target(r: &rusqlite::Row<'_>) -> rusqlite::Result<PushTarget> {
    Ok(PushTarget {
        device_id: r.get(0)?,
        provider: r.get(1)?,
        endpoint: r.get(2)?,
        key: r.get(3)?,
        preset_bot: r.get(4)?,
        updated_at: r.get(5)?,
    })
}

/// `bridge.db` now holds a push credential, so it is readable by its owner alone. WAL keeps the
/// newest pages in `-wal`/`-shm`, and a 0644 sidecar leaks as much as a 0644 database.
fn restrict_db_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        for suffix in ["", "-wal", "-shm"] {
            let candidate = path.with_file_name(format!("{name}{suffix}"));
            if candidate.exists() {
                let _ = std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Compare secrets without an early return, so a wrong token cannot be recovered from timing.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod usage_tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-store-usage-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn store(tag: &str) -> (Store, PathBuf) {
        let dir = scratch(tag);
        let store = Store::open(&dir.join("bridge.db")).expect("store");
        (store, dir)
    }

    #[test]
    fn a_turn_is_recorded_and_totalled_per_bot_per_conversation_and_for_the_host() {
        let (store, dir) = store("totals");
        store.record_turn_usage("aria", "harness-aria", "t1", Some("opencode-go/m"), 100, 20, 120, Some(0.01), "acp");
        store.record_turn_usage("aria", "harness-aria", "t2", Some("opencode-go/m"), 200, 40, 240, None, "acp");
        store.record_turn_usage("bruno", "harness-bruno", "t3", None, 10, 5, 15, Some(0.002), "acp");

        let aria = store.usage_for_bot("aria");
        assert_eq!(aria.turns, 2);
        assert_eq!(aria.input_tokens, 300);
        assert_eq!(aria.output_tokens, 60);
        assert_eq!(aria.total_tokens, 360);
        // One priced turn out of two: the total is that one, and it says how many it summed.
        assert_eq!(aria.priced_turns, 1);
        assert!((aria.cost_usd.expect("a price") - 0.01).abs() < 1e-9);

        let conversation = store.usage_for_conversation("harness-aria");
        assert_eq!(conversation.turns, 2);
        assert_eq!(conversation.total_tokens, 360);
        assert!(store.usage_for_conversation("nothing-here").turns == 0);

        let host = store.usage_by_bot();
        assert_eq!(host.len(), 2);
        // Sorted by spend, so the busiest bot is the first row a reader sees.
        assert_eq!(host[0].0, "aria");
        assert_eq!(host[0].1.total_tokens, 360);

        let turn = store.usage_for_turn("t1").expect("t1's record");
        assert_eq!(turn["bot"], "aria");
        assert_eq!(turn["total_tokens"], 120);
        assert!(store.usage_for_turn("nope").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_replayed_turn_replaces_its_row_instead_of_counting_twice() {
        let (store, dir) = store("idempotent");
        store.record_turn_usage("aria", "c", "t1", None, 10, 1, 11, None, "acp");
        store.record_turn_usage("aria", "c", "t1", None, 10, 1, 11, None, "acp");
        let totals = store.usage_for_bot("aria");
        assert_eq!(totals.turns, 1, "a retried write must not double the count");
        assert_eq!(totals.total_tokens, 11);
        // No priced turn anywhere: the total is unknown, not zero.
        assert!(totals.cost_usd.is_none(), "an unpriced bot must not read as free");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_a_bot_takes_its_spend_with_it() {
        let (store, dir) = store("forget");
        store.record_turn_usage("aria", "c", "t1", None, 10, 1, 11, None, "acp");
        assert_eq!(store.usage_for_bot("aria").turns, 1);
        store.forget_bot("aria");
        assert_eq!(store.usage_for_bot("aria").turns, 0);
        assert!(store.usage_by_bot().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_database_written_before_usage_opens_and_gains_the_table() {
        let dir = scratch("upgrade");
        let path = dir.join("bridge.db");
        {
            // A v3 database: everything the old ladder wrote, and `user_version = 3`.
            let conn = Connection::open(&path).expect("open");
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute_batch(SCHEMA_V2).unwrap();
            conn.execute_batch(SCHEMA_V3).unwrap();
            conn.execute_batch("PRAGMA user_version = 3").unwrap();
        }
        let store = Store::open(&path).expect("an old state directory upgrades in place");
        store.record_turn_usage("aria", "c", "t1", None, 1, 2, 3, None, "acp");
        assert_eq!(store.usage_for_bot("aria").total_tokens, 3);
        let version: i32 = {
            let conn = store.conn.lock().unwrap();
            conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(version, SCHEMA_VERSION);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod room_conversation_tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-store-roomcnv-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn store(tag: &str) -> (Store, PathBuf) {
        let dir = scratch(tag);
        let store = Store::open(&dir.join("bridge.db")).expect("store");
        (store, dir)
    }

    #[test]
    fn a_room_conversation_is_archived_so_it_can_never_be_the_current_one() {
        let (store, dir) = store("archived");
        let chat = store.conversation_ensure("aria");
        let room = store.room_conversation_ensure("lab-1", "aria").expect("minted");

        assert_ne!(room.id, chat.id);
        assert!(room.archived, "archived is what keeps it out of the current slot");
        assert!(room.hidden, "and out of the owner's archive list");
        assert!(room.id.starts_with("room-"), "a room id is recognisable: {}", room.id);

        // The chat the apps open is exactly the one it was, and the bot never got a second current
        // conversation (the partial unique index would have refused the insert).
        assert_eq!(store.conversation_current("aria").unwrap().id, chat.id);
        assert_eq!(store.room_conversation("lab-1", "aria").unwrap().id, room.id);
        // Asking again hands back the same conversation rather than minting a second one.
        assert_eq!(store.room_conversation_ensure("lab-1", "aria").unwrap().id, room.id);
        assert!(store.conversation_archived("aria").is_empty(),
                "a room's context is not one of the owner's archived conversations");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn two_rooms_with_one_member_speak_in_two_conversations() {
        let (store, dir) = store("two-rooms");
        let first = store.room_conversation_ensure("lab-1", "aria").unwrap();
        let second = store.room_conversation_ensure("lab-2", "aria").unwrap();
        assert_ne!(first.id, second.id, "one conversation per room, not one per bot");
        assert_eq!(store.room_conversation("lab-1", "aria").unwrap().id, first.id);
        assert_eq!(store.room_conversation("lab-2", "aria").unwrap().id, second.id);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_room_rows_are_in_its_conversation_and_never_in_the_chat_page() {
        let (store, dir) = store("rows");
        let chat = store.conversation_ensure("aria");
        let room = store.room_conversation_ensure("lab-1", "aria").unwrap();
        store.append_harness_message_to("aria", &room.id, &room.id, "turn-1", "user", "hello room");
        store.append_harness_message_to("aria", &chat.id, &chat.id, "turn-2", "user", "hello aria");

        assert_eq!(store.conversation_total("aria", &room.id), 1, "the room keeps its words");
        let page = store.harness_page("aria", None, 50);
        assert_eq!(page.len(), 1, "the chat page has the chat's row only");
        assert_eq!(page[0].content, "hello aria");
        assert_eq!(store.harness_total("aria"), 1);
        // The injected context is the conversation's own: a room turn must not be handed the chat's
        // words (nor the chat the room's).
        assert_eq!(store.harness_recent("aria", 10).len(), 1);
        assert_eq!(store.harness_recent("aria", 10)[0].content, "hello aria");
        assert_eq!(store.harness_recent_in("aria", &room.id, 10).len(), 1);
        assert_eq!(store.harness_recent_in("aria", &room.id, 10)[0].content, "hello room");
        assert!(store.search_harness("hello room", 10).is_empty(),
                "a room's words are not in the chat's search either");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_mapping_survives_a_restart() {
        let dir = scratch("restart");
        let path = dir.join("bridge.db");
        let room_id;
        {
            let store = Store::open(&path).expect("store");
            room_id = store.room_conversation_ensure("lab-1", "aria").unwrap().id;
            store.append_harness_message_to("aria", &room_id, &room_id, "t", "user", "before");
        }
        // A second `Store` over the same file is the restart: nothing is cached in the first.
        let store = Store::open(&path).expect("reopened");
        let reopened = store.room_conversation("lab-1", "aria").expect("mapping survived");
        assert_eq!(reopened.id, room_id);
        assert_eq!(store.conversation_total("aria", &room_id), 1);
        assert!(store.conversation_current("aria").is_none(),
                "a restart does not promote the room's conversation to current");
        assert_eq!(store.conversation_archived("aria").len(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
