//! The turn pipeline: a user message on the HTTP surface, an ACP turn on the harness, and the
//! same conversation the apps already render — history, streaming, unread counts — served from
//! this daemon's own store, not the engine's SQLite.
//!
//! Three facts shape this file:
//!
//! * **The binding is the bot.** A bot exists for this surface when it carries
//!   `$DUNE_HOME/bots/BOTID/harness/binding.json` (`binding::has_binding_file`); without one the
//!   routes answer `404 no such bot`, because there is no engine beside this daemon to hand the
//!   turn to.
//! * **The store is the transcript.** The harness child holds no database, so every row — the
//!   user's words, the assistant's own words — is written to `bridge.db`
//!   (`store::harness_messages`). History, paging, previews and unread counts read that table, so
//!   a bot's conversation survives a driver change and is never anything but this store's.
//! * **The event names are the contract.** A client reads `message.start`, `turn.stage`,
//!   `message.delta`, `message.thought`, `tool.update`, `server_request`, `request.cancel`,
//!   `approval`, `message.done`, `cancel`, `error` and `turn.idle` on the SSE stream
//!   (`GET /v1/bots/{bot}/events`) — one name per thing the app already reacts to, nothing invented
//!   per turn. `message.delta` is the answer and only the answer; `message.thought` is the model's
//!   reasoning, on a stream of its own, and it is never written to the transcript.
//!
//!   `turn.stage` is the turn's own progress, and it exists because of what the stream used to look
//!   like: `message.start` at 30 ms, then nothing at all until the first delta 4.8–41 s later. The
//!   three stages are facts this host knows — `queued` (claimed; `child: warm|cold` says whether a
//!   parked child answered or one is being opened), `sent` (the `session/prompt` frame went to the
//!   agent, so from here the wait is the model's) and `thinking` (the agent has begun producing
//!   something). A composer can say "waiting for the model" instead of sitting silent.
//!
//! ## Asking the owner
//!
//! Every harness turn carries an `OwnerHub` (`harness::owner`). Its sink publishes the engine's own
//! JSON-RPC server-request frame — `{"jsonrpc":"2.0","id":"srq-…","method":"approval","params":{…}}`
//! — as the `server_request` event, and the app answers it on
//! `POST /v1/bots/{bot}/messages/{turn_id}/answer` with `{"id":"srq-…","result":{…}}`, exactly the
//! answer it sends the engine over the socket. Both `ask_owner` and ACP `session/request_permission`
//! arrive this way. Nobody answering within the ask timeout / approval budget withdraws the card
//! (`request.cancel`) and the turn continues — the harness reads a refusal, not a hang.
//!
//! ## Turn lifecycle
//!
//! ```text
//! POST /v1/bots/{bot}/messages {"text": …}
//!   │ validate (422) · disabled bot (409) · running turn (202 steered/queued)
//!   ├─ engine bot   → prompt.submit proxied to the engine, reply returned (status/…)
//!   └─ harness bot  → 200 {bot, turn_id, session_id, status:"accepted"}
//!       (spawned task)
//!       binding::load → model merged into the driver's config
//!       the bot's current conversation → its id, resume id and base context (see "Conversations")
//!       user row persisted · assistant row opened (id known while deltas stream)
//!       harness::run_turn_with — persona and instruction documents prepended, context injected
//!         update → message.delta (answer only) / message.thought (reasoning) / tool.update / approval
//!       assistant row closed · message.done | error
//!       bot removed from the running table → the next send respawns
//! ```
//!
//! ## Conversations (one endless conversation per bot)
//!
//! A turn speaks in the bot's **current** conversation (`store::Conversation`, schema 3), which is
//! where its rows, its resume id and its compacted base context live. Its id is what the apps see as
//! `session_id` — `harness-<bot>` for the bot's first conversation, `conversation-<token>` after a
//! reset — and it never changes inside one conversation.
//!
//! When the driver advertises `loadSession`, the conversation's stored ACP session id is offered to
//! `session/load`; the agent's reply decides, and a load that is refused falls back to a fresh
//! session rather than losing the turn. When it does not — opencode today — every turn is a new child
//! and a new session, so the newest [`harness::CONTEXT_MESSAGES`] unfolded rows are injected ahead of
//! the user's text, after the compacted summary and the owner's instruction documents. The choice is
//! visible in the stream: the `session` event carries `resumed: true|false` and, when context was
//! injected, `contextChars`.
//!
//! Persona and context travel in the prompt and are never written as transcript rows: a
//! `harness_messages` row holds either the user's actual words or the assistant's actual words, so
//! the conversation the apps draw never shows a fake user message carrying instructions.
//!
//! ## Rooms
//!
//! A group chat's turn does **not** speak in that current conversation. `fire_room_turn` takes a
//! conversation of the room's own, minted per `(room, member)` by
//! `store::Store::room_conversation_ensure` and written `archived = 1`, so it can never take the
//! current slot and its rows never page into the chat. Before this, a room turn called
//! `conversation_ensure` like any other, and a line a bot wrote in a group chat turned up in its
//! direct chat — the transcript and the room's own log disagreeing about what was said where.
//!
//! ## Controls
//!
//! * one turn per bot: the running table owns the bot's single turn, and a second send **joins** it
//!   rather than failing — into the live session where the driver steers, onto the host's queue
//!   otherwise (`202`). No busy refusal: the only one left is the queue's bound (`429 queue_full`);
//! * `POST /v1/bots/{bot}/messages/{turn_id}/cancel` → `session/cancel`, then the kill ladder
//!   (SIGTERM, 5 s, SIGKILL) if the agent does not settle in [`harness::CANCEL_GRACE`];
//! * `POST /v1/bots/{bot}/messages/{turn_id}/steer` → the owner's words while a turn is running,
//!   the explicit form of the same hand-off. A driver whose table entry claims `session_steer`
//!   takes them as a second `session/prompt` on the live session and the route answers
//!   `202 {steered: true}`. Every other driver keeps them **on the host**: the row is written the
//!   moment they are sent and marked `queued` by the transcript route, the answer is
//!   `202 {steered: false, queued: true, position: n}`, and the message fires as the next turn in
//!   the same conversation when this one ends — answered, failed or cancelled — so the queue is
//!   never swallowed by a turn that did not finish. Past [`MAX_QUEUED`] waiting messages the route
//!   refuses with a sentence naming the bound and the position, never a silent drop. The explicit
//!   route still refuses a slot with no app behind it (a routine's turn, a room turn, a
//!   compaction); a **send** onto such a slot queues in the sender's own conversation instead;
//! * a whole-turn ceiling (`DUNE_HARNESS_TURN_CEILING`, six hours by default, independent of
//!   activity)
//!   ends a wedged or eternally chatty turn through the normal cancel ladder, reports `error` with
//!   code `turn_ceiling`, and leaves the bot idle with any queued message firing next;
//! * a child that dies mid-turn surfaces as `error` (`harness_closed`), the partial text stays in
//!   the transcript, the bot goes idle, and the next send spawns a fresh child.

use crate::harness::owner::{OwnerEvent, OwnerHub};
use crate::harness::{self, binding};
use crate::routes::{require_device, AppState, PROXY_HEADERS};
use crate::store::{Conversation, HarnessRow, Store};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event as SseEvent, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};

/// The id a harness bot's first conversation carries — the bucket the transcript route has always
/// reported, and the id an upgraded database's rows were migrated under. Later conversations get a
/// fresh `conversation-<token>` (see `store::Store::conversation_start`), so this is only ever the
/// *first* one's id; it is kept for the migration and for tests that seed a transcript.
pub fn transcript_session(bot: &str) -> String {
    format!("harness-{bot}")
}

/// `^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$` — the bot key every other route accepts.
/// A bot name the routes accept. `pub(crate)`: the routines scheduler validates the same rule
/// before it fires, and one validator means the two can never disagree.
pub(crate) fn valid_bot(bot: &str) -> bool {
    let bytes = bot.as_bytes();
    match bytes.first() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    bytes.len() <= 64
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn bad(status: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "detail": msg.into() })))
}

fn refused(status: StatusCode, error: &str, msg: impl Into<String>) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": error, "detail": msg.into() })))
}

/// The credential the pet's `ask` route already accepts: loopback, **or** a paired device. Through
/// `tailscale serve` every request is proxied, so loopback alone would leave the apps unable to
/// send a message at all — and no credential would leave it open to the network.
fn require_loopback_or_device(
    st: &AppState,
    peer: &SocketAddr,
    headers: &HeaderMap,
) -> Result<(), (StatusCode, Json<Value>)> {
    let proxied = PROXY_HEADERS.iter().any(|name| headers.contains_key(*name));
    if !proxied && peer.ip().is_loopback() {
        return Ok(());
    }
    match require_device(st, headers) {
        Ok(_) => Ok(()),
        // Same answer as an unknown route: nothing here is advertised to a caller without a ticket.
        Err(_) => Err(bad(StatusCode::NOT_FOUND, "not found")),
    }
}

fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// A bot is disabled exactly as the bot-to-bot route treats it: its schedules are paused, and a
/// message must not be the way around that.
fn disabled(st: &AppState, bot: &str) -> bool {
    st.store
        .doc_or("bots_disabled", json!({ "disabled": [] }))
        .get("disabled")
        .and_then(|v| v.as_array())
        .map(|list| list.iter().any(|v| v.as_str() == Some(bot)))
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------------------------
// The hub: one running turn per bot, and the event fan-out
// ---------------------------------------------------------------------------------------------

/// One message the owner sent while a turn was running, on a driver that cannot take it mid-turn.
///
/// Its row is **already in the transcript** — written the moment the owner sent it, marked `queued`
/// by the transcript route until it fires — so what is kept here is only the words, which row they
/// are, and the conversation they belong to. The conversation is carried per message because a send
/// can land while a turn in another conversation (a room) is running: the words still belong to the
/// chat the owner typed into, and the turn that eventually answers them claims that row instead of
/// writing a second copy.
struct Queued {
    row: i64,
    text: String,
    conversation_id: String,
    /// Where the sender was when these words were sent, so the turn that finally answers them
    /// knows the owner's clock. `None` when the sender is not a person (a bot, a routine).
    zone: Option<String>,
    /// The surface that sent them: a queued message keeps its own, so the turn that fires it is
    /// told the truth about what can draw.
    platform: crate::prompt::Platform,
}

/// How many mid-turn messages one conversation may have waiting behind a turn it cannot steer.
///
/// A queue exists so a correction is never refused for want of a steering primitive, not so that a
/// conversation can be flooded: eight is more than anyone types into a working turn, and past it the
/// route refuses with a sentence naming the bound and the position the message would have taken —
/// which is a refusal an owner can act on, not a dropped message.
pub const MAX_QUEUED: usize = 8;

/// How long a Stop waits for a just-claimed turn to publish its child pid before answering. The
/// window is between the claim (the route's 202) and `AcpClient::spawn` returning, which is
/// milliseconds; this is a floor for a loaded host, not a wait for a cold `initialize`.
const STOP_HANDLE_WAIT_MS: u64 = 2_000;

/// One turn in flight.
struct RunningTurn {
    cancel: harness::CancelFlag,
    /// The live child, so Stop can kill it without waiting for the turn loop.
    handle: harness::TurnHandle,
    turn_id: String,
    started: f64,
    /// The turn's owner channel. The app's answer arrives by request id on
    /// `POST …/messages/{turn_id}/answer`; both `ask_owner` and ACP permission requests are filed
    /// here, so one route serves both.
    owner: Arc<OwnerHub>,
    /// Where a correction goes (`POST …/messages/{turn_id}/steer`). The turn loop drains it; a send
    /// that fails is a turn that has ended, which the route answers 409 to instead of dropping the
    /// words.
    steer: tokio::sync::mpsc::UnboundedSender<harness::Steer>,
    /// Whether *this* turn's driver queues a mid-turn prompt (`drivers::Capabilities::session_steer`).
    /// Recorded at claim time, from the binding the turn will actually run, so the route does not
    /// have to guess a second time from a file that may have been edited since.
    steerable: bool,
    /// The messages waiting behind this turn, oldest first. `Some` only for a slot an app can queue
    /// onto — a send from the owner's own composer. `None` for a routine, a room turn or a
    /// compaction: none of those has an app watching it, and a queue on a slot `release_slot` drops
    /// would be a message lost in silence.
    queue: Option<std::collections::VecDeque<Queued>>,
    /// The conversation the turn is speaking in, so a steer can name it even if a reset archived it
    /// while the turn was running.
    conversation_id: String,
}

/// Why `hand_steer` refused a correction. Each variant is one HTTP answer, decided in the route where
/// the driver's name is known (so the 501 can say *which* driver it was).
#[derive(Debug)]
enum SteerRefused {
    /// Nothing is answering this bot.
    NotRunning,
    /// A turn is answering, but a different one.
    WrongTurn(String),
    /// This slot is not one an app can queue onto (a routine, a room turn, a compaction): there is
    /// no app to show a waiting message to and nothing that would fire the queue, so the route
    /// answers `501` naming the turn — a refusal the owner can act on.
    Unsupported,
    /// The conversation already has [`MAX_QUEUED`] messages waiting; this one would have been
    /// `len + 1`.
    Full(usize),
    /// The turn had ended by the time the words reached its channel. Not a refusal the owner can
    /// act on differently from "it already finished" — the slot is free again.
    Ended,
}

/// How a correction was taken.
enum SteerHand {
    /// The sending end of the live turn's channel: the caller sends and awaits the turn's ack, so a
    /// `202` means the words reached the session.
    Direct(tokio::sync::mpsc::UnboundedSender<harness::Steer>),
    /// Written as the owner's own row and waiting behind this turn at `position` (1-based).
    Queued { position: usize, at: f64 },
}

/// What claiming a turn slot hands back: the cancel switch, the owner channel and the two ends of the
/// steer channel.
struct Claimed {
    cancel: harness::CancelFlag,
    /// The live child behind this turn; `run_turn` fills it from the real process.
    handle: harness::TurnHandle,
    owner: Arc<OwnerHub>,
    /// The receiving end of the steer channel. The *sending* end stays in the hub's `RunningTurn`, which
    /// is what the steer route reads — one owner for "who can be steered right now".
    steered: harness::SteerReceiver,
}

/// The message that takes over a slot when the turn before it ends: everything `drive_turn` needs,
/// already claimed, with the fresh channels a new turn gets.
struct QueuedTurn {
    turn_id: String,
    text: String,
    /// The transcript row the owner's words were already written to when they were queued.
    row: i64,
    cancel: harness::CancelFlag,
    handle: harness::TurnHandle,
    owner: Arc<OwnerHub>,
    steered: harness::SteerReceiver,
    conversation_id: String,
    zone: Option<String>,
    platform: crate::prompt::Platform,
}

/// What the end of a turn leaves behind: a free bot, or a message that is now the next turn.
enum Settled {
    Idle,
    Next(QueuedTurn),
}

/// One published frame: its per-bot sequence number, the event name and the JSON payload. The id is
/// what a subscriber's `Last-Event-ID` carries, so a client that reconnects can say exactly where it
/// stopped instead of guessing from the transcript.
///
/// The number is per bot and monotonic from 1. It survives a turn (so a client that reconnects
/// between two turns resumes cleanly) and is **not** persisted: a daemon restart renumbers from 1,
/// which is why a client offering an id this process never issued is treated as offering none
/// (see [`TurnHub::replay`]) rather than being skipped past for ever.
#[derive(Debug, Clone, PartialEq)]
struct Frame {
    id: u64,
    name: String,
    payload: String,
}

/// How many frames one bot's ring keeps, and how many bytes they may total.
///
/// Both caps apply: a turn of thousands of tiny deltas is bounded by the count, and a turn whose
/// frames are large is bounded by the bytes. Whichever is reached first, the oldest frames go, so a
/// subscriber that asks for them is told (`replay.gap`) rather than handed a silently short turn.
pub const EVENT_RING_FRAMES: usize = 256;
pub const EVENT_RING_BYTES: usize = 1 << 20;
/// How much of a running answer is kept for a client that returns mid-turn. The turn's own ceiling
/// is the real bound on an answer; this is a resume buffer, so 64 KiB is far more than a screen and
/// far less than a runaway.
pub const PARTIAL_CAP: usize = 64 * 1024;
/// The longest an events stream may stay silent, in seconds. A stream writes one as soon as it
/// opens and another whenever it has had nothing to say for this long — so a healthy stream is
/// never silent past it, and a client's "no bytes for N seconds means dead" rule can be well under
/// the app's own 20 s re-dial threshold.
///
/// Two seconds of headroom under a 5 s client rule is deliberate: the send is best effort, so the
/// gap a client actually measures is this interval plus the write, never less than the interval.
/// Five seconds is also what makes the app's 20 s "the stream carried nothing" line impossible on a
/// healthy stream: four comments arrive inside any such window.
pub const EVENT_HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(5);

/// The comment an idle stream carries. An SSE comment (`:` + text) is not a frame: a conforming
/// client ignores it as data, and every transport — a proxy, `URLSession`, a raw socket — counts its
/// bytes as liveness. That is the whole point: liveness without inventing an event.
const HEARTBEAT_COMMENT: &str = "keepalive";

/// `DUNE_EVENTS_HEARTBEAT`, in seconds — the knob for [`EVENT_HEARTBEAT`]. Floored at one second
/// because a zero interval is a busy loop, and capped at five because a longer one is the fault
/// this constant exists to prevent: a stream the app re-dials while it is perfectly healthy.
fn heartbeat() -> std::time::Duration {
    std::env::var("DUNE_EVENTS_HEARTBEAT")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|s| std::time::Duration::from_secs(s.clamp(1, EVENT_HEARTBEAT.as_secs())))
        .unwrap_or(EVENT_HEARTBEAT)
}

/// The keepalive line: a bare SSE comment, ignored as a frame and counted as bytes.
fn heartbeat_line() -> SseEvent {
    SseEvent::default().comment(HEARTBEAT_COMMENT)
}

/// The last turn that ended for a bot, kept **outside** the ring.
///
/// A client that was backgrounded across a turn comes back with a `Last-Event-ID` from before it
/// ended; if enough frames were published since, the `turn.idle` that would have told it so has
/// rolled out. The ring keeps that one fact separately, so a reconnect that hits `replay.gap` can
/// be handed it instead of leaving the client to guess (and to keep a thinking badge up).
#[derive(Debug, Clone, PartialEq)]
struct Terminal {
    /// The id of the `turn.idle` frame that recorded it, so replay knows whether it rolled out.
    id: u64,
    /// The turn that ended, as the terminal frame named it.
    turn_id: String,
    /// When it ended, unix seconds. Carried on the re-sent frame so a client can tell an old
    /// terminal state from a turn that has just finished.
    ended_at: f64,
}

/// One bot's events: the live fan-out plus the ring a late subscriber is served from.
struct BotLog {
    sender: tokio::sync::broadcast::Sender<Frame>,
    ring: std::collections::VecDeque<Frame>,
    /// The bytes the ring's frames hold (`name` + `payload`), so the cap is measured, not estimated.
    bytes: usize,
    next_id: u64,
    /// The turn in flight, and the words it has said so far. Kept outside the ring on purpose: a
    /// chatty turn fills 256 frames in seconds, so a client that switched to another bot and came
    /// back arrives with an id the ring has rolled past — and without this it would sit on a blank
    /// pane, with no thinking badge and no text, until the *next* live frame happened to arrive
    /// (which for a long tool call is minutes later). Re-issued as `turn.resumed` on such a gap, and
    /// served by `GET …/turn`, so a returning client can draw the turn it is actually missing.
    live_turn: Option<String>,
    partial: String,
    /// The id of the `message.start` of the turn in flight, or `None` when the bot is idle. Kept even
    /// when that frame has rolled out of the ring: it is what "replay the running turn" means, and a
    /// pointer that outlives its frame is exactly how the gap gets reported.
    turn_start: Option<u64>,
    /// The turn that most recently ended, kept even after its `turn.idle` frame rolls out of the
    /// ring — see [`Terminal`]. Cleared by the next `message.start`, because from then on the bot is
    /// answering again and an idle frame would be a lie.
    last_terminal: Option<Terminal>,
}

impl BotLog {
    fn new() -> Self {
        Self {
            sender: tokio::sync::broadcast::channel(1024).0,
            ring: std::collections::VecDeque::new(),
            bytes: 0,
            next_id: 1,
            live_turn: None,
            partial: String::new(),
            turn_start: None,
            last_terminal: None,
        }
    }

    /// Number, remember and hand back one frame. The ring honours both caps; the newest frame is
    /// always kept, because dropping it would lose the end of a turn (usually `message.done`, which
    /// carries the answer). So the worst case is one frame's size — already resident in the process
    /// that produced it — and never an unbounded turn.
    fn record(&mut self, name: &str, payload: &str) -> Frame {
        let id = self.next_id;
        self.next_id += 1;
        match name {
            "message.start" => {
                self.turn_start = Some(id);
                // A new turn supersedes the old terminal state: a client that missed the end of the
                // previous turn must learn about *this* one, not be told the bot is idle under it.
                self.last_terminal = None;
                self.live_turn = serde_json::from_str::<Value>(payload)
                    .ok()
                    .and_then(|value| value.get("turn_id").and_then(Value::as_str).map(str::to_string));
                self.partial.clear();
            }
            // The words a returning client is missing: a turn's deltas are small and numerous, so
            // the ring rolls over them long before the turn ends.
            "message.delta" => {
                if let Some(text) = serde_json::from_str::<Value>(payload)
                    .ok()
                    .and_then(|value| value.get("text").and_then(Value::as_str).map(str::to_string))
                {
                    if self.partial.len() + text.len() <= PARTIAL_CAP {
                        self.partial.push_str(&text);
                    }
                }
            }
            // The turn is over: a subscriber that arrives now is owed the live edge, not a replay.
            // Its words are the transcript's job (`GET …/messages`), which is what an app reads
            // when it opens a conversation — and replaying a finished turn into a *fresh* stream
            // would draw yesterday's answer again.
            "turn.idle" => {
                self.turn_start = None;
                self.live_turn = None;
                self.partial.clear();
                let turn_id = serde_json::from_str::<Value>(payload)
                    .ok()
                    .and_then(|value| {
                        value.get("turn_id").and_then(Value::as_str).map(str::to_string)
                    })
                    .unwrap_or_default();
                self.last_terminal = Some(Terminal { id, turn_id, ended_at: unix_now() });
            }
            _ => {}
        }
        let frame = Frame {
            id,
            name: name.to_string(),
            payload: payload.to_string(),
        };
        self.bytes += frame.name.len() + frame.payload.len();
        self.ring.push_back(frame.clone());
        while self.ring.len() > EVENT_RING_FRAMES
            || (self.bytes > EVENT_RING_BYTES && self.ring.len() > 1)
        {
            match self.ring.pop_front() {
                Some(dropped) => {
                    self.bytes -= dropped.name.len() + dropped.payload.len();
                }
                None => break,
            }
        }
        frame
    }
}

/// What a subscriber gets before the live frames: the buffered frames it missed, where the live
/// stream picks up (`from`), and — when the ring had already rolled over the requested range — the
/// gap, said out loud rather than papered over.
#[derive(Debug, Default, PartialEq)]
struct Replay {
    frames: Vec<Frame>,
    gap: Option<Gap>,
    from: u64,
}

#[derive(Debug, PartialEq)]
struct Gap {
    /// The first id the client asked for (its `Last-Event-ID` + 1, or the running turn's start).
    from: u64,
    /// The oldest id the ring still holds.
    oldest: u64,
}

/// The per-bot turn table and event fan-out. Process-global because the routes are stateless and
/// the hub outlives any single request; a restart is the only reset, which is honest — every turn
/// dies with the process that spawned it.
pub struct TurnHub {
    running: std::sync::Mutex<HashMap<String, RunningTurn>>,
    events: std::sync::Mutex<HashMap<String, BotLog>>,
}

impl TurnHub {
    fn new() -> Self {
        Self {
            running: std::sync::Mutex::new(HashMap::new()),
            events: std::sync::Mutex::new(HashMap::new()),
        }
    }

    /// Claim the bot's turn slot. `None` means a turn is already running — the caller answers 409.
    ///
    /// Claiming also builds the turn's owner channel. `post_message` attaches the event-stream sink
    /// (`attach_owner_stream`) before the turn is spawned, so a harness that asks on its first tool
    /// call cannot race the subscription. The steer channel is built here for the same reason: a
    /// correction sent the instant a turn is accepted is queued, not refused.
    ///
    /// `queueable` is what makes a slot one an app can leave a message behind: the owner's own send.
    /// A routine, a room turn and a compaction all claim with `false`, because nobody is watching
    /// them and a queue left on a slot that `release_slot` drops would lose the words.
    fn claim(
        &self,
        bot: &str,
        turn_id: &str,
        steerable: bool,
        queueable: bool,
        conversation_id: &str,
    ) -> Option<Claimed> {
        let mut running = self.running.lock().ok()?;
        if running.contains_key(bot) {
            return None;
        }
        let cancel = harness::CancelFlag::default();
        let handle = harness::TurnHandle::default();
        let owner = OwnerHub::new();
        let (steer, steered) = tokio::sync::mpsc::unbounded_channel::<harness::Steer>();
        // `steer` is moved into the running entry below; `steered` goes back to the spawned turn.
        running.insert(
            bot.to_string(),
            RunningTurn {
                cancel: cancel.clone(),
                handle: handle.clone(),
                turn_id: turn_id.to_string(),
                started: unix_now(),
                owner: Arc::clone(&owner),
                steer: steer.clone(),
                steerable,
                queue: queueable.then(std::collections::VecDeque::new),
                conversation_id: conversation_id.to_string(),
            },
        );
        Some(Claimed {
            cancel,
            handle,
            owner,
            steered: Arc::new(tokio::sync::Mutex::new(steered)),
        })
    }

    /// Hand one correction to the running turn — into the live session where the driver takes one
    /// mid-turn, onto the host's queue where it does not.
    ///
    /// The decision and the write happen under the slot's own lock, and that is the point: if the
    /// turn ends while a correction is being taken, exactly one of {this call, `settle`} still holds
    /// the slot, so the words either reach a turn that is still running or are refused — never
    /// written into a row nothing will ever fire.
    ///
    /// Refusals, one per HTTP answer: [`SteerRefused::NotRunning`] (404, the turn already ended),
    /// [`SteerRefused::WrongTurn`] (409), [`SteerRefused::Unsupported`] (501, a slot with no app
    /// watching) and [`SteerRefused::Full`] (429, the queue is at [`MAX_QUEUED`]).
    fn hand_steer(
        &self,
        store: &Store,
        bot: &str,
        turn_id: &str,
        text: String,
    ) -> Result<SteerHand, SteerRefused> {
        self.hand_steer_marked(store, bot, turn_id, text, false)
    }

