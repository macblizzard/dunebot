//! Agent cards (`card.v1`): one GET route that resolves a card file the bot wrote, plus the
//! per-message snapshot that lets a reopened thread draw the card after the file is gone.
//!
//! ```text
//! GET /v1/cards/{id}?session=<session id>&message=<message id>
//!   -> 200 {"card": {...}, "mtime": "2026-11-22T21:04:06.120Z", "final": false}
//!   -> 400 {"error": "bad_id"}
//!   -> 403 {"error": "outside_base"}
//!   -> 404 {"error": "no_such_card"}
//!   -> 413 {"error": "too_large"}
//!   -> 422 {"error": "bad_card"}
//! ```
//!
//! Why the engine resolves the file and the client sends only an id: the client has the
//! transcript, not the host filesystem, and a path from a client is a path we would have to
//! sanitise. Here the id is matched against `^[A-Za-z0-9_-]{1,40}$` *before* a path is built, and
//! the path that results is canonicalised and must still be `<base>/cards/<id>.json` — a symlink
//! out of the directory is refused (`outside_base`), not followed.
//!
//! `<base>` is the session's `cwd` when the engine recorded one, else `profiles/<name>` for the
//! profile that owns the session. A session row is read from `profiles/<name>/state.db`
//! read-only — the same door `previews.rs` and `search.rs` use; nothing about the engine's
//! database is written from here.
//!
//! One base is not enough, because a bot writes where its instructions tell it to. `agent-cards`
//! was written for a profile-shaped home and told a bot to write under `profiles/<bot>/cards/`; a
//! harness bot on a direct host instead runs in `bots/<bot>/harness/workspace`, and this host mints
//! its own session ids (`harness-<bot>`, `conversation-<token>`) into its *own* store rather than an
//! engine `state.db`. So the route resolves a small ordered list — the recorded `cwd`, the bot's
//! home, its workspace, then that profile path — and every candidate is canonicalised and held to
//! the same containment rule. Without that list a card that exists, written exactly as instructed,
//! read `no_such_card` on both apps: the route never looked in the directory the bot was standing
//! in.
//!
//! When every candidate is missing, the host log names each path that was tried (one line);
//! the client still gets plain `no_such_card`, because a phone cannot act on a host path.
//!
//! Snapshots: the first successful read of `(session, message, card)` is stored in [`Store`], and
//! every later successful read moves it forward (the spec's live poll). When the file is gone the
//! snapshot is served instead, so a thread opened a week later still draws its approval. Two
//! messages that name the same file therefore keep their own copy: a later turn rewriting the file
//! cannot rewrite what an earlier message showed.
//!
//! A snapshot is only a fallback for a *missing* file. A file that exists but is too large, is not
//! JSON, or resolves outside the base is refused with its own code — the client shows "not
//! available" for that card rather than a stale one.
//!
//! Kind schemas: `approval`, `task` and `draft-email` are validated by the app's `CardModel`, whose
//! rules predate this route. The `infographic` kind — a short structured answer with one real
//! picture — is validated *here*, on arrival, because it is the first kind that names a remote URL:
//! `image` and `link.url` must be http(s), the title, facts and highlight are length-bounded, and
//! every refusal names the field (`facts[2].value must be 1-80 characters`) so the bot can fix what
//! it wrote. A card that fails is refused with `422 bad_card` and never snapshotted.

use crate::blocks_check::Problem;
use crate::routes::{require_device, AppState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The contract's ceiling, and also the snapshot's: a card is data, not an upload.
pub const MAX_CARD_BYTES: u64 = 32 * 1024;

// The ceilings an `infographic` card is held to. A card is a glance: a title that needs two lines is
// a paragraph, and a value that wraps twice is a sentence the reply should have carried instead.
const MIN_INFO_FACTS: usize = 3;
const MAX_INFO_FACTS: usize = 8;
const MAX_INFO_TITLE: usize = 120;
const MAX_INFO_SUBTITLE: usize = 160;
const MAX_INFO_FACT_LABEL: usize = 40;
const MAX_INFO_FACT_VALUE: usize = 80;
const MAX_INFO_HIGHLIGHT: usize = 40;
/// A seller or an availability note is one short row, never a paragraph.
const MAX_INFO_ASIDE: usize = 60;
const MAX_INFO_CAPTION: usize = 120;
const MAX_INFO_SOURCE: usize = 80;
const MAX_INFO_LINK_LABEL: usize = 40;
/// Long enough for a real product page, short enough that a card cannot become a URL dump.
const MAX_CARD_URL: usize = 2048;

/// Longest id the marker contract allows (`^[A-Za-z0-9_-]{1,40}$`).
const MAX_ID_LEN: usize = 40;

/// Session ids are `%Y%m%d_%H%M%S_` + six hex, and placeholders can be longer; 128 is the ceiling
/// `bot_sessions.rs` enforces for the same value.
const MAX_SESSION_LEN: usize = 128;

type Fail = (StatusCode, Json<Value>);

/// Every refusal the client branches on. Distinct variants on purpose: "the file is gone" and "the
/// file points outside the cards directory" are not the same answer, and one 404 for both would
/// hide a broken bot.
#[derive(Debug, PartialEq, Eq)]
pub enum CardError {
    BadId,
    OutsideBase,
    TooLarge,
    BadCard,
    /// A card of a kind this route validates that broke that kind's own schema. The payload names
    /// the field: a bot that wrote a 400-character title has to be told *which* field to fix, not
    /// only that the document is refused.
    BadField(String),
    /// A `blocks` card that broke the block schema. Separate from [`CardError::BadField`] because
    /// its sentence is already the whole message — `block 3 has type `chartt`, which this host does
    /// not draw (…)` — and deserves no prefix it would have to be read past.
    BadBlock(String),
    Missing,
}

impl CardError {
    fn code(&self) -> &'static str {
        match self {
            CardError::BadId => "bad_id",
            CardError::OutsideBase => "outside_base",
            CardError::TooLarge => "too_large",
            // A broken field and a broken document are the same class to a client: this card cannot
            // be drawn. The `detail` is what tells the two apart.
            CardError::BadCard | CardError::BadField(_) | CardError::BadBlock(_) => "bad_card",
            CardError::Missing => "no_such_card",
        }
    }

    /// The status a refusal answers with. One mapping, read by the JSON route and by the page's
    /// own card route, so a card cannot be `404` on the page and `422` on the phone.
    pub(crate) fn status(&self) -> StatusCode {
        match self {
            CardError::BadId => StatusCode::BAD_REQUEST,
            CardError::OutsideBase => StatusCode::FORBIDDEN,
            CardError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            CardError::BadCard | CardError::BadField(_) | CardError::BadBlock(_) => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            CardError::Missing => StatusCode::NOT_FOUND,
        }
    }

    /// The error name a client branches on.
    pub(crate) fn code_name(&self) -> &'static str {
        self.code()
    }

    /// The sentence a person reads. The block sentence is already the whole message.
    pub(crate) fn sentence(&self) -> String {
        match self {
            CardError::BadBlock(message) => message.clone(),
            CardError::BadField(field) => format!("infographic card: {field}"),
            CardError::BadId => "id must be 1-40 characters of [A-Za-z0-9_-]".to_string(),
            CardError::OutsideBase => "card file resolves outside the cards directory".to_string(),
            CardError::TooLarge => "card file is larger than 32 KB".to_string(),
            CardError::BadCard => "card file is not a JSON object".to_string(),
            CardError::Missing => "no card file for this message".to_string(),
        }
    }

    fn into_fail(self, detail: impl Into<String>) -> Fail {
        let status = self.status();
        (
            status,
            Json(json!({ "error": self.code(), "detail": detail.into() })),
        )
    }
}

/// The id grammar a card marker may carry, for a surface that has to decide whether a line *is* a
/// card before it can fetch one.
pub fn valid_card_id(id: &str) -> bool {
    valid_id(id)
}

#[derive(Deserialize)]
pub struct CardQuery {
    /// The session that owns the card. Required: it is what makes the base directory knowable.
    #[serde(default)]
    pub session: String,
    /// The message whose marker named this card. It is the snapshot's second key, so two messages
    /// showing the same file keep separate copies. Absent is a distinct key (`""`), never another
    /// message's row.
    #[serde(default, alias = "message_id")]
    pub message: String,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_session(session: &str) -> bool {
    !session.is_empty()
        && session.len() <= MAX_SESSION_LEN
        && session
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Where a session's card files live: what the engine recorded, plus where this host's bots
/// actually write. See [`Session::card_bases`] for the order and the reason for each entry.
#[derive(Debug)]
struct Session {
    /// The engine profile that owns the row, when an engine `state.db` has one.
    profile: Option<String>,
    cwd: Option<PathBuf>,
    /// The harness bot whose conversation this id names, when *this* host minted the id.
    bot: Option<String>,
}

impl Session {
    /// Every directory whose `cards/` may hold this session's card, nearest first.
    ///
    /// The engine's recorded `cwd` comes first because that is where the turn that wrote the marker
    /// ran, and it is the only answer when a session has no bot behind it. Next come the two places
    /// a harness bot's instructions point it at: its home (`bots/<bot>/harness`, which is its
    /// `HOME`, so `~/cards` lands there) and its workspace (`bots/<bot>/harness/workspace`, the
    /// directory the ACP child actually runs in). Last is `profiles/<bot>`: the path `agent-cards`
    /// taught before this host had bots of its own. It stays because cards written by that skill
    /// should not vanish, and because a bot honouring the skill it was given is not a bug in the bot.
    ///
    /// A candidate may repeat — a harness bot's recorded cwd *is* its workspace — and the first
    /// spelling wins: a duplicate could otherwise turn one refusal into a later miss.
    fn card_bases(&self, st: &AppState) -> Vec<PathBuf> {
        let mut bases: Vec<PathBuf> = Vec::new();
        // A relative cwd would resolve against *this service's* working directory, which is not
        // the bot's; treating it as absent is the only honest reading. The engine writes absolute
        // paths, so this only fires on a hand-edited row.
        if let Some(cwd) = self.cwd.as_ref().filter(|p| p.is_absolute()) {
            bases.push(cwd.clone());
        } else if let Some(profile) = self.profile.as_ref() {
            bases.push(st.engine_home.join("profiles").join(profile));
        }
        if let Some(bot) = self.bot.as_ref() {
            let harness = crate::harness::binding::harness_home(&st.home, bot);
            bases.push(harness.clone());
            bases.push(harness.join("workspace"));
            bases.push(st.engine_home.join("profiles").join(bot));
        }
        let mut seen: Vec<PathBuf> = Vec::new();
        bases.retain(|base| {
            if seen.contains(base) {
                false
            } else {
                seen.push(base.clone());
                true
            }
        });
        bases
    }
}

fn profile_dirs(st: &AppState) -> Vec<String> {
    let root = st.engine_home.join("profiles");
    let mut names: Vec<String> = std::fs::read_dir(&root)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn open_readonly(path: &FsPath) -> Option<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    conn.busy_timeout(Duration::from_millis(400)).ok()?;
    Some(conn)
}

/// The session row, wherever it lives. The route only receives the id, so the owning profile is
/// whichever `state.db` has that row — the same enumeration the search and preview routes do.
///
/// An engine row is not the only kind. A direct host mints its own conversation ids
/// (`harness-<bot>`, then `conversation-<token>` after a reset) and keeps them in *this* service's
/// store, so the engine-shaped walk below can never find one. That is the whole of the live
/// failure this route was fixed for: a `harness-aria` request found no session row, so the route
/// answered `no_such_card` before it had built a single path, while the card sat in
/// `bots/aria/harness/workspace/cards/`. Looking the id up in our own conversations table is what
/// turns the id into a bot, and the bot into directories.
fn find_session(st: &AppState, session: &str) -> Option<Session> {
    if !valid_session(session) {
        return None;
    }
    for profile in profile_dirs(st) {
        let db = st
            .engine_home
            .join("profiles")
            .join(&profile)
            .join("state.db");
        if !db.is_file() {
            continue;
        }
        let Some(conn) = open_readonly(&db) else {
            continue;
        };
        let known = conn
            .query_row(
                "SELECT 1 FROM sessions WHERE id = ?1",
                [session],
                |_| Ok(()),
            )
            .is_ok();
        if !known {
            continue;
        }
        // An older schema has no `cwd`: the column is optional, the session is not.
        let cwd: Option<String> = conn
            .query_row("SELECT cwd FROM sessions WHERE id = ?1", [session], |r| {
                r.get::<_, Option<String>>(0)
            })
            .ok()
            .flatten()
            .filter(|c| !c.trim().is_empty());
        return Some(Session {
            profile: Some(profile),
            cwd: cwd.map(PathBuf::from),
            bot: None,
        });
    }
    // Not an engine session. A conversation this host owns names its bot directly, and that is
    // enough to know every directory the bot could have written in.
    st.store
        .conversation_bot(session)
        .map(|bot| Session {
            profile: None,
            cwd: None,
            bot: Some(bot),
        })
}

/// The file, its mtime, validated. See the module docs for the order the guards run in.
fn read_card(base: &FsPath, id: &str) -> Result<(Value, String), CardError> {
    if !valid_id(id) {
        return Err(CardError::BadId);
    }
    let Ok(canon_base) = std::fs::canonicalize(base) else {
        return Err(CardError::Missing);
    };
    let Ok(canon_cards) = std::fs::canonicalize(canon_base.join("cards")) else {
        return Err(CardError::Missing);
    };
    // A `cards` directory that is itself a symlink out of the base is an escape, not a layout.
    if !canon_cards.starts_with(&canon_base) {
        return Err(CardError::OutsideBase);
    }
    // `id` is alphanumeric/`-`/`_` only, so this join cannot leave `canon_cards`.
    let candidate = canon_cards.join(format!("{id}.json"));
    let file = match std::fs::File::open(&candidate) {
        Ok(f) => f,
        Err(_) => return Err(CardError::Missing),
    };
    let Ok(meta) = file.metadata() else {
        return Err(CardError::Missing);
    };
    // The path we validated must name the file we opened: a symlink swapped between open and
    // resolve is exactly how a containment check gets defeated.
    let Ok(canon_file) = std::fs::canonicalize(&candidate) else {
        return Err(CardError::Missing);
    };
    if canon_file.parent() != Some(canon_cards.as_path()) || !canon_file.starts_with(&canon_base) {
        return Err(CardError::OutsideBase);
    }
    same_inode(&meta, &canon_file)?;
    if meta.len() > MAX_CARD_BYTES {
        return Err(CardError::TooLarge);
    }
    let mut buf = Vec::with_capacity(meta.len().min(MAX_CARD_BYTES) as usize + 1);
    if (&file)
        .take(MAX_CARD_BYTES + 1)
        .read_to_end(&mut buf)
        .is_err()
    {
        return Err(CardError::Missing);
    }
    // The file can grow after `metadata`: the read is what the limit is measured against.
    if buf.len() as u64 > MAX_CARD_BYTES {
        return Err(CardError::TooLarge);
    }
    let card: Value = serde_json::from_slice(&buf).map_err(|_| CardError::BadCard)?;
    if !card.is_object() {
        return Err(CardError::BadCard);
    }
    // A kind that carries its own schema is checked before the read counts as a good one: an
    // invalid card must not be snapshotted, or it would keep drawing after the bot fixed the file.
    validate_kind(&card).map_err(|message| match card.get("kind").and_then(Value::as_str) {
        Some("blocks") => CardError::BadBlock(message),
        _ => CardError::BadField(message),
    })?;
    let mtime = meta
        .modified()
        .map(iso8601)
        .unwrap_or_else(|_| iso8601(SystemTime::now()));
    Ok((card, mtime))
}

/// The first of `bases` that holds a readable `cards/<id>.json`, in order.
///
/// A miss is not an answer until every candidate has been tried. A *refusal* does not stop the
/// search either — a readable card in another candidate is still the card the bot meant — but when
/// none is readable the refusal is the answer, never `no_such_card`: too large, not JSON and a
/// symlink out of its own base are statements about a file that exists, and the client must show
/// "not available" rather than fall back to a snapshot of something the bot has replaced.
fn read_first(bases: &[PathBuf], id: &str) -> Result<(Value, String), CardError> {
    let mut refusal = CardError::Missing;
    for base in bases {
        match read_card(base, id) {
            Ok(found) => return Ok(found),
            Err(CardError::Missing) => {}
            Err(other) => refusal = other,
        }
    }
    Err(refusal)
}

/// One line, host-side, naming each path that was tried. Never in the response: the client's
/// contract for "gone" is `no_such_card` alone, and a host path is not something an app can act on.
fn log_missing(session: &str, card_id: &str, tried: &[PathBuf]) {
    if tried.is_empty() {
        eprintln!("cards: {card_id} not found (session {session:?} is not known to this host)");
        return;
    }
    let paths: Vec<String> = tried.iter().map(|path| path.display().to_string()).collect();
    eprintln!(
        "cards: {card_id} not found for session {session:?}; tried {}",
        paths.join(", ")
    );
}

#[cfg(unix)]
fn same_inode(opened: &std::fs::Metadata, path: &FsPath) -> Result<(), CardError> {
    use std::os::unix::fs::MetadataExt;
    let on_disk = std::fs::metadata(path).map_err(|_| CardError::Missing)?;
    if on_disk.dev() != opened.dev() || on_disk.ino() != opened.ino() {
        return Err(CardError::OutsideBase);
    }
    Ok(())
}

#[cfg(not(unix))]
fn same_inode(_: &std::fs::Metadata, _: &FsPath) -> Result<(), CardError> {
    Ok(())
}

/// `http://` or `https://`, an authority, and no whitespace.
///
/// Deliberately a scheme gate rather than a URL parser: the client hands the string to `URL`, and
/// what this route has to guarantee is that a card cannot name a `file:`, `data:` or `javascript:`
/// URL dressed as a picture — and that it is not a 4 KB redirect chain.
fn is_http_url(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > MAX_CARD_URL {
        return false;
    }
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let rest = match value.get(..8) {
        Some(prefix) if prefix.eq_ignore_ascii_case("https://") => &value[8..],
        _ => match value.get(..7) {
            Some(prefix) if prefix.eq_ignore_ascii_case("http://") => &value[7..],
            _ => return false,
        },
    };
    // An authority is the part before the first `/`, `?` or `#`, and it cannot be empty: `http://`
    // alone is not an address any client can open.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    !authority.is_empty() && !authority.starts_with('/') && !authority.contains('@')
}

fn bounded_text(value: Option<&Value>, max: usize) -> Result<Option<String>, ()> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let text = s.trim();
            if text.chars().count() > max {
                return Err(());
            }
            Ok(Some(text.to_string()))
        }
        _ => Err(()),
    }
}

