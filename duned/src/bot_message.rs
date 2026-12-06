//! One bot speaking to another, in the conversation the owner actually sees.
//!
//! Ported from `Bridge/dune_bridge/bot_message.py`, which is the contract the apps were written
//! against. Two routes, both loopback-only operator commands (no device ticket, like `/v1/pair/start`):
//!
//! ```text
//! POST /v1/bots/{profile}/message   {"text": "…", "from": "assistant", "from_profile": "cody"}
//!   -> {"profile", "from", "session_id", "text", "reply", "delivered": true}
//!
//!   … and optionally `"attachments": [{"name": "budget.xlsx", "data_base64": "…"}]` (at most four,
//!   8 MiB each, PDF/DOCX/XLSX/CSV/TXT). The host reads the document once and appends one labelled
//!   block per attachment/sheet to the message, so the engine sees the text rather than a filename.
//!   The response then also carries `attachments: [{name, kind, chars, truncated}]`.
//!
//! POST /v1/bots/{profile}/ask       {"question": "…", "from": "cody", "timeout": 300}
//!   -> {"profile", "from", "session_id", "question", "reply", "answered": <bool>}
//! ```
//!
//! Two things this file exists to make true:
//!
//! * a message addressed to a bot must land in **that bot's own chat** — the stored session pointer
//!   the apps open (`bot_sessions`), not a side session. The pointer is resolved here and resumed
//!   *with its profile*, because a multiplexed gateway resolves a stored id in the caller's default
//!   profile unless told otherwise;
//! * the exchange is **labelled** (`Assistant (cody) → Ops: …`), because the target's transcript
//!   renders every user row as if the owner typed it.
//!
//! A desktop pet is one sender among them: its question arrives as `from: "desktop-pet"`, carries
//! the brevity line, and is answered by the bot's own turn like every other message. The sender is
//! the whole of the pet's surface here; the balloon and its settings are the Mac app's.
//!
//! Delivery is *queued semantics*, not a promise of a reply: a busy session steers or queues (an
//! `ask` marks its prompt `queued: true` so a running turn holds it instead of swallowing it into
//! the reply). A timeout returns `delivered: true, reply: null`, so the caller reports "sent, no
//! answer yet" instead of "failed".
//!
//! Status codes, identical to the bridge: 404 (non-loopback, or a proxied caller), 422 (bad profile,
//! missing/blank/long text, bad `from`, bad `from_profile`, bad `timeout`), 409 (disabled bot, no
//! conversation yet, stale pointer), 413 (text over the cap), 502/503/504 (gateway faults).

use crate::office;
use crate::routes::{AppState, PROXY_HEADERS};
use crate::transfers;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Fail = (StatusCode, Json<Value>);

/// A cron report can be long (the daily changelog is ~16k); clip only the absurd.
const MAX_TEXT: usize = 32_000;

/// How long to wait for the target bot's turn to finish. A bot answering with tools can take a
/// while; past this the caller is told it was delivered without an answer.
const REPLY_TIMEOUT_S: f64 = 150.0;

/// How long an `ask` waits for the owner to answer before giving up.
const ASK_TIMEOUT_S: f64 = 300.0;

/// How often an `ask` re-reads the bot's own conversation while it waits.
const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// The sender the desktop pet puts on every balloon question.
///
/// It is a routing key, not a feature: this one string is the whole of the pet's surface in the
/// host. Everything else about the pet — the balloon, the geometry, the settings — is the Mac app's.
const PET_SENDER: &str = "desktop-pet";

/// The name the bot and the owner read on a balloon question.
const PET_TITLE: &str = "Desktop Pet";