    /// The same mid-turn hand-over for a card action's text: `card` writes the queued row with
    /// `kind = "card"` so no transcript shows it.
    fn hand_steer_card(
        &self,
        store: &Store,
        bot: &str,
        turn_id: &str,
        text: String,
        card: bool,
    ) -> Result<SteerHand, SteerRefused> {
        self.hand_steer_marked(store, bot, turn_id, text, card)
    }

    fn hand_steer_marked(
        &self,
        store: &Store,
        bot: &str,
        turn_id: &str,
        text: String,
        card: bool,
    ) -> Result<SteerHand, SteerRefused> {
        let mut running = match self.running.lock() {
            Ok(running) => running,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(turn) = running.get_mut(bot) else {
            return Err(SteerRefused::NotRunning);
        };
        if turn.turn_id != turn_id {
            return Err(SteerRefused::WrongTurn(turn.turn_id.clone()));
        }
        if turn.steerable {
            return Ok(SteerHand::Direct(turn.steer.clone()));
        }
        let conversation = turn.conversation_id.clone();
        let Some(queue) = turn.queue.as_mut() else {
            return Err(SteerRefused::Unsupported);
        };
        if queue.len() >= MAX_QUEUED {
            return Err(SteerRefused::Full(queue.len()));
        }
        // The row is written here, under the slot's lock, and nowhere else: the transcript shows the
        // owner's words the moment they were sent, and a correction that was refused never exists as
        // a row at all. It belongs to the conversation the turn is speaking in, and — until the
        // queue fires it — to the turn it interrupted.
        let row = if card {
            store.append_harness_message_kind(
                bot,
                &conversation,
                &conversation,
                turn_id,
                "user",
                &text,
                crate::store::KIND_CARD,
            )
        } else {
            store.append_harness_message_to(
                bot,
                &conversation,
                &conversation,
                turn_id,
                "user",
                &text,
            )
        };
        queue.push_back(Queued {
            row,
            text,
            conversation_id: conversation,
            // A correction carries no clock of its own; the running turn already has the zone the
            // message that started it arrived with.
            zone: None,
            platform: crate::prompt::Platform::App,
        });
        Ok(SteerHand::Queued { position: queue.len(), at: unix_now() })
    }

    /// Hand one **send** to a turn that is already running — the `POST …/messages` half of the same
    /// decision [`Self::hand_steer`] makes for the explicit steer route.
    ///
    /// A send must never be refused because the bot is busy, so this one accepts every slot: the
    /// words go into the live session where that driver takes a mid-turn prompt *in the conversation
    /// the owner typed into*, and onto the queue otherwise. Queueing is allowed even on a slot the
    /// explicit route calls unsupported (a routine, a compaction, a room turn), because here an app
    /// **is** watching and will answer the queued message; its row is written in the sender's own
    /// conversation, so a send during a room turn lands in the bot's chat, not in the room.
    ///
    /// The same lock discipline as `hand_steer`: the slot cannot end between the decision and the
    /// write, so a message is either handed to a live turn or queued behind one — never orphaned.
    fn hand_send(
        &self,
        store: &Store,
        bot: &str,
        turn_id: &str,
        text: String,
        conversation_id: &str,
        zone: Option<String>,
        platform: crate::prompt::Platform,
        card: bool,
    ) -> Result<SteerHand, SteerRefused> {
        let mut running = match self.running.lock() {
            Ok(running) => running,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(turn) = running.get_mut(bot) else {
            return Err(SteerRefused::NotRunning);
        };
        if turn.turn_id != turn_id {
            return Err(SteerRefused::WrongTurn(turn.turn_id.clone()));
        }
        // Steering into a session that belongs to another conversation (a room turn) would put the
        // owner's words where their chat cannot read them; such a send queues instead.
        if turn.steerable && turn.conversation_id == conversation_id {
            return Ok(SteerHand::Direct(turn.steer.clone()));
        }
        let queue = turn
            .queue
            .get_or_insert_with(std::collections::VecDeque::new);
        if queue.len() >= MAX_QUEUED {
            return Err(SteerRefused::Full(queue.len()));
        }
        let row = if card {
            store.append_harness_message_kind(
                bot,
                conversation_id,
                conversation_id,
                turn_id,
                "user",
                &text,
                crate::store::KIND_CARD,
            )
        } else {
            store.append_harness_message_to(
                bot,
                conversation_id,
                conversation_id,
                turn_id,
                "user",
                &text,
            )
        };
        queue.push_back(Queued {
            row,
            text,
            conversation_id: conversation_id.to_string(),
            zone,
            platform,
        });
        Ok(SteerHand::Queued { position: queue.len(), at: unix_now() })
    }

    /// Queue one message behind the running turn whose row is **already written** — the bot-to-bot
    /// shape, where the row is a structured `bot-message` and the prompt the next turn sends is the
    /// labelled sentence rather than the row's words. No second row is written.
    fn queue_written(
        &self,
        bot: &str,
        turn_id: &str,
        prompt: String,
        conversation_id: &str,
        row: i64,
    ) -> Result<usize, SteerRefused> {
        let mut running = match self.running.lock() {
            Ok(running) => running,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(turn) = running.get_mut(bot) else {
            return Err(SteerRefused::NotRunning);
        };
        if turn.turn_id != turn_id {
            return Err(SteerRefused::WrongTurn(turn.turn_id.clone()));
        }
        let queue = turn
            .queue
            .get_or_insert_with(std::collections::VecDeque::new);
        if queue.len() >= MAX_QUEUED {
            return Err(SteerRefused::Full(queue.len()));
        }
        queue.push_back(Queued {
            row,
            text: prompt,
            conversation_id: conversation_id.to_string(),
            zone: None,
            platform: crate::prompt::Platform::Bot,
        });
        Ok(queue.len())
    }

    /// The turn has ended — answered, failed or been cancelled. Hand the slot back, or hand it on.
    ///
    /// If a message was waiting behind the turn, the slot becomes that message's turn: a fresh turn
    /// id, a fresh owner channel and a fresh steer channel, in the same conversation, with whatever
    /// else arrived behind it still queued. Doing both under one lock is what makes the queue
    /// impossible to orphan and impossible to interleave: no send can claim the slot between the end
    /// of one turn and the start of the next, so order is the order the owner sent them in.
    ///
    /// `Idle` when nothing was waiting *and* when the caller's turn id is not the one holding the
    /// slot (a caller from a turn that is already gone must not free somebody else's).
    fn settle(&self, bot: &str, turn_id: &str) -> Settled {
        let mut running = match self.running.lock() {
            Ok(running) => running,
            Err(poisoned) => poisoned.into_inner(),
        };
        // Take the message first, so the entry's own borrow is over before the map is touched again.
        let popped = {
            let Some(turn) = running.get_mut(bot) else {
                return Settled::Idle;
            };
            if turn.turn_id != turn_id {
                return Settled::Idle;
            }
            turn.queue.as_mut().and_then(|queue| queue.pop_front())
        };
        let Some(next) = popped else {
            running.remove(bot);
            return Settled::Idle;
        };
        let Some(turn) = running.get_mut(bot) else {
            return Settled::Idle;
        };
        let turn_id = format!("turn-{}", crate::auth::random_token(12));
        let cancel = harness::CancelFlag::default();
        let handle = harness::TurnHandle::default();
        let owner = OwnerHub::new();
        let (steer, steered) = tokio::sync::mpsc::unbounded_channel::<harness::Steer>();
        turn.cancel = cancel.clone();
        turn.handle = handle.clone();
        turn.turn_id = turn_id.clone();
        turn.started = unix_now();
        turn.owner = Arc::clone(&owner);
        turn.steer = steer;
        // The next message carries its own conversation: a send that queued during a room turn
        // belongs to the bot's chat, not to the room's. The slot follows it so a later steer for
        // this turn is judged against the conversation it actually speaks in.
        turn.conversation_id = next.conversation_id.clone();
        // `steerable` stays as it was: the driver has not changed, so the next message behind this
        // one queues exactly as this one did.
        Settled::Next(QueuedTurn {
            turn_id,
            text: next.text,
            row: next.row,
            cancel,
            handle,
            owner,
            steered: Arc::new(tokio::sync::Mutex::new(steered)),
            conversation_id: next.conversation_id,
            zone: next.zone,
            platform: next.platform,
        })
    }

    /// Drop one waiting message from the queue (the row it already wrote is removed by the caller).
    fn remove_queued(&self, bot: &str, row: i64) -> bool {
        let mut running = match self.running.lock() {
            Ok(r) => r,
            Err(p) => p.into_inner(),
        };
        let Some(turn) = running.get_mut(bot) else { return false };
        let Some(queue) = turn.queue.as_mut() else { return false };
        let before = queue.len();
        queue.retain(|q| q.row != row);
        queue.len() != before
    }

    /// Put one waiting message at the front so the next settled turn answers it immediately.
    fn promote_queued(&self, bot: &str, row: i64) -> bool {
        let mut running = match self.running.lock() {
            Ok(r) => r,
            Err(p) => p.into_inner(),
        };
        let Some(turn) = running.get_mut(bot) else { return false };
        let Some(queue) = turn.queue.as_mut() else { return false };
        let Some(index) = queue.iter().position(|q| q.row == row) else { return false };
        if index > 0 {
            let mut items: Vec<Queued> = queue.drain(..).collect();
            let picked = items.remove(index);
            items.insert(0, picked);
            queue.extend(items);
        }
        true
    }

    /// Where each message waiting behind this bot's turn stands, by transcript row id (1-based).
    ///
    /// Read by the transcript route and by nothing else. The queue is live state — like the running
    /// turn itself, it is not persisted — so the mark it produces disappears exactly when the
    /// message is fired and can never outlive the wait it describes.
    fn queued_positions(&self, bot: &str) -> HashMap<i64, usize> {
        let Ok(running) = self.running.lock() else {
            return HashMap::new();
        };
        let Some(queue) = running.get(bot).and_then(|turn| turn.queue.as_ref()) else {
            return HashMap::new();
        };
        queue
            .iter()
            .enumerate()
            .map(|(index, queued)| (queued.row, index + 1))
            .collect()
    }

    /// Answer one owner request the running turn asked. `false` means the id is unknown, already
    /// answered, or withdrawn — three outcomes that are the same stale card to the caller.
    ///
    /// The result is the app's own answer shape (`{"choice": …}` / `{"answers": {…}}`), passed
    /// through untouched: `owner.rs` is the only reader of it, and it is the reader that knows the
    /// secret rule.
    fn answer(&self, bot: &str, turn_id: &str, id: &str, result: Value) -> bool {
        let owner = {
            let running = match self.running.lock() {
                Ok(running) => running,
                Err(_) => return false,
            };
            match running.get(bot) {
                Some(turn) if turn.turn_id == turn_id => Arc::clone(&turn.owner),
                _ => return false,
            }
        };
        owner.answer(id, result)
    }

    /// The bot is idle again. Dropping the entry is what makes "the next send respawns" true.
    fn release(&self, bot: &str) {
        if let Ok(mut running) = self.running.lock() {
            running.remove(bot);
        }
    }

    fn running_turn(&self, bot: &str) -> Option<(String, harness::CancelFlag, f64)> {
        let running = self.running.lock().ok()?;
        running.get(bot).map(|t| (t.turn_id.clone(), t.cancel.clone(), t.started))
    }

    /// The turn id and the two things Stop needs, read under one lock so the id and the handle
    /// cannot describe two different turns.
    fn live_turn(
        &self,
        bot: &str,
    ) -> Option<(String, harness::CancelFlag, harness::TurnHandle)> {
        let running = self.running.lock().ok()?;
        running
            .get(bot)
            .map(|t| (t.turn_id.clone(), t.cancel.clone(), t.handle.clone()))
    }

    /// Stop whatever this bot is running — addressed to the **bot**, not to a turn id.
    ///
    /// `expect` is only what a legacy client still names. When it is `Some` and does not match the
    /// turn actually running, the stop is refused rather than killing a turn the caller never saw;
    /// the bot-addressed route passes `None` and never depends on an id at all.
    ///
    /// The flag is set first (so the loop stops taking steps and will not reuse the session), then
    /// the handle's ladder runs: `session/cancel`, SIGTERM the process group, [`CANCEL_GRACE`], then
    /// SIGKILL. The ladder is awaited here and its result returned — "stopped" is only claimed when
    /// a process was actually signalled.
    async fn stop(&self, bot: &str, expect: Option<&str>) -> StopOutcome {
        let Some((turn_id, cancel, handle)) = self.live_turn(bot) else {
            return StopOutcome::Idle;
        };
        if let Some(expected) = expect {
            if expected != turn_id {
                return StopOutcome::WrongTurn(turn_id);
            }
        }
        // The turn loop's own poll: a cooperative agent ends within one tick and the transcript is
        // finished by the normal path.
        cancel.trigger();
        // A Stop can land in the window between "turn claimed" and "child spawned". The flag is
        // already set, so the runner will end the turn before its prompt; wait briefly for the pid
        // to be published so the ladder can signal it, and answer from what actually happened.
        let deadline = tokio::time::Instant::now()
            + std::time::Duration::from_millis(STOP_HANDLE_WAIT_MS);
        while !handle.attached() && self.still_running(bot, &turn_id) {
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let mut report = handle.stop(harness::CANCEL_GRACE).await;
        if !report.was_running && !self.still_running(bot, &turn_id) {
            // The turn ended on the flag before it ever had a child to signal (or it finished
            // between the read and the ladder). The turn is stopped; no process was killed.
            report = harness::StopReport {
                was_running: true,
                signalled: false,
                forced: false,
                exited: true,
                pid: None,
            };
        }
        StopOutcome::Stopped { turn_id, report }
    }

    /// Whether the named turn still holds this bot's slot. A Stop uses it to tell "the child is
    /// not spawned yet" from "the turn has already ended".
    fn still_running(&self, bot: &str, turn_id: &str) -> bool {
        self.running
            .lock()
            .ok()
            .and_then(|running| running.get(bot).map(|turn| turn.turn_id == turn_id))
            .unwrap_or(false)
    }

    /// The bot's live fan-out. Every subscriber — and the sender — for one bot's event stream.
    fn channel(&self, bot: &str) -> tokio::sync::broadcast::Sender<Frame> {
        let mut logs = match self.events.lock() {
            Ok(logs) => logs,
            Err(poisoned) => poisoned.into_inner(),
        };
        logs.entry(bot.to_string()).or_insert_with(BotLog::new).sender.clone()
    }

    /// The turn in flight and the words it has said so far — what `GET …/turn` adds to
    /// `running`/`turn_id` so an app that opens a conversation mid-turn can draw the answer it
    /// walked away from, instead of an empty pane that looks like a dead bot.
    pub fn live_partial(&self, bot: &str) -> Option<(String, String)> {
        let logs = match self.events.lock() {
            Ok(logs) => logs,
            Err(poisoned) => poisoned.into_inner(),
        };
        let log = logs.get(bot)?;
        Some((log.live_turn.clone()?, log.partial.clone()))
    }

    /// Publish one named event with its payload to every open stream for this bot, numbered and
    /// remembered for whoever connects next.
    ///
    /// Recording and sending happen under one lock, so the id order in the ring is the id order a
    /// subscriber sees: a subscriber that takes its snapshot after this call has the frame in the
    /// snapshot, one that subscribed before has it in its queue, and the duplicate is dropped by id.
    fn publish(&self, bot: &str, name: &str, payload: &Value) {
        let mut logs = match self.events.lock() {
            Ok(logs) => logs,
            Err(poisoned) => poisoned.into_inner(),
        };
        let log = logs.entry(bot.to_string()).or_insert_with(BotLog::new);
        let frame = log.record(name, &payload.to_string());
        // Never blocks: a lagging reader is dropped forward, not waited for.
        let _ = log.sender.send(frame);
    }

    /// What a subscriber that connects **now** missed: the frames from `last_event_id` onward, or —
    /// when it offers none — from the running turn's `message.start` (so a client that subscribes
    /// mid-turn sees the whole turn from its first frame), or from the live edge when no turn runs.
    ///
    /// Two cases are answered rather than hidden:
    ///
    /// * **rolled over** — the requested id is older than the ring's oldest, so the frames in
    ///   between are gone. Everything still buffered is replayed and a `replay.gap` frame says what
    ///   was lost, which is a client's cue to read the transcript for the rest;
    /// * **an id this process never issued** — a daemon restart renumbers from 1, so a client's
    ///   remembered id can be ahead of ours. It is treated as *no* id: skip nothing, start from the
    ///   live edge (or the running turn), rather than filtering every future frame out.
    ///
    /// Call [`Self::channel`] first and this second: the receiver then holds every frame published
    /// during the snapshot, and the stream drops the overlap by id.
    ///
    /// **A gap is also where the last terminal state is re-sent.** A client that was backgrounded
    /// across a turn reconnects with an id from before it ended; once the ring has rolled past that
    /// turn's `turn.idle`, the frames it missed no longer contain the one fact it needs (nothing is
    /// running). The ring keeps that state outside its window and this re-issues it as the newest
    /// frame — after the gap frame and the buffered frames — so a client learns the turn is over
    /// instead of keeping a thinking badge up. It is only re-issued when the bot is idle: a new
    /// `message.start` clears `last_terminal`, so a live turn is never told it is idle.
    fn replay(&self, bot: &str, last_event_id: Option<u64>) -> Replay {
        let mut logs = match self.events.lock() {
            Ok(logs) => logs,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(log) = logs.get_mut(bot) else {
            // Nothing has ever been published for this bot: live frames only.
            return Replay { frames: Vec::new(), gap: None, from: 1 };
        };
        // An id from a previous process cannot be resumed from; nor can one ahead of what we have
        // issued. Both fall back to "from the beginning of what we can still show".
        let last = last_event_id.filter(|id| *id < log.next_id);
        let from = match last {
            Some(id) => id.saturating_add(1),
            // No id: the turn in flight, from its own `message.start`. An idle bot owes a new
            // subscriber nothing — the transcript is the durable copy — and playing a finished turn
            // into a fresh stream would draw yesterday's answer under today's question.
            None => log.turn_start.unwrap_or(log.next_id),
        };
        let mut frames: Vec<Frame> = log.ring.iter().filter(|f| f.id >= from).cloned().collect();
        let gap = match log.ring.front().map(|f| f.id) {
            Some(oldest) if from < oldest => Some(Gap { from, oldest }),
            None if from < log.next_id => Some(Gap { from, oldest: log.next_id }),
            _ => None,
        };
        if let Some(gap) = &gap {
            // Only when the terminal frame itself rolled out: if it is still in the ring it is
            // already one of `frames`, and re-issuing it would draw the same state twice.
            if let Some(terminal) = log.last_terminal.clone().filter(|t| t.id < gap.oldest) {
                let payload = json!({
                    "bot": bot,
                    "turn_id": terminal.turn_id,
                    "ended_at": terminal.ended_at,
                })
                .to_string();
                // Recorded with a fresh id so the client's `Last-Event-ID` advances past this dial
                // rather than asking for the same missing range on the next one.
                let frame = log.record("turn.idle", &payload);
                // `record` stamps "now"; the fact being reported is when the turn actually ended.
                if let Some(stored) = log.last_terminal.as_mut() {
                    stored.ended_at = terminal.ended_at;
                }
                frames.push(frame);
            }
            // …and the other half of the same gap: a turn that is *still running*. Its deltas are
            // small and numerous, so they are the first thing the ring drops — leaving a returning
            // client with no `message.start`, no thinking badge and no words, until the next live
            // frame happens to arrive. That is the "switched away and came back to a dead pane"
            // report: nothing is wrong with the turn, the client simply has no way to know it.
            if log.turn_start.is_some() {
                if let Some(turn_id) = log.live_turn.clone() {
                    let payload = json!({
                        "bot": bot,
                        "turn_id": turn_id,
                        "text": log.partial.clone(),
                    })
                    .to_string();
                    let frame = log.record("turn.resumed", &payload);
                    frames.push(frame);
                }
            }
        }
        Replay { frames, gap, from }
    }
}

/// What [`TurnHub::stop`] found. `Idle` is an answer, not an error: the turn had already ended.
enum StopOutcome {
    Idle,
    WrongTurn(String),
    Stopped {
        turn_id: String,
        report: harness::StopReport,
    },
}

fn hub() -> &'static TurnHub {
    static HUB: OnceLock<TurnHub> = OnceLock::new();
    HUB.get_or_init(TurnHub::new)
}

/// Point one turn's owner hub at this bot's event stream. The published payload is the exact
/// JSON-RPC server-request frame the apps already answer (`OwnerEvent::frame`), published under the
/// `server_request` / `request.cancel` event names — no parallel card contract.
fn attach_owner_stream(owner: &Arc<OwnerHub>, bot: &str) {
    let bot = bot.to_string();
    owner.attach(Arc::new(move |event: &OwnerEvent| {
        let name = match event {
            OwnerEvent::Request { .. } => "server_request",
            OwnerEvent::Cancelled { .. } => "request.cancel",
        };
        hub().publish(&bot, name, &event.frame());
    }));
}

// ---------------------------------------------------------------------------------------------
// The turn runner (spawned task)
// ---------------------------------------------------------------------------------------------

/// Everything one spawned turn needs; owned by the task, nothing borrowed.
struct TurnInput {
    bot: String,
    turn_id: String,
    text: String,
    cancel: harness::CancelFlag,
    /// The live child, filled by the runner; the hub keeps a clone so Stop can signal it.
    handle: harness::TurnHandle,
    /// The turn's owner channel, built and wired by `TurnHub::claim`. `ctx.owner` carries it to the
    /// MCP host (`ask_owner`) and, because no separate approver is passed, to the ACP permission
    /// bridge — one store answers both.
    owner: Arc<OwnerHub>,
    /// Nobody is watching this turn: a routine fired by the scheduler, not a person pressing Send.
    /// A headless turn passes no owner to the harness, so an ACP permission request is answered at
    /// once with the narrowest allow the agent offered (`harness`'s own headless rule) instead of
    /// waiting for an app that is not going to answer — which is how a scheduled turn used to hang
    /// until its ceiling and record a timeout on work it had already done.
    headless: bool,
    /// The corrections this turn may receive (`POST …/messages/{turn_id}/steer`), and the switch that
    /// makes the turn loop drain them. `None` would mean "not steerable", which the route has already
    /// refused; the hub always builds one.
    steered: harness::SteerReceiver,
    /// The conversation the turn is speaking in. Fixed at claim time so a correction written
    /// mid-turn lands in the same conversation the turn's own rows do.
    conversation_id: String,
    /// The transcript row this turn's words are already in, when they were queued behind an earlier
    /// turn: the owner's message was written the moment they sent it, so the turn that finally
    /// answers it claims that row instead of writing the same words a second time.
    user_row: Option<i64>,
    /// The IANA zone the sending client was in, when it sent one. The prompt says where the owner is
    /// so the bot never has to assume a zone; absent means the client has not been updated yet and
    /// the fleet rules' own fallback applies.
    zone: Option<String>,
    /// What this turn's surface can draw: the app (cards), a schedule (plain text), another bot.
    platform: crate::prompt::Platform,
    /// The prompt is a routine's own instructions, not something the owner said: its `user` row is
    /// written with `kind = "routine"` and the transcript route leaves it out of the chat.
    routine: bool,
    /// The prompt is a card action's text (`APPROVE c-…`) chosen by tapping a card button: the bot
    /// gets it as the turn's words, but its `user` row is written with `kind = "card"` and no
    /// transcript shows it — a tap is a control, not a chat message.
    card: bool,
}

/// How often a running turn says "still working" on the event stream.
///
/// This is not the SSE keepalive comment ([`EVENT_HEARTBEAT`]): that exists so a proxy or a socket
/// sees bytes on an idle connection, and it carries no facts. This is a named event with the turn's
/// id, how long it has been running and the kind of the last thing the harness said — enough for a
/// client to draw "working 3m12s" instead of a mute spinner. Fifteen seconds is long enough to be
/// cheap on a quiet turn and short enough that an app's 20-second patience never runs out.
pub const TURN_HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(15);

/// `DUNE_TURN_HEARTBEAT_SECS` — the knob a test (or a very chatty client) uses for [`TURN_HEARTBEAT`].
/// Clamped to a sane range so zero can never become a busy loop.
fn turn_heartbeat_interval() -> std::time::Duration {
    std::env::var("DUNE_TURN_HEARTBEAT_SECS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|seconds| std::time::Duration::from_secs(seconds.clamp(1, 300)))
        .unwrap_or(TURN_HEARTBEAT)
}

/// The last thing the turn heard from the harness, for a heartbeat and for the reason row a bad
/// ending writes. One mutex is enough: every writer is the turn's own emit closure, and every reader
/// only takes a short clone.
#[derive(Debug, Default)]
struct Activity {
    last: std::sync::Mutex<String>,
}

impl Activity {
    fn observe(&self, seen: impl Into<String>) {
        if let Ok(mut last) = self.last.lock() {
            *last = seen.into();
        }
    }

    fn last_seen(&self) -> String {
        self.last
            .lock()
            .map(|last| last.clone())
            .ok()
            .filter(|last| !last.is_empty())
            .unwrap_or_else(|| "starting".to_string())
    }
}

/// Publish `turn.heartbeat` every `every` until `stop` is notified. Deliberately not a transcript
/// row: a heartbeat is a fact about the wait, not words anybody said.
async fn publish_turn_heartbeats(
    bot: String,
    turn_id: String,
    started_at: f64,
    activity: Arc<Activity>,
    every: std::time::Duration,
    stop: Arc<tokio::sync::Notify>,
) {
    let mut ticker = tokio::time::interval(every);
    // The first tick of an interval is immediate; consume it so the first heartbeat is one interval
    // in, not at the instant the turn starts.
    ticker.tick().await;
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = ticker.tick() => {
                let elapsed = (unix_now() - started_at).max(0.0).round() as u64;
                hub().publish(
                    &bot,
                    "turn.heartbeat",
                    &json!({
                        "bot": &bot,
                        "turn_id": &turn_id,
                        "elapsed": elapsed,
                        "last": activity.last_seen(),
                    }),
                );
            }
            _ = stop.notified() => break,
        }
    }
}

/// Run one harness turn to the end (success, cancel, timeout or a dead child) and leave the store
/// and the stream in the state the contract promises. Errors never bubble: the event is the answer.
///
/// The turn's own work is [`run_turn`]. This wrapper exists for the two things that must happen after
/// **every** ending: the heartbeat stops (so a finished turn never looks busy), and a message the
/// owner left waiting behind the turn is fired as the next turn. One call site, reached by
/// `run_turn` returning however it returned, is what makes "a failed turn still drains the queue" a
/// property of the code rather than of three branches that could drift.
async fn drive_turn(st: Arc<AppState>, input: TurnInput) {
    let bot = input.bot.clone();
    let turn_id = input.turn_id.clone();
    let started_at = unix_now();
    hub().publish(
        &bot,
        "message.start",
        &json!({"bot": bot, "turn_id": turn_id}),
    );

    let activity = Arc::new(Activity::default());
    let heartbeat_stop = Arc::new(tokio::sync::Notify::new());
    let heartbeat = tokio::spawn(publish_turn_heartbeats(
        bot.clone(),
        turn_id.clone(),
        started_at,
        Arc::clone(&activity),
        turn_heartbeat_interval(),
        Arc::clone(&heartbeat_stop),
    ));

    run_turn(&st, &input, &bot, &turn_id, &activity).await;
    // The turn has ended. Stop the heartbeat before the queue hands the slot on, so the next turn
    // starts its own clock rather than inheriting this one's — but do not *await* it: `turn.idle`
    // has already told clients the bot is free, and a release that waits even a tick here is a
    // window in which the next send is refused as busy.
    heartbeat_stop.notify_one();
    heartbeat.abort();
    settle_or_drain(&st, &bot, &turn_id);
}

/// One turn's own work: the binding, the conversation, the transcript rows, the harness, and the
/// outcome. It returns — rather than bubbling an error — however the turn ended, because what the
/// caller does next is the same in every case.
async fn run_turn(
    st: &Arc<AppState>,
    input: &TurnInput,
    bot: &str,
    turn_id: &str,
    activity: &Activity,
) {
    let started = std::time::Instant::now();
    // The conversation this turn speaks in. Fixed at claim time (the route archived nothing while a
    // turn runs, but a `PATCH` — a rename — may have landed), and the source of the resume id and the
    // compacted base context.
    let conversation = st
        .store
        .conversation_get(&bot, &input.conversation_id)
        .unwrap_or_else(|| st.store.conversation_ensure(&bot));
    // The transcript id the apps see: the conversation's own id, whether or not this driver can
    // resume one. It never changes inside a conversation and never repeats across two.
    let session = conversation.id.clone();

    // The user's row first: it is what the transcript shows even if the turn never answers. A turn
    // fired from the queue skips this — its words were written when the owner sent them, and are
    // already the row this turn claims.
    if input.user_row.is_none() {
        let kind = if input.routine {
            crate::store::KIND_ROUTINE
        } else if input.card {
            crate::store::KIND_CARD
        } else {
            crate::store::KIND_CHAT
        };
        st.store.append_harness_message_kind(
            &bot,
            &session,
            &session,
            &turn_id,
            "user",
            &input.text,
            kind,
        );
    }

    // The assistant row is opened now so its id rides every delta; the words arrive at the end
    // (or the partial words, when the turn dies, or one segment per steer).
    let assistant_id = st.store.append_harness_message_to(
        &bot,
        &session,
        &session,
        &turn_id,
        "assistant",
        "",
    );

    let bound = match binding::load(&st.home, &bot) {
        Ok(bound) => bound,
        Err(e) => {
            // The owner's words are already in the transcript, and the turn now says why nothing
            // came back instead of leaving the row empty for ever.
            let last_seen = activity.last_seen();
            let detail = format!("{}: {}", e.code, e.message);
            finish_with_reason(
                &st.store,
                &bot,
                assistant_id,
                "",
                BadExit::Error,
                started.elapsed().as_secs_f64(),
                &detail,
                &last_seen,
            );
            fail(&bot, &turn_id, e.code, &e.message);
            return;
        }
    };

    // The context a fresh session is injected with, in the order the bot should read it: the compacted
    // summary (when a compaction folded older rows), the owner's named instruction documents, then the
    // newest unfolded rows. None of it is a transcript row — rows are the words that were said.
    // A loaded session carries its own history; injecting ours would double it, and `compression`
    // clears the resume id precisely so its summary is what the next session starts from.
    let loadable = bound.driver.capabilities.session_load;
    // The resume id and the folded rows come from **this turn's** conversation, not from the bot's
    // current one: a room's turn must neither resume the direct chat's ACP session nor be injected
    // with the chat's words, which is what asking the store by bot would do.
    let resume_candidate = conversation
        .resume_id
        .clone()
        .filter(|id| !id.is_empty())
        .unwrap_or_default();
    let base = conversation.base_context.clone().unwrap_or_default();
    let documents = crate::instructions::context_block(
        &st.home,
        &bot,
        input.zone.as_deref(),
        input.platform,
        &bound.binding.harness,
    );
    let recent = st.store.harness_recent_in(&bot, &session, harness::CONTEXT_MESSAGES);
    let mut context = String::new();
    if !base.trim().is_empty() {
        context.push_str("Earlier conversation, compacted into a summary:\n");
        context.push_str(base.trim());
        context.push_str("\n\n");
    }
    if !documents.is_empty() {
        context.push_str(&documents);
        context.push_str("\n\n");
    }
    if !recent.is_empty() {
        context.push_str(
            "Earlier conversation (context only — those turns are already answered):\n",
        );
        for row in &recent {
            let who = if row.role == "assistant" { "Assistant" } else { "User" };
            context.push_str(&format!("{who}: {}\n", row.content.trim()));
        }
    }

    // Deltas, tools and approvals stream through here; the words accumulate for the final write.
    // A steer splits the answer: the row that was open is finished with what it has said so far, the
    // correction becomes a `user` row of its own, and a fresh assistant row opens for the rest — so the
    // transcript reads ask → partial answer → correction → answer, in the order it happened.
    let words = Arc::new(std::sync::Mutex::new(String::new()));
    let publisher_words = Arc::clone(&words);
    let open_row = Arc::new(std::sync::Mutex::new(assistant_id));
    let publisher_row = Arc::clone(&open_row);
    let finished_rows = Arc::new(std::sync::Mutex::new(Vec::<i64>::new()));
    let publisher_finished = Arc::clone(&finished_rows);
    let emit_bot = bot.clone();
    let emit_turn = turn_id.clone();
    let emit_session = session.clone();
    let emit_conversation = session.clone();
    let emit_state = Arc::clone(&st);
    let emit_cancel = input.cancel.clone();
    // The assistant message the last text chunk belonged to. An agent that narrates while it works
    // sends one assistant message per paragraph, and this turn accumulates them all into one row:
    // without the boundary the paragraphs are glued together (`…the brief.Scrape finished…`), which
    // is the wall of text the owner reported.
    let mut last_assistant_message: Option<String> = None;
    // ACP sends a tool call's `title` and `kind` on the opening `tool_call` and omits them from
    // every `tool_call_update` after it. A client that attaches mid-call therefore saw a frame
    // with a `tool_call_id` and no name, and drew "unknown tool" (2026-12-06). The host remembers
    // the label for the turn, so every frame it publishes carries one.
    let mut tool_labels: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::new();
    let mut emit = move |event: Value| {
        let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
        if !kind.is_empty() {
            activity.observe(kind);
        }
        match kind {
            "update" => {
                // The update's own discriminator decides where it goes — never "it carried text".
                // `agent_message_chunk` is the answer: it accumulates into the row this turn
                // writes and streams as `message.delta`. `agent_thought_chunk` is the model
                // thinking out loud: it gets its own event and is never accumulated, so it cannot
                // reach the transcript, the preview or the final text.
                let session_update = event.get("kind").and_then(Value::as_str).unwrap_or("");
                match session_update {
                    harness::acp::SessionUpdate::ASSISTANT_TEXT => {
                        let text = event.get("text").and_then(Value::as_str).unwrap_or("");
                        if text.is_empty() {
                            return;
                        }
                        // ACP names the assistant message each chunk belongs to (`messageId`).
                        // Paragraphs are separate messages, so a change of id is a paragraph break
                        // the agent already meant; a driver that sends no id keeps the old shape.
                        let message_id = assistant_message_id(&event);
                        let separator = assistant_message_separator(
                            last_assistant_message.as_deref(),
                            message_id,
                        );
                        if let Some(id) = message_id {
                            last_assistant_message = Some(id.to_string());
                        }
                        let text = format!("{separator}{text}");
                        activity.observe("message.delta");
                        if let Ok(mut words) = publisher_words.lock() {
                            words.push_str(&text);
                        }
                        hub().publish(
                            &emit_bot,
                            "message.delta",
                            &json!({
                                "bot": emit_bot, "turn_id": emit_turn,
                                "session_id": emit_session, "text": text,
                            }),
                        );
                    }
                    harness::acp::SessionUpdate::THOUGHT
                    | harness::acp::SessionUpdate::THOUGHT_MESSAGE => {
                        let thought = event.get("thought").and_then(Value::as_str).unwrap_or("");
                        if thought.is_empty() {
                            return;
                        }
                        activity.observe("message.thought");
                        // Its own stream, named for what it is: a reader that draws an answer
                        // reads `message.delta` and never this. Same `text` field as a delta so
                        // the apps' existing thinking renderer (`.thinkingDelta`) can take it.
                        hub().publish(
                            &emit_bot,
                            "message.thought",
                            &json!({
                                "bot": emit_bot, "turn_id": emit_turn,
                                "session_id": emit_session, "text": thought,
                            }),
                        );
                    }
                    other if other.starts_with(harness::acp::SessionUpdate::TOOL_CALL) => {
                        // `tool_call` and `tool_call_update` (`TOOL_RESULT`) both land here.
                        // `update` is only the flattened extras, so the kind comes from the event.
                        let raw = event.get("update");
                        let call_id = raw
                            .and_then(|r| r.get("toolCallId"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let field = |key: &str| {
                            raw.and_then(|r| r.get(key))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                        };
                        // `title` is what a person reads; `name` is the fallback for a driver that
                        // labels the call only by the tool it runs.
                        let given_title = match field("title") {
                            "" => field("name"),
                            title => title,
                        };
                        let given_kind = field("kind");
                        let (title, kind) = match tool_labels.get(call_id) {
                            Some((known_title, known_kind)) => (
                                if given_title.is_empty() { known_title.clone() } else { given_title.to_string() },
                                if given_kind.is_empty() { known_kind.clone() } else { given_kind.to_string() },
                            ),
                            None => (given_title.to_string(), given_kind.to_string()),
                        };
                        if !call_id.is_empty() && (!title.is_empty() || !kind.is_empty()) {
                            tool_labels.insert(call_id.to_string(), (title.clone(), kind.clone()));
                        }
                        activity.observe(if title.is_empty() {
                            "tool.update".to_string()
                        } else {
                            format!("tool.update ({})", fit_chars(&title, 48))
                        });
                        hub().publish(
                            &emit_bot,
                            "tool.update",
                            &json!({
                                "bot": emit_bot, "turn_id": emit_turn,
                                "tool_call_id": call_id,
                                "title": title,
                                "kind": kind,
                                "status": field("status"),
                            }),
                        );
                    }
                    // A plan is the agent's own task list and no app draws it; a kind this build
                    // does not model is reported on `update` for a reader that knows it. Neither is
                    // the assistant's words, so neither becomes a delta.
                    _ => {}
                }
            }
            "permission" => {
                activity.observe("approval");
                hub().publish(
                    &emit_bot,
                    "approval",
                    &json!({
                        "bot": emit_bot, "turn_id": emit_turn,
                        "tool_call_id": event.get("toolCallId").and_then(Value::as_str).unwrap_or(""),
                        "title": event.get("title").and_then(Value::as_str).unwrap_or(""),
                        "kind": event.get("kind").and_then(Value::as_str).unwrap_or(""),
                        "decision": event.get("decision").cloned().unwrap_or(Value::Null),
                        // Who took the decision is app-visible too: `settings` is the host's saved
                        // Allow-always answering on the owner's behalf, `owner` a card they
                        // answered, `default` the narrowest allow a headless turn took. Dropping
                        // this here would leave every decision looking the same to the app.
                        "decidedBy": event.get("decidedBy").cloned().unwrap_or(Value::Null),
                    }),
                );
            }
            "cancel" => {
                activity.observe("cancel");
                hub().publish(
                    &emit_bot,
                    "cancel",
                    &json!({"bot": emit_bot, "turn_id": emit_turn, "reason": "requested"}),
                );
            }
            "steer" => {
                activity.observe("steer");
                // The turn loop forwarded a correction to the session. Record it as the owner's own
                // words, in the conversation this turn is speaking in, at this point in the turn:
                // finish the segment that was open, write the correction, open the next segment. The
                // loop acks the route only after this returns, so a 200 means "said and recorded".
                let text = event.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                let said = publisher_words
                    .lock()
                    .map(|mut words| std::mem::take(&mut *words))
                    .unwrap_or_default();
                let row = *publisher_row.lock().unwrap();
                if said.trim().is_empty() {
                    // Nothing was said in this segment (a steer before the first delta): the empty
                    // row would draw a blank bubble, so it goes.
                    emit_state.store.remove_harness_message(&emit_bot, row);
                } else {
                    emit_state.store.finish_harness_message(&emit_bot, row, &said);
                    if let Ok(mut finished) = publisher_finished.lock() {
                        finished.push(row);
                    }
                }
                emit_state.store.append_harness_message_to(
                    &emit_bot,
                    &emit_conversation,
                    &emit_session,
                    &emit_turn,
                    "user",
                    &text,
                );
                let next = emit_state.store.append_harness_message_to(
                    &emit_bot,
                    &emit_conversation,
                    &emit_session,
                    &emit_turn,
                    "assistant",
                    "",
                );
                *publisher_row.lock().unwrap() = next;
                // No new event name here on purpose: the stream's contract is one name per thing the
                // app already reacts to, and the transcript route is the durable copy of a steer. The
                // row above is what the app reads on its next page.
            }
            "agent_closed" => {
                activity.observe("harness closed");
                // A cancel stops the child on purpose, so the close that follows is the cancel
                // landing, not a failure: the turn's own ending already reports `cancelled`, and a
                // second `harness_closed` error would draw a failure the owner did not have.
                if emit_cancel.cancelled() {
                    return;
                }
                hub().publish(
                    &emit_bot,
                    "error",
                    &json!({
                        "bot": emit_bot, "turn_id": emit_turn,
                        "code": "harness_closed",
                        "message": "the harness closed while the turn was in flight",
                    }),
                );
            }
            "stage" => {
                // The harness's own progress, for a composer that would otherwise sit silent: the
                // whole point is that a cold turn spends seconds before the model is asked anything,
                // and a thinking one spends more before it says a word. Three stages, each a fact
                // this host knows rather than a guess:
                //
                // * `queued` — the turn is claimed; `child: warm|cold` says whether a parked child
                //   answered it or one is being opened, which is the difference between "now" and
                //   ten seconds;
                // * `sent` — the prompt frame went to the agent. Everything from here is the model;
                // * `thinking` — the agent has begun producing something (a thought, a tool call, a
                //   word). Said once.
                let stage = event.get("stage").and_then(Value::as_str).unwrap_or("");
                activity.observe(format!("turn.stage ({stage})"));
                let mut payload = json!({"bot": emit_bot, "turn_id": emit_turn, "stage": stage});
                if let Some(child) = event.get("child").and_then(Value::as_str) {
                    payload["child"] = json!(child);
                }
                hub().publish(&emit_bot, "turn.stage", &payload);
            }
            _ => {}
        }
    };

    // The ceiling: a backstop over the whole turn (six hours by default), covering the init/session
    // steps before the prompt as well. The clock the harness actually enforces is **silence** — a
    // turn that keeps producing updates is never cut off — so this is only here for a child that
    // talks forever, and a wedged child therefore always ends in an error event too. The deadline is
    // the ceiling itself, not ceiling + the pre-prompt steps: adding them made the turn stop at
    // 3660 s while the error named 3660, and neither number was the one an operator configured.
    let ceiling = harness::turn_ceiling();
    let hard_deadline = Some(ceiling);
    let mut ctx = harness::TurnContext {
        conversation: session.clone(),
        context,
        // The owner's documents are standing instructions, not history: they reach a session with
        // its first prompt and again only when they changed (see `prompt_delivery`), so a live
        // session that already holds them is not sent a second copy.
        instructions: documents.clone(),
        resume: loadable
            .then_some(resume_candidate)
            .filter(|s| !s.is_empty()),
        cancel: input.cancel.clone(),
        handle: input.handle.clone(),
        // A correction is offered to the loop only when this driver queues a mid-turn prompt; the
        // route refuses otherwise, and `drive` has no steer arm to run.
        steer: bound
            .driver
            .capabilities
            .session_steer
            .then(|| Arc::clone(&input.steered)),
        hard_deadline,
        // The app is the owner of this turn: both `ask_owner` and `session/request_permission`
        // become the `server_request` event it already renders, and its answer comes back on
        // `POST …/messages/{turn_id}/answer`. A headless routine turn has no app attached, so it
        // passes none and the harness answers a permission request itself.
        owner: (!input.headless).then(|| Arc::clone(&input.owner)),
        // The host's one approval policy, read when the turn is claimed: `off` makes this turn
        // answer a permission request itself, on any harness, without showing the owner a card.
        auto_approve: crate::bridge_routes::auto_approve(&st.store),
        // One answer for every harness: the Settings → Chat switch, read when the turn is claimed
        // so a change reaches the next turn without a host restart.
        reasoning_off: crate::bridge_routes::reasoning_disabled(&st.store),
    };

    // Running totals across this turn **and its continuations**: one turn, one transcript row, one
    // `message.done`. A continuation is the same turn's second wind, not a new send.
    let mut prompt = input.text.clone();
    let cap = crate::auto_continue::max_per_turn();
    let mut continuations = 0u32;
    let mut total_updates = 0u64;
    let mut total_permissions = 0u64;
    let mut total_usage: Option<harness::TurnUsage> = None;
    let mut last_context: Option<(u64, u64)> = None;

    // No `--attach` list on this route: what the turn carries is what the stored message already
    // names — the `@image:`/`@file:` reference lines `drive` parses out of the prompt itself — plus
    // the engine home the attachment planner reads profiles from. No separate `Approver` is passed:
    // the turn's `OwnerHub` is attached (see `TurnHub::claim`), so `run_turn_with` bridges
    // `session/request_permission` into it and the app answers the same `server_request` card it
    // answers for `ask_owner`. Nobody answering means `cancelled` for the agent, never a deny.
    let outcome = loop {
        let attempt =
            harness::run_turn_with(&bound, &prompt, &[], &st.data_home, &ctx, &mut emit, None)
                .await;
        let joined = match attempt {
            Ok(outcome) => outcome,
            Err(error) => break Err(error),
        };
        total_updates += joined.updates;
        total_permissions += joined.permission_requests;
        total_usage = crate::auto_continue::merge_usage(total_usage, joined.usage);
        if joined.context.is_some() {
            last_context = joined.context;
        }
        // The turn ended on a promise instead of on finished work: the owner's report was bots that
        // stop between stages and never finish. One continuation prompt, inside this same turn, is
        // the host's answer; `turn_auto_continued` is the record, and the cap is the brake.
        let words_now = words.lock().map(|w| w.clone()).unwrap_or_default();
        let reason = crate::auto_continue::should_continue(
            &joined.stop_reason,
            joined.permission_requests,
            input.cancel.cancelled(),
            bound.binding.auto_continue != Some(false),
            continuations,
            cap,
            &words_now,
        );
        let Some(reason) = reason else {
            break Ok(joined);
        };
        continuations += 1;
        st.audit.emit(
            "turn_auto_continued",
            crate::audit::Event {
                profile: Some(bot),
                outcome: Some("continued"),
                // A token, not the sentence: `reason` is matched against a closed charset, and the
                // promise that fired is carried in `detail` where printable ASCII is allowed.
                reason: Some("promise_in_final_text"),
                detail: Some(&format!(
                    "attempt {continuations} of {cap}: the reply ended on \"{reason}\""
                )),
                ..Default::default()
            },
        );
        prompt = crate::auto_continue::CONTINUE_PROMPT.to_string();
        ctx = harness::TurnContext {
            conversation: session.clone(),
            // A driver that cannot `session/load` starts a fresh session for the continuation, so
            // the request being finished has to travel with it; a resumed session already holds it
            // and the harness ignores this then (it is only injected into a new session).
            context: format!(
                "You are continuing the same turn. The owner's request was:\n{}\n\n\
                 Your work so far ended with:\n{}",
                input.text,
                words_now.trim()
            ),
            instructions: documents.clone(),
            resume: Some(joined.session_id.clone()),
            cancel: input.cancel.clone(),
            handle: input.handle.clone(),
            // The owner's corrections belong to the first attempt; a continuation is the host's
            // instruction, and a second steer arm would race it.
            steer: None,
            // The same ceiling, measured from the turn's start: a continuation may not outlive the
            // turn the owner is waiting on.
            hard_deadline: Some(ceiling.saturating_sub(started.elapsed())),
            owner: (!input.headless).then(|| Arc::clone(&input.owner)),
            auto_approve: crate::bridge_routes::auto_approve(&st.store),
            reasoning_off: crate::bridge_routes::reasoning_disabled(&st.store),
        };
    };

    let elapsed = started.elapsed().as_secs_f64();
    let last_seen = activity.last_seen();
    // What the turn cost, when the driver said. Recorded before the frame is published so the
    // conversation's own total (the frame's `session_total_tokens`) already includes this turn: a
    // reader that adds the delta to the total must not count it twice. A continued turn records the
    // **sum** of its attempts, under the one turn id, because the owner sent one message and the
    // conversation total is per message.
    let usage_for_turn = |session_id: &str| -> Value {
        match total_usage {
            Some(usage) => {
                st.store.record_turn_usage(
                    &bot,
                    session_id,
                    &turn_id,
                    bound.binding.model.as_deref(),
                    usage.input_tokens as i64,
                    usage.output_tokens as i64,
                    usage.total_tokens as i64,
                    usage.cost_usd,
                    "acp",
                );
                let totals = st.store.usage_for_conversation(session_id);
                // The model's own window, from the driver's registry, is the fallback denominator:
                // it is what the engine's `usage_update` replaces when it sends a `size` of its own.
                let window = crate::model_catalogue::context_window(
                    &st.home,
                    bound.driver.id,
                    bound.binding.model.as_deref(),
                );
                usage_frame(
                    usage,
                    &totals,
                    last_context,
                    window,
                    bound.binding.model.as_deref(),
                )
            }
            None => Value::Null,
        }
    };

    match outcome {
        Ok(outcome) => {
            let text = words.lock().map(|w| w.clone()).unwrap_or_default();
            let assistant_id = *open_row.lock().unwrap();
            let mut finished = finished_rows.lock().map(|f| f.clone()).unwrap_or_default();

            if outcome.stop_reason == "cancelled" || input.cancel.cancelled() {
                // A cancel is an ending the owner chose, so it is reported as cancelled (the state
                // word the apps already draw) — but never as silence. The open row is finished with
                // whatever it said and a one-line reason, so a paused turn still reads as one.
                let content = finish_with_reason(
                    &st.store,
                    &bot,
                    assistant_id,
                    &text,
                    BadExit::Cancel,
                    elapsed,
                    "",
                    &last_seen,
                );
                finished.push(assistant_id);
                if loadable {
                    st.store.conversation_set_resume(&bot, &session, Some(&outcome.session_id));
                }
                let usage_frame = usage_for_turn(&session);
                hub().publish(&bot, "message.done", &json!({
                        "bot": bot, "turn_id": turn_id, "session_id": session,
                        "message_id": assistant_id, "text": content,
                        "segments": finished.len(),
                        "stop_reason": "cancelled",
                        "updates": total_updates,
                        "permission_requests": total_permissions,
                        "usage": usage_frame,
                    }),
                );
                publish_turn_idle(&bot, turn_id);
                return;
            }

            // A turn that ended without one `agent_message_chunk` said nothing: reasoning is a
            // separate stream and is never promoted into the answer, so there is no reply to report.
            // The open row is not withdrawn — it becomes the reason row, because an empty
            // transcript is exactly the silence this turn must never leave behind. A turn that was
            // steered may have answered in an earlier segment, where the final one is empty: that is
            // still an answer, and the last finished row is the one `message.done` names.
            let answered = !text.is_empty() || !finished.is_empty();
            if !answered {
                let detail = format!(
                    "harness_no_reply: the harness ended the turn without sending any answer text"
                );
                let _ = finish_with_reason(
                    &st.store,
                    &bot,
                    assistant_id,
                    "",
                    BadExit::Error,
                    elapsed,
                    &detail,
                    &last_seen,
                );
                fail(
                    &bot,
                    &turn_id,
                    "harness_no_reply",
                    "the harness ended the turn without sending any answer text",
                );
            } else {
                if text.is_empty() {
                    // A trailing empty segment (a steer arrived as the turn was ending). An earlier
                    // segment answered, so there is no reason row to add here.
                    st.store.remove_harness_message(&bot, assistant_id);
                } else {
                    st.store.finish_harness_message(&bot, assistant_id, &text);
                    finished.push(assistant_id);
                }
                let last = finished.last().copied().unwrap_or(assistant_id);
                // Only a load-capable driver keeps a resumable id across processes; the rest are
                // recorded for the record (`session` events), not for continuity. The id lives on the
                // conversation, so a reset/archive of that conversation takes it with it.
                if loadable {
                    st.store.conversation_set_resume(&bot, &session, Some(&outcome.session_id));
                }
                let usage_frame = usage_for_turn(&session);
                hub().publish(&bot, "message.done", &json!({
                        "bot": bot, "turn_id": turn_id, "session_id": session,
                        "message_id": last, "text": text,
                        "segments": finished.len(),
                        "stop_reason": outcome.stop_reason,
                        "updates": total_updates,
                        "permission_requests": total_permissions,
                        "usage": usage_frame,
                    }),
                );
                publish_turn_idle(&bot, turn_id);
            }
        }
        Err(error) => {
            let text = words.lock().map(|w| w.clone()).unwrap_or_default();
            let assistant_id = *open_row.lock().unwrap();
            let finished = finished_rows.lock().map(|f| f.clone()).unwrap_or_default();
            if input.cancel.cancelled() || error.code == "harness_cancelled" {
                // Stop killed a process the agent did not end politely. That is still the owner's
                // decision, not a harness failure: report the turn as cancelled (the state word the
                // apps already draw), keep whatever it said, and go idle. Reporting `error` here
                // would put "the harness died" on screen for a button the owner pressed.
                let content = finish_with_reason(
                    &st.store,
                    &bot,
                    assistant_id,
                    &text,
                    BadExit::Cancel,
                    elapsed,
                    "",
                    &last_seen,
                );
                hub().publish(
                    &bot,
                    "message.done",
                    &json!({
                        "bot": bot, "turn_id": turn_id, "session_id": session,
                        "message_id": assistant_id,
                        "text": content,
                        "segments": finished.len() + 1,
                        "stop_reason": "cancelled",
                        "updates": total_updates,
                        "permission_requests": total_permissions,
                        "usage": Value::Null,
                    }),
                );
                publish_turn_idle(&bot, turn_id);
            } else {
                // Stall, ceiling/timeout, a dead child or anything else the harness raised: the row
                // keeps the words it had and names the ending in one line, with the elapsed time and
                // the last thing the harness was seen doing.
                let detail = format!("{}: {}", error.code, error.message);
                let _ = finish_with_reason(
                    &st.store,
                    &bot,
                    assistant_id,
                    &text,
                    BadExit::from_code(error.code),
                    elapsed,
                    &detail,
                    &last_seen,
                );
                fail(&bot, &turn_id, error.code, &error.message);
            }
        }
    }
}

/// The turn is over: give the slot back, or give it to the message waiting behind it.
///
/// This is the only place a `post_message` slot is released, and it is reached on every ending —
/// answered, failed, cancelled, or refused before the prompt was ever sent. A queued message whose
/// words are already in the transcript must not wait for a turn that will never come: a failure
/// drains the queue exactly as a success does.
///
/// The queued row is restamped **here**, before the next turn starts, so the transcript reads
/// "message, then the answer to it" rather than a question filed under the turn that was
/// interrupted. The turn itself is spawned, not awaited: the chain of queued turns unwinds through
/// the runtime rather than through this stack, which is what keeps a long queue from nesting.
fn settle_or_drain(st: &Arc<AppState>, bot: &str, turn_id: &str) {
    let Settled::Next(next) = hub().settle(bot, turn_id) else {
        return;
    };
    st.store.restamp_harness_message(bot, next.row, &next.turn_id);
    attach_owner_stream(&next.owner, bot);
    tokio::spawn(drive_turn(
        Arc::clone(st),
        TurnInput {
            bot: bot.to_string(),
            turn_id: next.turn_id,
            text: next.text,
            cancel: next.cancel,
            handle: next.handle,
            owner: next.owner,
            // The owner is waiting for this answer as much as for the first: the app that queued
            // the message answers its cards.
            headless: false,
            steered: next.steered,
            conversation_id: next.conversation_id,
            zone: next.zone,
            platform: next.platform,
            user_row: Some(next.row),
            routine: false,
            card: false,
        },
    ));
}

/// The `usage` block on `message.done`: what the turn cost, and how full the window is.
///
/// The two are different numbers and the frame keeps them apart. `input_tokens` / `output_tokens` /
/// `total_tokens` / `session_total_tokens` are **spend** — what the turn was billed for, and what
/// the conversation has been billed for over its whole life. `context_used` / `context_max` are
/// **occupancy**: the request in flight, over the window it is sent into, which is the pair the
/// composer's row prints.
///
/// `context_used` comes from [`harness::context_gauge`], so the order is: the engine's own
/// `usage_update`, else the prompt's `input_tokens` alone — never `input + output`, because the
/// generation is not the context. `context_max` is the engine's `size` when it sent one, else the
/// model's window from the driver's registry, else `null` and the row prints no denominator.
fn usage_frame(
    usage: harness::TurnUsage,
    totals: &crate::store::UsageTotals,
    engine_context: Option<(u64, u64)>,
    window: Option<u64>,
    model: Option<&str>,
) -> Value {
    let (context_used, context_max) = harness::context_gauge(Some(&usage), engine_context, window);
    json!({
        "input_tokens": usage.input_tokens,
        "output_tokens": usage.output_tokens,
        "total_tokens": usage.total_tokens,
        "cost_usd": usage.cost_usd,
        "model": model,
        "source": "acp",
        // The running totals the composer keeps in its tooltip, from the same row set: this
        // conversation's whole spend, and how many turns it covers.
        "session_total_tokens": totals.total_tokens,
        "session_total_cost_usd": totals.cost_usd,
        "session_turns": totals.turns,
        // The engine's own field names for the gauge, so one decoder reads both kinds of host.
        "context_used": context_used,
        "context_max": context_max,
    })
}

/// The four ways a turn can end without an answer the owner asked for. The distinction is only for
/// the sentence written into the transcript; every variant takes the same row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BadExit {
    /// The harness said nothing for the idle window.
    Stall,
    /// The owner stopped the turn (Stop, or `session/cancel`).
    Cancel,
    /// The whole-turn ceiling, or an ACP request timeout.
    Timeout,
    /// Anything else: a dead child, a refused binding, a turn that ended with no text.
    Error,
}

impl BadExit {
    fn from_code(code: &str) -> Self {
        match code {
            "harness_stalled" => Self::Stall,
            "harness_cancelled" => Self::Cancel,
            "turn_ceiling" | "harness_timeout" => Self::Timeout,
            _ => Self::Error,
        }
    }
}

/// `45s`, `3m12s`, `1h02m` — short enough to ride one pane line, precise enough to be useful.
fn human_elapsed(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    if total < 60 {
        format!("{total}s")
    } else if total < 3600 {
        format!("{}m{:02}s", total / 60, total % 60)
    } else {
        format!("{}h{:02}m", total / 3600, (total % 3600) / 60)
    }
}

/// Cut `text` to `max` characters, with an ellipsis when it was cut. Counts characters, not bytes,
/// so a multi-byte reason is not sliced mid-codepoint.
fn fit_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let keep = max.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('…');
    out
}

/// The assistant message a text chunk belongs to, from the raw ACP update the turn carries.
///
/// opencode's adapter names it `messageId`; `message_id` is the same field written by a driver
/// that prefers snake case. An update without one is a driver this host cannot split, and it keeps
/// its old shape rather than guessing a boundary.
fn assistant_message_id(event: &Value) -> Option<&str> {
    event
        .get("update")
        .and_then(|update| update.get("messageId").or_else(|| update.get("message_id")))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
}

/// What separates two assistant messages that one turn accumulates into one row.
///
/// ACP names each assistant message with `messageId`; an agent that narrates while it works sends
/// one message per paragraph. Those paragraphs are separate blocks in every renderer, but a turn
/// concatenates them into a single row, so without this boundary the phone draws one wall
/// (`…the brief.Scrape finished…`). A driver that sends no id keeps the shape it had.
fn assistant_message_separator(previous: Option<&str>, current: Option<&str>) -> &'static str {
    match (previous, current) {
        (Some(previous), Some(current)) if previous != current => "\n\n",
        _ => "",
    }
}

/// The single line a bad ending leaves in the transcript. It is deliberately one sentence and never
/// longer than a pane can show (140 characters): the reason, the elapsed time, and the last thing
/// the harness was seen doing. The detail is budgeted rather than truncated blind, so "Last seen"
/// always survives.
fn one_line_reason(
    exit: BadExit,
    elapsed_seconds: f64,
    detail: &str,
    last_seen: &str,
) -> String {
    const LIMIT: usize = 140;
    let elapsed = human_elapsed(elapsed_seconds);
    let detail = detail.replace('\n', " ").replace('\r', " ");
    let detail = detail.trim().trim_end_matches('.');
    let last = fit_chars(last_seen.trim(), 48);
    let head = match exit {
        BadExit::Stall => format!("⚠ Stopped after {elapsed}: "),
        BadExit::Cancel => format!("⚠ Cancelled after {elapsed}."),
        BadExit::Timeout => format!("⚠ Timed out after {elapsed}: "),
        BadExit::Error => format!("⚠ Failed after {elapsed}: "),
    };
    // A cancellation is an authoritative terminal outcome chosen by the owner. Appending a
    // "Last seen: turn_done" suffix to it made the row read as both cancelled and completed;
    // other endings keep the diagnostic suffix.
    let tail = if exit == BadExit::Cancel {
        String::new()
    } else {
        format!(". Last seen: {last}.")
    };
    let budget = LIMIT
        .saturating_sub(head.chars().count() + tail.chars().count())
        .max(8);
    let reason = if exit == BadExit::Cancel {
        String::new()
    } else {
        fit_chars(detail, budget)
    };
    fit_chars(&format!("{head}{reason}{tail}"), LIMIT)
}

/// Finish the assistant row a turn opened with whatever it said, then a one-line reason for a bad
/// ending. Returns the row's content.
///
/// One row, always: the open row is reused rather than withdrawn, so a turn that produced nothing
/// still leaves the owner something to read, and a turn that produced something keeps it instead of
/// trading it for an error. The reason rides after the partial words, separated by a blank line, so
/// the answer is intact and the ending is explicit.
fn finish_with_reason(
    store: &Store,
    bot: &str,
    row: i64,
    partial: &str,
    exit: BadExit,
    elapsed_seconds: f64,
    detail: &str,
    last_seen: &str,
) -> String {
    let reason = one_line_reason(exit, elapsed_seconds, detail, last_seen);
    let content = if partial.trim().is_empty() {
        reason
    } else {
        format!("{}\n\n{}", partial.trim_end(), reason)
    };
    store.finish_harness_message(bot, row, &content);
    content
}

fn fail(bot: &str, turn_id: &str, code: &str, message: &str) {
    hub().publish(
        bot,
        "error",
        &json!({"bot": bot, "turn_id": turn_id, "code": code, "message": message}),
    );
    publish_turn_idle(bot, turn_id);
}

fn harness_session_key(bot: &str) -> String {
    format!("harness_session_{bot}")
}

// ---------------------------------------------------------------------------------------------
// The routes
// ---------------------------------------------------------------------------------------------

/// `POST /v1/bots/{bot}/messages` — send the bot a user message.
///
/// The body is the shape the apps already send on `prompt.submit`: `{"text": …}`, with an optional
/// `session_id` the engine path resumes. When the bot is idle the answer names what to watch:
/// `{"bot", "turn_id", "session_id", "status": "accepted"}`. When a turn is already running the
/// words join it — `202 {"status": "steered" | "queued"}` with the same shape the steer route
/// answers — so a send is never refused for being busy: the queue's bound is the only refusal, and
/// it names the position the message would have taken.
pub async fn post_message(
    State(st): State<Arc<AppState>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(bot): Path<String>,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    if let Err(fail) = require_loopback_or_device(&st, &peer, &headers) {
        return Err(fail);
    }
    if !valid_bot(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if disabled(&st, &bot) {
        return Err(bad(StatusCode::CONFLICT, format!("{bot} is disabled")));
    }
    let value: Value = serde_json::from_slice(&body)
        .map_err(|_| bad(StatusCode::UNPROCESSABLE_ENTITY, "body must be a JSON object"))?;
    if !value.is_object() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "body must be a JSON object"));
    }
    let text = match value.get("text").and_then(Value::as_str) {
        Some(text) if !text.trim().is_empty() => text.trim().to_string(),
        _ => return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "text is required")),
    };
    if text.chars().count() > 32_000 {
        return Err(bad(
            StatusCode::PAYLOAD_TOO_LARGE,
            "text longer than 32000 characters",
        ));
    }
    // Where the owner is, as the device knows it. Optional on purpose: an app that predates this
    // field sends no zone and the fleet rules' fallback applies, so the rollout cannot break a send.
    let zone = crate::prompt::client_timezone(value.get("timezone").and_then(Value::as_str));
    // A card's button sends its action as a prompt the bot acts on, but the transcript must never
    // draw it as something the person typed: `card: true` marks the row hidden.
    let card = value.get("card").and_then(Value::as_bool).unwrap_or(false);

    if !binding::has_binding_file(&st.home, &bot) {
        return Err(bad(StatusCode::NOT_FOUND, "no such bot"));
    }

    // The driver decides whether a correction can reach this turn, and the conversation the turn
    // writes into is fixed here: both are facts the binding already holds, so they are read once
    // rather than guessed again by the steer route.
    let bound = binding::load(&st.home, &bot)
        .map_err(|e| refused(StatusCode::SERVICE_UNAVAILABLE, e.code, e.message))?;
    // A bot may be bound to a harness that is installed but not signed in (the owner created it
    // before adding the login). Its first turn says so in one sentence, naming the login, instead of
    // spawning a CLI that fails with its own stderr.
    let path_env = std::env::var_os("PATH");
    if let Some(sentence) =
        crate::harness::login::turn_refusal(&st.home, &bot, bound.driver, path_env.as_deref())
    {
        return Err(refused(StatusCode::CONFLICT, "harness_not_signed_in", sentence));
    }
    let steerable = bound.driver.capabilities.session_steer;
    let conversation = st.store.conversation_ensure(&bot);

    let turn_id = format!("turn-{}", crate::auth::random_token(12));
    // A send into a running turn is not a failure — it is a message for the turn already answering.
    // The loop covers only the race between reading the slot and handing the words over: the slot
    // either still holds the turn that was read, or has ended (and can be claimed), or holds a turn
    // that started in between (whose id the next pass reads).
    for _ in 0..4 {
        if let Some((running, _, _)) = hub().running_turn(&bot) {
            let hand = hub().hand_send(
                &st.store,
                &bot,
                &running,
                text.clone(),
                &conversation.id,
                zone.clone(),
                crate::prompt::Platform::App,
                card,
            );
            match take_mid_turn(&bot, &running, &text, hand).await? {
                MidTurn::Answered(mut answer) => {
                    answer["session_id"] = json!(conversation.id.clone());
                    return Ok((StatusCode::ACCEPTED, Json(answer)));
                }
                MidTurn::Retry(_) => continue,
            }
        }
        // `queueable`: this is the owner's own send, so a mid-turn message can wait behind it.
        let Some(claimed) = hub().claim(&bot, &turn_id, steerable, true, &conversation.id) else {
            continue;
        };
        attach_owner_stream(&claimed.owner, &bot);

        tokio::spawn(drive_turn(
            Arc::clone(&st),
            TurnInput {
                bot: bot.clone(),
                turn_id: turn_id.clone(),
                text: text.clone(),
                cancel: claimed.cancel,
                handle: claimed.handle,
                owner: claimed.owner,
                headless: false,
                steered: claimed.steered,
                conversation_id: conversation.id.clone(),
                user_row: None,
                zone: zone.clone(),
                platform: crate::prompt::Platform::App,
                routine: false,
                card,
            },
        ));

        return Ok((
            StatusCode::OK,
            Json(json!({
                "bot": bot,
                "turn_id": turn_id,
                "session_id": conversation.id,
                "status": "accepted",
                "steerable": steerable,
                "events": format!("/v1/bots/{bot}/events"),
            })),
        ));
    }
    Err(refused(
        StatusCode::SERVICE_UNAVAILABLE,
        "turn_churn",
        format!("{bot}'s turn slot changed hands faster than the message could be handed over — send it again"),
    ))
}