fn required_text(value: Option<&Value>, max: usize) -> Result<String, ()> {
    match bounded_text(value, max)? {
        Some(text) if !text.is_empty() => Ok(text),
        _ => Err(()),
    }
}

/// The `infographic` schema: a short title, one real picture, the number that matters, three to
/// eight facts, an optional link and a source line.
///
/// Only this kind is checked here. The other three predate this route and are validated by the
/// app's `CardModel`; this one is checked on arrival because it is the first kind that carries a
/// remote URL, and a host that served `image: "javascript:…"` would be handing the client something
/// no renderer should have to defend against.
///
/// Every refusal names the field (`facts[2].value …`), because the bot that wrote the file is the
/// one who can fix it.
fn validate_infographic(card: &Value) -> Result<(), String> {
    required_text(card.get("title"), MAX_INFO_TITLE)
        .map_err(|_| format!("title must be 1-{MAX_INFO_TITLE} characters"))?;

    bounded_text(card.get("subtitle"), MAX_INFO_SUBTITLE).map_err(|_| {
        format!("subtitle must be a string of at most {MAX_INFO_SUBTITLE} characters")
    })?;

    let facts = match card.get("facts") {
        Some(Value::Array(items)) => items,
        _ => {
            return Err(format!(
                "facts must be a list of {MIN_INFO_FACTS}-{MAX_INFO_FACTS} {{label, value}} objects"
            ))
        }
    };
    if facts.len() < MIN_INFO_FACTS || facts.len() > MAX_INFO_FACTS {
        return Err(format!(
            "facts must hold {MIN_INFO_FACTS}-{MAX_INFO_FACTS} entries, not {}",
            facts.len()
        ));
    }
    for (index, fact) in facts.iter().enumerate() {
        required_text(fact.get("label"), MAX_INFO_FACT_LABEL).map_err(|_| {
            format!("facts[{index}].label must be 1-{MAX_INFO_FACT_LABEL} characters")
        })?;
        required_text(fact.get("value"), MAX_INFO_FACT_VALUE).map_err(|_| {
            format!("facts[{index}].value must be 1-{MAX_INFO_FACT_VALUE} characters")
        })?;
    }

    match card.get("highlight") {
        None | Some(Value::Null) => {}
        Some(Value::Object(highlight)) => {
            required_text(highlight.get("value"), MAX_INFO_HIGHLIGHT).map_err(|_| {
                format!("highlight.value must be 1-{MAX_INFO_HIGHLIGHT} characters")
            })?;
            for (field, max) in [
                ("label", MAX_INFO_HIGHLIGHT),
                ("seller", MAX_INFO_ASIDE),
                ("availability", MAX_INFO_ASIDE),
            ] {
                bounded_text(highlight.get(field), max)
                    .map_err(|_| format!("highlight.{field} must be at most {max} characters"))?;
            }
        }
        _ => {
            return Err(
                "highlight must be an object {value, label?, seller?, availability?}".to_string(),
            )
        }
    }

    let image = match card.get("image") {
        None | Some(Value::Null) => None,
        Some(value) => {
            if url_too_long(Some(value)) {
                return Err(format!("image must be at most {MAX_CARD_URL} characters"));
            }
            match value.as_str() {
                Some(url) if is_http_url(url) => Some(url.trim().to_string()),
                _ => return Err("image must be an http(s) URL".to_string()),
            }
        }
    };
    let caption = bounded_text(card.get("imageCaption"), MAX_INFO_CAPTION)
        .map_err(|_| format!("imageCaption must be at most {MAX_INFO_CAPTION} characters"))?;
    if image.is_none() && caption.is_some() {
        // A caption over no picture is a claim about something the card does not show.
        return Err("imageCaption needs an image".to_string());
    }

    match card.get("link") {
        None | Some(Value::Null) => {}
        Some(Value::Object(link)) => {
            required_text(link.get("label"), MAX_INFO_LINK_LABEL)
                .map_err(|_| format!("link.label must be 1-{MAX_INFO_LINK_LABEL} characters"))?;
            match link.get("url").and_then(Value::as_str) {
                Some(url) if is_http_url(url) => {}
                Some(_) if url_too_long(link.get("url")) => {
                    return Err(format!(
                        "link.url must be at most {MAX_CARD_URL} characters"
                    ))
                }
                _ => return Err("link.url must be an http(s) URL".to_string()),
            }
        }
        _ => return Err("link must be an object {label, url}".to_string()),
    }

    bounded_text(card.get("source"), MAX_INFO_SOURCE)
        .map_err(|_| format!("source must be at most {MAX_INFO_SOURCE} characters"))?;

    Ok(())
}

/// A URL that failed the scheme gate still needs its own answer when the only fault is its length.
fn url_too_long(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .map(|url| url.chars().count() > MAX_CARD_URL)
        .unwrap_or(false)
}

// ---- the `blocks` kind -------------------------------------------------------------

/// Every block type `docs/BLOCKS.md` defines, in the document's own order: containers, data
/// blocks, the blocks that speak or act, then the atoms.
///
/// The list is also the refusal's own words. A bot that wrote `type: "chartt"` is told what this
/// host *does* draw, by name, so the fix is a rename and not a guess.
pub const BLOCK_TYPES: &[&str] = &[
    // containers
    "section",
    "row",
    "grid",
    "columns",
    "tabs",
    "include",
    // data
    "chart",
    "kpis",
    "table",
    "list",
    "heatmap",
    "progress",
    "streak",
    "timeline",
    "flow",
    "steps",
    "layers",
    "flip",
    "checklist",
    "form",
    "calculator",
    "simulate",
    // blocks that speak, and blocks that act
    "callout",
    "actions",
    "tiles",
    "images",
    "source",
    // A file the host holds, as a card — see `docs/FILES.md`.
    "file",
    // atoms
    "heading",
    "text",
    "stat",
    "divider",
    "badge",
    "link",
    "button",
    "image",
    "bar",
];

/// 60 blocks is an answer drawn; more is a document the reply should have carried as a file.
pub(crate) const MAX_BLOCKS: usize = 60;
/// A container inside a container inside a container … is a page, not a card. Six is deeper than
/// any fixture and shallow enough that the recursion cannot be the stack.
pub(crate) const MAX_BLOCK_DEPTH: usize = 6;

// The three character caps `docs/BLOCKS.md` states, plus the ones its per-type tables state.
const MAX_TITLE: usize = 200;
const MAX_LABEL: usize = 60;
const MAX_BODY: usize = 2000;
const MAX_TAB_LABEL: usize = 30;
const MAX_FLIP_FRONT: usize = 120;
const MAX_FLIP_BACK: usize = 240;

/// Points in one series, and series in one chart. The document caps neither; an unbounded list is
/// an unbounded page, so both are bounded here at the size a readable drawing can carry.
const MAX_POINTS: usize = 60;
const MAX_SERIES: usize = 8;

const CHART_KINDS: &[&str] = &["line", "bar", "hbar", "donut", "pie", "stacked", "area", "combo"];
const CHANGE_UNITS: &[&str] = &["%", "pt"];
const HEATMAP_SCALES: &[&str] = &["diverging", "sequential"];
const CALLOUT_TONES: &[&str] = &["info", "tip", "warn"];
const BADGE_TONES: &[&str] = &["good", "warn"];
const FLOW_DIRECTIONS: &[&str] = &["right", "down"];
const FIELD_KINDS: &[&str] = &["select", "radio", "checkbox", "slider", "text"];
const VIEW_KINDS: &[&str] = &["dots", "chart"];
const LAYER_TONES: &[&str] = &["blue", "amber", "green", "violet", "accent", "grey"];

/// The closed formula grammar, `(name, least args, most args)`. This is the *whole* surface: a
/// formula that calls anything else is refused by name rather than evaluated to `undefined` by a
/// page that had to guess.
const FORMULA_FUNCTIONS: &[(&str, usize, usize)] = &[
    ("min", 1, 8),
    ("max", 1, 8),
    ("round", 2, 2),
    ("abs", 1, 1),
    ("if", 3, 3),
    ("emi", 3, 3),
    ("sip", 3, 3),
    ("pct", 2, 2),
    ("prepay_years", 4, 4),
    ("prepay_interest", 4, 4),
    ("balance", 4, 4),
    ("principal_paid", 4, 4),
    ("interest_paid", 4, 4),
    ("sip_value", 3, 3),
];

type Obj = serde_json::Map<String, Value>;

/// What a bad value *is*, named the way a person would say it — never a dump of the value.
pub(crate) fn shape(value: &Value) -> &'static str {
    match value {
        Value::Null => "nothing",
        Value::Bool(_) => "true or false",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// `<b>`, `</div>`, `<img onerror=…>`, `javascript:` — a block's text is drawn as text on every
/// surface, so text that *is* markup is refused where it arrives rather than defended against five
/// times. `5 < 6` stays legal: an angle bracket that opens no tag is arithmetic.
fn carries_markup(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("<script") || lower.contains("<style") || lower.contains("javascript:") {
        return true;
    }
    let bytes = text.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'<' {
            if let Some(next) = bytes.get(index + 1) {
                if next.is_ascii_alphabetic() || matches!(next, b'/' | b'!' | b'?') {
                    return true;
                }
            }
        }
    }
    false
}

/// One text field: bounded, no markup, and never silently truncated.
fn text_at(
    value: Option<&Value>,
    path: &str,
    cap: usize,
    required: bool,
) -> Result<Option<String>, Problem> {
    match value {
        None | Some(Value::Null) => {
            if required {
                Err(format!("{path} is missing").into())
            } else {
                Ok(None)
            }
        }
        Some(Value::String(raw)) => {
            let text = raw.trim();
            if carries_markup(text) {
                return Err(format!("{path} carries HTML; a block's text is drawn as text").into());
            }
            if text.chars().count() > cap {
                return Err(format!(
                    "{path} is {} characters; the most it may be is {cap}",
                    text.chars().count()
                ).into());
            }
            if required && text.is_empty() {
                return Err(format!("{path} is empty; it needs 1-{cap} characters").into());
            }
            Ok(Some(text.to_string()))
        }
        Some(other) => Err(format!("{path} must be a string, not {}", shape(other)).into()),
    }
}

fn req_text(map: &Obj, key: &str, path: &str, cap: usize) -> Result<String, Problem> {
    text_at(map.get(key), path, cap, true).map(|text| text.unwrap_or_default())
}

fn opt_text(map: &Obj, key: &str, path: &str, cap: usize) -> Result<(), Problem> {
    text_at(map.get(key), path, cap, false).map(|_| ())
}

/// A number a page will draw: finite, and never the string `"12"`.
fn number_at(value: Option<&Value>, path: &str) -> Result<Option<f64>, Problem> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => match number.as_f64() {
            Some(found) if found.is_finite() => Ok(Some(found)),
            _ => Err(format!("{path} is not a finite number").into()),
        },
        Some(Value::String(_)) => Err(format!("{path} is a string where a number belongs").into()),
        Some(other) => Err(format!("{path} must be a number, not {}", shape(other)).into()),
    }
}

fn req_number(map: &Obj, key: &str, path: &str) -> Result<f64, Problem> {
    match number_at(map.get(key), path)? {
        Some(found) => Ok(found),
        None => Err(format!("{path} is missing").into()),
    }
}

fn opt_number(map: &Obj, key: &str, path: &str) -> Result<(), Problem> {
    number_at(map.get(key), path).map(|_| ())
}

fn flag_at(map: &Obj, key: &str, path: &str) -> Result<(), Problem> {
    match map.get(key) {
        None | Some(Value::Null) | Some(Value::Bool(_)) => Ok(()),
        Some(other) => Err(format!(
            "{path} must be true or false, not {}",
            shape(other)
        ).into()),
    }
}

/// A bounded list, refused by name when it is not one or is the wrong length.
fn list_at<'a>(
    map: &'a Obj,
    key: &str,
    path: &str,
    min: usize,
    max: usize,
) -> Result<Option<&'a Vec<Value>>, Problem> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            if items.len() < min || items.len() > max {
                let allowed = if min == 0 {
                    format!("at most {max}")
                } else if min == max {
                    format!("exactly {min}")
                } else {
                    format!("{min}-{max}")
                };
                return Err(format!(
                    "{path} holds {} entries; it must hold {allowed}",
                    items.len()
                ).into());
            }
            Ok(Some(items))
        }
        Some(other) => Err(format!("{path} must be a list, not {}", shape(other)).into()),
    }
}