/// How long a balloon answer may be, appended to every pet question.
///
/// The balloon is a small chat beside an icon, not a page: a two-paragraph answer is unreadable
/// there and costs the latency the pet's own session exists to avoid. It lives here, in the route
/// that assembles the message, rather than in the app's view, because a view can only cut text the
/// model already produced — the rule has to reach the model to make it shorter in the first place,
/// and this is the one place every balloon question (Mac, phone, a script) passes through. The app
/// still clamps what it *displays* as a backstop, since a prompt is not a contract.
///
/// One line, not a system prompt: `session.create` carries no prompt parameter (see
/// `docs/DUNED.md`), and the pet's session is the bot's own — the owner's real conversation must
/// not inherit this.
const PET_BREVITY: &str =
    "Reply in at most two sentences of plain text — no preamble, no lists, no headings.";

/// The window a pet's separate transcript used to be rotated at. The separate session is gone; the
/// constant stays out of the code, not out of the history.
///
/// Rotation rather than compaction: the gateway's compaction threshold is *profile* config, and a
/// config write would change the bot's normal conversation too — the one thing this change must not
/// do. Two rows per exchange makes this ~30 questions, and the pet's own transcript is the only
/// thing ever written there, so the window can never approach the endless conversation it replaced.


/// A document key owned by `bridge_routes` (`DOC_DISABLED`); the toggle writes it, this reads it.
const DOC_DISABLED: &str = "bots_disabled";

// The proxy-header list (`PROXY_HEADERS`) is imported from `routes`: pairing guards on the same
// list, because a proxy makes every caller look like 127.0.0.1 to both.

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({ "detail": msg.into() })))
}

/// `^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$` — the shape the session pointer accepts. Never a path.
fn valid_profile(profile: &str) -> bool {
    let bytes = profile.as_bytes();
    match bytes.first() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    bytes.len() <= 64
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// `^[A-Za-z0-9 ._-]{1,40}$` — a bot may name itself; a newline or a colon would break the label.
fn valid_from(sender: &str) -> bool {
    let chars: Vec<char> = sender.chars().collect();
    (1..=40).contains(&chars.len())
        && chars
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-'))
}

/// Python's `str.title()`: a letter is uppercased when the previous character is not cased, and
/// lowercased otherwise — so `CODY` -> `Cody` and `don't` -> `Don'T`, exactly as the bridge labelled
/// rows the apps already render.
fn python_title(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut previous_cased = false;
    for ch in value.chars() {
        if previous_cased {
            out.extend(ch.to_lowercase());
        } else {
            out.extend(ch.to_uppercase());
        }
        previous_cased = ch.is_alphabetic();
    }
    out
}

/// The label the target bot reads, and the owner reads over its shoulder.
///
/// The sender's profile id is in brackets when the caller knows it: `Assistant (cody) → Ops:`. It
/// is what lets the apps turn this row back into a face and a name instead of a prefix.
fn label(sender: &str, target: &str, text: &str, sender_profile: Option<&str>) -> String {
    // The pet's wire id is `desktop-pet`; the name the bot and the owner read is `Desktop Pet`.
    // Title-casing the id gave `Desktop-Pet`, which is a slug leaking into a sentence.
    let sender_title = if sender == PET_SENDER { PET_TITLE.to_string() } else { python_title(sender) };
    let who = match sender_profile {
        Some(profile) => format!("{} ({profile})", sender_title),
        None => sender_title,
    };
    format!("{who} → {}: {}", python_title(target), text.trim())
}

/// A pet's question: the ordinary label, then the one line that bounds the answer.
///
/// A second line rather than a suffix, so the owner's own words stay intact at the top of the row
/// and the instruction reads as a rule rather than as part of his question.
fn pet_message(sender: &str, target: &str, text: &str, sender_profile: Option<&str>) -> String {
    format!(
        "{}\n{}",
        label(sender, target, text, sender_profile),
        PET_BREVITY
    )
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Loopback, **or** a call that carries a real device ticket.
///
/// `require_loopback` alone made `ask` unusable from the apps: the phone and the Mac reach the host
/// through tailscale serve, every proxied request is refused by design ("not found"), and the pet could
/// therefore never ask anything — it showed the host's own "not found" in its balloon. A device that
/// already holds a ticket can do exactly this by typing in a conversation, so the ticket is the honest
/// boundary here; an unauthenticated proxied call still gets the same "not found" as an unknown route.
fn require_loopback_or_device(
    st: &AppState,
    peer: &SocketAddr,
    headers: &HeaderMap,
) -> Result<(), Fail> {
    if require_loopback(peer, headers).is_ok() {
        return Ok(());
    }
    match crate::routes::require_device(st, headers) {
        Ok(_) => Ok(()),
        // Same answer as an unknown route: nothing here is advertised to a caller without a ticket.
        Err(_) => Err(bad(StatusCode::NOT_FOUND, "not found")),
    }
}

/// `is_local_host_request`: direct loopback only, never a proxied one.
fn require_loopback(peer: &SocketAddr, headers: &HeaderMap) -> Result<(), Fail> {
    let proxied = PROXY_HEADERS.iter().any(|name| headers.contains_key(*name));
    // Deliberately the same answer as an unknown route: an operator command is not a thing to
    // advertise to the network.
    if proxied || !peer.ip().is_loopback() {
        return Err(bad(StatusCode::NOT_FOUND, "not found"));
    }
    Ok(())
}

/// Python's `body: dict` needs a JSON object; anything else was a 422 there too.
fn parse_body(raw: &[u8]) -> Result<Value, Fail> {
    let value: Value = serde_json::from_slice(raw)
        .map_err(|_| bad(StatusCode::UNPROCESSABLE_ENTITY, "body must be a JSON object"))?;
    if !value.is_object() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "body must be a JSON object"));
    }
    Ok(value)
}