/// What a bot-to-bot message did on the target's harness.
pub(crate) struct Forwarded {
    /// The answer, when this call waited for it and the turn produced one.
    pub reply: Option<String>,
}

/// Run one turn for a message another bot sent (`POST /v1/bots/{profile}/message`).
///
/// The difference from [`post_message`] is the transcript: the receiver's row is **already written**
/// by the caller as a structured `bot-message`, so `user_row` tells the turn not to write a second
/// one, and `prompt` is the labelled sentence the agent reads rather than the row's bare words. A
/// target that is answering queues the same row behind its turn; nothing is refused and nothing is
/// duplicated.
///
/// `wait` bounds only this caller's wait for an answer. A turn still running at the bound has the
/// message delivered and its row in place — the caller reports "sent, no answer yet", exactly the
/// queued semantics of the engine path, and the turn finishes the transcript when it ends.
pub(crate) async fn forward_bot_message(
    st: &Arc<AppState>,
    bot: &str,
    prompt: &str,
    conversation_id: &str,
    user_row: Option<i64>,
    wait: std::time::Duration,
) -> Result<Forwarded, (StatusCode, Json<Value>)> {
    let bound = binding::load(&st.home, bot)
        .map_err(|e| refused(StatusCode::SERVICE_UNAVAILABLE, e.code, e.message))?;
    for _ in 0..3 {
        if let Some((running, _, _)) = hub().running_turn(bot) {
            let queue_full = |n: usize| {
                refused(
                    StatusCode::TOO_MANY_REQUESTS,
                    "queue_full",
                    format!(
                        "{bot} already has {n} messages waiting behind the turn it is answering, \
                         which is the limit of {MAX_QUEUED}"
                    ),
                )
            };
            let Some(row) = user_row else {
                // No structured row to carry (a cron delivery, the pet): the message becomes an
                // ordinary mid-turn send, exactly as it would on `POST …/messages`.
                match hub().hand_send(
                    &st.store,
                    bot,
                    &running,
                    prompt.to_string(),
                    conversation_id,
                    None,
                    crate::prompt::Platform::Bot,
                    false,
                ) {
                    Ok(hand) => match take_mid_turn(bot, &running, prompt, Ok(hand)).await? {
                        MidTurn::Answered(_) => return Ok(Forwarded { reply: None }),
                        MidTurn::Retry(_) => continue,
                    },
                    Err(SteerRefused::Full(n)) => return Err(queue_full(n)),
                    Err(_) => continue,
                }
            };
            match hub().queue_written(bot, &running, prompt.to_string(), conversation_id, row) {
                Ok(_) => return Ok(Forwarded { reply: None }),
                Err(SteerRefused::Full(n)) => return Err(queue_full(n)),
                Err(_) => continue,
            }
        }
        let turn_id = format!("turn-{}", crate::auth::random_token(12));
        let steerable = bound.driver.capabilities.session_steer;
        let Some(claimed) = hub().claim(bot, &turn_id, steerable, true, conversation_id) else {
            continue;
        };
        // Subscribe before the spawn. A frame published before this line is a frame this caller
        // can never see, which would turn a fast answer into a 150-second wait.
        let mut events = hub().channel(bot).subscribe();
        tokio::spawn(drive_turn(
            Arc::clone(st),
            TurnInput {
                bot: bot.to_string(),
                turn_id: turn_id.clone(),
                text: prompt.to_string(),
                cancel: claimed.cancel,
                handle: claimed.handle,
                owner: claimed.owner,
                // A bot is not the owner: an approval request is answered by the host's policy,
                // exactly as a routine's turn answers it.
                headless: true,
                steered: claimed.steered,
                conversation_id: conversation_id.to_string(),
                user_row,
                zone: None,
                platform: crate::prompt::Platform::Bot,
                routine: false,
                card: false,
            },
        ));
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            match tokio::time::timeout_at(deadline, events.recv()).await {
                Ok(Ok(frame)) if frame.name == "message.done" || frame.name == "error" => {
                    let payload: Value =
                        serde_json::from_str(&frame.payload).unwrap_or(Value::Null);
                    if payload.get("turn_id").and_then(Value::as_str) == Some(turn_id.as_str()) {
                        let reply = (frame.name == "message.done")
                            .then(|| {
                                payload
                                    .get("text")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string()
                            })
                            .filter(|text| !text.trim().is_empty());
                        return Ok(Forwarded { reply });
                    }
                }
                Ok(Ok(_)) => continue,
                // A closed or lagged subscription is not a lost message: the row is written and
                // the turn keeps running. Report delivery without an answer.
                Ok(Err(_)) | Err(_) => return Ok(Forwarded { reply: None }),
            }
        }
    }
    Err(refused(
        StatusCode::SERVICE_UNAVAILABLE,
        "turn_churn",
        format!("{bot}'s turn slot changed hands faster than the message could be handed over"),
    ))
}