fn req_list<'a>(
    map: &'a Obj,
    key: &str,
    path: &str,
    min: usize,
    max: usize,
) -> Result<&'a Vec<Value>, Problem> {
    list_at(map, key, path, min, max)?.ok_or_else(|| format!("{path} is missing").into())
}

fn obj_at<'a>(map: &'a Obj, key: &str, path: &str) -> Result<Option<&'a Obj>, Problem> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(inner)) => Ok(Some(inner)),
        Some(other) => Err(format!("{path} must be an object, not {}", shape(other)).into()),
    }
}

fn req_obj<'a>(map: &'a Obj, key: &str, path: &str) -> Result<&'a Obj, Problem> {
    obj_at(map, key, path)?.ok_or_else(|| format!("{path} is missing").into())
}

/// An item of a list, which must be an object: `series[2]` is not a place a string can live.
fn item<'a>(list: &'a [Value], index: usize, path: &str) -> Result<&'a Obj, Problem> {
    match &list[index] {
        Value::Object(inner) => Ok(inner),
        other => Err(format!(
            "{path}[{index}] must be an object, not {}",
            shape(other)
        ).into()),
    }
}

fn choice(
    map: &Obj,
    key: &str,
    path: &str,
    allowed: &[&str],
    required: bool,
) -> Result<(), Problem> {
    match map.get(key) {
        None | Some(Value::Null) => {
            if required {
                Err(format!(
                    "{path} is missing; it must be one of {}",
                    allowed.join(", ")
                ).into())
            } else {
                Ok(())
            }
        }
        Some(Value::String(found)) if allowed.contains(&found.as_str()) => Ok(()),
        Some(Value::String(found)) => Err(format!(
            "{path} is `{found}`; it must be one of {}",
            allowed.join(", ")
        ).into()),
        Some(other) => Err(format!(
            "{path} must be one of {}, not {}",
            allowed.join(", "),
            shape(other)
        ).into()),
    }
}

/// An `https://` address with an authority — the only kind of URL a block may name.
fn https_at(map: &Obj, key: &str, path: &str) -> Result<(), Problem> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(url)) => {
            let trimmed = url.trim();
            if trimmed.chars().count() > MAX_CARD_URL {
                return Err(format!("{path} is longer than {MAX_CARD_URL} characters").into());
            }
            let secure = trimmed
                .get(..8)
                .map(|prefix| prefix.eq_ignore_ascii_case("https://"))
                .unwrap_or(false);
            if !secure || !is_http_url(trimmed) {
                return Err(format!("{path} must be an https URL").into());
            }
            Ok(())
        }
        Some(other) => Err(format!(
            "{path} must be an https URL, not {}",
            shape(other)
        ).into()),
    }
}

/// A link to something this host serves: `http` or `https`, absolute.
///
/// The `file` block needs this rather than [`https_at`] because the host mints links from the
/// request's own origin (`files.rs`): a phone on the tailnet gets `http://dune.tailnet…` when the
/// proxy terminates nothing, and every link a test host mints is `http://127.0.0.1:8788`. A card
/// that refused those would be a card the only real producer cannot fill.
fn http_url_at(map: &Obj, key: &str, path: &str) -> Result<(), Problem> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(url)) => {
            let trimmed = url.trim();
            if trimmed.chars().count() > MAX_CARD_URL {
                return Err(format!("{path} is longer than {MAX_CARD_URL} characters").into());
            }
            if !is_http_url(trimmed) {
                return Err(format!("{path} must be an http or https URL").into());
            }
            Ok(())
        }
        Some(other) => Err(format!(
            "{path} must be an http or https URL, not {}",
            shape(other)
        ).into()),
    }
}

/// What a reader reads in a cell: a short string or a number.
fn cell_at(value: &Value, path: &str) -> Result<(), Problem> {
    match value {
        Value::Null => Ok(()),
        Value::Number(number) => match number.as_f64() {
            Some(found) if found.is_finite() => Ok(()),
            _ => Err(format!("{path} is not a finite number").into()),
        },
        Value::String(_) => text_at(Some(value), path, MAX_TITLE, false).map(|_| ()),
        other => Err(format!(
            "{path} must be text or a number, not {}",
            shape(other)
        ).into()),
    }
}

/// A `stat` value, a `kpis` value, a `list` row's value.
fn scalar_at(map: &Obj, key: &str, path: &str, cap: usize) -> Result<(), Problem> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(()),
        value => cell_at(value.unwrap(), path).or_else(|_| {
            text_at(map.get(key), path, cap, false).map(|_| ())
        }),
    }
}

/// A list of bounded labels: `x`, `columns`, `rows`, `cols`, a flow's group nodes.
fn labels_at(
    map: &Obj,
    key: &str,
    path: &str,
    cap: usize,
    max: usize,
) -> Result<(), Problem> {
    let Some(items) = list_at(map, key, path, 0, max)? else {
        return Ok(());
    };
    for (index, label) in items.iter().enumerate() {
        match label {
            Value::Number(number) => {
                if !number.as_f64().map(f64::is_finite).unwrap_or(false) {
                    return Err(format!("{path}[{index}] is not a finite number").into());
                }
            }
            Value::String(_) => {
                text_at(Some(label), &format!("{path}[{index}]"), cap, false)?;
            }
            other => {
                return Err(format!(
                    "{path}[{index}] must be a label, not {}",
                    shape(other)
                ).into())
            }
        }
    }
    Ok(())
}

/// `validate_blocks` — every rule `docs/BLOCKS.md` states, one sentence per refusal. The sentence
/// names the block by its zero-based index (`block 3 …`, the index `facts[2]` already uses) and
/// then the field whose rule broke.
///
/// This is the only validator there is. It delegates to [`crate::blocks_check::validate_card`],
/// which walks the document with [`check_block`] below and stops at the first [`Problem`]: the
/// sentence a bot reads, plus the path, kind and field it is about. The save path (a bot's card
/// file, read by [`read_card`]) and `POST /v1/blocks/validate` therefore cannot disagree — one
/// validator, two doors.
pub fn validate_blocks(card: &Value) -> Result<(), String> {
    crate::blocks_check::validate_card(card).map_err(|problem| problem.message)
}

/// One block, with the path that got here: `"block 0 "` at the top, `children[1] ` inside a
/// container. The kind is resolved first so every refusal below can say *which block type* broke
/// the rule, not just which field did.
pub(crate) fn check_block(block: &Value, path: &str, depth: usize, top: bool) -> Result<(), Problem> {
    let map = match block {
        Value::Object(map) => map,
        other => {
            return Err(Problem::from(format!(
                "{path}is not a block object but {}",
                shape(other)
            )))
        }
    };
    let kind = match map.get("type") {
        Some(Value::String(found)) => found.as_str(),
        Some(other) => {
            return Err(Problem::from(format!(
                "{path}`type` must be a string, not {}",
                shape(other)
            )))
        }
        None => return Err(Problem::from(format!("{path}has no `type`"))),
    };
    if depth > MAX_BLOCK_DEPTH {
        return Err(Problem::from(format!(
            "{path}nests deeper than {MAX_BLOCK_DEPTH} containers, which is a page and not a card"
        ))
        .with_kind(kind));
    }
    // The catalogue is the field-level door. A kind it does not list is a type this host cannot
    // draw, and the refusal names what the bot wrote before listing what it may write — a bot that
    // spelled `chart` as `chartt` should be told which of the two words was wrong.
    let Some(entry) = crate::blocks_check::entry(kind) else {
        return Err(Problem::about(
            path,
            "type",
            format!(
                "{path}has type `{kind}`, which this host does not draw ({})",
                BLOCK_TYPES.join(", ")
            ),
        )
        .with_kind(kind));
    };
    if kind == "tabs" && !top {
        // `tabs` is top level only: a tab strip inside a row has nowhere to draw its labels, and
        // the page's switch would move a control the reader did not press.
        return Err(Problem::from(format!(
            "{path}is a `tabs`, which is top level only"
        ))
        .with_kind(kind));
    }
    // What the catalogue says a block of this kind cannot be without — one sentence naming the
    // kind and the field. The per-type checks below still hold the caps, the types and the rules.
    for field in &entry.requires {
        if map.get(field).is_none_or(Value::is_null) {
            return Err(Problem::about(
                path,
                field,
                format!("{path}is `{kind}` with no `{field}`"),
            )
            .with_kind(kind));
        }
    }
    let outcome: Result<(), Problem> = (|| {
        match kind {
        "section" => {
            opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
            flag_at(map, "collapsed", &format!("{path}collapsed"))?;
            let children = req_list(map, "children", &format!("{path}children"), 0, 30)?;
            for (index, child) in children.iter().enumerate() {
                check_block(child, &format!("{path}children[{index}] "), depth + 1, false)?;
            }
        }
        "row" => container(map, path, depth, 2, 3)?,
        "grid" => container(map, path, depth, 2, 6)?,
        "columns" => container(map, path, depth, 2, 3)?,
        "tabs" => {
            let tabs = req_list(map, "tabs", &format!("{path}tabs"), 2, 6)?;
            for (index, _) in tabs.iter().enumerate() {
                let inner = item(tabs, index, &format!("{path}tabs"))?;
                let at = format!("{path}tabs[{index}]");
                req_text(inner, "label", &format!("{at}.label"), MAX_TAB_LABEL)?;
                let children = req_list(inner, "children", &format!("{at}.children"), 1, 30)?;
                for (child_index, child) in children.iter().enumerate() {
                    check_block(
                        child,
                        &format!("{at}.children[{child_index}] "),
                        depth + 1,
                        false,
                    )?;
                }
            }
        }
        "include" => {
            req_text(map, "id", &format!("{path}id"), MAX_LABEL)?;
        }
        "chart" => check_chart(map, path)?,
        "kpis" => {
            let items = req_list(map, "items", &format!("{path}items"), 2, 4)?;
            for (index, _) in items.iter().enumerate() {
                let inner = item(items, index, &format!("{path}items"))?;
                let at = format!("{path}items[{index}]");
                req_text(inner, "label", &format!("{at}.label"), MAX_LABEL)?;
                scalar_at(inner, "value", &format!("{at}.value"), MAX_LABEL)?;
                if inner.get("value").is_none() {
                    return Err(format!("{at}.value is missing").into());
                }
                opt_text(inner, "unit", &format!("{at}.unit"), MAX_LABEL)?;
                opt_number(inner, "change", &format!("{at}.change"))?;
                choice(
                    inner,
                    "change_unit",
                    &format!("{at}.change_unit"),
                    CHANGE_UNITS,
                    false,
                )?;
                if let Some(trend) = list_at(inner, "trend", &format!("{at}.trend"), 0, MAX_POINTS)? {
                    for (point, value) in trend.iter().enumerate() {
                        number_at(Some(value), &format!("{at}.trend[{point}]"))?;
                    }
                }
            }
        }
        "table" => check_table(map, path)?,
        "list" => check_list(map, path)?,
        "heatmap" => check_heatmap(map, path)?,
        "progress" => {
            opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
            req_number(map, "value", &format!("{path}value"))?;
            let goal = req_number(map, "goal", &format!("{path}goal"))?;
            if goal <= 0.0 {
                return Err(format!(
                    "{path}`goal` is {goal}; a goal is greater than zero"
                ).into());
            }
            opt_text(map, "unit", &format!("{path}unit"), MAX_LABEL)?;
            if let Some(steps) = list_at(map, "steps", &format!("{path}steps"), 0, 6)? {
                for (index, _) in steps.iter().enumerate() {
                    let inner = item(steps, index, &format!("{path}steps"))?;
                    let at = format!("{path}steps[{index}]");
                    req_text(inner, "label", &format!("{at}.label"), MAX_LABEL)?;
                    req_number(inner, "at", &format!("{at}.at"))?;
                }
            }
        }
        "streak" => {
            req_number(map, "count", &format!("{path}count"))?;
            opt_text(map, "label", &format!("{path}label"), MAX_TITLE)?;
            opt_text(map, "unit", &format!("{path}unit"), MAX_LABEL)?;
            if let Some(days) = list_at(map, "days", &format!("{path}days"), 0, 7)? {
                for (index, _) in days.iter().enumerate() {
                    let inner = item(days, index, &format!("{path}days"))?;
                    let at = format!("{path}days[{index}]");
                    opt_text(inner, "label", &format!("{at}.label"), MAX_LABEL)?;
                    opt_text(inner, "date", &format!("{at}.date"), MAX_LABEL)?;
                    flag_at(inner, "done", &format!("{at}.done"))?;
                    flag_at(inner, "today", &format!("{at}.today"))?;
                }
            }
        }
        "timeline" => {
            opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
            let groups = req_list(map, "groups", &format!("{path}groups"), 0, 14)?;
            for (index, _) in groups.iter().enumerate() {
                let group = item(groups, index, &format!("{path}groups"))?;
                let at = format!("{path}groups[{index}]");
                req_text(group, "label", &format!("{at}.label"), MAX_LABEL)?;
                let entries = req_list(group, "items", &format!("{at}.items"), 0, 12)?;
                for (row, _) in entries.iter().enumerate() {
                    let entry = item(entries, row, &format!("{at}.items"))?;
                    let row_at = format!("{at}.items[{row}]");
                    opt_text(entry, "time", &format!("{row_at}.time"), MAX_LABEL)?;
                    req_text(entry, "title", &format!("{row_at}.title"), MAX_TITLE)?;
                    opt_text(entry, "place", &format!("{row_at}.place"), MAX_LABEL)?;
                    opt_text(entry, "note", &format!("{row_at}.note"), MAX_BODY)?;
                    opt_text(entry, "icon", &format!("{row_at}.icon"), MAX_LABEL)?;
                }
            }
        }
        "flow" => check_flow(map, path)?,
        "steps" => {
            opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
            opt_text(map, "for", &format!("{path}for"), MAX_LABEL)?;
            let items = req_list(map, "items", &format!("{path}items"), 2, 12)?;
            for (index, _) in items.iter().enumerate() {
                let step = item(items, index, &format!("{path}items"))?;
                let at = format!("{path}items[{index}]");
                req_text(step, "title", &format!("{at}.title"), MAX_TITLE)?;
                opt_text(step, "text", &format!("{at}.text"), MAX_BODY)?;
                opt_text(step, "node", &format!("{at}.node"), MAX_LABEL)?;
                https_at(step, "image", &format!("{at}.image"))?;
                holds(step, &at)?;
                flag_at(step, "send", &format!("{at}.send"))?;
                opt_number(step, "tick", &format!("{at}.tick"))?;
            }
        }
        "layers" => {
            opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
            opt_text(map, "caption", &format!("{path}caption"), MAX_TITLE)?;
            let layers = req_list(map, "layers", &format!("{path}layers"), 2, 12)?;
            for (index, _) in layers.iter().enumerate() {
                let layer = item(layers, index, &format!("{path}layers"))?;
                let at = format!("{path}layers[{index}]");
                opt_text(layer, "id", &format!("{at}.id"), MAX_LABEL)?;
                req_text(layer, "label", &format!("{at}.label"), MAX_LABEL)?;
                choice(layer, "tone", &format!("{at}.tone"), LAYER_TONES, false)?;
                opt_text(layer, "note", &format!("{at}.note"), MAX_BODY)?;
            }
        }
        "flip" => {
            opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
            let cards = req_list(map, "cards", &format!("{path}cards"), 2, 12)?;
            for (index, _) in cards.iter().enumerate() {
                let card = item(cards, index, &format!("{path}cards"))?;
                let at = format!("{path}cards[{index}]");
                req_text(card, "front", &format!("{at}.front"), MAX_FLIP_FRONT)?;
                req_text(card, "back", &format!("{at}.back"), MAX_FLIP_BACK)?;
                https_at(card, "image", &format!("{at}.image"))?;
            }
        }
        "checklist" => {
            opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
            flag_at(map, "numbered", &format!("{path}numbered"))?;
            let items = req_list(map, "items", &format!("{path}items"), 0, 40)?;
            for (index, entry) in items.iter().enumerate() {
                let at = format!("{path}items[{index}]");
                match entry {
                    Value::String(_) => {
                        text_at(Some(entry), &at, MAX_BODY, true)?;
                    }
                    Value::Object(inner) => {
                        req_text(inner, "text", &format!("{at}.text"), MAX_BODY)?;
                        opt_text(inner, "group", &format!("{at}.group"), MAX_LABEL)?;
                    }
                    other => {
                        return Err(format!(
                            "{at} must be a line of text or an object {{text, group}}, not {}",
                            shape(other)
                        ).into())
                    }
                }
            }
        }
        "form" => check_form(map, path)?,
        "calculator" => check_calculator(map, path)?,
        "simulate" => check_simulate(map, path)?,
        "callout" => {
            choice(map, "tone", &format!("{path}tone"), CALLOUT_TONES, false)?;
            opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
            req_text(map, "text", &format!("{path}text"), MAX_BODY)?;
        }
        "actions" => {
            let items = req_list(map, "items", &format!("{path}items"), 0, 3)?;
            for (index, _) in items.iter().enumerate() {
                let action = item(items, index, &format!("{path}items"))?;
                let at = format!("{path}items[{index}]");
                req_text(action, "label", &format!("{at}.label"), MAX_LABEL)?;
                req_text(action, "run", &format!("{at}.run"), MAX_BODY)?;
            }
        }
        "tiles" => {
            let items = req_list(map, "items", &format!("{path}items"), 2, 8)?;
            for (index, _) in items.iter().enumerate() {
                let tile = item(items, index, &format!("{path}items"))?;
                let at = format!("{path}items[{index}]");
                req_text(tile, "title", &format!("{at}.title"), MAX_TITLE)?;
                opt_text(tile, "subtitle", &format!("{at}.subtitle"), MAX_TITLE)?;
                https_at(tile, "image", &format!("{at}.image"))?;
                opt_text(tile, "icon", &format!("{at}.icon"), MAX_LABEL)?;
                opt_text(tile, "ask", &format!("{at}.ask"), MAX_BODY)?;
                opt_text(tile, "run", &format!("{at}.run"), MAX_BODY)?;
            }
        }
        "images" => {
            opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
            let images = req_list(map, "images", &format!("{path}images"), 1, 12)?;
            for (index, _) in images.iter().enumerate() {
                let image = item(images, index, &format!("{path}images"))?;
                let at = format!("{path}images[{index}]");
                if image.get("url").is_none() {
                    return Err(format!("{at}.url is missing").into());
                }
                https_at(image, "url", &format!("{at}.url"))?;
                opt_text(image, "caption", &format!("{at}.caption"), MAX_TITLE)?;
                opt_text(image, "source", &format!("{at}.source"), MAX_TITLE)?;
            }
        }
        "source" => {
            req_text(map, "text", &format!("{path}text"), MAX_BODY)?;
            https_at(map, "url", &format!("{path}url"))?;
        }
        "heading" => {
            req_text(map, "text", &format!("{path}text"), MAX_TITLE)?;
        }
        "text" => {
            req_text(map, "text", &format!("{path}text"), MAX_BODY)?;
        }
        "stat" => {
            req_text(map, "label", &format!("{path}label"), MAX_LABEL)?;
            if map.get("value").is_none() {
                return Err(format!("{path}`value` is missing").into());
            }
            scalar_at(map, "value", &format!("{path}value"), MAX_LABEL)?;
            opt_text(map, "unit", &format!("{path}unit"), MAX_LABEL)?;
            opt_number(map, "change", &format!("{path}change"))?;
            choice(map, "change_unit", &format!("{path}change_unit"), CHANGE_UNITS, false)?;
        }
        "divider" => {}
        "badge" => {
            req_text(map, "text", &format!("{path}text"), MAX_LABEL)?;
            choice(map, "tone", &format!("{path}tone"), BADGE_TONES, false)?;
        }
        "link" => {
            req_text(map, "text", &format!("{path}text"), MAX_LABEL)?;
            if map.get("url").is_none() {
                return Err(format!("{path}`url` is missing").into());
            }
            https_at(map, "url", &format!("{path}url"))?;
        }
        "button" => {
            req_text(map, "label", &format!("{path}label"), MAX_LABEL)?;
            opt_text(map, "run", &format!("{path}run"), MAX_BODY)?;
            https_at(map, "url", &format!("{path}url"))?;
            if map.get("run").is_none() && map.get("url").is_none() {
                return Err(format!(
                    "{path}names neither `run` nor `url`, so it does nothing"
                ).into());
            }
        }
        "image" => {
            if map.get("url").is_none() {
                return Err(format!("{path}`url` is missing").into());
            }
            https_at(map, "url", &format!("{path}url"))?;
            opt_text(map, "caption", &format!("{path}caption"), MAX_TITLE)?;
        }
        "file" => {
            // A file the host holds. `url` is the signed link the host answered, and it may be
            // `http://` on a host reached over the tailnet or loopback — refusing it here would
            // make the only link a local host can mint undrawable.
            req_text(map, "name", &format!("{path}name"), MAX_TITLE)?;
            if map.get("url").is_none() {
                return Err(format!("{path}`url` is missing").into());
            }
            http_url_at(map, "url", &format!("{path}url"))?;
            if let Some(size) = number_at(map.get("size"), &format!("{path}size"))? {
                if size < 0.0 {
                    return Err(format!("{path}size must be a number of bytes, not negative").into());
                }
            }
            opt_text(map, "mime", &format!("{path}mime"), MAX_TITLE)?;
            opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
        }
        "bar" => {
            req_text(map, "label", &format!("{path}label"), MAX_LABEL)?;
            req_number(map, "value", &format!("{path}value"))?;
            opt_number(map, "max", &format!("{path}max"))?;
            opt_text(map, "unit", &format!("{path}unit"), MAX_LABEL)?;
        }
        other => {
            // Unreachable: the catalogue lists every kind this match has an arm for, and a kind it
            // does not list was refused above. A test holds the two lists to each other.
            return Err(format!(
                "{path}is `{other}`, which this host lists but does not check"
            ).into());
        }
        }
        Ok(())
    })();
    outcome.map_err(|problem| problem.with_kind(kind))
}