/// A disabled bot has its schedules paused; a peer's message must not be the way around that.
fn disabled(st: &AppState, profile: &str) -> bool {
    st.store
        .doc_or(DOC_DISABLED, json!({ "disabled": [] }))
        .get("disabled")
        .and_then(|v| v.as_array())
        .map(|list| list.iter().any(|v| v.as_str() == Some(profile)))
        .unwrap_or(false)
}

// ---- request planning (pure: every status code is decided here) -----------------------------

#[derive(Debug)]
pub(crate) struct MessagePlan {
    pub sender: String,
    pub sender_profile: Option<String>,
    /// The caller's words without the label — what the transfer record and the apps show.
    pub text: String,
    /// The labelled row that is submitted into the target's conversation, with the attachments'
    /// extracted text after it.
    pub message: String,
    /// One `{name, kind, chars, truncated}` per attachment, in the order they were handed over.
    /// Empty for a plain message, which is what keeps the response byte-identical for every caller
    /// that never sends one.
    pub attachments: Vec<Value>,
}

#[derive(Debug)]
pub(crate) struct AskPlan {
    pub sender: String,
    pub sender_profile: Option<String>,
    pub text: String,
    pub message: String,
    pub timeout: f64,
    /// Which role the answer will be written under.
    ///
    /// The route was built for one bot asking another bot's *owner*, so it waited for a `user` row.
    /// A desktop pet asks the bot itself: the question is delivered as the `user` row and the answer
    /// arrives as `assistant`, so waiting for `user` meant every pet question timed out while the
    /// answer sat in the transcript.
    pub await_role: &'static str,
}

fn invalid_profile() -> Fail {
    bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid profile")
}