/// `POST /v1/bots/{bot}/prewarm` — open the child and its session **now**, so the owner's first
/// message does not pay for them.
///
/// This is the whole point of the route: `spawn` + `initialize` + `session/new` are what make the
/// first message after an idle window take ~12 s while the second takes ~1.7 s. The apps know a
/// conversation is about to be used several seconds before a message is sent, so this does exactly
/// what a turn's opening does — and nothing else: no prompt, no transcript row, no model call. The
/// pair is parked in the warm pool, where the turn that follows claims it (`child=warm
/// session_reuse=true spawn_ms=0 initialize_ms=0 session_new_ms=0`).
///
/// Three answers that are not a spawn, because idempotence is the contract:
/// `status: "already_warm"` (this bot is in the pool), `"recently_warmed"` (one ran inside the idle
/// window) and `"disabled"` (pooling off). A bot that is *answering* is refused with 409 rather than
/// queued behind — a pre-warm must never be a reason a turn waits. The whole thing is under
/// [`harness::prewarm::ceiling`], so a wedged driver answers 504 instead of hanging the app.
pub async fn prewarm_bot(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if !valid_bot(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if disabled(&st, &bot) {
        return Err(bad(StatusCode::CONFLICT, format!("{bot} is disabled")));
    }
    if !binding::has_binding_file(&st.home, &bot) {
        // Not "no such bot": an engine bot has no child to warm, and pretending otherwise would
        // have a client believe the first message is warm when nothing was opened.
        return Err(bad(
            StatusCode::NOT_FOUND,
            format!("{bot} does not run on a harness, so there is nothing to warm"),
        ));
    }
    if let Some(turn_id) = hub().running_turn(&bot).map(|(id, _, _)| id) {
        return Err(refused(
            StatusCode::CONFLICT,
            "turn_running",
            format!("{bot} is answering turn {turn_id} — a pre-warm would fight it"),
        ));
    }
    let bound = binding::load(&st.home, &bot)
        .map_err(|e| refused(StatusCode::SERVICE_UNAVAILABLE, e.code, e.message))?;
    let conversation = st.store.conversation_ensure(&bot);
    match tokio::time::timeout(
        harness::prewarm::ceiling(),
        harness::prewarm::warm(
            &bound,
            &conversation.id,
            crate::bridge_routes::reasoning_disabled(&st.store),
        ),
    )
    .await
    {
        Ok(Ok(report)) => {
            report.log();
            Ok(Json(report.to_json()))
        }
        Ok(Err(e)) => Err(refused(StatusCode::SERVICE_UNAVAILABLE, e.code, e.message)),
        Err(_) => Err(refused(
            StatusCode::GATEWAY_TIMEOUT,
            "prewarm_timeout",
            format!(
                "{bot}'s harness did not open within {}s",
                harness::prewarm::ceiling().as_secs()
            ),
        )),
    }
}

/// Warm one bot without waiting for it.
///
/// The two callers are paths that must never be held behind an agent boot: the roster's **first**
/// read after the daemon starts (the bot the owner last spoke to is the one they are most likely to
/// open) and the web app's conversation page (a refresh must paint, not wait). Both pass the bot
/// they already resolved; a failure here is one log line and nothing else, because a pre-warm is a
/// hint — the turn path never requires it.
pub(crate) fn prewarm_in_background(st: &Arc<AppState>, bot: &str) {
    if is_running(bot) || !binding::has_binding_file(&st.home, bot) {
        return;
    }
    let st = Arc::clone(st);
    let bot = bot.to_string();
    tokio::spawn(async move {
        let bound = match binding::load(&st.home, &bot) {
            Ok(bound) => bound,
            Err(e) => {
                eprintln!("duned prewarm bot={bot} skipped: {}", e.message);
                return;
            }
        };
        let conversation = st.store.conversation_ensure(&bot);
        let reasoning_off = crate::bridge_routes::reasoning_disabled(&st.store);
        match harness::prewarm::warm(&bound, &conversation.id, reasoning_off).await {
            Ok(report) => report.log(),
            Err(e) => eprintln!("duned prewarm bot={bot} failed ({}): {}", e.code, e.message),
        }
    });
}

/// `POST /v1/bots/{bot}/stop` — end **whatever this bot is running**, addressed to the bot.
///
/// This is the route every client's Stop button calls. It does not take a turn id: the hub stops
/// whatever turn this bot holds, so a stale or absent id in an app can never turn Stop into a
/// no-op. Nothing running is a `200` with `stopped: false` and a sentence — never a `404` that a
/// person reads as "my press failed".
///
/// The ladder is [`harness::TurnHandle::stop`]: `session/cancel`, the cancel flag, SIGTERM to the
/// whole process group, [`harness::CANCEL_GRACE`], SIGKILL. The answer is built from what the
/// ladder observed, so `stopped: true` always means a process was signalled.
pub async fn stop_turn(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if !valid_bot(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if !binding::has_binding_file(&st.home, &bot) {
        // An engine bot is not a failure of the press: this host has no harness turn to kill, and
        // saying so in one sentence is more useful than a 404 that looks like a broken app.
        return Ok(Json(json!({
            "bot": bot,
            "turn_id": Value::Null,
            "stopped": false,
            "reason": "not_a_harness_bot",
            "message": format!("{bot} does not run on this host's harness — there is no turn here to stop"),
        })));
    }
    stop_reply(&bot, None).await
}

/// `POST /v1/bots/{bot}/messages/{turn_id}/cancel` — the pre-Stop route, kept for old clients.
///
/// It now goes through the same ladder as [`stop_turn`]; a turn id that does not match the one
/// running is still refused (an old client naming a different turn must not kill it), but a bot
/// with nothing running answers `200 {cancelled:false}` with a sentence instead of the `404` that
/// made Stop look broken.
pub async fn cancel_turn(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((bot, turn_id)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if !valid_bot(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if !binding::has_binding_file(&st.home, &bot) {
        return Ok(Json(json!({
            "bot": bot,
            "turn_id": Value::Null,
            "cancelled": false,
            "stopped": false,
            "reason": "not_a_harness_bot",
            "message": format!("{bot} does not run on this host's harness — there is no turn here to stop"),
        })));
    }
    let reply = stop_reply(&bot, Some(&turn_id)).await?;
    // Old clients read `cancelled`; keep it true only when a process was actually stopped.
    let mut value = reply.0;
    let stopped = value["stopped"].as_bool().unwrap_or(false);
    if let Some(object) = value.as_object_mut() {
        object.insert("cancelled".to_string(), json!(stopped));
    }
    Ok(Json(value))
}

/// Build the stop answer from the hub's observation, publishing the `cancel` frame a subscribed
/// app already reacts to. One builder for both routes, so they cannot disagree about what
/// "stopped" means.
async fn stop_reply(
    bot: &str,
    expect: Option<&str>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    match hub().stop(bot, expect).await {
        StopOutcome::Idle => Ok(Json(json!({
            "bot": bot,
            "turn_id": Value::Null,
            "stopped": false,
            "reason": "no_running_turn",
            "message": format!("{bot} is not answering a turn — there was nothing to stop"),
        }))),
        StopOutcome::WrongTurn(current) => Err(refused(
            StatusCode::CONFLICT,
            "turn_mismatch",
            format!("{bot} is answering turn {current}, not the one this request named"),
        )),
        StopOutcome::Stopped { turn_id, report } => {
            // The turn loop publishes its own `cancel` when its poll sees the flag; publishing here
            // too means a client sees the turn end even when the process was killed before it could
            // say so. Duplicate frames are harmless — both name the same turn.
            hub().publish(
                bot,
                "cancel",
                &json!({"bot": bot, "turn_id": turn_id, "reason": "requested"}),
            );
            // `exited` is the fact that matters: either the ladder confirmed the process group gone,
            // or the turn ended on the cancel flag before it had a child to signal. Both mean the
            // turn is no longer running; `signalled`/`forced` say which route it took.
            let stopped = report.exited;
            Ok(Json(json!({
                "bot": bot,
                "turn_id": turn_id,
                "stopped": stopped,
                "forced": report.forced,
                "signalled": report.signalled,
                "exited": report.exited,
                "pid": report.pid,
                "reason": if stopped {
                    if report.forced { "killed" } else { "cancelled" }
                } else if !report.was_running {
                    "turn_ended"
                } else {
                    "kill_unconfirmed"
                },
                "message": if stopped {
                    if report.forced {
                        format!("{bot}'s harness ignored the stop request and its process tree was killed")
                    } else if report.signalled {
                        format!("{bot}'s turn was cancelled and its process is gone")
                    } else {
                        format!("{bot}'s turn was stopped before its prompt was sent")
                    }
                } else if !report.was_running {
                    format!("{bot}'s turn ended before the stop landed — nothing was left to kill")
                } else {
                    format!("{bot}'s harness was signalled but its process was not confirmed gone")
                },
            })))
        }
    }
}

/// `POST /v1/bots/{bot}/messages/{turn_id}/answer` — the owner's answer to a `server_request`.
///
/// The body is the same JSON-RPC response the apps already send the engine for the same card:
/// `{"id": "srq-…", "result": {"choice": "once"}}` (or `{"answers": {field: value}}` for a typed
/// entry). It is passed to the turn's owner hub untouched — the hub is the only reader of the
/// answer, and the only place the secret rule is enforced.
///
/// A request that is gone (answered, withdrawn after its timeout, or never this turn's) is a `409`
/// with a sentence: the card the client drew is stale, and a stale card must not look like consent.
pub async fn answer_request(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((bot, turn_id)): Path<(String, String)>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if !valid_bot(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if !binding::has_binding_file(&st.home, &bot) {
        return Err(bad(StatusCode::NOT_FOUND, "not found"));
    }
    let value: Value = serde_json::from_slice(&body)
        .map_err(|_| bad(StatusCode::UNPROCESSABLE_ENTITY, "body must be a JSON object"))?;
    let Some(id) = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
    else {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "id is required: the server request's own id",
        ));
    };
    let Some(result) = value.get("result").cloned().filter(Value::is_object) else {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "result is required: the answer object the card sends back",
        ));
    };
    if !hub().answer(&bot, &turn_id, id, result) {
        return Err(refused(
            StatusCode::CONFLICT,
            "request_not_waiting",
            format!("{id} is not waiting for an answer on turn {turn_id} — it was answered, withdrawn, or never existed"),
        ));
    }
    Ok(Json(json!({
        "bot": bot,
        "turn_id": turn_id,
        "id": id,
        "answered": true,
    })))
}

/// `POST /v1/bots/{bot}/messages/{turn_id}/steer` — the owner's words while a turn is **running**.
///
/// The body is `{"text": …}`. What happens to it depends on what the driver can do, and the route is
/// honest about which happened:
///
/// * **the driver queues a second prompt** (`Capabilities::session_steer`) — the words go into the
///   live session as a second `session/prompt`, ACP v1's only mid-turn channel, written as a `user`
///   row at the point they were sent. The answer is
///   `202 {"steered": true, "message_id", "at"}` once the turn has both written the row and handed it
///   to the driver — a `200`-style "accepted, maybe later" would be the silent drop this route
///   exists to prevent;
/// * **the driver does not** — the host keeps them: the row is written at once, the answer is
///   `202 {"steered": false, "queued": true, "position": n, "at"}`, and the message fires as the
///   next turn in the same conversation when this one ends, success or failure. Nothing is refused
///   for want of a steering primitive.
///
/// `steered` keeps its old meaning: `true` means the words are in the running turn. `queued` and
/// `position` are additive — a client that has never heard of them still gets a `202`, the owner's
/// row in the transcript, and `at` to place it.
///
/// Refusals, each with the sentence an app can show:
///
/// * `404` — no turn is running (it already ended, which is not a failure);
/// * `409` — a turn is running but it is not this one;
/// * `409` — the turn ended between the request and the delivery;
/// * `429 queue_full` — this conversation already has [`MAX_QUEUED`] messages waiting behind the
///   turn. The sentence names the bound and the position the message would have taken;
/// * `501 steer_unsupported` — this slot is not one an app can queue onto (a routine's turn, a room
///   turn, a compaction). Nothing is dropped and the answer says exactly that.
pub async fn steer_turn(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((bot, turn_id)): Path<(String, String)>,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if !valid_bot(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if !binding::has_binding_file(&st.home, &bot) {
        return Err(bad(StatusCode::NOT_FOUND, "not found"));
    }
    let value: Value = serde_json::from_slice(&body)
        .map_err(|_| bad(StatusCode::UNPROCESSABLE_ENTITY, "body must be a JSON object"))?;
    let text = match value.get("text").and_then(Value::as_str) {
        Some(text) if !text.trim().is_empty() => text.trim().to_string(),
        _ => return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "text is required")),
    };
    if text.chars().count() > 8_000 {
        return Err(bad(
            StatusCode::PAYLOAD_TOO_LARGE,
            "a correction is longer than 8000 characters",
        ));
    }
    let card = value.get("card").and_then(Value::as_bool).unwrap_or(false);

    // One decision, taken under the slot's own lock: into the live turn, or onto the host's queue —
    // or refused, with the reason the HTTP answer names.
    let hand = if card {
        hub().hand_steer_card(&st.store, &bot, &turn_id, text.clone(), true)
    } else {
        hub().hand_steer(&st.store, &bot, &turn_id, text.clone())
    };
    match take_mid_turn(&bot, &turn_id, &text, hand).await? {
        MidTurn::Answered(answer) => Ok((StatusCode::ACCEPTED, Json(answer))),
        MidTurn::Retry(SteerRefused::NotRunning) => Err(refused(
            StatusCode::NOT_FOUND,
            "no_running_turn",
            format!("{bot} is not answering a turn — there is nothing to steer"),
        )),
        MidTurn::Retry(SteerRefused::WrongTurn(running)) => Err(refused(
            StatusCode::CONFLICT,
            "turn_mismatch",
            format!("{bot} is answering turn {running}, not {turn_id}"),
        )),
        MidTurn::Retry(_) => Err(refused(
            StatusCode::CONFLICT,
            "turn_ended",
            format!("{bot} stopped answering before the correction reached the session"),
        )),
    }
}