/// `row` / `grid` / `columns`: one shape, three different count windows.
fn container(map: &Obj, path: &str, depth: usize, min: usize, max: usize) -> Result<(), Problem> {
    let children = req_list(map, "children", &format!("{path}children"), min, max)?;
    for (index, child) in children.iter().enumerate() {
        check_block(child, &format!("{path}children[{index}] "), depth + 1, false)?;
    }
    Ok(())
}

/// `flow.nodes[].holds` and `steps.items[].holds` — chips. A list of chips, or the
/// `{node id: [chips]}` shape a `steps` item uses to say which node it lights, which is what the
/// document's `holds` on a step means in practice.
fn holds(map: &Obj, path: &str) -> Result<(), Problem> {
    let at = format!("{path}.holds");
    match map.get("holds") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Array(chips)) => chips_at(chips, &at),
        Some(Value::Object(inner)) => {
            for (node, chips) in inner {
                let list = chips
                    .as_array()
                    .ok_or_else(|| Problem::from(format!("{at}.{node} must be a list of chips")))?;
                chips_at(list, &format!("{at}.{node}"))?;
            }
            Ok(())
        }
        Some(other) => Err(format!(
            "{at} must be a list of chips or an object of them, not {}",
            shape(other)
        ).into()),
    }
}

fn chips_at(chips: &[Value], path: &str) -> Result<(), Problem> {
    if chips.len() > 10 {
        return Err(format!(
            "{path} holds {} chips; it holds at most 10",
            chips.len()
        ).into());
    }
    for (index, chip) in chips.iter().enumerate() {
        let at = format!("{path}[{index}]");
        match chip {
            Value::String(_) => {
                text_at(Some(chip), &at, MAX_LABEL, false)?;
            }
            Value::Object(inner) => {
                req_text(inner, "text", &format!("{at}.text"), MAX_LABEL)?;
                choice(inner, "tone", &format!("{at}.tone"), &["accent"], false)?;
            }
            other => {
                return Err(format!(
                    "{at} must be a chip or an object {{text, tone}}, not {}",
                    shape(other)
                ).into())
            }
        }
    }
    Ok(())
}

fn check_chart(map: &Obj, path: &str) -> Result<(), Problem> {
    choice(map, "kind", &format!("{path}kind"), CHART_KINDS, true)?;
    opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
    labels_at(map, "x", &format!("{path}x"), MAX_LABEL, MAX_POINTS)?;
    opt_text(map, "unit", &format!("{path}unit"), MAX_LABEL)?;
    choice(map, "tone", &format!("{path}tone"), &["change"], false)?;
    opt_text(map, "source", &format!("{path}source"), MAX_TITLE)?;
    let series = req_list(map, "series", &format!("{path}series"), 1, MAX_SERIES)?;
    for (index, _) in series.iter().enumerate() {
        let one = item(series, index, &format!("{path}series"))?;
        let at = format!("{path}series[{index}]");
        req_text(one, "name", &format!("{at}.name"), MAX_LABEL)?;
        let data = req_list(one, "data", &format!("{at}.data"), 1, MAX_POINTS)?;
        for (point, value) in data.iter().enumerate() {
            match value {
                Value::Null => {}
                other => {
                    number_at(Some(other), &format!("{at}.data[{point}]"))?;
                }
            }
        }
    }
    Ok(())
}

fn check_table(map: &Obj, path: &str) -> Result<(), Problem> {
    let columns = req_list(map, "columns", &format!("{path}columns"), 1, 8)?;
    for (index, column) in columns.iter().enumerate() {
        match column {
            Value::String(_) => {
                text_at(
                    Some(column),
                    &format!("{path}columns[{index}]"),
                    MAX_LABEL,
                    true,
                )?;
            }
            other => {
                return Err(format!(
                    "{path}columns[{index}] must be a column label, not {}",
                    shape(other)
                ).into())
            }
        }
    }
    let rows = req_list(map, "rows", &format!("{path}rows"), 0, 30)?;
    for (index, row) in rows.iter().enumerate() {
        let Value::Array(cells) = row else {
            return Err(format!(
                "{path}rows[{index}] must be a list of cells, not {}",
                shape(row)
            ).into());
        };
        if cells.len() != columns.len() {
            return Err(format!(
                "{path}rows[{index}] holds {} cells for {} columns",
                cells.len(),
                columns.len()
            ).into());
        }
        for (cell, value) in cells.iter().enumerate() {
            cell_at(value, &format!("{path}rows[{index}][{cell}]"))?;
        }
    }
    opt_text(map, "caption", &format!("{path}caption"), MAX_TITLE)?;
    if let Some(highlight) = obj_at(map, "highlight", &format!("{path}highlight"))? {
        if highlight.get("row").is_none() && highlight.get("column").is_none() {
            return Err(format!(
                "{path}highlight names neither `row` nor `column`, so it highlights nothing"
            ).into());
        }
        for key in ["row", "column"] {
            if let Some(found) = number_at(highlight.get(key), &format!("{path}highlight.{key}"))? {
                if found < 0.0 || found.fract() != 0.0 {
                    return Err(format!(
                        "{path}highlight.{key} must be a whole row or column number"
                    ).into());
                }
            }
        }
    }
    Ok(())
}

fn check_list(map: &Obj, path: &str) -> Result<(), Problem> {
    opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
    flag_at(map, "ranked", &format!("{path}ranked"))?;
    let items = req_list(map, "items", &format!("{path}items"), 0, 12)?;
    for (index, _) in items.iter().enumerate() {
        let one = item(items, index, &format!("{path}items"))?;
        let at = format!("{path}items[{index}]");
        req_text(one, "title", &format!("{at}.title"), MAX_TITLE)?;
        opt_text(one, "subtitle", &format!("{at}.subtitle"), MAX_TITLE)?;
        scalar_at(one, "value", &format!("{at}.value"), MAX_LABEL)?;
        opt_text(one, "icon", &format!("{at}.icon"), MAX_LABEL)?;
        https_at(one, "image", &format!("{at}.image"))?;
        opt_text(one, "run", &format!("{at}.run"), MAX_BODY)?;
        https_at(one, "url", &format!("{at}.url"))?;
    }
    Ok(())
}

fn check_heatmap(map: &Obj, path: &str) -> Result<(), Problem> {
    opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
    let rows = req_list(map, "rows", &format!("{path}rows"), 1, 12)?;
    let cols = req_list(map, "cols", &format!("{path}cols"), 1, 12)?;
    labels_at(map, "rows", &format!("{path}rows"), MAX_LABEL, 12)?;
    labels_at(map, "cols", &format!("{path}cols"), MAX_LABEL, 12)?;
    let values = req_list(map, "values", &format!("{path}values"), 1, 12)?;
    if values.len() != rows.len() {
        return Err(format!(
            "{path}values holds {} rows for {} row labels",
            values.len(),
            rows.len()
        ).into());
    }
    for (index, row) in values.iter().enumerate() {
        let Value::Array(cells) = row else {
            return Err(format!(
                "{path}values[{index}] must be a list of numbers, not {}",
                shape(row)
            ).into());
        };
        if cells.len() != cols.len() {
            return Err(format!(
                "{path}values[{index}] holds {} values for {} column labels",
                cells.len(),
                cols.len()
            ).into());
        }
        for (cell, value) in cells.iter().enumerate() {
            number_at(Some(value), &format!("{path}values[{index}][{cell}]"))?;
        }
    }
    opt_text(map, "unit", &format!("{path}unit"), MAX_LABEL)?;
    choice(map, "scale", &format!("{path}scale"), HEATMAP_SCALES, false)?;
    Ok(())
}

fn check_flow(map: &Obj, path: &str) -> Result<(), Problem> {
    opt_text(map, "id", &format!("{path}id"), MAX_LABEL)?;
    opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
    choice(
        map,
        "direction",
        &format!("{path}direction"),
        FLOW_DIRECTIONS,
        false,
    )?;
    let nodes = req_list(map, "nodes", &format!("{path}nodes"), 2, 10)?;
    for (index, _) in nodes.iter().enumerate() {
        let node = item(nodes, index, &format!("{path}nodes"))?;
        let at = format!("{path}nodes[{index}]");
        req_text(node, "id", &format!("{at}.id"), MAX_LABEL)?;
        req_text(node, "label", &format!("{at}.label"), MAX_LABEL)?;
        opt_text(node, "icon", &format!("{at}.icon"), MAX_LABEL)?;
        opt_text(node, "note", &format!("{at}.note"), MAX_BODY)?;
        holds(node, &at)?;
    }
    if let Some(groups) = list_at(map, "groups", &format!("{path}groups"), 0, 3)? {
        for (index, _) in groups.iter().enumerate() {
            let group = item(groups, index, &format!("{path}groups"))?;
            let at = format!("{path}groups[{index}]");
            req_text(group, "label", &format!("{at}.label"), MAX_LABEL)?;
            req_list(group, "nodes", &format!("{at}.nodes"), 1, 10)?;
            labels_at(group, "nodes", &format!("{at}.nodes"), MAX_LABEL, 10)?;
            opt_number(group, "count", &format!("{at}.count"))?;
        }
    }
    Ok(())
}