/// Validate `POST …/message` and build the row to submit. Order matters and follows the bridge:
/// disabled before the body, `text` before `from`.
pub(crate) fn plan_message(profile: &str, body: &Value, is_disabled: bool) -> Result<MessagePlan, Fail> {
    if !valid_profile(profile) {
        return Err(invalid_profile());
    }
    if is_disabled {
        return Err(bad(StatusCode::CONFLICT, format!("{profile} is disabled")));
    }

    let text = match body.get("text").and_then(|v| v.as_str()) {
        Some(text) if !text.trim().is_empty() => text,
        _ => return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "text is required")),
    };
    if text.chars().count() > MAX_TEXT {
        return Err(bad(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("text longer than {MAX_TEXT} characters"),
        ));
    }
    let sender = match body.get("from") {
        None => "assistant",
        Some(value) => value.as_str().unwrap_or(""),
    };
    if !valid_from(sender) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid from"));
    }
    let sender_profile = sender_profile(body)?;
    let (blocks, attachments) = attachment_blocks(body)?;

    // The label stays the first line — both apps parse `Assistant (cody) → Ops:` off it — and the
    // document text follows as labelled blocks, so a bot reading the row sees the words first.
    let mut message = label(sender, profile, text, sender_profile.as_deref());
    if !blocks.is_empty() {
        message.push_str("\n\n");
        message.push_str(&blocks);
    }

    Ok(MessagePlan {
        text: text.trim().to_string(),
        message,
        sender: sender.to_string(),
        sender_profile,
        attachments,
    })
}

/// Validate `POST …/ask`. Same order as `plan_message`, then `timeout`.
pub(crate) fn plan_ask(profile: &str, body: &Value, is_disabled: bool) -> Result<AskPlan, Fail> {
    if !valid_profile(profile) {
        return Err(invalid_profile());
    }
    if is_disabled {
        return Err(bad(StatusCode::CONFLICT, format!("{profile} is disabled")));
    }

    let question = match body.get("question").and_then(|v| v.as_str()) {
        Some(text) if !text.trim().is_empty() => text,
        _ => return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "question is required")),
    };
    if question.chars().count() > MAX_TEXT {
        return Err(bad(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("question longer than {MAX_TEXT} characters"),
        ));
    }
    let sender = match body.get("from") {
        None => "assistant",
        Some(value) => value.as_str().unwrap_or(""),
    };
    if !valid_from(sender) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid from"));
    }
    let sender_profile = sender_profile(body)?;

    // An `ask` is one question and one answer; a document with nowhere to be read would be a file
    // the caller believes it sent. Say so instead.
    if body
        .get("attachments")
        .filter(|value| !value.is_null())
        .and_then(|value| value.as_array())
        .map(|items| !items.is_empty())
        .unwrap_or(false)
    {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "ask does not take attachments: use message",
        ));
    }

    // A JSON `true` is a Python `int`, so the bridge accepted it as a one-second timeout; a boolean
    // is not a duration here and is refused rather than silently reinterpreted.
    let timeout = match body.get("timeout") {
        None => ASK_TIMEOUT_S,
        Some(value) if value.is_number() => match value.as_f64() {
            Some(seconds) if (1.0..=ASK_TIMEOUT_S).contains(&seconds) => seconds,
            _ => return Err(bad_ask_timeout()),
        },
        _ => return Err(bad_ask_timeout()),
    };

    let await_role = match body.get("await").and_then(|v| v.as_str()) {
        None | Some("owner") | Some("user") => "user",
        Some("bot") | Some("assistant") | Some("self") => "assistant",
        Some(_) => return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "await must be owner or bot")),
    };

    Ok(AskPlan {
        await_role,
        text: question.trim().to_string(),
        message: if sender == PET_SENDER {
            pet_message(sender, profile, question, sender_profile.as_deref())
        } else {
            label(sender, profile, question, sender_profile.as_deref())
        },
        sender: sender.to_string(),
        sender_profile,
        timeout,
    })
}