/// How a mid-turn message was taken, and what the route should answer.
enum MidTurn {
    Answered(Value),
    /// The turn ended between the slot read and the hand-over, and the refusal says how. The
    /// caller may claim the slot and start a fresh turn; the words were not written anywhere.
    Retry(SteerRefused),
}

/// Take one mid-turn message from the hub's decision to the HTTP answer. Shared by the explicit
/// steer route and by `POST …/messages` (a send during a turn), so the two cannot answer
/// differently about the same act. Refusals that mean "the slot moved" come back as
/// [`MidTurn::Retry`] rather than an error: the caller knows whether it can start a turn instead.
async fn take_mid_turn(
    bot: &str,
    turn_id: &str,
    text: &str,
    hand: Result<SteerHand, SteerRefused>,
) -> Result<MidTurn, (StatusCode, Json<Value>)> {
    let steer = match hand {
        Ok(SteerHand::Direct(steer)) => steer,
        Ok(SteerHand::Queued { position, at }) => {
            return Ok(MidTurn::Answered(json!({
                "bot": bot, "turn_id": turn_id,
                "status": "queued",
                // Additive, and deliberately so: `steered` keeps its old meaning, and a client that
                // has never heard of `queued` still gets a 202 it can show.
                "steered": false, "queued": true, "position": position,
                "text": text, "at": at,
            })))
        }
        Err(
            refused @ (SteerRefused::NotRunning
            | SteerRefused::WrongTurn(_)
            | SteerRefused::Ended),
        ) => return Ok(MidTurn::Retry(refused)),
        Err(SteerRefused::Full(queued)) => {
            return Err(refused(
                StatusCode::TOO_MANY_REQUESTS,
                "queue_full",
                format!(
                    "{bot} already has {queued} mid-turn messages waiting behind the turn it is \
                     answering, which is the limit of {MAX_QUEUED}; this one would have been number \
                     {}. Wait for the turn to finish, or cancel it and send.",
                    queued + 1
                ),
            ))
        }
        Err(SteerRefused::Unsupported) => {
            return Err(refused(
                StatusCode::NOT_IMPLEMENTED,
                "steer_unsupported",
                format!(
                    "turn {turn_id} cannot take a mid-turn message: no app is watching it to hold \
                     one — a scheduled, room or compaction turn. The correction was not dropped \
                     into the conversation; send it as the next message, or cancel this turn and \
                     resend."
                ),
            ));
        }
    };

    let (ack, wait) = tokio::sync::oneshot::channel();
    if steer.send(harness::Steer { text: text.to_string(), ack }).is_err() {
        return Ok(MidTurn::Retry(SteerRefused::Ended));
    }
    // The turn polls its channel every `harness::CANCEL_POLL`; this waits a little longer than one
    // poll plus a write, and never blocks the request on the model's own answer.
    match tokio::time::timeout(std::time::Duration::from_secs(5), wait).await {
        Ok(Ok(harness::SteerAck::Recorded { at })) => Ok(MidTurn::Answered(json!({
            "bot": bot, "turn_id": turn_id,
            "status": "steered", "steered": true, "text": text, "at": at,
        }))),
        Ok(Ok(harness::SteerAck::Failed(why))) => Err(refused(
            StatusCode::BAD_GATEWAY,
            "steer_failed",
            format!("the harness refused the correction: {why}"),
        )),
        Ok(Err(_)) => Ok(MidTurn::Retry(SteerRefused::Ended)),
        Err(_) => Err(refused(
            StatusCode::GATEWAY_TIMEOUT,
            "steer_timeout",
            "the running turn did not take the correction within 5s; it was not recorded",
        )),
    }
}

/// `GET /v1/bots/{bot}/messages` — the harness bot's transcript, paged.
///
/// The same three names a `session.history` reply carries (`messages`, `cursor`, `total`), so a
/// client that pages one can page the other; `cursor` is the oldest id on the page, or `null` when
/// the page reaches the beginning.
#[derive(Deserialize)]
pub struct PageQuery {
    #[serde(default)]
    pub before: Option<i64>,
    #[serde(default)]
    pub limit: Option<i64>,
}

/// One stored row, as both the transcript route and the event stream answer it.
///
/// The two shapes are one function so an open chat cannot draw a row from the stream that differs
/// from the same row after a re-read: `kind` says whether this is an ordinary chat row or one bot
/// addressing another, and a bot row carries the participants beside it. `queued` is the owner's
/// mid-turn message and is only ever added, never repeated.
pub(crate) fn message_json(row: &HarnessRow, queued: Option<&usize>) -> Value {
    let mut out = json!({
        "id": row.id, "role": row.role, "text": row.content,
        "at": row.timestamp, "session_id": row.session_id, "turn_id": row.turn_id,
        "kind": row.kind,
    });
    if row.kind == crate::store::KIND_BOT_MESSAGE {
        out["bot_message"] = json!({
            "from": row.bot_from, "to": row.bot_to,
            "direction": row.bot_direction, "text": row.bot_text, "reply": row.bot_reply,
        });
    }
    if row.kind == crate::store::KIND_ROUTINE {
        // A routine's prompt is the bot's own instructions, not the owner's words: the transcript
        // route leaves it out of `messages` (`prompt_hidden` says it was there), and a reader that
        // still asks for the row gets the same marker.
        out["prompt_hidden"] = json!(true);
    }
    if let Some(position) = queued {
        // Additive: a reader that has never heard of `queued` draws an ordinary message.
        out["queued"] = json!(position);
    }
    out
}

/// Publish a stored bot-message row on its bot's stream.
///
/// A bot message is not a turn: there is no `message.start`, no delta and no completion, because
/// nothing is being generated. One frame, named `bot.message`, carrying the row exactly as
/// `GET …/messages` would answer it — a chat that is open appends it where it belongs, and one that
/// is closed reads it with the transcript on the next open.
pub(crate) fn publish_bot_message(bot: &str, row: &HarnessRow) {
    hub().publish(bot, "bot.message", &message_json(row, None));
}

/// Publish one reaction change on the bot's stream.
///
/// The stream is how the other device hears about it while the conversation is open: one frame named
/// `reaction.updated`, carrying the same four facts the HTTP read answers with. A client that was
/// closed reads them with `GET /v1/reactions` on its next open.
pub(crate) fn publish_reaction(bot: &str, session: &str, message: &str, emoji: Option<&str>, by: &str) {
    let payload = json!({
        "bot": bot,
        "session": session,
        "message": message,
        "emoji": emoji,
        "by": by,
    });
    hub().publish(bot, "reaction.updated", &payload);
}

pub async fn get_messages(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
    Query(page): Query<PageQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if !valid_bot(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if !binding::has_binding_file(&st.home, &bot) {
        return Err(bad(StatusCode::NOT_FOUND, "no such bot"));
    }
    let limit = page.limit.unwrap_or(50).clamp(1, 200);
    // Reading the transcript is how a conversation is opened; that is the owner about to type. The
    // same free moment the events dial uses — see `prewarm_in_background`.
    prewarm_in_background(&st, &bot);
    let rows: Vec<HarnessRow> = st.store.harness_page(&bot, page.before, limit);
    let session_id = st
        .store
        .conversation_current(&bot)
        .map(|conversation| conversation.id)
        .unwrap_or_else(|| transcript_session(&bot));
    let cursor = rows.first().map(|r| r.id);
    // A message the owner sent while a turn was running on a driver that cannot take one mid-turn is
    // already a row here. The queue is what says it has not been said to the model yet, and where it
    // stands; the mark disappears the moment it fires, so it cannot outlive the wait it describes.
    let waiting = hub().queued_positions(&bot);
    // `harness_page` already leaves a routine's prompt row out (`Store::KIND_ROUTINE`: it is the
    // bot's own instructions, not words anyone in the chat said); `prompt_hidden` says one exists
    // in this conversation, so a reader can tell a run that said nothing from one that never ran.
    let messages: Vec<Value> = rows
        .into_iter()
        .map(|r| message_json(&r, waiting.get(&r.id)))
        .collect();
    Ok(Json(json!({
        "bot": bot,
        "session_id": session_id,
        "total": st.store.harness_total(&bot),
        "cursor": cursor,
        "messages": messages,
        "prompt_hidden": st.store.has_routine_prompt(&bot, &session_id),
    })))
}

/// `GET /v1/bots/{bot}/events` — the turn stream.
///
/// Server-sent events, one `event:` name per contract line: `message.start`, `turn.stage`,
/// `message.delta`, `message.thought`, `tool.update`, `approval`, `message.done`, `cancel`,
/// `error`, `turn.idle` — every frame numbered (`id:`) so the next dial can resume from
/// `Last-Event-ID`.
///
/// **Subscribing before sending is now a habit, not a requirement.** A subscriber that connects
/// after a turn has started is handed the turn from its `message.start` (and every delta since),
/// then the live frames; one that reconnects with `Last-Event-ID: N` is handed everything after N.
/// When the requested range has already rolled out of the bot's ring the stream says so with a
/// `replay.gap` frame — never a silently short turn — and `GET …/messages` is the durable copy.
///
/// **The head goes out first, and the first body byte with it.** A stream is not a turn: the status
/// line and the headers are written the moment the route runs, and the body's first write is a
/// keepalive comment that is emitted before anything else can hold it up — before the replay, before
/// the first frame, and with no turn in flight at all. That is what makes the dial instant, and it
/// is why this handler contains no `await` on a turn: a route that waits for its first frame makes
/// every open wait for the model, and the owner reads 10 s of that as a broken app.
///
/// An idle stream then carries a comment line every [`EVENT_HEARTBEAT`] seconds, so a client can
/// tell "quiet" from "dead" without re-dialling, and a proxy cannot time the stream out.
pub async fn events(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if !valid_bot(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    // An id that is not a number is not an id: the client is treated as if it offered none, which
    // is the same treatment an id from a previous process gets (`TurnHub::replay`).
    let last_id = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());
    // The app dials this stream when it opens a conversation — seconds before the owner has typed
    // anything. That is the one moment a child and a session can be opened for free, so the turn
    // that follows starts at `session/prompt` instead of paying `spawn` + `initialize` +
    // `session/new` (measured on the live host: 0 ms warm, 3.5–15 s cold). It cannot delay the
    // dial: the work is a task, the answer is a log line, and a turn never requires it.
    prewarm_in_background(&st, &bot);
    // Subscribe **first**, snapshot **second**. The receiver therefore holds every frame published
    // while the ring was being read; the overlap between the two is dropped by id in the stream.
    let receiver = hub().channel(&bot).subscribe();
    let replay = hub().replay(&bot, last_id);
    let stream = event_stream(bot, receiver, replay, heartbeat());
    // The head is written from a stream that has already been handed its first line, so the
    // response is complete before this function returns. No turn is awaited here and none may be:
    // that is the difference between a 2 ms dial and a 10 s one.
    //
    // No `KeepAlive` layer either. It is a second timer writing an empty comment on its own clock,
    // and two writers with one contract is how a stream ends up with comments at 5 s *and* at 10 s
    // and nobody able to say which interval the client is relying on. The stream owns the
    // heartbeat, at `heartbeat()`, measured from the last thing it wrote.
    Ok(Sse::new(stream).into_response())
}

/// One `Frame` on the wire: its name, its id and its payload.
fn frame_event(frame: Frame) -> SseEvent {
    SseEvent::default()
        .event(frame.name)
        .id(frame.id.to_string())
        .data(frame.payload)
}

/// Map the broadcast receiver (a sync `recv`) onto the async stream SSE wants, after the replay.
///
/// Order is the contract: **the opening keepalive**, then `replay.gap` (when the buffer had rolled
/// over), then the buffered frames oldest-first, then the live ones — filtered to `id >= from` so a
/// frame that was in both the snapshot and the receiver's queue is delivered once, and with a
/// comment whenever `every` has passed with nothing sent.
///
/// The opening comment is the first thing written on *every* stream, idle or busy. It is what a
/// client's "the dial opened" milestone is measured against (`URLSession.bytes` does not answer
/// until the first body byte arrives), so a stream that only speaks when it has a frame makes every
/// open take as long as the first keepalive tick — ten seconds of an app that looks hung for no
/// reason the owner can see.
///
/// A lagged subscriber skips forward (the frames it missed are in the ring, and the next dial asks
/// for them by id); a closed channel ends the stream, and the client re-subscribes with its
/// `Last-Event-ID`.
fn event_stream(
    bot: String,
    mut receiver: tokio::sync::broadcast::Receiver<Frame>,
    replay: Replay,
    every: std::time::Duration,
) -> futures_util::stream::BoxStream<'static, Result<SseEvent, Infallible>> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<SseEvent, Infallible>>();
    tokio::spawn(async move {
        // First body byte, unconditionally: the head is already written by the time this runs, and
        // a stream that has written nothing yet is a stream the client cannot call open.
        if tx.send(Ok(heartbeat_line())).is_err() {
            return;
        }
        if let Some(gap) = replay.gap {
            // Not an error and not a past-tense transcript: a statement of what this client did not
            // see, so a reader can fetch it (`GET /v1/bots/{bot}/messages`) instead of showing a
            // turn that began mid-sentence.
            let payload = json!({
                "bot": bot,
                "from": gap.from,
                "oldest": gap.oldest,
                "detail": format!(
                    "events {}..{} were published before this subscriber attached and have rolled \
                     out of the {} frame buffer; GET /v1/bots/{bot}/messages has the transcript",
                    gap.from,
                    gap.oldest.saturating_sub(1),
                    EVENT_RING_FRAMES
                ),
            });
            let event = SseEvent::default().event("replay.gap").data(payload.to_string());
            if tx.send(Ok(event)).is_err() {
                return;
            }
        }
        // Where the live frames pick up: after the last replayed frame. A frame that is in both the
        // snapshot and the receiver's queue (it was published while the ring was being read) is
        // therefore delivered once — by the snapshot.
        let from = replay
            .frames
            .last()
            .map(|frame| frame.id + 1)
            .unwrap_or(replay.from);
        for frame in replay.frames {
            if tx.send(Ok(frame_event(frame))).is_err() {
                return;
            }
        }
        // Silence, measured from the last thing written rather than from a fixed ticker: a turn that
        // is streaming deltas is never interrupted by a comment, and a stream with nothing to say
        // writes one the moment `every` has elapsed.
        let mut due = tokio::time::Instant::now() + every;
        loop {
            tokio::select! {
                received = receiver.recv() => match received {
                    Ok(frame) => {
                        // Already delivered in the snapshot.
                        if frame.id < from {
                            continue;
                        }
                        if tx.send(Ok(frame_event(frame))).is_err() {
                            return;
                        }
                        due = tokio::time::Instant::now() + every;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                },
                _ = tokio::time::sleep_until(due) => {
                    if tx.send(Ok(heartbeat_line())).is_err() {
                        return;
                    }
                    due = tokio::time::Instant::now() + every;
                }
            }
        }
    });
    tokio_stream_from(rx)
}

/// Bridge an unbounded channel into a boxed stream (no `tokio-stream` dependency: `futures_util`
/// is already here).
fn tokio_stream_from(
    mut rx: tokio::sync::mpsc::UnboundedReceiver<Result<SseEvent, Infallible>>,
) -> futures_util::stream::BoxStream<'static, Result<SseEvent, Infallible>> {
    use futures_util::stream::StreamExt as _;
    futures_util::stream::poll_fn(move |cx| match rx.poll_recv(cx) {
        std::task::Poll::Ready(Some(item)) => std::task::Poll::Ready(Some(item)),
        std::task::Poll::Ready(None) => std::task::Poll::Ready(None),
        std::task::Poll::Pending => std::task::Poll::Pending,
    })
    .boxed()
}