fn check_form(map: &Obj, path: &str) -> Result<(), Problem> {
    opt_text(map, "id", &format!("{path}id"), MAX_LABEL)?;
    opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
    let fields = req_list(map, "fields", &format!("{path}fields"), 1, 12)?;
    for (index, _) in fields.iter().enumerate() {
        let field = item(fields, index, &format!("{path}fields"))?;
        let at = format!("{path}fields[{index}]");
        req_text(field, "id", &format!("{at}.id"), MAX_LABEL)?;
        choice(field, "kind", &format!("{at}.kind"), FIELD_KINDS, true)?;
        req_text(field, "label", &format!("{at}.label"), MAX_TITLE)?;
        scalar_at(field, "value", &format!("{at}.value"), MAX_LABEL)?;
        flag_at(field, "required", &format!("{at}.required"))?;
        opt_text(field, "group", &format!("{at}.group"), MAX_LABEL)?;
        opts(field, &at)?;
        for key in ["min", "max", "step"] {
            opt_number(field, key, &format!("{at}.{key}"))?;
        }
        opt_text(field, "unit", &format!("{at}.unit"), MAX_LABEL)?;
        opt_text(field, "placeholder", &format!("{at}.placeholder"), MAX_TITLE)?;
        flag_at(field, "multiline", &format!("{at}.multiline"))?;
    }
    Ok(())
}

/// A form field's choices: strings, or `{value, label, note}` objects.
fn opts(map: &Obj, path: &str) -> Result<(), Problem> {
    let Some(options) = list_at(map, "options", &format!("{path}.options"), 0, 12)? else {
        return Ok(());
    };
    for (index, option) in options.iter().enumerate() {
        let at = format!("{path}.options[{index}]");
        match option {
            Value::String(_) => {
                text_at(Some(option), &at, MAX_LABEL, true)?;
            }
            Value::Object(inner) => {
                req_text(inner, "value", &format!("{at}.value"), MAX_LABEL)?;
                opt_text(inner, "label", &format!("{at}.label"), MAX_LABEL)?;
                opt_text(inner, "note", &format!("{at}.note"), MAX_TITLE)?;
            }
            other => {
                return Err(format!(
                    "{at} must be a choice or an object {{value, label}}, not {}",
                    shape(other)
                ).into())
            }
        }
    }
    Ok(())
}

fn check_calculator(map: &Obj, path: &str) -> Result<(), Problem> {
    if let Some(inputs) = list_at(map, "inputs", &format!("{path}inputs"), 0, 6)? {
        for (index, _) in inputs.iter().enumerate() {
            let input = item(inputs, index, &format!("{path}inputs"))?;
            let at = format!("{path}inputs[{index}]");
            req_text(input, "id", &format!("{at}.id"), MAX_LABEL)?;
            req_text(input, "label", &format!("{at}.label"), MAX_LABEL)?;
            for key in ["min", "max", "step"] {
                opt_number(input, key, &format!("{at}.{key}"))?;
            }
            req_number(input, "value", &format!("{at}.value"))?;
            opt_text(input, "unit", &format!("{at}.unit"), MAX_LABEL)?;
        }
    }
    let outputs = req_list(map, "outputs", &format!("{path}outputs"), 1, 6)?;
    for (index, _) in outputs.iter().enumerate() {
        let output = item(outputs, index, &format!("{path}outputs"))?;
        let at = format!("{path}outputs[{index}]");
        req_text(output, "label", &format!("{at}.label"), MAX_LABEL)?;
        let formula = req_text(output, "formula", &format!("{at}.formula"), MAX_BODY)?;
        check_formula(&formula, &format!("{at}.formula"))?;
        opt_text(output, "unit", &format!("{at}.unit"), MAX_LABEL)?;
    }
    if let Some(chart) = obj_at(map, "chart", &format!("{path}chart"))? {
        let at = format!("{path}chart");
        choice(chart, "kind", &format!("{at}.kind"), &["line", "area", "bar"], true)?;
        opt_text(chart, "title", &format!("{at}.title"), MAX_TITLE)?;
        opt_text(chart, "unit", &format!("{at}.unit"), MAX_LABEL)?;
        if let Some(x) = obj_at(chart, "x", &format!("{at}.x"))? {
            req_text(x, "name", &format!("{at}.x.name"), MAX_LABEL)?;
            for key in ["from", "to", "step"] {
                match x.get(key) {
                    Some(Value::String(formula)) => check_formula(formula, &format!("{at}.x.{key}"))?,
                    None | Some(Value::Null) => {
                        return Err(format!("{at}.x.{key} is missing").into())
                    }
                    _ => {
                        number_at(x.get(key), &format!("{at}.x.{key}"))?;
                    }
                }
            }
            opt_text(x, "label", &format!("{at}.x.label"), MAX_TITLE)?;
        }
        if let Some(series) = list_at(chart, "series", &format!("{at}.series"), 0, 3)? {
            for (index, _) in series.iter().enumerate() {
                let one = item(series, index, &format!("{at}.series"))?;
                let slice = format!("{at}.series[{index}]");
                req_text(one, "name", &format!("{slice}.name"), MAX_LABEL)?;
                let formula = req_text(one, "formula", &format!("{slice}.formula"), MAX_BODY)?;
                check_formula(&formula, &format!("{slice}.formula"))?;
            }
        }
    }
    Ok(())
}

fn check_simulate(map: &Obj, path: &str) -> Result<(), Problem> {
    opt_text(map, "title", &format!("{path}title"), MAX_TITLE)?;
    let t = req_obj(map, "t", &format!("{path}t"))?;
    req_text(t, "name", &format!("{path}t.name"), MAX_LABEL)?;
    req_number(t, "to", &format!("{path}t.to"))?;
    opt_number(t, "step", &format!("{path}t.step"))?;
    opt_text(t, "unit", &format!("{path}t.unit"), MAX_LABEL)?;
    opt_number(t, "speed", &format!("{path}t.speed"))?;
    if let Some(inputs) = list_at(map, "inputs", &format!("{path}inputs"), 0, 4)? {
        for (index, _) in inputs.iter().enumerate() {
            let input = item(inputs, index, &format!("{path}inputs"))?;
            let at = format!("{path}inputs[{index}]");
            req_text(input, "name", &format!("{at}.name"), MAX_LABEL)?;
            opt_text(input, "label", &format!("{at}.label"), MAX_LABEL)?;
            for key in ["min", "max", "step"] {
                opt_number(input, key, &format!("{at}.{key}"))?;
            }
            opt_number(input, "value", &format!("{at}.value"))?;
            opt_text(input, "unit", &format!("{at}.unit"), MAX_LABEL)?;
        }
    }
    if let Some(values) = obj_at(map, "values", &format!("{path}values"))? {
        for (name, value) in values {
            if name.trim().is_empty() || name.chars().count() > MAX_LABEL {
                return Err(format!(
                    "{path}values names a value that is not 1-{MAX_LABEL} characters"
                ).into());
            }
            if number_at(Some(value), &format!("{path}values.{name}"))?.is_none() {
                return Err(format!("{path}values.{name} must be a number").into());
            }
        }
    }
    let view = req_obj(map, "view", &format!("{path}view"))?;
    choice(view, "kind", &format!("{path}view.kind"), VIEW_KINDS, false)?;
    opt_number(view, "per", &format!("{path}view.per"))?;
    opt_number(view, "start", &format!("{path}view.start"))?;
    let piles = req_list(view, "piles", &format!("{path}view.piles"), 1, 3)?;
    for (index, _) in piles.iter().enumerate() {
        let pile = item(piles, index, &format!("{path}view.piles"))?;
        let at = format!("{path}view.piles[{index}]");
        req_text(pile, "name", &format!("{at}.name"), MAX_LABEL)?;
        let formula = req_text(pile, "formula", &format!("{at}.formula"), MAX_BODY)?;
        check_formula(&formula, &format!("{at}.formula"))?;
        opt_text(pile, "adds", &format!("{at}.adds"), MAX_LABEL)?;
    }
    opt_text(map, "unit", &format!("{path}unit"), MAX_LABEL)?;
    opt_text(map, "source", &format!("{path}source"), MAX_TITLE)?;
    Ok(())
}

// ---- the formula grammar -----------------------------------------------------------
//
// `calculator` and `simulate` carry formulas the *surface* evaluates. The host does not evaluate
// them — it proves they are inside the closed grammar, so a page never has to guess whether an
// expression is data or an injection, and a bot is told the name it got wrong.

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Name(String),
    Symbol(&'static str),
}

fn tokenize(src: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
            continue;
        }
        if ch.is_ascii_digit() || ch == '.' {
            let start = index;
            while index < chars.len() && (chars[index].is_ascii_digit() || chars[index] == '.') {
                index += 1;
            }
            // An exponent belongs to the number: `1e3` is one token, not `1` and `e3`.
            if index < chars.len() && (chars[index] == 'e' || chars[index] == 'E') {
                index += 1;
                if index < chars.len() && (chars[index] == '+' || chars[index] == '-') {
                    index += 1;
                }
                while index < chars.len() && chars[index].is_ascii_digit() {
                    index += 1;
                }
            }
            let raw: String = chars[start..index].iter().collect();
            let parsed: f64 = raw
                .parse()
                .map_err(|_| format!("is not a formula: `{raw}` is not a number"))?;
            if !parsed.is_finite() {
                return Err(format!("is not a formula: `{raw}` is not a finite number"));
            }
            out.push(Token::Number(parsed));
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = index;
            while index < chars.len()
                && (chars[index].is_ascii_alphanumeric() || chars[index] == '_' || chars[index] == '.')
            {
                index += 1;
            }
            out.push(Token::Name(chars[start..index].iter().collect()));
            continue;
        }
        match ch {
            '+' => out.push(Token::Symbol("+")),
            '-' => out.push(Token::Symbol("-")),
            '*' => out.push(Token::Symbol("*")),
            '/' => out.push(Token::Symbol("/")),
            '^' => out.push(Token::Symbol("^")),
            '(' => out.push(Token::Symbol("(")),
            ')' => out.push(Token::Symbol(")")),
            ',' => out.push(Token::Symbol(",")),
            '<' => out.push(Token::Symbol("<")),
            '>' => out.push(Token::Symbol(">")),
            '=' => {
                if chars.get(index + 1) == Some(&'=') {
                    index += 1;
                    out.push(Token::Symbol("=="));
                } else {
                    return Err(format!(
                        "is not a formula: `=` at {index} compares nothing; write `==`"
                    ));
                }
            }
            other => {
                return Err(format!(
                    "is not a formula: `{other}` at {index} is not part of the grammar"
                ))
            }
        }
        index += 1;
    }
    Ok(out)
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn eat(&mut self, symbol: &str) -> bool {
        if matches!(self.peek(), Some(Token::Symbol(found)) if *found == symbol) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expression(&mut self) -> Result<(), String> {
        self.sum()?;
        for symbol in ["<", ">", "=="] {
            if self.eat(symbol) {
                self.sum()?;
            }
        }
        Ok(())
    }

    fn sum(&mut self) -> Result<(), String> {
        self.product()?;
        while self.eat("+") || self.eat("-") {
            self.product()?;
        }
        Ok(())
    }

    fn product(&mut self) -> Result<(), String> {
        self.unary()?;
        while self.eat("*") || self.eat("/") {
            self.unary()?;
        }
        Ok(())
    }

    fn unary(&mut self) -> Result<(), String> {
        if self.eat("-") {
            return self.unary();
        }
        self.power()
    }

    fn power(&mut self) -> Result<(), String> {
        self.primary()?;
        if self.eat("^") {
            // Right associative, and the exponent may itself be signed: `2^-1`.
            self.unary()?;
        }
        Ok(())
    }

    fn primary(&mut self) -> Result<(), String> {
        match self.peek().cloned() {
            Some(Token::Number(_)) => {
                self.at += 1;
                Ok(())
            }
            Some(Token::Symbol("(")) => {
                self.at += 1;
                self.expression()?;
                if !self.eat(")") {
                    return Err("is not a formula: a `(` is never closed".to_string());
                }
                Ok(())
            }
            Some(Token::Name(name)) => {
                self.at += 1;
                if !self.eat("(") {
                    // A bare name is an input id or a value name; the surface knows those, so the
                    // host accepts the name and lets an unknown one evaluate to nothing.
                    return Ok(());
                }
                let known = FORMULA_FUNCTIONS
                    .iter()
                    .find(|(function, _, _)| *function == name);
                let Some((_, min, max)) = known else {
                    let names: Vec<&str> =
                        FORMULA_FUNCTIONS.iter().map(|(one, _, _)| *one).collect();
                    return Err(format!(
                        "calls `{name}`, which this host does not evaluate ({})",
                        names.join(", ")
                    ));
                };
                let mut count = 0;
                if !self.eat(")") {
                    loop {
                        self.expression()?;
                        count += 1;
                        if self.eat(",") {
                            continue;
                        }
                        if self.eat(")") {
                            break;
                        }
                        return Err(format!("is not a formula: `{name}(` is never closed"));
                    }
                }
                if count < *min || count > *max {
                    let wanted = if min == max {
                        format!("{min}")
                    } else {
                        format!("{min}-{max}")
                    };
                    return Err(format!(
                        "calls `{name}` with {count} arguments; it takes {wanted}"
                    ));
                }
                Ok(())
            }
            Some(Token::Symbol(symbol)) => {
                Err(format!("is not a formula: `{symbol}` is not a value"))
            }
            None => Err("is not a formula: it ends where a value was expected".to_string()),
        }
    }
}

/// A formula the surfaces can evaluate: inside the closed grammar, calling nothing else.
pub fn check_formula(src: &str, path: &str) -> Result<(), Problem> {
    if src.trim().is_empty() {
        return Err(format!("{path} is empty; it needs one formula").into());
    }
    let tokens = tokenize(src).map_err(|message| format!("{path} {message}"))?;
    if tokens.is_empty() {
        return Err(format!("{path} is empty; it needs one formula").into());
    }
    let mut parser = Parser {
        tokens: &tokens,
        at: 0,
    };
    match parser.expression() {
        Ok(()) if parser.at == tokens.len() => Ok(()),
        Ok(()) => Err(format!(
            "{path} is not a formula: there is more after the end of it"
        ).into()),
        Err(message) => Err(format!("{path} {message}").into()),
    }
}

/// The kinds this route validates, and the ones it leaves to the client.
fn validate_kind(card: &Value) -> Result<(), String> {
    match card.get("kind").and_then(Value::as_str) {
        // A block list is drawn from numbers a tool or the owner gave the bot, so every one of them
        // is checked *here*: the document is the contract between the bot and three renderers, and
        // a page that had to guess what `type: "chartt"` meant would draw nothing at all.
        Some("blocks") => validate_blocks(card),
        Some("infographic") => validate_infographic(card),
        _ => Ok(()),
    }
}