/// Read every attachment into one block of labelled text, bounded twice over: per document
/// ([`office::MAX_EXTRACT_CHARS`]) and across the message
/// ([`office::MAX_MESSAGE_ATTACHMENT_CHARS`]).
///
/// Refusals are 422 with the same `{"detail": …}` shape the rest of the route uses, and each one
/// names the file: a caller that sent three documents needs to know which one was wrong.
fn attachment_blocks(body: &Value) -> Result<(String, Vec<Value>), Fail> {
    let Some(raw) = body.get("attachments").filter(|value| !value.is_null()) else {
        return Ok((String::new(), Vec::new()));
    };
    let Some(items) = raw.as_array() else {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "attachments must be a list",
        ));
    };
    if items.is_empty() {
        return Ok((String::new(), Vec::new()));
    }
    if items.len() > office::MAX_ATTACHMENTS_PER_MESSAGE {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "at most {} attachments per message",
                office::MAX_ATTACHMENTS_PER_MESSAGE
            ),
        ));
    }

    let mut blocks = String::new();
    let mut summaries = Vec::new();
    let mut spent = 0usize;
    for item in items {
        let Some(object) = item.as_object() else {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                "each attachment must be an object with a name and data_base64",
            ));
        };
        let name = object
            .get("name")
            .and_then(|value| value.as_str())
            .ok_or_else(|| {
                bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "each attachment needs a name",
                )
            })?;
        if !office::valid_attachment_name(name) {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("invalid attachment name: {name}"),
            ));
        }
        // Only the two byte-carrying keys, exactly as the relay allows: a caller cannot smuggle a
        // `path` alongside the bytes for a later layer to honour.
        if object
            .keys()
            .any(|key| !matches!(key.as_str(), "name" | "data_base64" | "data_url"))
        {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("{name}: only name and data_base64 (or data_url) are allowed"),
            ));
        }
        let data = match (
            object.get("data_base64").and_then(|value| value.as_str()),
            object.get("data_url").and_then(|value| value.as_str()),
        ) {
            (Some(base64), None) => base64,
            (None, Some(url)) => url,
            (Some(_), Some(_)) => {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!("{name}: give data_base64 or data_url, not both"),
                ))
            }
            (None, None) => {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!("{name}: data_base64 (or data_url) is required"),
                ))
            }
        };
        let bytes = office::decode_attachment(&office::Incoming { name, data })
            .map_err(|error| bad(StatusCode::UNPROCESSABLE_ENTITY, error.detail().to_string()))?;

        // Three documents at full length would crowd the bot's own prompt, so the message's budget
        // is spent in order and a document with no room left says so instead of arriving empty.
        let budget = office::MAX_EXTRACT_CHARS.min(office::MAX_MESSAGE_ATTACHMENT_CHARS - spent);
        if budget < 200 {
            blocks.push_str(&format!(
                "--- attachment: {name} (not included) ---\n\
                 [not included: this message already carries {} characters of attachments]\n",
                office::MAX_MESSAGE_ATTACHMENT_CHARS
            ));
            summaries.push(serde_json::json!({
                "name": name, "kind": null, "chars": 0, "truncated": true,
            }));
            continue;
        }

        let extraction = office::extract_with_budget(name, &bytes, budget)
            .map_err(|error| bad(StatusCode::UNPROCESSABLE_ENTITY, error.detail().to_string()))?;
        spent += extraction.chars();
        if !blocks.is_empty() {
            blocks.push('\n');
        }
        blocks.push_str(&extraction.block());
        summaries.push(extraction.summary());
    }

    Ok((blocks, summaries))
}

fn bad_ask_timeout() -> Fail {
    bad(
        StatusCode::UNPROCESSABLE_ENTITY,
        format!("timeout must be 1..{ASK_TIMEOUT_S:.0} seconds"),
    )
}

/// `from_profile` may be absent or null (both mean "the caller did not name itself"), otherwise it
/// must be a profile name.
pub(crate) fn sender_profile(body: &Value) -> Result<Option<String>, Fail> {
    match body.get("from_profile") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => match value.as_str() {
            Some(profile) if valid_profile(profile) => Ok(Some(profile.to_string())),
            _ => Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid from_profile")),
        },
    }
}

/// "No conversation yet" is a 409, not a 404: the bot exists, the app has just never opened it.