/// `GET /v1/bots/{bot}/turn` — whether a turn is running, and which. The heartbeat a client can
/// poll instead of holding an SSE socket.
#[derive(Serialize)]
pub struct TurnStatus {
    pub bot: String,
    pub turn_id: Option<String>,
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<f64>,
    /// What the running turn has said so far (capped at [`PARTIAL_CAP`]). Present only while a turn
    /// runs: an idle bot's answer belongs to the transcript, not to this gauge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// `DELETE /v1/bots/{bot}/queue/{row}` — cancel a message that has not been sent to the model yet.
pub async fn delete_queued(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((bot, row)): Path<(String, i64)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if !valid_bot(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if hub().remove_queued(&bot, row) {
        st.store.delete_queued_message(&bot, row);
        Ok(Json(json!({"bot": bot, "row": row, "removed": true})))
    } else {
        Err(bad(StatusCode::CONFLICT, "that message is no longer queued"))
    }
}

/// `POST /v1/bots/{bot}/queue/{row}/send-now` — promote a waiting message and stop the current
/// turn so it fires next. The turn loop answers the promoted row; the client sees the usual frames.
pub async fn send_queued_now(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((bot, row)): Path<(String, i64)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if !valid_bot(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if !hub().promote_queued(&bot, row) {
        return Err(bad(StatusCode::CONFLICT, "that message is no longer queued"));
    }
    let mut reply = stop_reply(&bot, None).await?.0;
    if let Some(object) = reply.as_object_mut() {
        object.insert("promoted".to_string(), json!(row));
    }
    Ok(Json(reply))
}

pub async fn turn_status(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<TurnStatus>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if !valid_bot(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if !binding::has_binding_file(&st.home, &bot) {
        return Err(bad(StatusCode::NOT_FOUND, "not found"));
    }
    let running = hub().running_turn(&bot);
    let text = hub().live_partial(&bot).map(|(_, text)| text).filter(|t| !t.is_empty());
    Ok(Json(TurnStatus {
        bot,
        turn_id: running.as_ref().map(|(id, _, _)| id.clone()),
        running: running.is_some(),
        started_at: running.map(|(_, _, started)| started),
        text,
    }))
}

/// Claim the bot's slot for work that is not a user message but *is* a turn on the same child — a
/// compaction's summarising turn (`conversation::compress`). `None` means a turn is already running.
///
/// The caller holds the slot with a guard that releases it; the switch and handle are passed into
/// the summarising turn's [`harness::TurnContext`], so a Stop aimed at the bot during a compaction
/// ends that child too rather than waiting for the compaction ceiling.
pub(crate) fn claim_slot(
    bot: &str,
    turn_id: &str,
    conversation_id: &str,
) -> Option<(harness::CancelFlag, harness::TurnHandle)> {
    hub()
        .claim(bot, turn_id, false, false, conversation_id)
        .map(|claimed| (claimed.cancel, claimed.handle))
}

/// Claim a bot's slot for the web app's turn, handing back the two things a Stop needs.
///
/// The web page used to keep its turn only in its own registry, so a Stop addressed to the bot
/// could not see it. Registering it in the same hub as every other turn is what makes "one bot,
/// one running turn" true across surfaces — and what lets either surface stop the other.
pub(crate) fn claim_web(
    bot: &str,
    turn_id: &str,
    conversation_id: &str,
) -> Option<(harness::CancelFlag, harness::TurnHandle)> {
    hub()
        .claim(bot, turn_id, false, false, conversation_id)
        .map(|claimed| (claimed.cancel, claimed.handle))
}

/// Release a slot claimed by [`claim_slot`]. Only for callers that hold it without a spawned turn.
pub(crate) fn release_slot(bot: &str) {
    hub().release(bot);
}

/// Whether this bot is answering a turn right now — the roster's `answering` field, and the one
/// question a delete, an edit or a second send asks. One authority: the hub's own record, never a
/// timer.
pub fn is_running(bot: &str) -> bool {
    hub().running_turn(bot).is_some()
}

/// The turn id in flight for this bot, if any — the same authority as [`is_running`], for a route
/// that refuses an edit or a delete and wants to name the turn it is refusing on.
pub fn running_turn(bot: &str) -> Option<String> {
    hub().running_turn(bot).map(|(id, _, _)| id)
}

/// Announce one turn's end on the **app** event channel, whatever surface ran it.
///
/// The harness route published `turn.idle` from its own endings only; a turn started in the web
/// composer (or a compaction) claimed the same slot and released it silently, so an app watching
/// the stream never learned those turns were over. One shape, one place, so every ending says the
/// same thing — and the ring records the terminal state a reconnecting client is owed.
pub(crate) fn publish_turn_idle(bot: &str, turn_id: &str) {
    hub().publish(bot, "turn.idle", &json!({"bot": bot, "turn_id": turn_id}));
}

// ---------------------------------------------------------------------------------------------
// A routine's turn: the same turn a send makes, fired by the scheduler
// ---------------------------------------------------------------------------------------------

/// Why a routine's (or a room's) fire was refused.
///
/// `Busy` is the bot's turn slot already taken: the caller may queue the fire for when that turn
/// ends, which is what the routines scheduler does. `Refused` is everything else — a disabled bot,
/// no harness binding — and is final.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FireRefusal {
    Busy(String),
    Refused(String),
}

impl FireRefusal {
    /// The one sentence a caller records or prints.
    pub(crate) fn sentence(&self) -> &str {
        match self {
            Self::Busy(sentence) | Self::Refused(sentence) => sentence,
        }
    }

    pub(crate) fn is_busy(&self) -> bool {
        matches!(self, Self::Busy(_))
    }
}

/// Fire one turn at a bot's harness with the routine's prompt — the turn
/// `POST /v1/bots/{bot}/messages` spawns, minus the HTTP surface: the same slot claim (so a
/// routine never stacks a second turn on a bot that is answering), the same owner channel, the
/// same conversation. Its `user` row is tagged `routine` so the transcript shows the report and
/// not the instructions the bot was handed.
///
/// "The same conversation" is the bot's **chat** conversation, which is right for a routine (its
/// work belongs in the thread the owner reads) and wrong for a room (a group chat's words belong to
/// the room): [`fire_room_turn`] is the same turn in a conversation of the room's own.
///
/// `Ok` is the turn id to watch (`turn_outcome`); `Err` is the sentence the caller records in the
/// routine's history — a bot that is disabled, not harness-backed, or already answering (the last
/// one is [`FireRefusal::Busy`], which the scheduler queues instead of losing the window).
pub(crate) fn fire_routine_turn(
    st: Arc<AppState>,
    bot: &str,
    prompt: &str,
) -> Result<RoutineFire, FireRefusal> {
    if !valid_bot(bot) {
        return Err(FireRefusal::Refused(format!(
            "`{bot}` is not a bot name this host can use"
        )));
    }
    if disabled(&st, bot) {
        return Err(FireRefusal::Refused(format!(
            "{bot} is disabled — its routines are paused"
        )));
    }
    if !binding::has_binding_file(&st.home, bot) {
        return Err(FireRefusal::Refused(format!(
            "{bot} does not run on this host's harness: a host routine can only fire at a bot \
             the host itself runs"
        )));
    }
    let conversation = st.store.conversation_ensure(bot);
    claim_and_spawn(
        st,
        bot,
        prompt,
        &conversation.id,
        format!("{bot} is already answering a turn"),
        crate::prompt::Platform::Routine,
        true,
    )
}

/// Fire one turn at a bot's harness in **the room's own conversation** for that member.
///
/// The same turn [`fire_routine_turn`] fires — the slot claim, the headless owner channel, the
/// whole-turn ceiling — in the conversation `rooms_host` resolved for `(room, member)` instead of the
/// bot's chat. That difference is the whole point: a room turn used to call `conversation_ensure`,
/// so a line a bot wrote in a group chat was written into the transcript its direct chat draws.
///
/// The conversation is passed in, never looked up by name: the caller has already minted or found the
/// archived row that cannot take the current slot (`Store::room_conversation_ensure`), and a second
/// lookup here could only disagree with it.
pub(crate) async fn fire_room_turn(
    st: Arc<AppState>,
    bot: &str,
    prompt: &str,
    conversation: &Conversation,
) -> Result<RoutineFire, FireRefusal> {
    if !valid_bot(bot) {
        return Err(FireRefusal::Refused(format!(
            "`{bot}` is not a bot name this host can use"
        )));
    }
    if disabled(&st, bot) {
        return Err(FireRefusal::Refused(format!(
            "{bot} is disabled, so it cannot answer in a room"
        )));
    }
    if !binding::has_binding_file(&st.home, bot) {
        return Err(FireRefusal::Refused(format!(
            "{bot} does not run on this host's harness: a room can only ask a bot the host \
             itself runs"
        )));
    }
    claim_and_spawn(
        st,
        bot,
        prompt,
        &conversation.id,
        format!("{bot} is already answering a turn"),
        crate::prompt::Platform::App,
        false,
    )
}

/// Claim `bot`'s slot for one turn in `conversation_id`, spawn `drive_turn` on it, and hand back the
/// watcher. Shared by the routine and room fires so the two cannot claim, mark headless or spawn
/// differently — the only thing either varies is which conversation the words land in.
///
/// `busy` is the sentence a caller records when the bot is already answering; the two callers phrase
/// it for their own audience (a routine's history, a room's system line).
fn claim_and_spawn(
    st: Arc<AppState>,
    bot: &str,
    prompt: &str,
    conversation_id: &str,
    busy: String,
    platform: crate::prompt::Platform,
    routine: bool,
) -> Result<RoutineFire, FireRefusal> {
    // Before the claim and the spawn: see `RoutineFire` — a frame published before this receiver
    // exists is a frame this watcher will never see.
    let receiver = hub().channel(bot).subscribe();
    let turn_id = format!("turn-{}", crate::auth::random_token(12));
    // Not queueable: a routine's or a room's turn has no app watching it, so a correction aimed at it
    // is answered with the 501 sentence rather than parked where nothing would fire it.
    let Some(claimed) = hub().claim(bot, &turn_id, false, false, conversation_id) else {
        return Err(FireRefusal::Busy(busy));
    };
    // No owner stream: these turns fire with nobody watching, so an approval request must not wait
    // for an app that is not there. `headless` is what tells the harness to answer it itself.
    tokio::spawn(drive_turn(
        st,
        TurnInput {
            bot: bot.to_string(),
            turn_id: turn_id.clone(),
            text: prompt.to_string(),
            cancel: claimed.cancel,
            handle: claimed.handle,
            owner: claimed.owner,
            headless: true,
            steered: claimed.steered,
            conversation_id: conversation_id.to_string(),
            user_row: None,
            zone: None,
            platform,
            routine,
            card: false,
        },
    ));
    Ok(RoutineFire { turn_id, receiver })
}

/// A routine's turn, fired and **not yet waited on**: the id to answer with, and the live frame
/// stream for it.
///
/// The receiver is taken *before* the turn is spawned. A broadcast channel keeps nothing for a
/// subscriber that arrives late, and a routine's turn can answer in well under a second — so a
/// watcher that subscribed after the fire would wait out the whole ceiling and record a timeout on
/// a turn that succeeded. Subscribing first is what makes the outcome racy-free rather than lucky.
pub(crate) struct RoutineFire {
    pub turn_id: String,
    receiver: tokio::sync::broadcast::Receiver<Frame>,
}

impl RoutineFire {
    /// Wait for this turn to end and answer `(status, detail)`: `("ok", "")` on a turn that
    /// answered, `("error", message)` on one that failed, timed out, was cancelled or said nothing.
    ///
    /// Frames for any other turn are skipped, so a receiver that also holds the tail of an earlier
    /// turn still answers about this one. The ceiling is the harness's own whole-turn timeout, plus
    /// the init/session steps, plus one minute of slack — the same bound `drive_turn` enforces, so
    /// this cannot outwait a turn that is itself bounded.
    pub(crate) async fn outcome(self) -> (String, String) {
        let (status, detail, _) = self.outcome_with_text().await;
        (status, detail)
    }

    /// [`RoutineFire::outcome`], with the text `message.done` carried. A room needs the words, not
    /// just the fact that the turn ended: the answer becomes the bot's line in the room's log, and
    /// reading it here means it is exactly what the turn published rather than a second guess from
    /// the transcript. `None` when the turn failed or said nothing.
    pub(crate) async fn outcome_with_text(mut self) -> (String, String, Option<String>) {
        let turn_id = self.turn_id.clone();
        // Waits for the turn's own ceiling plus the steps that open a session, so it can never be
        // the thing that ends a turn the harness is still running.
        let ceiling = harness::turn_ceiling() + harness::INIT_TIMEOUT + harness::SESSION_TIMEOUT
            + std::time::Duration::from_secs(60);
        let deadline = tokio::time::Instant::now() + ceiling;
        loop {
            let frame = match tokio::time::timeout_at(deadline, self.receiver.recv()).await {
                Ok(Ok(frame)) => frame,
                Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                    return (
                        "error".to_string(),
                        "the turn stream closed without an answer".to_string(),
                        None,
                    );
                }
                Err(_) => {
                    return (
                        "error".to_string(),
                        format!(
                            "the turn did not end within {}s — recorded as a failure",
                            ceiling.as_secs()
                        ),
                        None,
                    );
                }
            };
            if frame.name != "message.done" && frame.name != "error" {
                continue;
            }
            let payload: Value = serde_json::from_str(&frame.payload).unwrap_or(Value::Null);
            if payload.get("turn_id").and_then(Value::as_str) != Some(turn_id.as_str()) {
                continue;
            }
            return match frame.name.as_str() {
                "error" => (
                    "error".to_string(),
                    payload
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("the turn failed")
                        .to_string(),
                    None,
                ),
                _ => (
                    "ok".to_string(),
                    String::new(),
                    payload.get("text").and_then(Value::as_str).map(str::to_string),
                ),
            };
        }
    }

}

/// Forget the daemon-side state a deleted bot leaves behind: the legacy `documents` row a pre-conversation
/// build kept its ACP session id in, and the card snapshots recorded under its transcript session.
/// Rows keyed by the bot itself — the transcript and the conversations — are `Store::forget_bot`'s; these
/// two are keyed by a session id, which is why the key formats live here rather than in a caller.
pub(crate) fn forget_transcript(store: &Store, bot: &str) {
    store.forget_doc(&harness_session_key(bot));
    store.forget_cards(&transcript_session(bot));
}

/// The hub, exposed for the integration test that must watch a turn end before it asserts.
#[cfg(test)]
pub(crate) fn test_hub() -> &'static TurnHub {
    hub()
}

/// Test seam: release **one** bot's slot — the one this test took.
///
/// There is deliberately no "clear every slot" seam any more: the hub is **process-global** and the
/// tests run in parallel, so a global clear frees a turn another test is holding. That is how a
/// reset test came to see `409 turn_running` from a slot none of its own tests had taken, and how a
/// steer test could lose its claim halfway through.
#[cfg(test)]
pub(crate) fn release_for_tests(bot: &str) {
    if let Ok(mut running) = hub().running.lock() {
        running.remove(bot);
    }
}

/// Test seam: claim a bot's turn slot without spawning anything, so a test can hold a bot in the
/// "answering" state the edit and delete routes refuse on. Returns the turn id, or `None` when the
/// slot was already taken. Not queueable: this is the routine/compaction shape.
#[cfg(test)]
pub(crate) fn claim_for_tests(bot: &str, turn_id: &str) -> Option<String> {
    hub().claim(bot, turn_id, false, false, &transcript_session(bot))
        .map(|_| turn_id.to_string())
}

/// Test seam: claim a bot's turn slot as a **steerable** one, returning the end of the steer channel
/// so a test can prove a correction reaches the turn that is actually running.
#[cfg(test)]
pub(crate) fn claim_steerable_for_tests(
    bot: &str,
    turn_id: &str,
) -> Option<(String, harness::SteerReceiver)> {
    hub()
        .claim(bot, turn_id, true, true, &transcript_session(bot))
        .map(|claimed| (turn_id.to_string(), claimed.steered))
}

/// Test seam: claim the slot exactly as `post_message` does for a driver that cannot steer — an app
/// is watching, so a mid-turn message is queued rather than refused.
#[cfg(test)]
pub(crate) fn claim_queueable_for_tests(bot: &str, turn_id: &str) -> Option<String> {
    hub().claim(bot, turn_id, false, true, &transcript_session(bot))
        .map(|_| turn_id.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{RateLimiter, Tickets};
    use crate::pairing::Pairing;
    use crate::test_support::scratch;
    use futures_util::StreamExt as _;
    use std::path::Path;

    #[test]
    fn a_new_assistant_message_starts_a_new_paragraph() {
        // One message's chunks stay one paragraph: a model writes sentences across chunks.
        assert_eq!(assistant_message_separator(None, Some("m1")), "");
        assert_eq!(assistant_message_separator(Some("m1"), Some("m1")), "");
        // The next message is a new paragraph, which is what a blank line draws.
        assert_eq!(assistant_message_separator(Some("m1"), Some("m2")), "\n\n");
        // A driver that names no message keeps the shape it had: no invented boundary.
        assert_eq!(assistant_message_separator(Some("m1"), None), "");
        assert_eq!(assistant_message_separator(None, None), "");
    }

    #[test]
    fn the_assistant_message_id_is_read_from_the_raw_update() {
        // The shape `update_event` publishes: the raw ACP update under `update`.
        let event = json!({
            "type": "update", "kind": "agent_message_chunk", "text": "hi",
            "update": {"messageId": "m1"},
        });
        assert_eq!(assistant_message_id(&event), Some("m1"));
        // A driver that spells it snake_case is the same message.
        let snake = json!({"update": {"message_id": "m2"}});
        assert_eq!(assistant_message_id(&snake), Some("m2"));
        // No id, an empty id, or no update at all: no boundary to infer.
        assert_eq!(assistant_message_id(&json!({"update": {}})), None);
        assert_eq!(assistant_message_id(&json!({"update": {"messageId": ""}})), None);
        assert_eq!(assistant_message_id(&json!({"text": "hi"})), None);
    }

    fn state_on(dir: &Path) -> Arc<AppState> {
        Arc::new(AppState {
            store: crate::store::Store::open(&dir.join("bridge.db")).unwrap(),
            pairing: Pairing::new(600.0),
            accounts: crate::accounts::Accounts::new(),
            tickets: Tickets::new(30.0, 300.0),
            limiter: RateLimiter::new(30, 60.0),
            salt: "test-salt".to_string(),
            public_host: "localhost".to_string(),
            data_home: dir.join("engine"),
            local_computers: Default::default(),
            browsers: Default::default(),
            display_backend: crate::display_host::Backend::Host,
            // No desktop sidecar in this test's host: the routes answer 503 naming the
            // variable, which is exactly the standalone container's behaviour.
            desktop: None,
            reactions: crate::reactions::Registry::in_dir(dir),
            home: dir.to_path_buf(),
            attachments_dir: dir.join("attachments"),
            local_token: Arc::new(crate::local_token::LocalToken::from_value(
                "test-local-token",
                dir.join("local.token"),
            )),
            routines_host: crate::routines_host::RoutineStore::in_dir(dir),
            audit: Arc::new(crate::audit::AuditLog::in_dir(dir)),
        })
    }

    /// The local bearer `state_on`'s token accepts (see `test_support`).
    fn auth() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer test-local-token".parse().unwrap(),
        );
        headers
    }