/// The skill's own stop rule: `resolved` set, or a terminal state. `awaiting-approval` is the
/// whole point of an approval card, so it is emphatically not final.
pub fn is_final(card: &Value) -> bool {
    let resolved = card.get("resolved").map(|r| !r.is_null()).unwrap_or(false);
    if resolved {
        return true;
    }
    // An infographic is a still picture of an answer: nothing about it is going to change, so a
    // reader should never keep re-reading it. A block list is the same kind of object — numbers a
    // tool already produced, drawn once — so the same rule applies.
    if matches!(
        card.get("kind").and_then(Value::as_str),
        Some("infographic") | Some("blocks")
    ) {
        return true;
    }
    matches!(
        card.pointer("/status/state").and_then(Value::as_str),
        Some("done") | Some("error")
    )
}

/// `2026-11-22T21:04:06.120Z` — no date crate, so the civil conversion is here. `mtime` only has
/// to be a stable string the client can compare and display; milliseconds keep a rewrite inside
/// the same second visible to the 3 s poll.
fn iso8601(t: SystemTime) -> String {
    let since = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs() as i64;
    let millis = since.subsec_millis();
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 to a proleptic Gregorian date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11], March-based
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `GET /v1/cards/{id}?session=<session id>&message=<message id>`
pub async fn get_card(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(card_id): Path<String>,
    Query(q): Query<CardQuery>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_id(&card_id) {
        return Err(CardError::BadId.into_fail("id must be 1-40 characters of [A-Za-z0-9_-]"));
    }

    // The live file wins while it is readable; a refusal is remembered so the answer below can be
    // its own code rather than "missing" once the snapshot lookup misses too. `tried` is for the
    // log line only — the same paths, spelled out, so a missing card says where it looked.
    let mut refusal: Option<CardError> = None;
    let mut tried: Vec<PathBuf> = Vec::new();
    if let Some(session) = find_session(&st, &q.session) {
        let bases = session.card_bases(&st);
        tried = bases
            .iter()
            .map(|base| base.join("cards").join(format!("{card_id}.json")))
            .collect();
        match read_first(&bases, &card_id) {
            Ok((card, mtime)) => {
                // First read persists; a later poll moves the row forward. A file that is missing
                // is not a read and must not erase what a reader already saw.
                st.store.put_card_snapshot(
                    &q.session,
                    &q.message,
                    &card_id,
                    &card.to_string(),
                    &mtime,
                );
                return Ok(Json(json!({
                    "card": card,
                    "mtime": mtime,
                    "final": is_final(&card),
                })));
            }
            Err(CardError::Missing) => {}
            Err(other) => refusal = Some(other),
        }
    }

    // Only a file that is gone falls back to the snapshot: too large, malformed or outside the base
    // are answers about the file as it is now, and hiding them behind an old copy would drawn a
    // card the bot has already replaced with something broken.
    if let Some((text, mtime)) = st.store.card_snapshot(&q.session, &q.message, &card_id) {
        if let Ok(card) = serde_json::from_str::<Value>(&text) {
            return Ok(Json(json!({
                "card": card,
                "mtime": mtime,
                "final": is_final(&card),
            })));
        }
    }

    if let Some(refusal) = refusal {
        let detail = match &refusal {
            CardError::TooLarge => "card file is larger than 32 KB".to_string(),
            CardError::OutsideBase => "card file resolves outside the cards directory".to_string(),
            CardError::BadCard => "card file is not a JSON object".to_string(),
            // The field is the whole message: this is the one refusal a bot reads and fixes.
            CardError::BadField(field) => format!("infographic card: {field}"),
            // A block sentence is already the whole message: the index and the rule it broke.
            CardError::BadBlock(message) => message.clone(),
            _ => "card file is not readable".to_string(),
        };
        return Err(refusal.into_fail(detail));
    }
    // Nothing readable anywhere: one line to the host log, plain `no_such_card` to the client.
    log_missing(&q.session, &card_id, &tried);
    Err(CardError::Missing.into_fail("no card file and no snapshot for this message"))
}