// ---- what a delivery hands back -------------------------------------------------------------

#[derive(Debug)]
pub(crate) struct Delivered {
    pub session_id: String,
    /// The assistant text of the completion event — the row the apps render under the message.
    pub reply: Option<String>,
}

// ---- waiting for the owner's answer ---------------------------------------------------------

// ---- the routes ------------------------------------------------------------------------------

/// The audit record says who spoke to whom and whether an answer came back; the words themselves
/// are the owner's conversation, not an audit artefact. `nbytes` is the labelled message's size,
/// never the message (Python did the same at `bot_message.py:129-135`).
fn audit(
    st: &AppState,
    kind: &str,
    profile: &str,
    method: &str,
    path: &str,
    nbytes: usize,
    outcome: &str,
) {
    st.audit.emit(
        kind,
        crate::audit::Event {
            profile: Some(profile),
            method: Some(method),
            path: Some(path),
            bytes: Some(nbytes),
            outcome: Some(outcome),
            ..crate::audit::Event::default()
        },
    );
}

fn message_body(profile: &str, plan: &MessagePlan, delivered: &Delivered) -> Value {
    let mut body = json!({
        "profile": profile,
        "from": plan.sender,
        "session_id": delivered.session_id,
        "text": plan.message,
        "reply": delivered.reply,
        "delivered": true,
    });
    // Only when there were attachments: six fields is the contract every existing caller reads, and
    // a message without a document must look exactly as it did.
    if !plan.attachments.is_empty() {
        body["attachments"] = Value::Array(plan.attachments.clone());
    }
    body
}

fn ask_body(profile: &str, plan: &AskPlan, session_id: &str, reply: Option<&str>) -> Value {
    json!({
        "profile": profile,
        "from": plan.sender,
        "session_id": session_id,
        "question": plan.message,
        "reply": reply,
        "answered": reply.is_some(),
    })
}

/// How a hand-off is recorded. Production passes `transfers::record`; the tests pass a recorder,
/// because the record's destination is resolved from the host's environment and a test must never
/// append to a real host's file.
pub(crate) trait RecordTransfer {
    #[allow(clippy::too_many_arguments)]
    fn record(
        &self,
        from_profile: Option<&str>,
        from_label: &str,
        to_profile: &str,
        session_id: Option<&str>,
        text: &str,
        at: f64,
    );
}

impl<F> RecordTransfer for F
where
    F: Fn(Option<&str>, &str, &str, Option<&str>, &str, f64),
{
    fn record(
        &self,
        from_profile: Option<&str>,
        from_label: &str,
        to_profile: &str,
        session_id: Option<&str>,
        text: &str,
        at: f64,
    ) {
        self(from_profile, from_label, to_profile, session_id, text, at)
    }
}

/// The production record: `transfers::record`, and a record that could not be written must not fail
/// the send.
pub(crate) fn record_transfer(
    st: &AppState,
) -> impl Fn(Option<&str>, &str, &str, Option<&str>, &str, f64) + '_ {
    move |from_profile, from_label, to_profile, session_id, text, at| {
        let _ = transfers::record(
            st,
            from_profile,
            from_label,
            to_profile,
            session_id,
            text,
            at,
        );
    }
}

/// The `message` route minus the HTTP plumbing — testable without an axum request.
pub(crate) async fn run_message<R: RecordTransfer + ?Sized>(
    st: &Arc<AppState>,
    profile: &str,
    raw: &[u8],
    record: &R,
) -> Result<Value, Fail> {
    let body = parse_body(raw)?;
    let plan = plan_message(profile, &body, disabled(st, profile))?;
    if !crate::harness::binding::has_binding_file(&st.home, profile) {
        return Err(bad(StatusCode::NOT_FOUND, "no such bot"));
    }
    run_harness_message(st, profile, &plan, record).await
}