    fn binding_for(home: &Path, bot: &str, json: &str) {
        let dir = crate::harness::binding::harness_home(home, bot);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(crate::harness::binding::BINDING_FILE), json).unwrap();
    }

    // ---- the lock -------------------------------------------------------------------------------

    // ---- the composer's gauge -------------------------------------------------------------------

    fn gauge_totals() -> crate::store::UsageTotals {
        crate::store::UsageTotals {
            turns: 3,
            input_tokens: 300_000,
            output_tokens: 200_000,
            total_tokens: 500_000,
            cost_usd: Some(0.01),
            priced_turns: 2,
        }
    }

    fn gauge_usage() -> harness::TurnUsage {
        harness::TurnUsage {
            input_tokens: 149_000,
            output_tokens: 114_000,
            total_tokens: 263_000,
            cost_usd: Some(0.004),
        }
    }

    #[test]
    fn the_usage_update_is_what_the_frame_calls_the_context() {
        // The engine said how full the window is: its `used` of `size` reaches the frame as
        // `context_used` / `context_max`, and the registry's window is not used.
        let frame = usage_frame(
            gauge_usage(),
            &gauge_totals(),
            Some((151_000, 1_048_576)),
            Some(200_000),
            Some("opencode-go/deepseek-v4.1-flash"),
        );
        assert_eq!(frame["context_used"], json!(151_000));
        assert_eq!(frame["context_max"], json!(1_048_576));
        // The spend row is untouched: it is the tooltip's, and the owner's row is not it.
        assert_eq!(frame["input_tokens"], json!(149_000));
        assert_eq!(frame["output_tokens"], json!(114_000));
        assert_eq!(frame["session_total_tokens"], json!(500_000));
        assert_eq!(frame["session_turns"], json!(3));
    }

    #[test]
    fn with_no_usage_update_the_frame_counts_the_prompt_and_never_the_spend() {
        // No `usage_update`: `context_used` is the prompt the engine was handed — 149k, not the
        // 263k that `input + output` produced and the owner complained about.
        let frame = usage_frame(
            gauge_usage(),
            &gauge_totals(),
            None,
            Some(1_048_576),
            Some("opencode-go/deepseek-v4.1-flash"),
        );
        assert_eq!(frame["context_used"], json!(149_000));
        assert_ne!(frame["context_used"], json!(263_000));
        assert_ne!(
            frame["context_used"],
            json!(149_000 + 114_000),
            "the generation is not the context"
        );
        assert_eq!(frame["context_max"], json!(1_048_576));
        // No window stated and no engine size: the count, and a null denominator rather than a guess.
        let bare = usage_frame(gauge_usage(), &gauge_totals(), None, None, None);
        assert_eq!(bare["context_used"], json!(149_000));
        assert!(bare["context_max"].is_null());
    }

    #[test]
    fn one_turn_per_bot_and_the_slot_back_when_it_ends() {
        let hub = TurnHub::new();
        assert!(hub.claim("aria", "t1", true, false, "harness-aria").is_some());
        let (running_id, _, _) = hub.running_turn("aria").expect("running");
        assert_eq!(running_id, "t1");
        assert!(hub.claim("aria", "t2", true, false, "harness-aria").is_none(), "the second send is refused");
        assert!(hub.claim("bruno", "t2", true, false, "harness-bruno").is_some(), "another bot has its own slot");
        hub.release("aria");
        assert!(hub.claim("aria", "t3", true, false, "harness-aria").is_some(), "the next send respawns");
    }

    #[test]
    fn an_answer_lands_only_on_the_turn_that_asked() {
        let hub = TurnHub::new();
        let claimed = hub.claim("aria", "t1", false, false, "harness-aria").expect("slot");
        attach_owner_stream(&claimed.owner, "aria");
        // A turn with nobody asking: every id is stale, and a stale answer is refused.
        assert!(!hub.answer("aria", "t1", "srq-000000000000", json!({ "choice": "once" })));
        // The wrong turn id — or a bot that is not running — is refused even for a live request.
        assert!(!hub.answer("aria", "t2", "srq-000000000000", json!({ "choice": "once" })));
        assert!(!hub.answer("bruno", "t1", "srq-000000000000", json!({ "choice": "once" })));
    }

    #[test]
    fn cancel_reaches_the_running_turn_by_id_and_only_by_id() {
        let hub = TurnHub::new();
        let claimed = hub.claim("aria", "t1", false, false, "harness-aria").unwrap();
        let cancel = claimed.cancel.clone();
        assert!(!cancel.cancelled());
        let (running_id, cancel_of_running, _) = hub.running_turn("aria").unwrap();
        assert_eq!(running_id, "t1");
        cancel_of_running.trigger();
        assert!(cancel.cancelled(), "the trigger lands on the turn's own flag");
    }

    // ---- Stop: addressed to the bot, and a real process-group ladder ---------------------------

    /// A real child in its own process group, the same way `AcpClient::spawn` starts a harness.
    /// `prefix` runs before the process announces itself (a stubborn stub sets `trap '' TERM`
    /// there); the marker is written only once the shell is past it, so a test never signals a
    /// shell that has not installed its trap yet — the race that made the SIGKILL test flaky.
    fn stub_client(dir: &std::path::Path, prefix: &str) -> Arc<harness::acp::AcpClient> {
        let ready = dir.join("ready");
        let _ = std::fs::remove_file(&ready);
        let script = format!(
            "{prefix} echo ready > '{}'; exec sleep 60",
            ready.display()
        );
        let client = Arc::new(
            harness::acp::AcpClient::spawn(
                "sh",
                &["-c".to_string(), script],
                &[],
                dir,
            )
            .expect("spawn a stub process"),
        );
        for _ in 0..200 {
            if ready.exists() {
                return client;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the stub shell never announced it was ready");
    }

    #[tokio::test]
    async fn the_harness_child_leads_its_own_process_group() {
        let dir = scratch("stop-pgid");
        let client = stub_client(&dir, "");
        let pid = client.pid().expect("pid");
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("proc stat");
        let after_comm = stat.rsplit_once(')').expect("comm").1;
        // Field 5 of `/proc/<pid>/stat` is pgrp; after the `)` it is the third token
        // (state, ppid, pgrp).
        let pgrp: i32 = after_comm
            .split_whitespace()
            .nth(2)
            .expect("pgrp")
            .parse()
            .expect("a number");
        assert_eq!(pgrp, pid as i32, "the child must lead a group whose id is its own pid");
        let _ = client.kill_group(std::time::Duration::from_millis(200)).await;
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn stop_with_no_running_turn_says_so_and_never_404s() {
        let dir = scratch("stop-idle");
        let st = state_on(&dir);
        binding_for(&st.home, "stopidle", r#"{"harness":"opencode"}"#);

        let reply = stop_turn(
            State(Arc::clone(&st)),
            auth(),
            axum::extract::Path("stopidle".to_string()),
        )
        .await
        .expect("an idle bot answers 200, not a 404");
        assert_eq!(reply.0["stopped"], json!(false));
        assert_eq!(reply.0["reason"], json!("no_running_turn"));
        assert!(
            reply.0["message"].as_str().unwrap_or("").contains("nothing to stop"),
            "the sentence says what happened: {}",
            reply.0
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn the_old_cancel_route_answers_idle_instead_of_404() {
        let dir = scratch("stop-idle-old");
        let st = state_on(&dir);
        binding_for(&st.home, "stopold", r#"{"harness":"opencode"}"#);

        let reply = cancel_turn(
            State(Arc::clone(&st)),
            auth(),
            axum::extract::Path(("stopold".to_string(), "turn-gone".to_string())),
        )
        .await
        .expect("a turn that already ended is not an error");
        assert_eq!(reply.0["cancelled"], json!(false));
        assert_eq!(reply.0["stopped"], json!(false));
        assert_eq!(reply.0["reason"], json!("no_running_turn"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn stop_with_a_running_turn_kills_the_process_group_without_a_turn_id() {
        let dir = scratch("stop-running");
        let st = state_on(&dir);
        binding_for(&st.home, "stoprun", r#"{"harness":"opencode"}"#);
        // Claim through the real hub API the routes use, then give it a real child.
        let claimed = hub()
            .claim("stoprun", "turn-running", false, false, "harness-stoprun")
            .expect("the slot was free");
        let client = stub_client(&dir, "");
        let pid = client.pid().expect("the stub has a pid");
        claimed.handle.attach(Arc::clone(&client), "");

        // The bot-addressed route: no turn id anywhere in the request.
        let reply = stop_turn(
            State(Arc::clone(&st)),
            auth(),
            axum::extract::Path("stoprun".to_string()),
        )
        .await
        .expect("stop answers");
        assert_eq!(reply.0["stopped"], json!(true), "{}", reply.0);
        assert_eq!(reply.0["exited"], json!(true), "{}", reply.0);
        assert_eq!(reply.0["pid"], json!(pid));
        assert_eq!(reply.0["forced"], json!(false), "a sleeping child leaves on SIGTERM: {}", reply.0);
        #[cfg(unix)]
        assert!(
            unsafe { libc::kill(pid as libc::pid_t, 0) } != 0,
            "the process group leader is gone"
        );

        release_for_tests("stoprun");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn the_ladder_reaches_sigkill_when_the_child_ignores_sigterm() {
        let dir = scratch("stop-stubborn");
        // A shell that ignores SIGTERM; its `sleep` inherits the ignored disposition across exec, so
        // asking politely does nothing and only SIGKILL ends the group.
        let client = stub_client(&dir, "trap '' TERM;");
        let pid = client.pid().expect("the stub has a pid");
        let handle = harness::TurnHandle::default();
        handle.attach(Arc::clone(&client), "");

        let report = handle.stop(std::time::Duration::from_millis(300)).await;
        assert!(report.was_running, "{report:?}");
        assert!(report.signalled, "{report:?}");
        assert!(report.forced, "SIGTERM was ignored, so the ladder must escalate: {report:?}");
        assert!(report.exited, "SIGKILL confirms the group is gone: {report:?}");
        #[cfg(unix)]
        assert!(
            unsafe { libc::kill(pid as libc::pid_t, 0) } != 0,
            "the stubborn process is gone"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn every_driver_entry_routes_to_the_same_stop_path() {
        let dir = scratch("stop-drivers");
        for driver in crate::harness::drivers::DRIVERS {
            let bot = format!("stopdrv-{}", driver.id);
            let hub = TurnHub::new();
            let claimed = hub
                .claim(&bot, "turn-1", false, false, "harness-driver")
                .expect("a fresh hub has the slot");
            let client = stub_client(&dir, "");
            claimed.handle.attach(Arc::clone(&client), "");
            let outcome = hub.stop(&bot, None).await;
            match outcome {
                StopOutcome::Stopped { report, .. } => assert!(
                    report.exited,
                    "{}: the same ladder ends every driver's process: {report:?}",
                    driver.id
                ),
                _ => panic!("{}: a claimed turn was not found", driver.id),
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    // ---- events ---------------------------------------------------------------------------------

    #[tokio::test]
    async fn published_events_reach_a_subscriber_numbered_and_named() {
        let hub = TurnHub::new();
        let mut rx = hub.channel("aria").subscribe();
        hub.publish("aria", "message.delta", &json!({"bot": "aria", "text": "hi"}));
        let frame = rx.recv().await.expect("the event");
        assert_eq!(frame.id, 1, "the first frame of a bot's stream is id 1");
        assert_eq!(frame.name, "message.delta");
        assert_eq!(frame.payload, r#"{"bot":"aria","text":"hi"}"#);
        // The next frame is numbered after it, so `Last-Event-ID: 1` means "after this one".
        hub.publish("aria", "message.done", &json!({}));
        let second = rx.recv().await.expect("the second event");
        assert_eq!(second.id, 2);
    }

    #[tokio::test]
    async fn events_are_per_bot() {
        let hub = TurnHub::new();
        let mut rx = hub.channel("bruno").subscribe();
        hub.publish("aria", "message.done", &json!({}));
        rx.try_recv().expect_err("another bot's events are not this bot's");
    }

    // ---- the stream's own words: a keepalive before anything else ---------------------------------

    /// Render one SSE event the way the socket would, so a test can tell a comment from a frame.
    async fn rendered(event: SseEvent) -> String {
        let body = Sse::new(futures_util::stream::iter(vec![Ok::<SseEvent, Infallible>(event)]))
            .into_response()
            .into_body();
        let bytes = axum::body::to_bytes(body, 4096).await.expect("the event's bytes");
        String::from_utf8_lossy(&bytes).to_string()
    }

    /// The 10-second dial: a client counts the stream as open when its first **body byte** arrives,
    /// so a stream that writes nothing until it has a frame — or until the first keepalive tick —
    /// makes every open wait that long. The first thing an idle stream writes is a comment, now.
    #[tokio::test]
    async fn a_stream_writes_a_keepalive_before_it_has_anything_to_say() {
        let (_sender, receiver) = tokio::sync::broadcast::channel::<Frame>(8);
        // Two seconds: if the opening comment came from the ticker instead of the open, this test
        // would take two seconds and fail its own budget.
        let mut stream = event_stream(
            "aria".to_string(),
            receiver,
            Replay::default(),
            std::time::Duration::from_secs(2),
        );
        let started = std::time::Instant::now();
        let first = tokio::time::timeout(std::time::Duration::from_millis(500), stream.next())
            .await
            .expect("a byte at the open, not a wait")
            .expect("one item")
            .expect("not an error");
        let elapsed = started.elapsed();
        assert_eq!(rendered(first).await, format!(": {HEARTBEAT_COMMENT}\n\n"));
        assert!(
            elapsed < std::time::Duration::from_millis(200),
            "the open wrote nothing for {elapsed:?} — a client measures its dial against this"
        );
    }

    /// Silence is bounded: with nothing to say, the stream writes a comment every `every`, so a
    /// client's "no bytes means dead" rule can never fire on a healthy stream.
    #[tokio::test]
    async fn an_idle_stream_keeps_talking_at_the_heartbeat_interval() {
        let (_sender, receiver) = tokio::sync::broadcast::channel::<Frame>(8);
        let every = std::time::Duration::from_millis(40);
        let mut stream = event_stream("aria".to_string(), receiver, Replay::default(), every);
        let started = std::time::Instant::now();
        let mut arrivals = Vec::new();
        for _ in 0..4 {
            let item = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
                .await
                .expect("the stream never went quiet")
                .expect("one item")
                .expect("not an error");
            assert_eq!(rendered(item).await, format!(": {HEARTBEAT_COMMENT}\n\n"));
            arrivals.push(started.elapsed());
        }
        // The first is the open, the rest are ticks: no gap may be longer than one interval plus
        // enough slack for a loaded box to run the task.
        let slack = std::time::Duration::from_millis(120);
        for pair in arrivals.windows(2) {
            let gap = pair[1] - pair[0];
            assert!(gap <= every + slack, "a {gap:?} gap with a {every:?} heartbeat: {arrivals:?}");
        }
        assert!(
            arrivals[3] < every * 4 + slack,
            "four comments inside four intervals: {arrivals:?}"
        );
    }

    /// A frame is what a busy stream writes, and the heartbeat hides behind it: the comment is
    /// timed from the last thing sent, so a turn that is streaming is never interleaved with
    /// keepalives it does not need.
    #[tokio::test]
    async fn a_frame_takes_the_place_of_the_comment_that_was_due() {
        let (sender, receiver) = tokio::sync::broadcast::channel::<Frame>(8);
        let mut stream = event_stream(
            "aria".to_string(),
            receiver,
            Replay::default(),
            std::time::Duration::from_millis(400),
        );
        // The open.
        let _ = tokio::time::timeout(std::time::Duration::from_millis(200), stream.next())
            .await
            .expect("open")
            .expect("one item");
        // A frame inside the interval: it arrives as itself, numbered, with no comment in front.
        sender
            .send(Frame { id: 7, name: "message.delta".to_string(), payload: json!({"text": "hi"}).to_string() })
            .expect("a subscriber is attached");
        let item = tokio::time::timeout(std::time::Duration::from_millis(200), stream.next())
            .await
            .expect("the frame")
            .expect("one item")
            .expect("not an error");
        let wire = rendered(item).await;
        assert!(wire.contains("event:message.delta") || wire.contains("event: message.delta"), "{wire}");
        assert!(wire.contains("id:7") || wire.contains("id: 7"), "{wire}");
        assert!(!wire.starts_with(':'), "a frame, not a comment: {wire}");
    }

    // ---- the ring: replay to a subscriber that arrived late -------------------------------------

    /// A subscriber with no `Last-Event-ID` that connects **mid-turn** is handed the turn from its
    /// `message.start` and every delta since, in order — the frames that were published with nobody
    /// attached. This is the whole point: the app's 15-second dial used to miss them for good.
    #[tokio::test]
    async fn a_subscriber_that_arrives_mid_turn_gets_the_turn_from_its_start() {
        let hub = TurnHub::new();
        hub.publish("aria", "message.start", &json!({"bot": "aria", "turn_id": "turn-1"}));
        hub.publish("aria", "message.delta", &json!({"text": "the "}));
        hub.publish("aria", "message.delta", &json!({"text": "answer"}));

        let replay = hub.replay("aria", None);
        assert_eq!(
            replay.frames.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["message.start", "message.delta", "message.delta"],
            "start first, then every delta so far, oldest first"
        );
        assert_eq!(replay.frames.iter().map(|f| f.id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(replay.gap, None, "nothing was lost: the whole turn is here");
        assert_eq!(replay.from, 1, "the client asked from the turn's own start");
    }

    /// A reconnecting client names the last frame it saw. Everything after it is replayed, and the
    /// live stream continues from there — no duplicate, no hole.
    #[tokio::test]
    async fn replay_from_last_event_id_resumes_exactly_where_the_client_stopped() {
        let hub = TurnHub::new();
        for text in ["one", "two", "three", "four", "five"] {
            hub.publish("aria", "message.delta", &json!({"text": text}));
        }
        let replay = hub.replay("aria", Some(2));
        assert_eq!(replay.frames.iter().map(|f| f.id).collect::<Vec<_>>(), [3, 4, 5]);
        assert_eq!(replay.from, 3, "the client asked from 3, which is where the snapshot starts");
        assert_eq!(replay.gap, None);

        // The id we just received is what the client sends next: nothing at all to replay.
        assert!(hub.replay("aria", Some(5)).frames.is_empty());
        assert_eq!(hub.replay("aria", Some(5)).from, 6);
    }

    /// The ring is capped. When a client asks for frames that have rolled out, it is told what it
    /// lost and given everything still buffered — a short turn that says it is short, never one that
    /// pretends to be whole.
    #[tokio::test]
    async fn a_rolled_over_ring_replays_what_it_has_and_says_what_it_lost() {
        let hub = TurnHub::new();
        hub.publish("aria", "message.start", &json!({"turn_id": "turn-1"}));
        for i in 0..EVENT_RING_FRAMES + 10 {
            hub.publish("aria", "message.delta", &json!({"text": i}));
        }
        let replay = hub.replay("aria", Some(1));
        assert_eq!(
            replay.gap,
            Some(Gap { from: 2, oldest: 12 }),
            "ids 2..=11 are gone, and the stream says so"
        );
        // The ring holds its cap. The running turn's `turn.resumed` is re-issued *after* the
        // buffered frames, not inside the window, so it is one frame more than the cap.
        let buffered: Vec<&Frame> = replay
            .frames
            .iter()
            .filter(|frame| frame.name != "turn.resumed")
            .collect();
        assert_eq!(buffered.len(), EVENT_RING_FRAMES, "the ring holds its cap, no more");
        assert_eq!(buffered.first().map(|f| f.id), Some(12));
        assert_eq!(buffered.last().map(|f| f.id), Some(EVENT_RING_FRAMES as u64 + 11));
        assert_eq!(
            replay.frames.last().map(|frame| frame.name.as_str()),
            Some("turn.resumed"),
            "the turn is still running, so its start follows what the ring kept"
        );
        assert_eq!(replay.from, 2, "the client asked from 2; the snapshot starts at 12");

        // A subscriber with no id gets the same treatment: the turn's own start has rolled over.
        let fresh = hub.replay("aria", None);
        assert!(fresh.gap.is_some(), "a turn whose start is gone is announced as partial");
        assert_eq!(fresh.frames.len(), EVENT_RING_FRAMES + 1);
    }

    /// The report behind this fix: a turn ends, the client was away long enough that the ring rolled
    /// past its `turn.idle`, and it reconnects with an id from mid-turn. It must be told the turn is
    /// over — the terminal state is kept outside the window and re-sent on the gap — or it keeps a
    /// thinking badge up over a finished answer.
    #[tokio::test]
    async fn a_reconnect_after_the_ring_rolled_learns_the_turn_is_over() {
        let hub = TurnHub::new();
        hub.publish("aria", "message.start", &json!({"bot": "aria", "turn_id": "turn-1"}));
        hub.publish("aria", "message.done", &json!({"bot": "aria", "turn_id": "turn-1", "text": "hi"}));
        hub.publish("aria", "turn.idle", &json!({"bot": "aria", "turn_id": "turn-1"}));
        // Enough frames after the terminal that it is no longer in the ring.
        for i in 0..EVENT_RING_FRAMES + 10 {
            hub.publish("aria", "message.delta", &json!({"text": i}));
        }

        // The client stopped mid-turn: `Last-Event-ID: 2` asks for a range the ring has rolled past.
        let replay = hub.replay("aria", Some(2));
        assert!(replay.gap.is_some(), "the range really did roll out");
        let terminal = replay
            .frames
            .last()
            .expect("the terminal state is re-sent after the buffered frames");
        assert_eq!(terminal.name, "turn.idle");
        let payload: Value = serde_json::from_str(&terminal.payload).expect("json");
        assert_eq!(payload["turn_id"], "turn-1");
        assert!(payload["ended_at"].as_f64().unwrap_or(0.0) > 0.0, "{payload}");
        assert!(
            replay.frames[..replay.frames.len() - 1].iter().all(|f| f.name != "turn.idle"),
            "it is appended once, as the newest frame, not duplicated through the ring"
        );

        // And the re-issue advances the client past the gap: a second reconnect from that id does
        // not ask for the same missing range again.
        let next = hub.replay("aria", Some(terminal.id));
        assert_eq!(next.gap, None, "the fresh terminal id is the new resume mark");
        assert!(next.frames.is_empty());
    }

    /// A turn that is still running must never be told it is idle: the new `message.start` clears
    /// the previous terminal state, so a gap during it re-sends nothing.
    #[tokio::test]
    async fn a_new_turn_clears_the_terminal_state_a_gap_would_resend() {
        let hub = TurnHub::new();
        hub.publish("aria", "message.start", &json!({"turn_id": "turn-1"}));
        hub.publish("aria", "turn.idle", &json!({"turn_id": "turn-1"}));
        hub.publish("aria", "message.start", &json!({"turn_id": "turn-2"}));
        for i in 0..EVENT_RING_FRAMES + 10 {
            hub.publish("aria", "message.delta", &json!({"text": i}));
        }
        let replay = hub.replay("aria", Some(1));
        assert!(replay.gap.is_some());
        assert!(
            replay.frames.iter().all(|f| f.name != "turn.idle"),
            "the bot is answering turn-2; an idle frame here would hide it"
        );
    }

    /// An id this process never issued — a client's memory of a previous daemon, which numbered from
    /// 1 as well — must not filter every future frame out. It is treated as no id: nothing to
    /// replay, and the live edge is *this* build's next number.
    #[tokio::test]
    async fn an_id_from_a_previous_process_is_treated_as_no_id() {
        let hub = TurnHub::new();
        hub.publish("aria", "message.delta", &json!({"text": "one"}));
        hub.publish("aria", "message.delta", &json!({"text": "two"}));
        let replay = hub.replay("aria", Some(9_999));
        assert!(replay.frames.is_empty(), "nothing to replay from an id we never issued");
        assert_eq!(replay.from, 3, "the live edge is where this build is, not 10 000");
        assert_eq!(replay.gap, None, "and nothing was lost: the client is not owed a transcript read");
        // Ids keep arriving from 1 upward, so the next frame is delivered rather than filtered.
        hub.publish("aria", "message.delta", &json!({"text": "three"}));
        assert_eq!(hub.replay("aria", Some(9_999)).from, 4);
    }

    /// A finished turn is not replayed to a *fresh* stream: the transcript is the durable copy, and
    /// a stream that re-sent the last answer on every new dial would draw it twice. A client that
    /// names its id is a different matter — it is asking for what it missed, and gets it.
    #[tokio::test]
    async fn a_finished_turn_is_not_replayed_to_a_new_stream_but_a_resume_still_is() {
        let hub = TurnHub::new();
        hub.publish("aria", "message.start", &json!({"turn_id": "turn-1"}));
        hub.publish("aria", "message.delta", &json!({"text": "done"}));
        hub.publish("aria", "message.done", &json!({"text": "done"}));
        hub.publish("aria", "turn.idle", &json!({"turn_id": "turn-1"}));

        let fresh = hub.replay("aria", None);
        assert!(fresh.frames.is_empty(), "an idle bot owes a new stream nothing");
        assert_eq!(fresh.from, 5, "the next frame is 5; nothing before it is replayed");

        // A reconnect that names its id is served exactly what it missed, finished turn or not.
        let resumed = hub.replay("aria", Some(2));
        assert_eq!(resumed.frames.iter().map(|f| f.id).collect::<Vec<_>>(), [3, 4]);
    }

    /// Both caps hold, and the newest frame survives eviction: a huge turn cannot grow the daemon's
    /// heap without bound, and the frame that ends it (`message.done`, often the whole answer) is
    /// never the one dropped.
    #[tokio::test]
    async fn the_ring_is_bounded_by_frames_and_by_bytes_and_keeps_the_newest() {
        let hub = TurnHub::new();
        let big = "x".repeat(64 * 1024);
        for _ in 0..40 {
            hub.publish("aria", "message.delta", &json!({"text": big}));
        }
        let logs = hub.events.lock().unwrap();
        let log = logs.get("aria").expect("a log");
        assert!(log.ring.len() <= EVENT_RING_FRAMES, "count cap");
        assert!(log.bytes <= EVENT_RING_BYTES, "byte cap: {} bytes retained", log.bytes);
        assert_eq!(log.ring.back().map(|f| f.id), Some(40), "the newest frame is always kept");
        drop(logs);

        // A single frame larger than the whole budget is still kept — dropping it would lose the
        // end of a turn — so the worst case is one frame, not a turn.
        hub.publish("aria", "message.done", &json!({"text": "y".repeat(EVENT_RING_BYTES + 16)}));
        let logs = hub.events.lock().unwrap();
        let log = logs.get("aria").expect("a log");
        assert_eq!(log.ring.len(), 1);
        assert_eq!(log.ring.front().map(|f| f.name.as_str()), Some("message.done"));
    }

    // ---- the store side -------------------------------------------------------------------------

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_transcript_rows_survive_and_page_and_count() {
        let dir = scratch("harness-store");
        let st = state_on(&dir);
        let first = st.store.append_harness_message("aria", "s1", "t1", "user", "first ask");
        let second = st.store.append_harness_message("aria", "s1", "t1", "assistant", "first answer");
        let third = st.store.append_harness_message("aria", "s1", "t2", "user", "second ask");
        let fourth = st.store.append_harness_message("aria", "s1", "t2", "assistant", "second answer");

        let page = st.store.harness_page("aria", None, 50);
        assert_eq!(page.len(), 4);
        assert_eq!(page[0].id, first, "oldest first");
        assert_eq!(page[3].id, fourth);

        // `before` is exclusive, and the page is returned oldest-first: the newest row strictly
        // older than the cursor (`third`) is the last of the three.
        let older = st.store.harness_page("aria", Some(fourth), 50);
        assert_eq!(older.len(), 3);
        assert_eq!(older[0].id, first);
        assert_eq!(older[2].id, third, "the cursor cuts the page");
        assert_eq!(older[2].id, second + 1, "and the cut is exactly one row wide");

        assert_eq!(st.store.harness_total("aria"), 4);
        assert_eq!(st.store.harness_total("bruno"), 0);

        // The unread count is the assistant's turns only, after the mark.
        let recent = st.store.harness_recent("aria", 2);
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].role, "user", "oldest first, for context injection");

        // The preview is the newest conversation row.
        let preview = st.store.harness_preview("aria").expect("a row");
        assert_eq!(preview.id, fourth);
        assert_eq!(preview.role, "assistant");

        // An opened-but-empty assistant row is taken back out.
        let empty = st.store.append_harness_message("aria", "s1", "t3", "assistant", "");
        st.store.remove_harness_message("aria", empty);
        assert_eq!(st.store.harness_total("aria"), 4);

        // And the finished write lands on the row that was opened empty.
        let opened = st.store.append_harness_message("aria", "s1", "t4", "assistant", "");
        st.store.finish_harness_message("aria", opened, "late answer");
        assert_eq!(st.store.harness_preview("aria").unwrap().content, "late answer");
        st.store.remove_harness_message("aria", opened); // no longer empty: kept
        assert_eq!(st.store.harness_total("aria"), 5);
    }

    #[tokio::test]
    async fn unread_counts_assistant_turns_after_the_mark_only() {
        let dir = scratch("harness-unread");
        let st = state_on(&dir);
        st.store.append_harness_message("aria", "s1", "t1", "user", "hi");
        st.store.append_harness_message("aria", "s1", "t1", "assistant", "hello");
        assert_eq!(st.store.harness_unread("aria", 0.0), 0, "no mark, no badge");
        assert_eq!(st.store.harness_unread("aria", unix_now() + 100.0), 0, "future mark");
        assert_eq!(st.store.harness_unread("aria", unix_now() - 100.0), 1);
    }

    // ---- the shapes ------------------------------------------------------------------------------

    #[test]
    fn the_transcript_session_is_one_stable_bucket_per_bot() {
        assert_eq!(transcript_session("aria"), "harness-aria");
        assert_eq!(transcript_session("aria"), transcript_session("aria"));
    }

    #[test]
    fn a_bot_key_is_strict() {
        for good in ["aria", "bot-2", "bot_2", "A1"] {
            assert!(valid_bot(good), "{good}");
        }
        for bad in ["../ops", "", "-ops", "a b", "a/b"] {
            assert!(!valid_bot(bad), "{bad:?}");
        }
    }

    #[tokio::test]
    async fn a_disabled_bot_is_refused_before_any_turn() {
        let dir = scratch("harness-disabled");
        let st = state_on(&dir);
        st.store.set_doc("bots_disabled", &json!({"disabled": ["aria"]}));
        assert!(disabled(&st, "aria"));
        assert!(!disabled(&st, "bruno"));
    }

    #[tokio::test]
    async fn the_binding_is_the_opt_in() {
        let dir = scratch("harness-optin");
        let st = state_on(&dir);
        assert!(
            !crate::harness::binding::has_binding_file(&st.home, "aria"),
            "no binding file, no harness"
        );
        binding_for(&st.home, "aria", r#"{"harness":"opencode"}"#);
        assert!(crate::harness::binding::has_binding_file(&st.home, "aria"));
        assert_eq!(crate::harness::binding::bound_bots(&st.home), vec!["aria".to_string()]);
    }

    #[test]
    fn the_page_query_is_bounded() {
        let query: PageQuery = serde_json::from_str("{}").unwrap();
        assert_eq!(query.before, None);
        assert_eq!(query.limit, None);
        let query: PageQuery = serde_json::from_str(r#"{"before": 12, "limit": 7}"#).unwrap();
        assert_eq!(query.before, Some(12));
        assert_eq!(query.limit, Some(7));
    }

    // `state_on` builds the whole `AppState`, and the display hub is spawned on a Tokio runtime —
    // so this test needs one even though the code under test is synchronous.
    #[tokio::test]
    async fn the_credential_is_loopback_or_a_device() {
        let dir = scratch("harness-cred");
        let st = state_on(&dir);
        let peer: SocketAddr = "127.0.0.1:41000".parse().unwrap();
        let mut headers = HeaderMap::new();
        assert!(require_loopback_or_device(&st, &peer, &headers).is_ok(), "loopback");
        let remote: SocketAddr = "10.0.0.9:41000".parse().unwrap();
        assert!(require_loopback_or_device(&st, &remote, &headers).is_err(), "no credential");
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer test-local-token".parse().unwrap(),
        );
        assert!(
            require_loopback_or_device(&st, &remote, &headers).is_ok(),
            "a device bearer is the remote credential"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- steer ----------------------------------------------------------------------------------

    /// The correction the owner sends into a running turn: the route hands it to the turn that is
    /// actually answering, the turn writes it as the owner's own row, and only then does the route
    /// answer 202 — so "accepted" can never mean "dropped".
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_steer_reaches_the_running_turn_and_lands_in_the_transcript() {
        let dir = scratch("steer");
        let st = state_on(&dir);
        binding_for(&st.home, "steerbot", r#"{"harness":"opencode"}"#);
        st.store.conversation_ensure("steerbot");
        let (turn_id, steered) =
            claim_steerable_for_tests("steerbot", "turn-steer").expect("the slot was free");

        // The turn loop's half, exactly as `drive` does it: take the correction, write the row where
        // the loop writes it, then ack.
        let turn = Arc::clone(&st);
        let actor = tokio::spawn(async move {
            let mut pending = steered.lock().await;
            let correction = pending.recv().await.expect("a correction arrived");
            let id = turn.store.append_harness_message_to(
                "steerbot",
                &transcript_session("steerbot"),
                &transcript_session("steerbot"),
                "turn-steer",
                "user",
                &correction.text,
            );
            let _ = correction
                .ack
                .send(harness::SteerAck::Recorded { at: unix_now() });
            id
        });

        let (status, body) = steer_turn(
            State(Arc::clone(&st)),
            auth(),
            Path(("steerbot".to_string(), turn_id.clone())),
            axum::body::Bytes::from(r#"{"text":"no, the other file"}"#),
        )
        .await
        .expect("the correction is delivered");
        assert_eq!(status, StatusCode::ACCEPTED, "{}", body.0);
        assert_eq!(body.0["steered"], true);
        assert_eq!(body.0["turn_id"], turn_id);

        let row_id = actor.await.expect("the turn took it");
        let page = st.store.harness_page("steerbot", None, 50);
        let row = page
            .iter()
            .find(|row| row.id == row_id)
            .expect("the correction is in the transcript");
        assert_eq!(row.role, "user", "it is the owner's own message");
        assert_eq!(row.content, "no, the other file");
        assert_eq!(row.turn_id, turn_id, "it belongs to the turn it corrected");

        // Steered means steered: a driver that takes one mid-turn leaves nothing on the host's
        // queue, and the answer says nothing about one.
        assert!(
            hub().queued_positions("steerbot").is_empty(),
            "a steered correction is in the turn, not waiting behind it"
        );
        assert!(body.0.get("queued").is_none(), "no queue for a driver that does not need one");

        // The turn ended: the same correction is now a 404, not a second delivery.
        hub().release("steerbot");
        let gone = steer_turn(
            State(Arc::clone(&st)),
            auth(),
            Path(("steerbot".to_string(), turn_id)),
            axum::body::Bytes::from(r#"{"text":"again"}"#),
        )
        .await
        .unwrap_err();
        assert_eq!(gone.0, StatusCode::NOT_FOUND);
        assert_eq!(gone.1 .0["error"], "no_running_turn");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A message sent while a turn is running on a driver that cannot take one mid-turn: accepted,
    /// kept on the host, and in the transcript at once — `steered` still means what it always meant,
    /// and `queued`/`position` say what actually happened.
    #[tokio::test]
    async fn a_message_queued_on_a_driver_that_cannot_steer_is_accepted_with_its_position() {
        let dir = scratch("steer-queue");
        let st = state_on(&dir);
        // `dsh`'s ACP profile permits one in-flight prompt per session, so `session_steer` is false
        // and the route has to keep the words itself.
        binding_for(&st.home, "queuebot", r#"{"harness":"dsh"}"#);
        st.store.conversation_ensure("queuebot");
        let turn_id = claim_queueable_for_tests("queuebot", "turn-queue").expect("the slot was free");

        let (status, first) = steer_turn(
            State(Arc::clone(&st)),
            auth(),
            Path(("queuebot".to_string(), turn_id.clone())),
            axum::body::Bytes::from(r#"{"text":"no, the other file"}"#),
        )
        .await
        .expect("an unsteerable driver still takes the message");
        assert_eq!(status, StatusCode::ACCEPTED, "{}", first.0);
        assert_eq!(first.0["steered"], false, "{}", first.0);
        assert_eq!(first.0["queued"], true, "{}", first.0);
        assert_eq!(first.0["position"], 1, "{}", first.0);
        assert_eq!(first.0["turn_id"], turn_id, "it names the turn it is waiting behind");
        assert!(first.0["at"].as_f64().unwrap_or(0.0) > 0.0, "a client can place the row: {}", first.0);

        let (_, second) = steer_turn(
            State(Arc::clone(&st)),
            auth(),
            Path(("queuebot".to_string(), turn_id.clone())),
            axum::body::Bytes::from(r#"{"text":"and the tests"}"#),
        )
        .await
        .expect("a second message queues behind the first");
        assert_eq!(second.0["position"], 2, "in the order they were sent: {}", second.0);

        // Both rows exist **now**, before the turn they interrupt has ended, and the transcript marks
        // them as waiting — that mark is the queue's, read live, so it cannot outlive the wait.
        let page = get_messages(
            State(Arc::clone(&st)),
            auth(),
            Path("queuebot".to_string()),
            Query(PageQuery { before: None, limit: None }),
        )
        .await
        .expect("the transcript");
        let messages = page.0["messages"].as_array().expect("messages").clone();
        assert_eq!(messages.len(), 2, "both messages are rows already: {}", page.0);
        assert_eq!(messages[0]["text"], "no, the other file");
        assert_eq!(messages[0]["queued"], 1, "{}", messages[0]);
        assert_eq!(messages[0]["turn_id"], turn_id, "{}", messages[0]);
        assert_eq!(messages[1]["text"], "and the tests");
        assert_eq!(messages[1]["queued"], 2, "{}", messages[1]);

        hub().release("queuebot");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A routine fires its prompt as a `user` row — the bot did not type it and the owner did not
    /// say it. The row is tagged `routine` at write time and the transcript route leaves it out:
    /// the chat shows the report, never the instructions the bot was handed. An ordinary owner send
    /// in the same conversation stays where it was.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_routine_prompt_is_tagged_and_left_out_of_the_transcript() {
        let dir = scratch("routine-prompt");
        let st = state_on(&dir);
        binding_for(&st.home, "routinebot", r#"{"harness":"opencode"}"#);
        let conversation = st.store.conversation_ensure("routinebot");
        let ordinary = st.store.append_harness_message_to(
            "routinebot",
            &conversation.id,
            &conversation.id,
            "turn-1",
            "user",
            "what changed overnight?",
        );
        let prompt = st.store.append_harness_message_kind(
            "routinebot",
            &conversation.id,
            &conversation.id,
            "turn-2",
            "user",
            "long private routine instructions",
            crate::store::KIND_ROUTINE,
        );
        let answer = st.store.append_harness_message_to(
            "routinebot",
            &conversation.id,
            &conversation.id,
            "turn-2",
            "assistant",
            "the report",
        );
        st.store.finish_harness_message("routinebot", answer, "the report");

        // The stored row still carries its kind, so context injection and compaction keep it.
        let stored = st.store.harness_row("routinebot", prompt).expect("the prompt row is kept");
        assert_eq!(stored.kind, crate::store::KIND_ROUTINE);
        assert!(st.store.harness_recent_in("routinebot", &conversation.id, 10)
            .iter()
            .any(|row| row.id == prompt), "the agent still reads the prompt from context");

        // The transcript the chat draws leaves the prompt out and says it did.
        let page = get_messages(
            State(Arc::clone(&st)),
            auth(),
            Path("routinebot".to_string()),
            Query(PageQuery { before: None, limit: None }),
        )
        .await
        .expect("the transcript");
        let messages = page.0["messages"].as_array().expect("messages");
        let ids: Vec<i64> = messages.iter().filter_map(|row| row["id"].as_i64()).collect();
        assert!(ids.contains(&ordinary), "the owner's own words stay: {messages:?}");
        assert!(ids.contains(&answer), "the report stays: {messages:?}");
        assert!(!ids.contains(&prompt), "the routine prompt is not drawn: {messages:?}");
        assert!(
            !messages.iter().any(|row| row["text"]
                .as_str()
                .map(|t| t.contains("long private routine instructions"))
                .unwrap_or(false)),
            "no row carries the instructions: {messages:?}"
        );
        assert_eq!(page.0["prompt_hidden"], true, "the page says a prompt was left out: {}", page.0);

        // The marker is the conversation's, not the page's: an earlier page of the same bot still
        // says a routine prompt exists in it, and a bot with none says false.
        let earlier = get_messages(
            State(Arc::clone(&st)),
            auth(),
            Path("routinebot".to_string()),
            Query(PageQuery { before: Some(prompt), limit: None }),
        )
        .await
        .expect("the earlier page");
        assert_eq!(earlier.0["prompt_hidden"], true, "{}", earlier.0);
        st.store.conversation_ensure("plainbot");
        binding_for(&st.home, "plainbot", r#"{"harness":"opencode"}"#);
        let plain = get_messages(
            State(Arc::clone(&st)),
            auth(),
            Path("plainbot".to_string()),
            Query(PageQuery { before: None, limit: None }),
        )
        .await
        .expect("a bot with no routine rows");
        assert_eq!(plain.0["prompt_hidden"], false, "{}", plain.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A card's option is a control, not typed words: the action text reaches the agent as the
    /// turn's prompt but its `card` row never draws in the transcript, preview or search.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_card_action_is_tagged_and_left_out_of_the_transcript() {
        let dir = scratch("card-action");
        let st = state_on(&dir);
        binding_for(&st.home, "cardbot", r#"{"harness":"opencode"}"#);
        let conversation = st.store.conversation_ensure("cardbot");
        let ordinary = st.store.append_harness_message_to(
            "cardbot", &conversation.id, &conversation.id, "turn-1", "user", "clean the caches",
        );
        let action = st.store.append_harness_message_kind(
            "cardbot", &conversation.id, &conversation.id, "turn-1", "user",
            "APPROVE c-test-card", crate::store::KIND_CARD,
        );
        let answer = st.store.append_harness_message_to(
            "cardbot", &conversation.id, &conversation.id, "turn-1", "assistant", "cleared",
        );
        st.store.finish_harness_message("cardbot", answer, "cleared");

        let stored = st.store.harness_row("cardbot", action).expect("the action row is kept");
        assert_eq!(stored.kind, crate::store::KIND_CARD);
        assert!(st.store.harness_recent_in("cardbot", &conversation.id, 10)
            .iter().any(|row| row.id == action), "the agent still reads the action from context");

        let page = get_messages(
            State(Arc::clone(&st)), auth(), Path("cardbot".to_string()),
            Query(PageQuery { before: None, limit: None }),
        ).await.expect("the transcript");
        let messages = page.0["messages"].as_array().expect("messages");
        let ids: Vec<i64> = messages.iter().filter_map(|row| row["id"].as_i64()).collect();
        assert!(ids.contains(&ordinary) && ids.contains(&answer), "{messages:?}");
        assert!(!ids.contains(&action), "the card action is not drawn: {messages:?}");
        assert!(!messages.iter().any(|row| row["text"].as_str()
            .map(|t| t.contains("APPROVE c-test-card")).unwrap_or(false)),
            "no row carries the action text: {messages:?}");
        let preview = st.store.harness_preview("cardbot").expect("a preview");
        assert_eq!(preview.id, answer, "the preview is the reply, not the hidden action");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One queue per conversation, drained in order and exactly once: each turn that ends hands the
    /// slot to the message at the front, and the last hand-back frees the bot.
    #[tokio::test]
    async fn a_queued_message_fires_once_in_order_and_the_queue_ends_empty() {
        let dir = scratch("steer-drain");
        let st = state_on(&dir);
        binding_for(&st.home, "drainbot", r#"{"harness":"dsh"}"#);
        st.store.conversation_ensure("drainbot");
        let mut turn_id = claim_queueable_for_tests("drainbot", "turn-drain").expect("the slot");

        for text in ["first", "second", "third"] {
            let (status, body) = steer_turn(
                State(Arc::clone(&st)),
                auth(),
                Path(("drainbot".to_string(), turn_id.clone())),
                axum::body::Bytes::from(format!(r#"{{"text":"{text}"}}"#)),
            )
            .await
            .expect("queued");
            assert_eq!(status, StatusCode::ACCEPTED, "{}", body.0);
        }

        for expected in ["first", "second", "third"] {
            let next = match hub().settle("drainbot", &turn_id) {
                Settled::Next(next) => next,
                Settled::Idle => panic!("a message was waiting behind {turn_id}"),
            };
            assert_eq!(next.text, expected, "the queue fires in the order the owner sent them");
            assert_ne!(next.turn_id, turn_id, "the queued message is a turn of its own");
            assert_eq!(
                next.conversation_id,
                transcript_session("drainbot"),
                "the next turn speaks in the conversation the message was sent in"
            );
            assert!(
                is_running("drainbot"),
                "the slot is handed on, never freed and re-claimed: that is what keeps the order"
            );
            turn_id = next.turn_id;
        }
        assert!(
            matches!(hub().settle("drainbot", &turn_id), Settled::Idle),
            "nothing else was waiting"
        );
        assert!(!is_running("drainbot"), "the bot is free once the queue is empty");
        assert!(hub().queued_positions("drainbot").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A turn that never reached its prompt still drains the queue. The binding names a driver no
    /// table knows, so `binding::load` fails before anything is spawned — the shape of a turn refused
    /// at its first step, and the one ending a queue must not be lost to.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_turn_still_drains_the_queue() {
        let dir = scratch("steer-fail");
        let st = state_on(&dir);
        binding_for(&st.home, "failbot", r#"{"harness":"no-such-driver"}"#);
        st.store.conversation_ensure("failbot");
        let turn_id = claim_queueable_for_tests("failbot", "turn-fail").expect("the slot");
        let (_, ack) = steer_turn(
            State(Arc::clone(&st)),
            auth(),
            Path(("failbot".to_string(), turn_id.clone())),
            axum::body::Bytes::from(r#"{"text":"carry on"}"#),
        )
        .await
        .expect("queued");
        assert_eq!(ack.0["queued"], true, "{}", ack.0);

        // Watch the stream before the turn runs: the drained turn is spawned by the settle, so its
        // frames are only visible to a subscriber that was already there.
        let mut frames = hub().channel("failbot").subscribe();
        // Nothing will ever be steered into this turn: it cannot load a binding at all.
        let (steer_tx, steer_rx) = tokio::sync::mpsc::unbounded_channel::<harness::Steer>();
        drive_turn(
            Arc::clone(&st),
            TurnInput {
                bot: "failbot".to_string(),
                turn_id: turn_id.clone(),
                text: "the turn that fails".to_string(),
                cancel: harness::CancelFlag::default(),
                handle: harness::TurnHandle::default(),
                owner: OwnerHub::new(),
                headless: false,
                steered: Arc::new(tokio::sync::Mutex::new(steer_rx)),
                conversation_id: transcript_session("failbot"),
                user_row: None,
                zone: None,
                platform: crate::prompt::Platform::App,
                routine: false,
                card: false,
            },
        )
        .await;
        drop(steer_tx);

        // The queue is empty and the row belongs to a new turn — before the spawned turn has even
        // answered, which is what "drained, not lost" means.
        assert!(hub().queued_positions("failbot").is_empty(), "the failed turn drained the queue");
        let row = st
            .store
            .harness_page("failbot", None, 50)
            .into_iter()
            .find(|row| row.content == "carry on")
            .expect("the owner's row is still in the transcript");
        assert_ne!(row.turn_id, turn_id, "it now belongs to the turn that will answer it");

        // And that turn really started: a `message.start` for a different turn id reaches a
        // subscriber, then the bot goes idle.
        let mut started_with = None;
        for _ in 0..400 {
            while let Ok(frame) = frames.try_recv() {
                if frame.name == "message.start" {
                    let payload: Value = serde_json::from_str(&frame.payload).unwrap_or(Value::Null);
                    if payload["turn_id"].as_str() != Some(turn_id.as_str()) {
                        started_with = payload["turn_id"].as_str().map(str::to_string);
                    }
                }
            }
            if started_with.is_some() && !is_running("failbot") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(
            started_with.as_deref(),
            Some(row.turn_id.as_str()),
            "the queued message fired as the next turn"
        );
        assert!(!is_running("failbot"), "the bot is idle again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Past the bound the route refuses with a sentence naming it and the position the message would
    /// have taken — never a message that looks sent and was not.
    #[tokio::test]
    async fn a_full_queue_names_its_bound_and_the_position_it_refused() {
        let dir = scratch("steer-full");
        let st = state_on(&dir);
        binding_for(&st.home, "fullbot", r#"{"harness":"dsh"}"#);
        st.store.conversation_ensure("fullbot");
        let turn_id = claim_queueable_for_tests("fullbot", "turn-full").expect("the slot");

        for n in 1..=MAX_QUEUED {
            let (status, body) = steer_turn(
                State(Arc::clone(&st)),
                auth(),
                Path(("fullbot".to_string(), turn_id.clone())),
                axum::body::Bytes::from(format!(r#"{{"text":"message {n}"}}"#)),
            )
            .await
            .expect("queued");
            assert_eq!(status, StatusCode::ACCEPTED, "{}", body.0);
            assert_eq!(body.0["position"], n, "{}", body.0);
        }

        let refused = steer_turn(
            State(Arc::clone(&st)),
            auth(),
            Path(("fullbot".to_string(), turn_id.clone())),
            axum::body::Bytes::from(r#"{"text":"one too many"}"#),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(refused.1 .0["error"], "queue_full");
        let detail = refused.1 .0["detail"].as_str().unwrap_or_default().to_string();
        assert!(
            detail.contains(&MAX_QUEUED.to_string()),
            "the sentence names the bound: {detail}"
        );
        assert!(
            detail.contains(&(MAX_QUEUED + 1).to_string()),
            "and the position it would have taken: {detail}"
        );
        assert_eq!(
            st.store.harness_total("fullbot"),
            MAX_QUEUED as i64,
            "the refused words were never written"
        );

        hub().release("fullbot");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A slot with no app behind it — a routine's turn, a room turn, a compaction — has nowhere to
    /// queue and nobody to show a queue to, so it keeps the sentence it always answered.
    #[tokio::test]
    async fn a_slot_nobody_can_queue_onto_is_told_so_and_nothing_is_recorded() {
        let dir = scratch("steer-501");
        let st = state_on(&dir);
        binding_for(&st.home, "steerunsupported", r#"{"harness":"opencode"}"#);
        st.store.conversation_ensure("steerunsupported");
        // The routine/compaction shape: claimed with `queueable = false`.
        let _held = claim_for_tests("steerunsupported", "turn-plain").expect("slot");

        let refused = steer_turn(
            State(Arc::clone(&st)),
            auth(),
            Path(("steerunsupported".to_string(), "turn-plain".to_string())),
            axum::body::Bytes::from(r#"{"text":"stop, wrong file"}"#),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(refused.1 .0["error"], "steer_unsupported");
        let detail = refused.1 .0["detail"].as_str().unwrap_or_default();
        assert!(detail.contains("turn-plain"), "it names the turn it refused: {detail}");
        assert!(detail.contains("not dropped"), "{detail}");
        assert_eq!(st.store.harness_total("steerunsupported"), 0, "nothing was written");

        // The wrong turn id is a 409 naming the one that is answering.
        let mismatch = steer_turn(
            State(Arc::clone(&st)),
            auth(),
            Path(("steerunsupported".to_string(), "turn-other".to_string())),
            axum::body::Bytes::from(r#"{"text":"hello"}"#),
        )
        .await
        .unwrap_err();
        assert_eq!(mismatch.0, StatusCode::CONFLICT);
        assert!(mismatch
            .1
             .0["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("turn-plain"));
        hub().release("steerunsupported");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A steer on an engine bot, or with no credential, is answered exactly like every other message
    /// route: 404 for the bot that is not this host's, 401 for the caller that has no ticket.
    #[tokio::test]
    async fn a_steer_is_gated_like_the_turn_it_corrects() {
        let dir = scratch("steer-gate");
        let st = state_on(&dir);
        let unauth = steer_turn(
            State(Arc::clone(&st)),
            HeaderMap::new(),
            Path(("aria".to_string(), "turn-1".to_string())),
            axum::body::Bytes::from(r#"{"text":"x"}"#),
        )
        .await
        .unwrap_err();
        assert_eq!(unauth.0, StatusCode::UNAUTHORIZED);
        let engine = steer_turn(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "turn-1".to_string())),
            axum::body::Bytes::from(r#"{"text":"x"}"#),
        )
        .await
        .unwrap_err();
        assert_eq!(engine.0, StatusCode::NOT_FOUND);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A room's turn speaks in the room's own conversation, and the bot's chat is left exactly as it
    /// was: the current conversation still current, no row added to it.
    ///
    /// The binding names a real driver and the image has no such binary, so the turn ends in an
    /// error at the spawn — after `drive_turn` has written the user row, which is the half of the
    /// pipeline this test reads without an ACP child.
    #[tokio::test]
    async fn a_room_turn_writes_into_the_rooms_conversation_only() {
        let dir = scratch("room-turn");
        let st = state_on(&dir);
        let bot = "zoner";
        let harness = crate::harness::binding::harness_home(&st.home, bot);
        std::fs::create_dir_all(&harness).unwrap();
        std::fs::write(harness.join("binding.json"), r#"{"harness":"opencode"}"#).unwrap();

        let chat = st.store.conversation_ensure(bot);
        let room = st.store.room_conversation_ensure("lab-1", bot).expect("minted");

        let fire = fire_room_turn(Arc::clone(&st), bot, "hello room", &room)
            .await
            .expect("the turn was claimed");
        let (status, _detail, said) = fire.outcome_with_text().await;
        assert_eq!(status, "error", "a bot with no driver cannot answer");
        assert!(said.is_none());

        assert_eq!(
            st.store.conversation_current(bot).expect("still has a chat").id,
            chat.id,
            "the room's conversation must not take the chat's slot"
        );
        assert_eq!(st.store.conversation_total(bot, &chat.id), 0, "the chat gained nothing");
        assert!(st.store.harness_page(bot, None, 50).is_empty());
        assert_eq!(
            st.store.conversation_total(bot, &room.id),
            2,
            "the room's own transcript holds the user row and the reason row"
        );
        let rows = st.store.harness_recent_in(bot, &room.id, 50);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0].role, "user");
        assert_eq!(rows[1].role, "assistant");
        assert!(
            rows[1].content.contains("Failed after") && rows[1].content.contains("Last seen"),
            "the failed room turn says why in the room: {}",
            rows[1].content
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- steering has a floor every driver stands on ------------------------------------------

    /// The whole point of the host queue: a driver whose table entry says it cannot take a second
    /// prompt mid-turn (`dsh` here) does not get to refuse the owner's correction. The row is written
    /// immediately, and the same words become the next turn in the same conversation when this one
    /// ends — order, row and conversation all preserved.
    #[tokio::test]
    async fn a_message_to_a_driver_with_no_mid_turn_queue_is_written_now_and_delivered_after() {
        let dir = scratch("steer-floor");
        let st = state_on(&dir);
        let hub = TurnHub::new();
        let driver = crate::harness::drivers::find("dsh").expect("dsh is in the table");
        assert!(
            !driver.capabilities.session_steer,
            "this test is only meaningful on a driver that does not queue a second prompt"
        );

        let conversation = st.store.conversation_ensure("floorbot");
        let _claimed = hub
            .claim(
                "floorbot",
                "turn-floor",
                driver.capabilities.session_steer,
                true,
                &conversation.id,
            )
            .expect("the slot was free");

        let hand = hub
            .hand_steer(&st.store, "floorbot", "turn-floor", "no, the other file".to_string())
            .expect("an unsteerable driver still accepts the message");
        match hand {
            SteerHand::Queued { position, at } => {
                assert_eq!(position, 1);
                assert!(at > 0.0);
            }
            SteerHand::Direct(_) => panic!("dsh must not take a second prompt mid-turn"),
        }

        // Written now, before the turn ends, and marked as waiting where the transcript reads it.
        let page = st.store.harness_page("floorbot", None, 50);
        assert_eq!(page.len(), 1, "the owner's words are a row already: {page:?}");
        assert_eq!(page[0].content, "no, the other file");
        assert_eq!(hub.queued_positions("floorbot").get(&page[0].id), Some(&1));

        // The turn ends (it failed; the queue drains on every ending): the words become the next
        // turn, in the same conversation, claiming the row that is already there.
        let next = match hub.settle("floorbot", "turn-floor") {
            Settled::Next(next) => next,
            Settled::Idle => panic!("a message was waiting behind turn-floor"),
        };
        assert_eq!(next.text, "no, the other file");
        assert_eq!(next.row, page[0].id);
        assert_eq!(next.conversation_id, conversation.id);
        assert_ne!(next.turn_id, "turn-floor");
        assert!(!hub.queued_positions("floorbot").contains_key(&page[0].id));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- a silent turn is never invisible ------------------------------------------------------

    /// The heartbeat is a named event on the app stream, not a transcript row: a client can draw
    /// "working 3m12s" from it, and it stops the instant the turn does.
    #[tokio::test]
    async fn a_turn_heartbeat_fires_on_its_interval_and_stops_when_the_turn_ends() {
        let bot = "heartbeat-loop";
        let mut rx = hub().channel(bot).subscribe();
        let activity = Arc::new(Activity::default());
        activity.observe("tool.update (diag_build)");
        let stop = Arc::new(tokio::sync::Notify::new());
        let task = tokio::spawn(publish_turn_heartbeats(
            bot.to_string(),
            "turn-hb".to_string(),
            unix_now(),
            Arc::clone(&activity),
            std::time::Duration::from_millis(60),
            Arc::clone(&stop),
        ));

        let mut beats = Vec::new();
        for _ in 0..2 {
            let frame = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
                .await
                .expect("a heartbeat inside two intervals")
                .expect("a live stream");
            assert_eq!(frame.name, "turn.heartbeat", "not a transcript row, and not a delta");
            beats.push(serde_json::from_str::<Value>(&frame.payload).expect("json"));
        }
        assert_eq!(beats[0]["bot"], bot);
        assert_eq!(beats[0]["turn_id"], "turn-hb");
        assert_eq!(beats[0]["last"], "tool.update (diag_build)");
        assert!(
            beats[0]["elapsed"].as_u64().is_some(),
            "elapsed seconds are a number: {}",
            beats[0]
        );

        stop.notify_one();
        tokio::time::timeout(std::time::Duration::from_secs(1), task)
            .await
            .expect("the heartbeat stops with the turn")
            .expect("the heartbeat task did not panic");
        // A beat that was already being published as the turn ended is not a leak; what matters is
        // that nothing arrives *after* the stop has been observed.
        while rx.try_recv().is_ok() {}
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert!(
            rx.try_recv().is_err(),
            "a finished turn must not keep beating"
        );
        assert_eq!(
            TURN_HEARTBEAT.as_secs(),
            15,
            "the production interval the apps rely on"
        );
    }

    // ---- a bad ending always leaves a row ------------------------------------------------------

    #[test]
    fn the_four_bad_endings_map_to_their_own_reason_words() {
        assert_eq!(BadExit::from_code("harness_stalled"), BadExit::Stall);
        assert_eq!(BadExit::from_code("harness_cancelled"), BadExit::Cancel);
        assert_eq!(BadExit::from_code("turn_ceiling"), BadExit::Timeout);
        assert_eq!(BadExit::from_code("harness_timeout"), BadExit::Timeout);
        assert_eq!(BadExit::from_code("harness_closed"), BadExit::Error);
        assert_eq!(BadExit::from_code("harness_no_reply"), BadExit::Error);
    }

    /// Each of the four ways a turn can end badly gets exactly one row, and that row keeps the
    /// partial text it had, the elapsed time and what was last seen — never silence, never an empty
    /// transcript, never a second empty bubble.
    #[tokio::test]
    async fn every_bad_ending_writes_exactly_one_row_with_the_partial_text_and_reason() {
        let dir = scratch("turn-reasons");
        let st = state_on(&dir);
        let cases = [
            (
                BadExit::Stall,
                "harness_stalled",
                "no output for 600s; sent `session/cancel`",
                "Stopped",
            ),
            (BadExit::Cancel, "harness_cancelled", "", "Cancelled"),
            (
                BadExit::Timeout,
                "turn_ceiling",
                "the turn reached its 3600-second whole-turn ceiling",
                "Timed out",
            ),
            (
                BadExit::Error,
                "harness_closed",
                "the harness closed while the turn was in flight",
                "Failed",
            ),
        ];

        for (index, (exit, code, detail, word)) in cases.into_iter().enumerate() {
            let bot = format!("reasonbot{index}");
            let session = transcript_session(&bot);
            let row =
                st.store
                    .append_harness_message(&bot, &session, "turn-reason", "assistant", "");
            let content = finish_with_reason(
                &st.store,
                &bot,
                row,
                "the partial answer",
                exit,
                192.0,
                detail,
                "tool.update (diag_build)",
            );

            let page = st.store.harness_page(&bot, None, 50);
            assert_eq!(
                page.len(),
                1,
                "{code}: exactly one row, with no empty bubble beside it: {page:?}"
            );
            assert_eq!(page[0].id, row, "{code}: the opened row was finished, not replaced");
            assert_eq!(page[0].content, content);
            assert!(
                content.contains("the partial answer"),
                "{code}: the partial text is kept: {content}"
            );
            assert!(
                content.contains("3m12s"),
                "{code}: elapsed time missing: {content}"
            );
            if exit == BadExit::Cancel {
                assert!(
                    !content.contains("Last seen:"),
                    "{code}: a cancellation is terminal on its own, not paired with a last-seen suffix: {content}"
                );
            } else {
                assert!(
                    content.contains("tool.update (diag_build)"),
                    "{code}: what was last seen missing: {content}"
                );
            }
            let reason = content.lines().last().unwrap_or_default();
            assert!(
                reason.contains(word),
                "{code}: the reason says what happened ({word}): {reason}"
            );
            assert!(
                reason.chars().count() <= 140,
                "{code}: a pane string, not a paragraph ({} chars): {reason}",
                reason.chars().count()
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The report behind the mid-turn resume: a client switches to another bot and comes back while
    /// the turn is still streaming. Its `Last-Event-ID` points into a range the ring has rolled over
    /// (deltas are small and numerous), so nothing buffered says a turn is running — the pane sat
    /// blank with no thinking badge until the next live frame, which for a long tool call is minutes
    /// away. The running turn is re-issued instead, with the words it has said so far.
    #[tokio::test]
    async fn a_reconnect_mid_turn_is_told_the_turn_is_still_running() {
        let hub = TurnHub::new();
        hub.publish("aria", "message.start", &json!({"bot": "aria", "turn_id": "turn-7"}));
        let deltas = EVENT_RING_FRAMES + 10;
        for _ in 0..deltas {
            hub.publish("aria", "message.delta", &json!({"bot": "aria", "turn_id": "turn-7", "text": "x"}));
        }

        let replay = hub.replay("aria", Some(2));
        assert!(replay.gap.is_some(), "the mid-turn range really rolled out");
        let resumed = replay.frames.last().expect("the running turn is re-issued");
        assert_eq!(resumed.name, "turn.resumed", "{:?}", replay.frames.last());
        let payload: Value = serde_json::from_str(&resumed.payload).expect("json");
        assert_eq!(payload["turn_id"], "turn-7");
        assert_eq!(
            payload["text"].as_str().map(str::len),
            Some(deltas),
            "the resume carries every delta the ring dropped: {payload}"
        );
        assert!(
            replay.frames[..replay.frames.len() - 1].iter().all(|f| f.name != "turn.resumed"),
            "re-issued once, as the newest frame"
        );
        // The gauge an app polls says the same thing, so a client that never held a socket can draw it.
        let (turn, text) = hub.live_partial("aria").expect("the running turn is readable");
        assert_eq!(turn, "turn-7");
        assert_eq!(text.len(), deltas);

        // An idle bot owes no resume: its answer lives in the transcript.
        let idle = TurnHub::new();
        idle.publish("aria", "message.start", &json!({"turn_id": "turn-1"}));
        idle.publish("aria", "turn.idle", &json!({"turn_id": "turn-1"}));
        for _ in 0..EVENT_RING_FRAMES + 10 {
            idle.publish("aria", "message.delta", &json!({"text": "x"}));
        }
        let after = idle.replay("aria", Some(1));
        assert!(
            after.frames.iter().all(|f| f.name != "turn.resumed"),
            "nothing is running, so nothing can be resumed"
        );
        assert!(idle.live_partial("aria").is_none(), "and the gauge is empty");
    }
}