/// The same card, for the page's own renderer.
///
/// The app fetches a card by session (`GET /v1/cards/{id}?session=…`) because a device has the
/// session id in its transcript. The web page has a cookie and a bot name, so it resolves the card
/// from the bot's own home instead — through the *same* guards ([`read_card`], the 32 KB ceiling,
/// the path containment, [`validate_kind`]) and with the same refusals, so a card cannot draw on
/// the page and be refused on the phone.
///
/// The order is the order a bot writes in, the same fallbacks the device route uses once a session
/// has no recorded `cwd`: the harness home (where `~/cards` lands), the workspace (the directory an
/// ACP agent actually runs in, and what the skill now tells a bot to use), then the engine-shaped
/// profile directory the older skill taught.
pub(crate) fn read_for_bot(
    st: &AppState,
    bot: &str,
    id: &str,
) -> Result<(Value, String), CardError> {
    let harness = crate::harness::binding::harness_home(&st.home, bot);
    let bases = [
        harness.clone(),
        harness.join("workspace"),
        st.engine_home.join("profiles").join(bot),
    ];
    read_first(&bases, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Tickets;
    use crate::pairing::Pairing;
    use crate::routes::AppState;
    use crate::store::Store;
    use std::path::Path;

    const LOCAL: &str = "local-cli-token-0123456789abcdef0123456789abcdef";
    const SESSION: &str = "20261122_120000_abcdef";
    const CARD: &str = "c-9b";

    fn scratch(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-cards-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn state(dir: &Path) -> Arc<AppState> {
        let engine_ws = "ws://127.0.0.1:9121/api/ws".to_string();
        let token_file = dir.join("engine.token");
        Arc::new(AppState {
            store: Store::open(&dir.join("bridge.db")).expect("store"),
            pairing: Pairing::new(600.0),
            accounts: crate::accounts::Accounts::new(),
            tickets: Tickets::new(30.0, 300.0),
            limiter: crate::auth::RateLimiter::new(30, 60.0),
            salt: "salt-".repeat(8),
            public_host: "localhost".to_string(),
            engine_ws: engine_ws.clone(),
            engine_token_file: token_file.clone(),
            engine_auth: crate::engine_auth::EngineAuth::Required,
            engine_probe: Default::default(),
            engine_home: dir.join("engine"),
            home: dir.to_path_buf(),
            attachments_dir: dir.join("attachments"),
            local_token: Arc::new(crate::local_token::LocalToken::from_value(
                LOCAL,
                dir.join("local.token"),
            )),
            local_computers: Default::default(),
            browsers: Default::default(),
            display: crate::display::DisplayHub::spawn(engine_ws, Some(token_file)),
            display_backend: crate::display_host::default_backend("ws://127.0.0.1:9121/api/ws"),
            // No desktop sidecar in this test's host: the routes answer 503 naming the
            // variable, which is exactly the standalone container's behaviour.
            desktop: None,
            relay_sockets: Default::default(),
            reactions: crate::reactions::Registry::in_dir(dir),
            routines_host: crate::routines_host::RoutineStore::in_dir(dir),
            audit: Arc::new(crate::audit::AuditLog::in_dir(dir)),
        })
    }

    fn auth() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {LOCAL}").parse().unwrap(),
        );
        headers
    }

    /// A session row, exactly the columns the engine writes that this route reads.
    fn session_row(engine_home: &Path, profile: &str, session: &str, cwd: Option<&Path>) {
        let dir = engine_home.join("profiles").join(profile);
        std::fs::create_dir_all(&dir).unwrap();
        let conn = Connection::open(dir.join("state.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, cwd TEXT, profile_name TEXT)",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (id, cwd, profile_name) VALUES (?1, ?2, ?3)",
            rusqlite::params![
                session,
                cwd.map(|p| p.to_string_lossy().to_string()),
                profile
            ],
        )
        .unwrap();
    }

    fn write_card(dir: &Path, id: &str, body: &str) -> PathBuf {
        let cards = dir.join("cards");
        std::fs::create_dir_all(&cards).unwrap();
        let path = cards.join(format!("{id}.json"));
        std::fs::write(&path, body).unwrap();
        path
    }

    fn valid_card(title: &str) -> String {
        json!({
            "schema": "card.v1",
            "kind": "approval",
            "title": title,
            "status": {"state": "awaiting-approval"},
            "body": [{"type": "text", "text": "Book the cabin?"}],
            "actions": [
                {"label": "Approve", "send": "APPROVE c-9b book the cabin", "style": "primary"},
                {"label": "No", "send": "NO c-9b", "style": "danger"}
            ],
            "resolved": null
        })
        .to_string()
    }

    async fn fetch(
        st: &Arc<AppState>,
        headers: HeaderMap,
        id: &str,
        session: &str,
        message: &str,
    ) -> Result<Json<Value>, Fail> {
        get_card(
            State(Arc::clone(st)),
            headers,
            Path(id.to_string()),
            Query(CardQuery {
                session: session.to_string(),
                message: message.to_string(),
            }),
        )
        .await
    }

    fn err_code(fail: Fail) -> (StatusCode, String) {
        let code = fail
            .1
             .0
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("<none>")
            .to_string();
        (fail.0, code)
    }

    /// The human half of a refusal: the field a fixed bot has to change.
    fn err_detail(fail: Fail) -> String {
        fail.1
             .0
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or("<none>")
            .to_string()
    }

    /// An `infographic` document: the shape a bot writes for "where is the Golden Gate Bridge".
    ///
    /// The picture URL is textual and never fetched: a test that reached the network would be a
    /// test that fails on a train. A real one is a public Wikimedia Commons file, e.g.
    /// `https://upload.wikimedia.org/wikipedia/commons/0/0c/GoldenGateBridge-001.jpg`.
    fn infographic() -> Value {
        json!({
            "schema": "card.v1",
            "kind": "infographic",
            "title": "Golden Gate Bridge",
            "subtitle": "San Francisco, California",
            "image": "https://example.com/golden-gate.jpg",
            "imageCaption": "The bridge from Fort Point",
            "highlight": { "label": "Main span", "value": "1,280 m" },
            "facts": [
                { "label": "Opened", "value": "27 May 1937" },
                { "label": "Total length", "value": "2,737 m" },
                { "label": "Clearance", "value": "67 m" },
                { "label": "Colour", "value": "International Orange" }
            ],
            "link": { "label": "Wikipedia", "url": "https://example.com/golden-gate" },
            "source": "Wikipedia"
        })
    }

    fn serve(dir: &Path, tag: &str) -> (Arc<AppState>, PathBuf) {
        let st = state(dir);
        let cwd = dir.join("bot-cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        session_row(&st.engine_home, tag, SESSION, Some(&cwd));
        (st, cwd)
    }

    #[tokio::test]
    async fn a_card_is_served_with_its_mtime_and_is_not_final() {
        let dir = scratch("serve");
        let st = state(&dir);
        let cwd = dir.join("bot-cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        write_card(&cwd, CARD, &valid_card("Book the cabin"));
        session_row(&st.engine_home, "cody", SESSION, Some(&cwd));

        let ok = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("served");
        assert_eq!(ok.0["card"]["title"], "Book the cabin");
        assert_eq!(ok.0["final"], false);
        let mtime = ok.0["mtime"].as_str().expect("mtime is a string");
        assert!(
            mtime.ends_with('Z') && mtime.len() == 24,
            "iso8601: {mtime}"
        );
        assert_eq!(
            ok.0.as_object().unwrap().len(),
            3,
            "exactly card, mtime, final"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_request_without_a_device_bearer_is_refused() {
        let dir = scratch("auth");
        let st = state(&dir);
        let refused = fetch(&st, HeaderMap::new(), CARD, SESSION, "m-1")
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::UNAUTHORIZED);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `..`, an absolute path, a separator and over-length are all refused before a path is built.
    #[tokio::test]
    async fn ids_that_could_be_paths_are_bad_ids() {
        let dir = scratch("bad-id");
        let st = state(&dir);
        let cwd = dir.join("bot-cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        session_row(&st.engine_home, "cody", SESSION, Some(&cwd));

        for id in [
            "..",
            "../c-9b",
            "../../etc/passwd",
            "/etc/passwd",
            "cards/c-9b",
            "a b",
            "c-9b.json",
            "",
        ] {
            let (status, code) =
                err_code(fetch(&st, auth(), id, SESSION, "m-1").await.unwrap_err());
            assert_eq!(status, StatusCode::BAD_REQUEST, "id {id:?}");
            assert_eq!(code, "bad_id", "id {id:?}");
        }
        // 41 characters is one over; 40 is legal.
        let long = "a".repeat(41);
        let (status, code) = err_code(fetch(&st, auth(), &long, SESSION, "m-1").await.unwrap_err());
        assert_eq!((status, code.as_str()), (StatusCode::BAD_REQUEST, "bad_id"));
        let at_limit = "a".repeat(40);
        let (_, code) = err_code(
            fetch(&st, auth(), &at_limit, SESSION, "m-1")
                .await
                .unwrap_err(),
        );
        assert_eq!(code, "no_such_card", "40 characters is a legal id");
        // Hyphen and underscore are legal; `c_9-b` must reach the filesystem, not the id guard.
        write_card(&cwd, "c_9-b", &valid_card("Underscore"));
        let ok = fetch(&st, auth(), "c_9-b", SESSION, "m-1")
            .await
            .expect("served");
        assert_eq!(ok.0["card"]["title"], "Underscore");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The card file is a symlink to something outside the base: the path names a valid id and the
    /// file exists, so only the canonical comparison can catch it.
    #[tokio::test]
    async fn a_symlinked_card_file_out_of_the_base_is_refused() {
        let dir = scratch("symlink-file");
        let st = state(&dir);
        let cwd = dir.join("bot-cwd");
        let cards = cwd.join("cards");
        std::fs::create_dir_all(&cards).unwrap();
        let secret = dir.join("secret.json");
        std::fs::write(&secret, valid_card("Leaked")).unwrap();
        std::os::unix::fs::symlink(&secret, cards.join(format!("{CARD}.json"))).unwrap();
        session_row(&st.engine_home, "cody", SESSION, Some(&cwd));

        let (status, code) = err_code(fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err());
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::FORBIDDEN, "outside_base")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The `cards` directory itself is a symlink out of the base — same escape, one level up.
    #[tokio::test]
    async fn a_symlinked_cards_directory_is_refused() {
        let dir = scratch("symlink-dir");
        let st = state(&dir);
        let cwd = dir.join("bot-cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let elsewhere = dir.join("elsewhere");
        write_card(&elsewhere, CARD, &valid_card("Elsewhere"));
        std::os::unix::fs::symlink(elsewhere.join("cards"), cwd.join("cards")).unwrap();
        session_row(&st.engine_home, "cody", SESSION, Some(&cwd));

        let (status, code) = err_code(fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err());
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::FORBIDDEN, "outside_base")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_missing_file_is_no_such_card() {
        let dir = scratch("missing");
        let st = state(&dir);
        let cwd = dir.join("bot-cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        session_row(&st.engine_home, "cody", SESSION, Some(&cwd));

        let (status, code) = err_code(fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err());
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::NOT_FOUND, "no_such_card")
        );

        // No session at all is the same answer: there is nothing to serve.
        let (status, code) = err_code(
            fetch(&st, auth(), CARD, "20200101_000000_ffffff", "m-1")
                .await
                .unwrap_err(),
        );
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::NOT_FOUND, "no_such_card")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_file_over_32_kb_is_too_large_and_one_at_the_limit_is_served() {
        let dir = scratch("oversize");
        let st = state(&dir);
        let cwd = dir.join("bot-cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        session_row(&st.engine_home, "cody", SESSION, Some(&cwd));

        // 40 KB of well-formed JSON: the size guard answers, not the parser.
        let mut huge = valid_card("Huge");
        huge.push_str(&" ".repeat(MAX_CARD_BYTES as usize));
        write_card(&cwd, CARD, &huge);
        let (status, code) = err_code(fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err());
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::PAYLOAD_TOO_LARGE, "too_large")
        );

        // Exactly 32 KB is inside the contract.
        let mut exact = valid_card("Exact");
        let pad = MAX_CARD_BYTES as usize - exact.len();
        exact.push_str(&" ".repeat(pad));
        assert_eq!(exact.len() as u64, MAX_CARD_BYTES);
        write_card(&cwd, CARD, &exact);
        let ok = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("32 KB is allowed");
        assert_eq!(ok.0["card"]["title"], "Exact");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The live shape this route was fixed for: a harness bot on a direct host writes
    /// `cards/<id>.json` in the directory its turn runs in (`bots/<bot>/harness/workspace`), and the
    /// app asks with the session id its transcript carries — `harness-<bot>`, an id *this* host
    /// minted into its own store, with no engine `sessions` row behind it.
    #[tokio::test]
    async fn a_card_in_a_harness_workspace_is_served_by_the_conversation_id() {
        let dir = scratch("harness-workspace");
        let st = state(&dir);
        let bot = "aria";
        let conversation = st.store.conversation_ensure(bot);
        assert_eq!(
            conversation.id,
            crate::harness_turn::transcript_session(bot),
            "the first conversation is the id the apps send"
        );
        let harness = crate::harness::binding::harness_home(&st.home, bot);
        write_card(
            &harness.join("workspace"),
            CARD,
            &valid_card("From the workspace"),
        );

        let ok = fetch(&st, auth(), CARD, &conversation.id, "m-1")
            .await
            .expect("a card in the workspace is served");
        assert_eq!(ok.0["card"]["title"], "From the workspace");

        // And it is snapshotted under that same id, so the thread still draws after a clean-up.
        std::fs::remove_dir_all(harness.join("workspace")).unwrap();
        let again = fetch(&st, auth(), CARD, &conversation.id, "m-1")
            .await
            .expect("served from the snapshot");
        assert_eq!(again.0["card"]["title"], "From the workspace");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The other directory a bot honours: its `HOME` is `bots/<bot>/harness`, so `~/cards` and a
    /// skill that says "in your own home" both land here.
    #[tokio::test]
    async fn a_card_in_the_bot_home_is_served() {
        let dir = scratch("harness-home");
        let st = state(&dir);
        let conversation = st.store.conversation_ensure("aria");
        let harness = crate::harness::binding::harness_home(&st.home, "aria");
        write_card(&harness, CARD, &valid_card("From the home"));

        let ok = fetch(&st, auth(), CARD, &conversation.id, "m-1")
            .await
            .expect("a card in the bot's home is served");
        assert_eq!(ok.0["card"]["title"], "From the home");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every candidate is held to the same rule: a symlink out of the directory is refused, not
    /// followed — including one in a fallback the bot is now encouraged to use.
    #[tokio::test]
    async fn a_symlink_out_of_a_bot_directory_is_refused() {
        let dir = scratch("harness-symlink");
        let st = state(&dir);
        let conversation = st.store.conversation_ensure("aria");
        let harness = crate::harness::binding::harness_home(&st.home, "aria");
        let elsewhere = harness.join("workspace");
        std::fs::create_dir_all(elsewhere.join("cards")).unwrap();
        let secret = dir.join("secret.json");
        std::fs::write(&secret, valid_card("Leaked")).unwrap();
        std::os::unix::fs::symlink(&secret, elsewhere.join("cards").join(format!("{CARD}.json")))
            .unwrap();

        let (status, code) = err_code(
            fetch(&st, auth(), CARD, &conversation.id, "m-1")
                .await
                .unwrap_err(),
        );
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::FORBIDDEN, "outside_base")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A bot conversation with no card anywhere: every candidate is tried, then the answer is the
    /// same `no_such_card` the client has always drawn (the paths go to the host log, not the body).
    #[tokio::test]
    async fn a_card_in_none_of_the_bot_directories_is_no_such_card() {
        let dir = scratch("harness-missing");
        let st = state(&dir);
        let conversation = st.store.conversation_ensure("aria");

        let (status, code) = err_code(
            fetch(&st, auth(), CARD, &conversation.id, "m-1")
                .await
                .unwrap_err(),
        );
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::NOT_FOUND, "no_such_card")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_broken_file_is_bad_card_not_a_card() {
        let dir = scratch("bad-card");
        let st = state(&dir);
        let cwd = dir.join("bot-cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        session_row(&st.engine_home, "cody", SESSION, Some(&cwd));

        write_card(&cwd, CARD, "{not json");
        let (status, code) = err_code(fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err());
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::UNPROCESSABLE_ENTITY, "bad_card")
        );

        // A bare array is JSON but not a card: the client decodes an object.
        write_card(&cwd, CARD, "[]");
        let (status, code) = err_code(fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err());
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::UNPROCESSABLE_ENTITY, "bad_card")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The whole reason the snapshot exists: the thread is reopened after the bot's working
    /// directory was cleaned, and the card must still draw.
    #[tokio::test]
    async fn a_snapshot_is_served_after_the_file_is_deleted() {
        let dir = scratch("snapshot");
        let st = state(&dir);
        let cwd = dir.join("bot-cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let path = write_card(&cwd, CARD, &valid_card("Book the cabin"));
        session_row(&st.engine_home, "cody", SESSION, Some(&cwd));

        let first = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("first read");
        let mtime = first.0["mtime"].as_str().unwrap().to_string();
        std::fs::remove_file(&path).unwrap();

        let again = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("from snapshot");
        assert_eq!(again.0["card"]["title"], "Book the cabin");
        assert_eq!(again.0["mtime"], mtime, "the snapshot keeps its own mtime");
        assert_eq!(again.0["final"], false);

        // Two messages naming the same card never share a row: this one was never read, so it has
        // nothing to draw and says so.
        let (status, code) = err_code(fetch(&st, auth(), CARD, SESSION, "m-2").await.unwrap_err());
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::NOT_FOUND, "no_such_card")
        );

        // A deleted file does not erase history either: the session row can go too.
        std::fs::remove_dir_all(st.engine_home.join("profiles")).unwrap();
        let orphan = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("snapshot without a session");
        assert_eq!(orphan.0["card"]["title"], "Book the cabin");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Live polling moves the snapshot forward, so the last state a reader saw is the state a
    /// later reader sees.
    #[tokio::test]
    async fn a_poll_moves_the_snapshot_forward() {
        let dir = scratch("snapshot-forward");
        let st = state(&dir);
        let cwd = dir.join("bot-cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let path = write_card(&cwd, CARD, &valid_card("Book the cabin"));
        session_row(&st.engine_home, "cody", SESSION, Some(&cwd));

        let _ = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("pending");

        let mut resolved: Value = serde_json::from_str(&valid_card("Book the cabin")).unwrap();
        resolved["resolved"] = json!({"action": "Approve", "at": 1795222533.1});
        std::fs::write(&path, resolved.to_string()).unwrap();

        let polled = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("poll");
        assert_eq!(polled.0["final"], true, "resolved is final");
        assert_eq!(polled.0["card"]["resolved"]["action"], "Approve");

        std::fs::remove_file(&path).unwrap();
        let after = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("snapshot");
        assert_eq!(after.0["final"], true);
        assert_eq!(after.0["card"]["resolved"]["action"], "Approve");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A session with no cwd writes cards beside the profile, which is the settled fallback.
    #[tokio::test]
    async fn a_session_without_a_cwd_uses_the_profile_directory() {
        let dir = scratch("no-cwd");
        let st = state(&dir);
        session_row(&st.engine_home, "cody", SESSION, None);
        let profile_dir = st.engine_home.join("profiles").join("cody");
        write_card(&profile_dir, CARD, &valid_card("Profile card"));

        let ok = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("profile fallback");
        assert_eq!(ok.0["card"]["title"], "Profile card");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The card a short query deserves: one real picture, the number that matters, four facts.
    ///
    /// It has no `status` at all — an infographic is finished the moment it is written — and the
    /// route says so with `final: true`, so nothing ever re-reads it.
    #[tokio::test]
    async fn an_infographic_is_served_and_is_already_final() {
        let dir = scratch("info");
        let (st, cwd) = serve(&dir, "cody");
        write_card(&cwd, CARD, &infographic().to_string());

        let ok = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("served");
        assert_eq!(ok.0["card"]["kind"], "infographic");
        assert_eq!(ok.0["card"]["title"], "Golden Gate Bridge");
        assert_eq!(ok.0["card"]["facts"].as_array().unwrap().len(), 4);
        assert_eq!(ok.0["final"], true, "an infographic is never polled");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The picture is optional: a card about a shop's opening hours still lays out without one.
    #[tokio::test]
    async fn an_infographic_with_no_image_still_serves() {
        let dir = scratch("info-no-image");
        let (st, cwd) = serve(&dir, "cody");
        let mut card = infographic();
        card.as_object_mut().unwrap().remove("image");
        card.as_object_mut().unwrap().remove("imageCaption");
        write_card(&cwd, CARD, &card.to_string());

        let ok = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("served");
        assert!(ok.0["card"].get("image").is_none());
        assert_eq!(ok.0["card"]["title"], "Golden Gate Bridge");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every refusal names the field, because the bot that wrote the file is the one who fixes it.
    #[tokio::test]
    async fn a_field_outside_its_bound_is_refused_by_name() {
        let dir = scratch("info-fields");
        let (st, cwd) = serve(&dir, "cody");

        let cases: Vec<(&str, Value, &str)> = vec![
            (
                "title",
                {
                    let mut card = infographic();
                    card["title"] = json!("t".repeat(MAX_INFO_TITLE + 1));
                    card
                },
                "title must be 1-120 characters",
            ),
            (
                "title-missing",
                {
                    let mut card = infographic();
                    card.as_object_mut().unwrap().remove("title");
                    card
                },
                "title must be 1-120 characters",
            ),
            (
                "facts-too-few",
                {
                    let mut card = infographic();
                    card["facts"] = json!([
                        { "label": "Opened", "value": "1937" },
                        { "label": "Length", "value": "2,737 m" }
                    ]);
                    card
                },
                "facts must hold 3-8 entries, not 2",
            ),
            (
                "facts-too-many",
                {
                    let mut card = infographic();
                    card["facts"] = json!(vec![
                        json!({ "label": "L", "value": "v" });
                        MAX_INFO_FACTS + 1
                    ]);
                    card
                },
                "facts must hold 3-8 entries, not 9",
            ),
            (
                "fact-value",
                {
                    let mut card = infographic();
                    card["facts"][1]["value"] = json!("v".repeat(MAX_INFO_FACT_VALUE + 1));
                    card
                },
                "facts[1].value must be 1-80 characters",
            ),
            (
                "highlight-seller",
                {
                    let mut card = infographic();
                    card["highlight"]["seller"] = json!("s".repeat(MAX_INFO_ASIDE + 1));
                    card
                },
                "highlight.seller must be at most 60 characters",
            ),
            (
                "source",
                {
                    let mut card = infographic();
                    card["source"] = json!("s".repeat(MAX_INFO_SOURCE + 1));
                    card
                },
                "source must be at most 80 characters",
            ),
            (
                "link",
                {
                    let mut card = infographic();
                    card["link"]["url"] = json!("example.com/nowhere");
                    card
                },
                "link.url must be an http(s) URL",
            ),
        ];

        for (name, card, expected) in cases {
            write_card(&cwd, CARD, &card.to_string());
            let (status, body) = fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err();
            let code = body
                .0
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("<none>")
                .to_string();
            let detail = body
                .0
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("<none>")
                .to_string();
            assert_eq!(
                (status, code.as_str()),
                (StatusCode::UNPROCESSABLE_ENTITY, "bad_card"),
                "{name}"
            );
            assert!(detail.contains(expected), "{name}: {detail}");
            assert!(detail.contains("infographic card"), "{name}: {detail}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An image is a URL, and only a scheme a client can actually load.
    #[tokio::test]
    async fn an_image_that_is_not_http_is_refused() {
        let dir = scratch("info-image");
        let (st, cwd) = serve(&dir, "cody");

        for url in [
            "file:///etc/passwd",
            "data:image/png;base64,AAAA",
            "javascript:alert(1)",
            "//example.com/a.jpg",
            "example.com/a.jpg",
            "http://",
            "https://exa mple.com/a.jpg",
        ] {
            let mut card = infographic();
            card["image"] = json!(url);
            write_card(&cwd, CARD, &card.to_string());
            let refused = fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err();
            assert_eq!(refused.0, StatusCode::UNPROCESSABLE_ENTITY, "{url}");
            assert!(
                err_detail(refused).contains("image must be an http(s) URL"),
                "{url}"
            );
        }

        // …and a URL that is only too long is told so, rather than called a bad scheme.
        let mut card = infographic();
        card["image"] = json!(format!("https://example.com/{}", "a".repeat(MAX_CARD_URL)));
        write_card(&cwd, CARD, &card.to_string());
        let detail = err_detail(fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err());
        assert!(
            detail.contains("image must be at most 2048 characters"),
            "{detail}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A caption with no picture is a claim about something the card does not show.
    #[tokio::test]
    async fn a_caption_without_an_image_is_refused() {
        let dir = scratch("info-caption");
        let (st, cwd) = serve(&dir, "cody");
        let mut card = infographic();
        card.as_object_mut().unwrap().remove("image");
        write_card(&cwd, CARD, &card.to_string());

        let detail = err_detail(fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err());
        assert!(detail.contains("imageCaption needs an image"), "{detail}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A product: the price is the highlight, and the seller and availability ride with it.
    #[tokio::test]
    async fn a_product_infographic_carries_price_seller_and_availability() {
        let dir = scratch("info-product");
        let (st, cwd) = serve(&dir, "cody");
        let card = json!({
            "schema": "card.v1",
            "kind": "infographic",
            "title": "Anker 737 Power Bank",
            "subtitle": "24,000 mAh, 140 W",
            "image": "https://example.com/anker-737.jpg",
            "imageCaption": "Front and side",
            "highlight": {
                "label": "Price",
                "value": "€ 129.99",
                "seller": "Sold by Anker Direct DE",
                "availability": "In stock"
            },
            "facts": [
                { "label": "Capacity", "value": "24,000 mAh" },
                { "label": "Output", "value": "140 W" },
                { "label": "Ports", "value": "2 × USB-C, 1 × USB-A" }
            ],
            "link": { "label": "Open on amazon.de", "url": "https://example.com/dp/B0B4Q1KZ2F" },
            "source": "amazon.de · checked just now"
        });
        write_card(&cwd, CARD, &card.to_string());

        let ok = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("served");
        assert_eq!(ok.0["card"]["highlight"]["value"], "€ 129.99");
        assert_eq!(
            ok.0["card"]["highlight"]["seller"],
            "Sold by Anker Direct DE"
        );
        assert_eq!(ok.0["card"]["highlight"]["availability"], "In stock");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The other kinds are untouched: their schema is the client's, and this route still serves an
    /// approval card that has no facts at all.
    #[tokio::test]
    async fn another_kind_is_not_held_to_the_infographic_schema() {
        let dir = scratch("info-other-kind");
        let (st, cwd) = serve(&dir, "cody");
        write_card(&cwd, CARD, &valid_card("Book the cabin"));

        let ok = fetch(&st, auth(), CARD, SESSION, "m-1")
            .await
            .expect("served");
        assert_eq!(ok.0["card"]["kind"], "approval");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A refused card is not a read: nothing is snapshotted, so a deleted file has nothing to draw
    /// and a fixed file is what the next reader gets.
    #[tokio::test]
    async fn a_refused_infographic_is_never_snapshotted() {
        let dir = scratch("info-snapshot");
        let (st, cwd) = serve(&dir, "cody");
        let mut broken = infographic();
        broken["title"] = json!("t".repeat(MAX_INFO_TITLE + 1));
        let path = write_card(&cwd, CARD, &broken.to_string());

        let _ = fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err();
        std::fs::remove_file(&path).unwrap();
        let (status, code) = err_code(fetch(&st, auth(), CARD, SESSION, "m-1").await.unwrap_err());
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::NOT_FOUND, "no_such_card"),
            "a refused card left no snapshot behind"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn http_urls_are_the_only_scheme_an_image_may_name() {
        assert!(is_http_url("https://upload.wikimedia.org/a.jpg"));
        assert!(is_http_url("http://example.com/a.jpg?w=800"));
        assert!(is_http_url("HTTPS://EXAMPLE.COM/a.jpg"));
        assert!(is_http_url("https://localhost:8080/a.jpg"));
        assert!(!is_http_url("file:///etc/passwd"));
        assert!(!is_http_url("data:image/png;base64,AAAA"));
        assert!(!is_http_url("javascript:alert(1)"));
        assert!(!is_http_url("//example.com/a.jpg"));
        assert!(!is_http_url("example.com/a.jpg"));
        assert!(!is_http_url("https://"));
        assert!(!is_http_url("https:///a.jpg"));
        assert!(!is_http_url("https://user:pass@example.com/a.jpg"));
        assert!(!is_http_url("https://example.com/a b.jpg"));
        assert!(!is_http_url(&format!(
            "https://example.com/{}",
            "a".repeat(MAX_CARD_URL)
        )));
    }

    /// Only `done`/`error`/`resolved` stop the poll: an approval is exactly what must keep polling.
    #[test]
    fn final_follows_the_skills_stop_rule() {
        let card = |state: &str, resolved: Value| json!({"status": {"state": state}, "resolved": resolved});
        assert!(!is_final(&card("awaiting-approval", Value::Null)));
        assert!(!is_final(&card("pending", Value::Null)));
        assert!(!is_final(&card("running", Value::Null)));
        assert!(is_final(&card("done", Value::Null)));
        assert!(is_final(&card("error", Value::Null)));
        assert!(is_final(&card(
            "awaiting-approval",
            json!({"action": "Approve"})
        )));
        // A card without a status object is the client's problem, not a final one.
        assert!(!is_final(&json!({"title": "x"})));
        // An infographic is a still picture of an answer: final without a status at all.
        assert!(is_final(
            &json!({"kind": "infographic", "title": "Golden Gate Bridge"})
        ));
    }

    #[test]
    fn iso8601_renders_a_known_instant() {
        assert_eq!(
            iso8601(UNIX_EPOCH + Duration::from_millis(1_795_222_346_120)),
            "2026-11-21T00:52:26.120Z"
        );
        assert_eq!(iso8601(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
        // A leap day, so the civil conversion is not just "day 1 of every month".
        assert_eq!(
            iso8601(UNIX_EPOCH + Duration::from_secs(1_709_164_800)),
            "2024-02-29T00:00:00.000Z"
        );
    }

    /// The real router, because a percent-encoded `..` is decoded by axum before the handler sees
    /// it. This is the attack the id guard exists for, so it is exercised through HTTP.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_percent_encoded_traversal_is_refused_by_the_mounted_route() {
        let dir = scratch("http");
        let st = state(&dir);
        let cwd = dir.join("bot-cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::write(dir.join("secret.json"), valid_card("Leaked")).unwrap();
        session_row(&st.engine_home, "cody", SESSION, Some(&cwd));

        let app = axum::Router::new()
            .route("/v1/cards/{card_id}", axum::routing::get(get_card))
            .with_state(Arc::clone(&st));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let client = reqwest::Client::new();
        let response = client
            .get(format!(
                "http://{addr}/v1/cards/..%2F..%2Fsecret.json?session={SESSION}&message=m-1"
            ))
            .header("authorization", format!("Bearer {LOCAL}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"], "bad_id");

        // The same route answers for a real card, so the refusal above is the guard, not a 404 for
        // a route that was never mounted.
        write_card(&cwd, CARD, &valid_card("Book the cabin"));
        let response = client
            .get(format!(
                "http://{addr}/v1/cards/{CARD}?session={SESSION}&message=m-1"
            ))
            .header("authorization", format!("Bearer {LOCAL}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["card"]["title"], "Book the cabin");

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod block_tests {
    //! The `blocks` kind's table and its refusals, held to `docs/BLOCKS.md` and to the golden files
    //! in `fixtures/blocks/` — the same files the Swift renderer and the web page are checked
    //! against, so all three surfaces read one document.

    use super::*;
    use std::path::{Path as FsPath, PathBuf};

    fn fixtures() -> PathBuf {
        FsPath::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/blocks")
    }

    fn card(text: &str) -> Value {
        serde_json::from_str(text).expect("a JSON document")
    }

    fn refusal(card: &Value) -> String {
        validate_blocks(card).expect_err("a refused card")
    }

    /// The table is the list, and the list is what an unknown type is told.
    #[test]
    fn the_type_table_is_the_one_the_document_names() {
        assert_eq!(BLOCK_TYPES.len(), 37, "docs/BLOCKS.md defines 37 types");
        let mut seen = BLOCK_TYPES.to_vec();
        seen.sort_unstable();
        let mut deduped = seen.clone();
        deduped.dedup();
        assert_eq!(seen, deduped, "a type is listed twice");
        for expected in [
            "section", "tabs", "include", "chart", "kpis", "table", "calculator", "simulate",
            "callout", "actions", "tiles", "images", "source", "heading", "divider", "bar",
        ] {
            assert!(BLOCK_TYPES.contains(&expected), "{expected} is missing from the table");
        }
    }

    /// One valid document per type, and the file name is the type: the fixture set is how a
    /// surface knows it draws everything the document defines.
    #[test]
    fn every_type_has_a_valid_fixture() {
        for kind in BLOCK_TYPES {
            let path = fixtures().join(format!("{kind}.json"));
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            let document = card(&text);
            assert_eq!(document["kind"], "blocks", "{kind}.json is not a blocks card");
            let listed = document["blocks"].as_array().expect("blocks");
            assert_eq!(listed.len(), 1, "{kind}.json carries one block");
            assert_eq!(listed[0]["type"], *kind, "{kind}.json names another type");
            if let Err(message) = validate_blocks(&document) {
                panic!("{kind}.json should be valid: {message}");
            }
        }
    }

    /// The invalid set, with the sentence each one must produce, exactly.
    #[test]
    fn every_invalid_fixture_produces_exactly_its_sentence() {
        let manifest = std::fs::read_to_string(fixtures().join("invalid/refusals.json"))
            .expect("invalid/refusals.json");
        let wanted: serde_json::Map<String, Value> =
            serde_json::from_str(&manifest).expect("the manifest is an object");
        assert!(wanted.len() >= 10, "the invalid set is a handful of rules, not one");
        for (file, sentence) in &wanted {
            let path = fixtures().join("invalid").join(file);
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            let document: Value = serde_json::from_str(&text).expect("JSON");
            let found = refusal(&document);
            assert_eq!(
                found,
                sentence.as_str().unwrap_or_default(),
                "{file} said something else"
            );
        }
    }

    /// A type in the table with no case in the checker would draw nothing; the match's own
    /// fallthrough names that, and no type may reach it.
    #[test]
    fn every_type_in_the_table_has_a_case_in_the_checker() {
        for kind in BLOCK_TYPES {
            let document = card(&format!("{{\"kind\":\"blocks\",\"blocks\":[{{\"type\":\"{kind}\"}}]}}"));
            if let Err(message) = validate_blocks(&document) {
                assert!(
                    !message.contains("lists but does not check"),
                    "{kind} has no case: {message}"
                );
            }
        }
    }

    #[test]
    fn an_unknown_type_names_the_index_and_the_list() {
        let document = card(
            r#"{"kind":"blocks","blocks":[{"type":"heading","text":"one"},{"type":"nope"}]}"#,
        );
        let message = refusal(&document);
        assert!(
            message.starts_with("block 1 has type `nope`, which this host does not draw ("),
            "the refusal names the kind the bot wrote: {message}"
        );
        for kind in BLOCK_TYPES {
            assert!(message.contains(kind), "the refusal must name {kind}");
        }
    }

    #[test]
    fn a_refusal_is_one_sentence_with_no_json_in_it() {
        let document = card(
            r#"{"kind":"blocks","blocks":[{"type":"kpis","items":[{"label":"only","value":1}]}]}"#,
        );
        let message = refusal(&document);
        assert!(!message.contains('\n'), "one sentence, not a paragraph: {message}");
        assert!(!message.contains("{\""), "no JSON dump: {message}");
        assert!(message.ends_with(|c: char| c.is_alphanumeric() || c == ')'), "{message}");
    }

    #[test]
    fn counts_are_refused_by_name() {
        let one_kpi = card(
            r#"{"kind":"blocks","blocks":[{"type":"kpis","items":[{"label":"only","value":1}]}]}"#,
        );
        assert_eq!(
            refusal(&one_kpi),
            "block 0 items holds 1 entries; it must hold 2-4"
        );

        let fields: Vec<String> = (0..13)
            .map(|index| format!(r#"{{"id":"f{index}","kind":"text","label":"L{index}"}}"#))
            .collect();
        let too_many = card(&format!(
            r#"{{"kind":"blocks","blocks":[{{"type":"form","fields":[{}]}}]}}"#,
            fields.join(",")
        ));
        assert_eq!(
            refusal(&too_many),
            "block 0 fields holds 13 entries; it must hold 1-12"
        );

        let no_blocks = card(r#"{"kind":"blocks","blocks":[]}"#);
        assert_eq!(refusal(&no_blocks), "blocks holds 0 entries; a card holds 1-60 blocks");
    }

    #[test]
    fn a_number_is_a_number_and_a_string_is_not() {
        let as_string = card(r#"{"kind":"blocks","blocks":[{"type":"bar","label":"Spent","value":"42"}]}"#);
        assert_eq!(refusal(&as_string), "block 0 value is a string where a number belongs");

        let as_bool = card(r#"{"kind":"blocks","blocks":[{"type":"bar","label":"Spent","value":true}]}"#);
        assert_eq!(refusal(&as_bool), "block 0 value must be a number, not true or false");

        let in_series = card(
            r#"{"kind":"blocks","blocks":[{"type":"chart","kind":"line","series":[{"name":"a","data":[1,null,"2"]}]}]}"#,
        );
        assert_eq!(
            refusal(&in_series),
            "block 0 series[0].data[2] is a string where a number belongs"
        );
    }

    #[test]
    fn markup_is_refused_wherever_text_is_drawn() {
        for body in [
            r#"{"type":"heading","text":"<b>bold</b>"}"#,
            r#"{"type":"text","text":"<img src=x onerror=alert(1)>"}"#,
            r#"{"type":"section","title":"</div>","children":[]}"#,
            r#"{"type":"badge","text":"javascript:alert(1)"}"#,
            r#"{"type":"callout","text":"<script>go()</script>"}"#,
            r#"{"type":"list","items":[{"title":"<i>x</i>"}]}"#,
        ] {
            let document = card(&format!(r#"{{"kind":"blocks","blocks":[{body}]}}"#));
            let message = refusal(&document);
            assert!(
                message.contains("carries HTML") || message.contains("carries markup"),
                "{body} was accepted: {message}"
            );
        }
        // Arithmetic is not markup: a `<` that opens no tag stays legal text.
        let arithmetic = card(r#"{"kind":"blocks","blocks":[{"type":"text","text":"5 < 6 and 7 > 4"}]}"#);
        assert!(validate_blocks(&arithmetic).is_ok());
    }

    #[test]
    fn only_https_may_be_named() {
        let insecure = card(
            r#"{"kind":"blocks","blocks":[{"type":"image","url":"http://example.com/a.png"}]}"#,
        );
        assert_eq!(refusal(&insecure), "block 0 url must be an https URL");

        let script = card(r#"{"kind":"blocks","blocks":[{"type":"link","text":"go","url":"javascript:alert(1)"}]}"#);
        assert_eq!(refusal(&script), "block 0 url must be an https URL");
    }

    #[test]
    fn a_container_nests_and_a_page_is_refused() {
        fn nest(depth: usize) -> Value {
            let mut inner = json!({"type":"divider"});
            for _ in 0..depth {
                inner = json!({"type":"section","title":"t","children":[inner]});
            }
            json!({"kind":"blocks","blocks":[inner]})
        }
        assert!(validate_blocks(&nest(6)).is_ok(), "six containers is a card");
        let message = refusal(&nest(8));
        assert!(
            message.contains("nests deeper than 6 containers"),
            "a page is refused: {message}"
        );
        assert!(message.starts_with("block 0 children[0]"), "{message}");
    }

    #[test]
    fn a_blocks_card_is_final_on_arrival() {
        let document = card(r#"{"kind":"blocks","blocks":[{"type":"divider"}]}"#);
        assert!(is_final(&document), "a block list is a still picture of an answer");
    }

    #[test]
    fn formulas_inside_the_grammar_are_accepted() {
        for formula in [
            "p",
            "emi(p, r, n)",
            "sip(monthly, rate, years)",
            "pct(part, whole)",
            "prepay_years(p, r, n, 5000)",
            "prepay_interest(p, r, n, 5000)",
            "balance(p, r, n, y)",
            "principal_paid(p, r, n, y)",
            "interest_paid(p, r, n, y)",
            "sip_value(m, r, y)",
            "round(x, 2)",
            "abs(-3)",
            "if(c, a, b)",
            "min(1, 2, 3)",
            "max(a, b)",
            "P*(1+r/100)^y",
            "P*(1+r/100*y)",
            "2^-1",
            "(a + b) * 3 / 4 - 1",
            "a < b",
            "a == b",
            "interest_paid(p, r, n, n) - 0",
        ] {
            if let Err(problem) = check_formula(formula, "block 0 outputs[0].formula") {
                let message = problem.message;
                panic!("{formula} should parse: {message}");
            }
        }
    }

    #[test]
    fn a_formula_outside_the_grammar_is_refused_by_name() {
        let unknown = check_formula("foo(p, 2)", "block 0 outputs[0].formula").unwrap_err().message;
        assert!(
            unknown.starts_with("block 0 outputs[0].formula calls `foo`, which this host does not evaluate ("),
            "{unknown}"
        );
        assert!(unknown.contains("emi, sip, pct"), "the refusal lists what exists: {unknown}");

        let arity = check_formula("round(x)", "block 0 outputs[0].formula").unwrap_err().message;
        assert!(arity.contains("calls `round` with 1 arguments; it takes 2"), "{arity}");

        for bad in ["(p + 1", "p +", "1 = 1", "p & 1", "emi(p, r, n) extra"] {
            let message = check_formula(bad, "block 0 outputs[0].formula").unwrap_err().message;
            assert!(
                message.starts_with("block 0 outputs[0].formula calls")
                    || message.starts_with("block 0 outputs[0].formula is not a formula"),
                "{bad}: {message}"
            );
        }
    }
}