/// One bot-to-bot message into a harness bot's own conversation.
///
/// The receiver's row is written **before** the turn and handed to it as the row that already holds
/// its words (`user_row`), so the agent reads the labelled sentence while the chat draws a structured
/// `bot-message` row: the sender's face, `Message from <Name>`, and the bare words. When the target
/// is answering, the same row queues behind that turn instead of a second one being written.
///
/// A sender with no profile (a cron job, the desktop pet) has no chat on this side to draw the row
/// in: the turn runs normally and writes the ordinary user row the engine path always wrote.
async fn run_harness_message<R: RecordTransfer + ?Sized>(
    st: &Arc<AppState>,
    profile: &str,
    plan: &MessagePlan,
    record: &R,
) -> Result<Value, Fail> {
    // A harness bot's conversation lives in the conversations table, not the legacy `bot_sessions`
    // pointer (which was written for engine sessions and has no row for a bot that never used one).
    // The first message mints it — a harness bot with no conversation yet is exactly the "open it
    // and send" case, not an error.
    let conversation = st.store.conversation_ensure(profile);
    st.store.set_push_prompt(profile, "program");

    let (user_row, sender_bot) = match plan.sender_profile.as_deref() {
        Some(sender_bot) => {
            let row = st.store.append_bot_message(
                profile,
                &conversation.id,
                sender_bot,
                profile,
                "in",
                &plan.message,
                &plan.text,
                None,
            );
            if let Some(stored) = st.store.harness_row(profile, row) {
                crate::harness_turn::publish_bot_message(profile, &stored);
            }
            (Some(row), Some(sender_bot.to_string()))
        }
        None => (None, None),
    };

    let forwarded = crate::harness_turn::forward_bot_message(
        st,
        profile,
        &plan.message,
        &conversation.id,
        user_row,
        Duration::from_secs_f64(REPLY_TIMEOUT_S),
    )
    .await?;
    let delivered = Delivered {
        session_id: conversation.id.clone(),
        reply: forwarded.reply.clone(),
    };

    record.record(
        plan.sender_profile.as_deref(),
        &plan.sender,
        profile,
        Some(&delivered.session_id),
        &plan.text,
        unix_now(),
    );
    audit(
        st,
        "bot_message",
        profile,
        &plan.sender,
        &format!("/v1/bots/{profile}/message"),
        plan.message.len(),
        if delivered.reply.is_some() { "replied" } else { "sent" },
    );

    // The sender's copy of the exchange, with the answer when this call waited for it.
    write_outgoing_exchange(
        st,
        &plan.sender,
        sender_bot.as_deref(),
        profile,
        &plan.text,
        delivered.reply.as_deref(),
    );
    Ok(message_body(profile, plan, &delivered))
}


/// The `ask` route minus the HTTP plumbing.
pub(crate) async fn run_ask<R: RecordTransfer + ?Sized>(
    st: &Arc<AppState>,
    profile: &str,
    raw: &[u8],
    record: &R,
) -> Result<Value, Fail> {
    let body = parse_body(raw)?;
    let plan = plan_ask(profile, &body, disabled(st, profile))?;
    if !crate::harness::binding::has_binding_file(&st.home, profile) {
        return Err(bad(StatusCode::NOT_FOUND, "no such bot"));
    }
    run_harness_ask(st, profile, &plan, record).await
}

/// The `ask` route's harness branch: the same structured row as a message, and the answer is the
/// turn's own reply — so a bot on this host can be asked by another bot, not only by an engine.
async fn run_harness_ask<R: RecordTransfer + ?Sized>(
    st: &Arc<AppState>,
    profile: &str,
    plan: &AskPlan,
    record: &R,
) -> Result<Value, Fail> {
    let conversation = st.store.conversation_ensure(profile);
    st.store.set_push_prompt(profile, "program");
    let user_row = match plan.sender_profile.as_deref() {
        Some(sender_bot) => {
            let row = st.store.append_bot_message(
                profile,
                &conversation.id,
                sender_bot,
                profile,
                "in",
                &plan.message,
                &plan.text,
                None,
            );
            if let Some(stored) = st.store.harness_row(profile, row) {
                crate::harness_turn::publish_bot_message(profile, &stored);
            }
            Some(row)
        }
        None => None,
    };
    let forwarded = crate::harness_turn::forward_bot_message(
        st,
        profile,
        &plan.message,
        &conversation.id,
        user_row,
        Duration::from_secs_f64(plan.timeout),
    )
    .await?;

    record.record(
        plan.sender_profile.as_deref(),
        &plan.sender,
        profile,
        Some(&conversation.id),
        &plan.text,
        unix_now(),
    );
    audit(
        st,
        "bot_ask",
        profile,
        &plan.sender,
        &format!("/v1/bots/{profile}/ask"),
        plan.message.len(),
        if forwarded.reply.is_some() { "answered" } else { "timeout" },
    );
    write_outgoing_exchange(
        st,
        &plan.sender,
        plan.sender_profile.as_deref(),
        profile,
        &plan.text,
        forwarded.reply.as_deref(),
    );
    Ok(ask_body(profile, plan, &conversation.id, forwarded.reply.as_deref()))
}

/// The sender's copy of one exchange, written into the sender's own current conversation.
///
/// Shared by the harness message and ask branches: `append_bot_message` resolves the sender's
/// conversation from the table itself, so the receiver's id never becomes the sender's row's home.
fn write_outgoing_exchange(
    st: &AppState,
    sender: &str,
    sender_profile: Option<&str>,
    target: &str,
    text: &str,
    reply: Option<&str>,
) {
    let Some(sender_bot) = sender_profile else { return };
    let conversation = st.store.conversation_ensure(sender_bot);
    let content = label(sender, target, text, Some(sender_bot));
    let row = st.store.append_bot_message(
        sender_bot,
        &conversation.id,
        sender_bot,
        target,
        "out",
        &content,
        text,
        reply,
    );
    if let Some(stored) = st.store.harness_row(sender_bot, row) {
        crate::harness_turn::publish_bot_message(sender_bot, &stored);
    }
}

/// `POST /v1/bots/{profile}/message` — deliver a message into a bot's canonical conversation.
pub async fn post_message(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    body: Bytes,
) -> Result<Json<Value>, Fail> {
    require_loopback(&peer, &headers)?;
    let record = record_transfer(&st);
    run_message(&st, &profile, &body, &record).await.map(Json)
}

/// `POST /v1/bots/{profile}/ask` — deliver a question, then wait for the owner's answer.
pub async fn post_ask(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    body: Bytes,
) -> Result<Json<Value>, Fail> {
    require_loopback_or_device(&st, &peer, &headers)?;
    let record = record_transfer(&st);
    run_ask(&st, &profile, &body, &record).await.map(Json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{RateLimiter, Tickets};
    use crate::pairing::Pairing;
    use crate::store::Store;
    use std::sync::Mutex;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duned-bot-message-{tag}-{}-{}",
            std::process::id(),
            unix_now()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_state(dir: &FsPath) -> AppState {
        AppState {
            store: Store::open(&dir.join("bridge.db")).unwrap(),
            pairing: Pairing::new(600.0),
            accounts: crate::accounts::Accounts::new(),
            tickets: Tickets::new(30.0, 300.0),
            limiter: RateLimiter::new(30, 60.0),
            salt: "test-salt".to_string(),
            public_host: "localhost".to_string(),
            // The pre-detection shape: a token file, and an engine that wants it.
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
            local_token: std::sync::Arc::new(crate::local_token::LocalToken::from_value(
                "test-local-token",
                dir.join("local.token"),
            )),
            routines_host: crate::routines_host::RoutineStore::in_dir(dir),
            audit: std::sync::Arc::new(crate::audit::AuditLog::in_dir(dir)),
        }
    }
}
