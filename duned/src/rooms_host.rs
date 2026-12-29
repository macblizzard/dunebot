//! Rooms this host owns, in process: the implementation `rooms.rs` calls.
//!
//! A host runs its own bots, as harness children, so it also owns a room's roster and its log:
//! both in `bridge.db` (schema 5, `store.rs`), and a send that asks each member's harness for one
//! turn. There is no engine here and no translator: `rooms.rs` has one path only, and it ends in
//! this module.
//!
//! ## What is stored, and why
//!
//! * A room is a **frozen roster**: membership is decided at creation (2–6 bots) and never edited.
//!   That is what the apps draw — faces from the members, no join, no "who is in this one today".
//! * The log is **append-only and dense**: `seq` runs 1, 2, 3… per room, which is the cursor the
//!   apps poll with (`GET …/log?since_seq=`).
//! * A **disband keeps the log and hides the room**. Deleting a chat is not a reason to shred what
//!   was said, and a `room_id` is never reused, so an old device that still polls it gets its
//!   transcript rather than a 404 that reads like "this never existed".
//!
//! ## The send, and its bound
//!
//! `POST …/send` appends the owner's line, then asks each member **in the room's member order** for
//! one turn and appends the answer as that bot's line. Sequential on purpose: the second bot reads
//! the first bot's answer in the prompt, which is the only thing that makes a group chat a
//! conversation rather than N private replies stapled together.
//!
//! A turn can hang (a wedged driver, a bot that never finishes), so the fan-out is bounded twice:
//! each member gets at most [`ROOM_TURN_SLICE`] (45 s) and the whole send at most
//! [`ROOM_SEND_BUDGET`] (90 s). A member that misses its slice while still answering keeps its turn
//! running — the harness's own whole-turn timeout ends it — and the room records **one** system
//! line naming that bot, then moves on. Nothing is swallowed: a failure that is not written into
//! the log is a failure the owner will meet again with no evidence.

use crate::auth::random_token;
use crate::harness::binding;
use crate::routes::AppState;
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

type Fail = (StatusCode, Json<Value>);

/// At most this long on any one member's turn.
pub(crate) const ROOM_TURN_SLICE: Duration = Duration::from_secs(45);
/// At most this long on the whole send, however many members the room has.
pub(crate) const ROOM_SEND_BUDGET: Duration = Duration::from_secs(90);

/// How many transcript lines a member is shown before it answers. Enough to follow the thread,
/// small enough that a long room does not turn every send into a context bill.
const PROMPT_LINES: i64 = 20;

/// A refusal in the shape every other room route answers: `{"detail": one sentence}`.
fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({ "detail": msg.into() })))
}

// ---------------------------------------------------------------------------------------------
// Reads and writes that both the route and the tests use
// ---------------------------------------------------------------------------------------------

/// The members stored on a room, as the app's `members` array. The JSON is written once at
/// creation and read whole; a row that somehow cannot be parsed reads as an empty roster rather
/// than failing the list.
fn members_of(room: &crate::store::Room) -> Vec<Value> {
    serde_json::from_str(&room.members).unwrap_or_default()
}

fn member_profiles(room: &crate::store::Room) -> Vec<String> {
    members_of(room)
        .iter()
        .filter_map(|m| m.get("profile").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// One room reduced to the fields the roster draws, with the last spoken line so a closed room can
/// still preview itself.
fn room_row(st: &AppState, room: &crate::store::Room) -> Value {
    let mut row = json!({
        "room_id": room.room_id,
        "name": room.name,
        "members": members_of(room),
        "created_at": room.created_at,
        "updated_at": room.updated_at,
        "latest_seq": room.latest_seq,
        "disbanded_at": room.disbanded_at,
        "capabilities": {
            "room_attachments_v1": true,
            "room_send_status_v1": true,
            "max_attachment_bytes": crate::room_attachments::MAX_FILE_BYTES,
            "max_attachments_per_message": crate::room_attachments::MAX_FILES_PER_MESSAGE,
            "max_message_attachment_bytes": crate::room_attachments::MAX_MESSAGE_BYTES,
        },
    });
    if let Some(event) = st.store.room_last_event(&room.room_id) {
        let owner = event.kind == "message.user";
        row["last_speaker"] = if owner { Value::Null } else { json!(event.label) };
        row["last_from_owner"] = json!(owner);
        let attachments = st.store.room_attachments_for_event(&room.room_id, &event.event_id);
        let preview = if !event.text.trim().is_empty() {
            event.text.clone()
        } else if attachments.len() == 1 && attachments[0].kind == "image" {
            "Photo".to_string()
        } else if attachments.len() == 1 {
            attachments[0].name.clone()
        } else if !attachments.is_empty() {
            format!("{} attachments", attachments.len())
        } else {
            event.text.clone()
        };
        row["last_text"] = json!(preview);
        row["last_at"] = json!(event.at);
    }
    row
}

/// One transcript line as a chat window draws it. `kind` is the wire vocabulary the apps already
/// decode (`message.user`, `message.member`), kept so they do not have to learn a second one.
fn event_row(event: &crate::store::RoomEvent, attachments: &[crate::store::RoomAttachmentRow]) -> Value {
    let (actor_kind, profile) = match event.kind.as_str() {
        "message.user" => ("user", Value::Null),
        "message.member" => ("bot", json!(event.speaker)),
        _ => ("system", Value::Null),
    };
    json!({
        "seq": event.seq,
        "event_id": event.event_id,
        "kind": event.kind,
        "actor": {
            "kind": actor_kind,
            "id": profile.clone(),
            "profile": profile,
            "label": event.label,
        },
        "text": event.text,
        "in_reply_to": event.in_reply_to,
        "at": event.at,
        "attachments": crate::room_attachments::descriptors_value(attachments),
    })
}

fn event_rows(st: &AppState, room_id: &str, events: &[crate::store::RoomEvent]) -> Vec<Value> {
    let ids: Vec<String> = events.iter().map(|e| e.event_id.clone()).collect();
    let mut map = st.store.room_attachments_map(room_id, &ids);
    events.iter().map(|event| {
        let attachments = map.remove(&event.event_id).unwrap_or_default();
        event_row(event, &attachments)
    }).collect()
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in name.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() { "room".to_string() } else { trimmed }
}

/// A short collision-resistant suffix. The room id is derived from the name so a person reading a
/// URL can tell rooms apart; the suffix is what makes it unique.
fn suffix() -> String {
    let raw: String = random_token(6).chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let lowered = raw.to_lowercase();
    if lowered.is_empty() { "id".to_string() } else { lowered }
}

/// One bot turn's answer, or the sentence saying why there is none. The sentence is what the room
/// writes into its log, so it must be safe to show: the harness's own error text, whitespace
/// collapsed and bounded, never a prompt.
fn sanitise(reason: &str) -> String {
    let flattened = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    if flattened.chars().count() > 240 {
        let cut: String = flattened.chars().take(240).collect();
        format!("{cut}…")
    } else if flattened.is_empty() {
        "it did not say why".to_string()
    } else {
        flattened
    }
}

/// Append one system line. Used for every failure a member produces, so the log never loses the
/// fact that a bot did not answer — and by the browser's room page, whose send is spawned and can
/// therefore fail where no response can say so.
pub(crate) fn append_system(st: &AppState, room_id: &str, text: &str) {
    st.store.room_append(
        room_id,
        &format!("sys-{}", random_token(8)),
        "message.system",
        None,
        "Room",
        text,
        crate::pairing::now(),
        None,
    );
}

// ---------------------------------------------------------------------------------------------
// The routes' bodies
// ---------------------------------------------------------------------------------------------

/// `POST /v1/rooms` on this host. The count, the name and duplicate members are already
/// validated by `rooms.rs`; the one check only a host that runs bots can make is that each named
/// bot exists **here**.
pub async fn create(st: &Arc<AppState>, name: &str, profiles: &[String]) -> Result<Json<Value>, Fail> {
    // The route has already checked this (`rooms::validated_members`), but a room is the one shape
    // every caller must agree on: a caller that reaches this function directly must not be able to
    // build a roster no route would accept.
    if profiles.len() < crate::rooms::MIN_MEMBERS || profiles.len() > crate::rooms::MAX_MEMBERS {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "a group chat has {}-{} bots",
                crate::rooms::MIN_MEMBERS,
                crate::rooms::MAX_MEMBERS
            ),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for profile in profiles {
        if !seen.insert(profile.as_str()) {
            return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "a bot is in the list twice"));
        }
        if !binding::has_binding_file(&st.home, profile) {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("`{profile}` is not a bot on this host"),
            ));
        }
    }
    let members: Vec<Value> = profiles
        .iter()
        .map(|profile| {
            json!({
                "profile": profile,
                "handle": profile,
                "display_name": profile,
            })
        })
        .collect();
    let members_json = Value::Array(members.clone()).to_string();
    let created_at = crate::pairing::now();

    // The id is derived from the name, so two rooms with one name are still distinguishable in a
    // URL. A collision is retried rather than reopening the older room.
    let mut room_id = String::new();
    let mut created = false;
    for _ in 0..6 {
        room_id = format!("{}-{}", slug(name), suffix());
        if st.store.room_create(&room_id, name, &members_json, created_at) {
            created = true;
            break;
        }
    }
    if !created {
        return Err(bad(
            StatusCode::SERVICE_UNAVAILABLE,
            "could not mint a room id — try again",
        ));
    }
    Ok(Json(json!({
        "room": {
            "room_id": room_id,
            "name": name,
            "members": members,
            "created_at": created_at,
        }
    })))
}

/// `GET /v1/rooms` on a direct host: the owner's rooms, newest first.
pub async fn list(st: &Arc<AppState>) -> Result<Json<Value>, Fail> {
    let rooms: Vec<Value> = st.store.room_list(50).iter().map(|room| room_row(st, room)).collect();
    Ok(Json(json!({ "rooms": rooms })))
}

/// `GET /v1/rooms/{room_id}/log` on a direct host. `since_seq` polls forward, `before` pages back,
/// and neither asks for the newest page. A hidden (disbanded) room still answers: its log is kept
/// on purpose, and an open device must not lose the thread it is reading.
pub async fn log(
    st: &Arc<AppState>,
    room_id: &str,
    since_seq: Option<i64>,
    before: Option<i64>,
    limit: Option<i64>,
) -> Result<Json<Value>, Fail> {
    if st.store.room_get(room_id).is_none() {
        return Err(bad(StatusCode::NOT_FOUND, "no such room"));
    }
    let rows = st.store.room_events(room_id, since_seq, before, limit.unwrap_or(200));
    let events = event_rows(st, room_id, &rows);
    Ok(Json(json!({
        "events": events,
        "latest_seq": st.store.room_latest_seq(room_id),
    })))
}

/// `POST /v1/rooms/{room_id}/send` on a direct host.
///
/// The owner's line is written before any turn is asked for, so an app that gave up waiting still
/// finds it in the log on its next poll — the app already refreshes after a failed send for exactly
/// that reason. Then the members answer in order, under the bounds in this module's header.
pub async fn send(
    st: &Arc<AppState>,
    room_id: &str,
    text: &str,
    event_id: Option<String>,
) -> Result<Json<Value>, Fail> {
    send_message(st, room_id, text, event_id, &[], false).await
}

/// Stable payload fingerprint for a modern send: normalized text + ordered attachment hashes.
fn send_fingerprint(st: &AppState, room_id: &str, text: &str, attachment_ids: &[String]) -> String {
    let mut material = text.trim().to_string();
    for id in attachment_ids {
        material.push('\0');
        if let Some(row) = st.store.room_attachment_get(room_id, id) {
            material.push_str(&row.sha256);
            material.push(':');
            material.push_str(&row.byte_count.to_string());
        } else {
            material.push_str("missing");
        }
    }
    crate::auth::sha256_hex(material.as_bytes())
}

fn member_outcome_append(
    st: &AppState, room_id: &str, bot: &str, event_id: &str, outcome: Result<String, String>,
    any_failed: &mut bool,
) {
    match outcome {
        Ok(answer) if !answer.trim().is_empty() => {
            st.store.room_append(room_id, &format!("evt-{}", random_token(8)), "message.member",
                Some(bot), bot, answer.trim(), crate::pairing::now(), Some(event_id));
            st.store.room_send_member_update(room_id, event_id, bot, "done", None, crate::pairing::now());
        }
        Ok(_) => {
            *any_failed = true;
            append_system(st, room_id, &format!("{bot} answered with nothing, so its turn was not added"));
            st.store.room_send_member_update(room_id, event_id, bot, "failed", Some("empty answer"), crate::pairing::now());
        }
        Err(reason) => {
            *any_failed = true;
            append_system(st, room_id, &format!("{bot} could not answer: {}", sanitise(&reason)));
            st.store.room_send_member_update(room_id, event_id, bot, "failed", Some(&sanitise(&reason)), crate::pairing::now());
        }
    }
}

fn materialize_for_member(
    st: &AppState, room_id: &str, event_id: &str, bot: &str,
) -> Result<Vec<String>, String> {
    let rows = st.store.room_attachments_for_event(room_id, event_id);
    let mut refs = Vec::new();
    for row in &rows {
        let bytes = std::fs::read(crate::room_attachments::storage_path(st, room_id, &row.storage_name))
            .map_err(|e| format!("cannot read attachment for {bot}: {e}"))?;
        if bytes.len() as i64 != row.byte_count || crate::auth::sha256_hex(&bytes) != row.sha256 {
            return Err(format!("attachment `{}` failed integrity verification", row.name));
        }
        let image = crate::harness::images::image_mime(&row.name).is_some();
        let folder = if image { "images" } else { "attachments" };
        let safe: String = row.name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '-' }).collect();
        let stored = format!("room_{}_{}", random_token(10), safe.trim_matches('-'));
        let dir = st.data_home.join("profiles").join(bot).join(folder);
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot prepare {bot}'s room files: {e}"))?;
        std::fs::write(dir.join(&stored), &bytes)
            .map_err(|e| format!("cannot materialize attachment for {bot}: {e}"))?;
        let marker = if image { "@image:" } else { "@file:" };
        refs.push(format!("{marker}profiles/{bot}/{folder}/{stored}"));
    }
    Ok(refs)
}

fn room_send_queue(room_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    static QUEUES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = std::sync::OnceLock::new();
    let map = QUEUES.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    let mut guard = map.lock().unwrap();
    guard.entry(room_id.to_string()).or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))).clone()
}

/// Startup reconciliation: accepted/responding sends left by a previous process become
/// interrupted. Already-started member work is never blindly re-executed; only status is truthful.
pub async fn recover_interrupted_sends(st: &Arc<AppState>) {
    let at = crate::pairing::now();
    for send in st.store.room_sends_nonterminal() {
        st.store.room_send_interrupt(&send.room_id, &send.event_id, at);
        append_system(st, &send.room_id,
            "The host restarted before this group send finished; unconfirmed replies were not repeated.");
    }
}

async fn run_fan_out<F, Fut>(
    st: &Arc<AppState>, room: &crate::store::Room, event_id: &str, _owner_seq: i64,
    turn: F, slice_ceiling: Duration, budget: Duration,
) -> bool
where
    F: Fn(String, String) -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    st.store.room_send_update(&room.room_id, event_id, "responding", crate::pairing::now());
    let deadline = tokio::time::Instant::now() + budget;
    let mut any_failed = false;
    for bot in member_profiles(room) {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let slice = remaining.min(slice_ceiling);
        if slice.is_zero() {
            any_failed = true;
            append_system(st, &room.room_id,
                &format!("{bot} did not answer: the room's {budget_s}s ran out", budget_s = budget.as_secs()));
            st.store.room_send_member_update(&room.room_id, event_id, &bot, "timeout", Some("room budget ran out"), crate::pairing::now());
            continue;
        }
        if !st.store.room_send_member_claim(&room.room_id, event_id, &bot, crate::pairing::now()) {
            continue;
        }
        let refs = match materialize_for_member(st, &room.room_id, event_id, &bot) {
            Ok(refs) => refs,
            Err(reason) => {
                any_failed = true;
                append_system(st, &room.room_id, &format!("{bot} could not receive the room files: {reason}"));
                st.store.room_send_member_update(&room.room_id, event_id, &bot, "failed", Some(&reason), crate::pairing::now());
                continue;
            }
        };
        let prompt = turn_prompt_with(st, room, &refs);
        let outcome = match tokio::time::timeout(slice, turn(bot.clone(), prompt)).await {
            Ok(result) => result,
            Err(_) => {
                any_failed = true;
                append_system(st, &room.room_id,
                    &format!("{bot} did not answer within {}s, so the room carried on", slice.as_secs().max(1)));
                st.store.room_send_member_update(&room.room_id, event_id, &bot, "timeout", Some("member turn timed out"), crate::pairing::now());
                for reference in &refs {
                    if let Some(rel) = reference.strip_prefix("@image:").or_else(|| reference.strip_prefix("@file:")) {
                        let _ = std::fs::remove_file(st.data_home.join(rel));
                    }
                }
                continue;
            }
        };
        // Per-member copies are short-lived staging: remove them once the turn has returned so
        // another session cannot keep reading room bytes from a bot's profile folder.
        for reference in &refs {
            if let Some(rel) = reference.strip_prefix("@image:").or_else(|| reference.strip_prefix("@file:")) {
                let _ = std::fs::remove_file(st.data_home.join(rel));
            }
        }
        member_outcome_append(st, &room.room_id, &bot, event_id, outcome, &mut any_failed);
    }
    let status = if any_failed { "partial" } else { "completed" };
    st.store.room_send_update(&room.room_id, event_id, status, crate::pairing::now());
    !any_failed
}

fn send_status_value(st: &AppState, room_id: &str, send: &crate::store::RoomSendRow,
                     attachments: &[crate::store::RoomAttachmentRow],
                     members: &[crate::store::RoomSendMemberRow], duplicate: bool) -> Value {
    let owner_seq = send.owner_seq.unwrap_or(0);
    let events = if owner_seq > 0 {
        event_rows(st, room_id, &st.store.room_events(room_id, Some(owner_seq - 1), None, 200))
    } else { Vec::new() };
    let event = if owner_seq > 0 {
        st.store.room_events(room_id, Some(owner_seq - 1), None, 1).first()
            .map(|e| event_row(e, attachments)).unwrap_or(Value::Null)
    } else { Value::Null };
    json!({
        "accepted": true,
        "duplicate": duplicate,
        "event_id": send.event_id,
        "seq": owner_seq,
        "status": send.status,
        "event": event,
        "events": events,
        "attachments": crate::room_attachments::descriptors_value(attachments),
        "members": members.iter().map(|m| json!({
            "bot": m.bot, "status": m.status, "detail": m.detail, "updated_at": m.updated_at,
        })).collect::<Vec<_>>(),
        "latest_seq": st.store.room_latest_seq(room_id),
    })
}

/// Modern room send: atomic ledger claim + optional staged attachments + sync or async fan-out.
pub async fn send_message(
    st: &Arc<AppState>, room_id: &str, text: &str, client_event_id: Option<String>,
    attachment_ids: &[String], async_send: bool,
) -> Result<Json<Value>, Fail> {
    let room = match st.store.room_get(room_id) {
        Some(room) => room,
        None => return Err(bad(StatusCode::NOT_FOUND, "no such room")),
    };
    if room.disbanded_at.is_some() {
        return Err(bad(StatusCode::CONFLICT, "this room was disbanded"));
    }
    let now = crate::pairing::now();
    let generated = client_event_id.as_deref().map(str::trim).map(str::is_empty).unwrap_or(true);
    let event_id = client_event_id
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| format!("evt-{}", random_token(8)));
    if text.trim().is_empty() && attachment_ids.is_empty() {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({
            "detail": "a group message needs text or at least one attachment",
            "code": "empty_message"
        }))));
    }
    if attachment_ids.len() > crate::room_attachments::MAX_FILES_PER_MESSAGE {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({
            "detail": "at most 4 attachments may be sent in one group message",
            "code": "too_many_attachments"
        }))));
    }
    let fingerprint = send_fingerprint(st, room_id, text, attachment_ids);
    let members = member_profiles(&room);
    let claim = st.store.room_send_claim(room_id, &event_id, &fingerprint, text, attachment_ids, &members, now);
    match claim {
        crate::store::RoomSendClaim::Conflict => Err((StatusCode::CONFLICT, Json(json!({
            "detail": "that event id was already used for different content",
            "code": "event_id_conflict"
        })))),
        crate::store::RoomSendClaim::Rejected(reason) => Err((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({
            "detail": reason, "code": "invalid_send"
        })))),
        crate::store::RoomSendClaim::Existing { send, attachments, members } => {
            let mut value = send_status_value(st, room_id, &send, &attachments, &members, true);
            value["at"] = json!(now);
            Ok(Json(value))
        }
        crate::store::RoomSendClaim::Created { owner_seq, send, attachments, .. } => {
            if async_send && !generated {
                let st2 = Arc::clone(st);
                let room2 = room.clone();
                let rid = room_id.to_string();
                let eid = event_id.clone();
                tokio::spawn(async move {
                    let rid2 = rid.clone();
                    let queue = room_send_queue(&room2.room_id);
                    let _turn = queue.lock().await;
                    run_fan_out(&st2, &room2, &eid, owner_seq,
                        |bot, prompt| {
                            let st3 = Arc::clone(&st2);
                            let rid3 = rid2.clone();
                            async move { ask_member(st3, &rid3, bot, prompt).await }
                        },
                        ROOM_TURN_SLICE, ROOM_SEND_BUDGET).await;
                });
                let mut value = send_status_value(st, room_id, &send, &attachments, &[], false);
                value["at"] = json!(now);
                value["accepted"] = json!(true);
                return Ok(Json(value));
            }
            let run_st = Arc::clone(st);
            let queue = room_send_queue(&room.room_id);
            let _turn = queue.lock().await;
            run_fan_out(&run_st, &room, &event_id, owner_seq,
                |bot, prompt| ask_member(Arc::clone(st), room_id, bot, prompt),
                ROOM_TURN_SLICE, ROOM_SEND_BUDGET).await;
            let send_now = st.store.room_send_get(room_id, &event_id).unwrap_or(send);
            let attached = st.store.room_attachments_for_event(room_id, &event_id);
            let member_rows = st.store.room_send_members(room_id, &event_id);
            let mut value = send_status_value(st, room_id, &send_now, &attached, &member_rows, false);
            value["at"] = json!(now);
            Ok(Json(value))
        }
    }
}

/// `GET /v1/rooms/{room_id}/sends/{event_id}` — exact idempotent send status lookup.
pub async fn send_status(st: &Arc<AppState>, room_id: &str, event_id: &str) -> Result<Json<Value>, Fail> {
    let Some(send) = st.store.room_send_get(room_id, event_id) else {
        if st.store.room_get(room_id).is_none() {
            return Err(bad(StatusCode::NOT_FOUND, "no such room"));
        }
        return Err((StatusCode::NOT_FOUND, Json(json!({
            "detail": "no send with that event id", "code": "send_not_found"
        }))));
    };
    let attachments = st.store.room_attachments_for_event(room_id, event_id);
    let members = st.store.room_send_members(room_id, event_id);
    Ok(Json(send_status_value(st, room_id, &send, &attachments, &members, false)))
}

/// The fan-out, with the bot turn as a parameter so tests can answer without a harness.
///
/// Production passes [`ask_member`]; a test passes a closure that answers (or fails) at once. The
/// bound below is on the *awaited* work, not a spawned task, which is what makes "the call cannot
/// hang" a property a test can observe.
pub(crate) async fn send_with<F, Fut>(
    st: &Arc<AppState>,
    room: &crate::store::Room,
    text: &str,
    client_event_id: Option<String>,
    turn: F,
) -> Result<Json<Value>, Fail>
where
    F: Fn(String, String) -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    send_with_bounds(st, room, text, client_event_id, turn, ROOM_TURN_SLICE, ROOM_SEND_BUDGET).await
}

/// The fan-out proper, with the two bounds as parameters so a test can shrink them without waiting
/// 45 seconds for a wedged bot. Production passes the constants above.
#[allow(clippy::too_many_arguments)]
async fn send_with_bounds<F, Fut>(
    st: &Arc<AppState>,
    room: &crate::store::Room,
    text: &str,
    client_event_id: Option<String>,
    turn: F,
    slice_ceiling: Duration,
    budget: Duration,
) -> Result<Json<Value>, Fail>
where
    F: Fn(String, String) -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    let now = crate::pairing::now();
    let event_id = client_event_id
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| format!("evt-{}", random_token(8)));
    let fingerprint = send_fingerprint(st, &room.room_id, text, &[]);
    let members = member_profiles(room);
    match st.store.room_send_claim(&room.room_id, &event_id, &fingerprint, text, &[], &members, now) {
        crate::store::RoomSendClaim::Conflict => Err((StatusCode::CONFLICT, Json(json!({
            "detail": "that event id was already used for different content", "code": "event_id_conflict"
        })))),
        crate::store::RoomSendClaim::Rejected(reason) => Err((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({
            "detail": reason, "code": "invalid_send"
        })))),
        crate::store::RoomSendClaim::Existing { send, attachments, members } => {
            let mut value = send_status_value(st, &room.room_id, &send, &attachments, &members, true);
            value["at"] = json!(now);
            Ok(Json(value))
        }
        crate::store::RoomSendClaim::Created { owner_seq, send, .. } => {
            let queue = room_send_queue(&room.room_id);
            let _turn = queue.lock().await;
            run_fan_out(st, room, &event_id, owner_seq, turn, slice_ceiling, budget).await;
            let send_now = st.store.room_send_get(&room.room_id, &event_id).unwrap_or(send);
            let attached = st.store.room_attachments_for_event(&room.room_id, &event_id);
            let member_rows = st.store.room_send_members(&room.room_id, &event_id);
            let mut value = send_status_value(st, &room.room_id, &send_now, &attached, &member_rows, false);
            value["at"] = json!(now);
            Ok(Json(value))
        }
    }
}

/// What one member is sent: who it is, who else is in the room, and the room so far.
///
/// The transcript is included because the members answer in order — each one must be able to see
/// what the bots before it already said, otherwise the "room" is N monologues. It is the room's
/// own log, not the bot's private transcript: the two are different conversations and mixing them
/// would leak a private chat into a group.
fn turn_prompt_with(st: &AppState, room: &crate::store::Room, refs: &[String]) -> String {
    let profiles = member_profiles(room);
    let others: Vec<String> = profiles
        .iter()
        .map(|p| format!("@{p}"))
        .collect();
    let mut prompt = format!(
        "You are in the group chat \"{}\" with {} and its owner.\n\n",
        room.name,
        others.join(", ")
    );
    let lines = st.store.room_events(&room.room_id, None, None, PROMPT_LINES);
    if !lines.is_empty() {
        prompt.push_str("The room so far:\n");
        let mut budget = 8_000usize;
        for line in &lines {
            let speaker = if line.kind == "message.user" {
                "you".to_string()
            } else if line.kind == "message.system" {
                continue;
            } else {
                format!("@{}", line.label)
            };
            let text = line.text.trim();
            if text.is_empty() || budget < text.len() + speaker.len() + 4 {
                continue;
            }
            budget -= text.len() + speaker.len() + 4;
            prompt.push_str(&format!("{speaker}: {text}\n"));
        }
        prompt.push('\n');
    }
    if !refs.is_empty() {
        prompt.push_str("Files attached by the owner for this message (read their actual content):\n");
        for reference in refs {
            prompt.push_str(reference);
            prompt.push('\n');
        }
        prompt.push('\n');
    }
    prompt.push_str(
        "Answer once, briefly, as yourself — a normal chat message. Other bots will answer too; do \
         not repeat what they already said.",
    );
    prompt
}

/// Ask one member for its line — in the conversation that belongs to **this room and this member**.
///
/// It used to call `fire_routine_turn`, which speaks in the bot's chat conversation, so the line a
/// bot wrote here also appeared in its direct chat. The room's conversation is minted on first use
/// and archived, so it can never take the bot's current slot (`store::Store::room_conversation_ensure`
/// says why). A pair whose conversation cannot be stored is a refused turn, never a fallback to the
/// chat: falling back is the bug.
async fn ask_member(
    st: Arc<AppState>,
    room_id: &str,
    bot: String,
    prompt: String,
) -> Result<String, String> {
    let conversation = st
        .store
        .room_conversation_ensure(room_id, &bot)
        .ok_or_else(|| {
            format!("{bot} has no conversation for this room, so its turn was not asked")
        })?;
    let fire = crate::harness_turn::fire_room_turn(st, &bot, &prompt, &conversation)
        .await
        .map_err(|refusal| refusal.sentence().to_string())?;
    let (status, detail, said) = fire.outcome_with_text().await;
    match (status.as_str(), said) {
        ("ok", Some(text)) if !text.trim().is_empty() => Ok(text),
        ("ok", _) => Err("it finished without saying anything".to_string()),
        _ => Err(detail),
    }
}

/// `POST /v1/rooms/{room_id}/rename` on a direct host.
pub async fn rename(st: &Arc<AppState>, room_id: &str, name: &str) -> Result<Json<Value>, Fail> {
    match st.store.room_get(room_id) {
        None => return Err(bad(StatusCode::NOT_FOUND, "no such room")),
        Some(room) if room.disbanded_at.is_some() => {
            return Err(bad(StatusCode::CONFLICT, "this room was disbanded"))
        }
        Some(_) => {}
    }
    if !st.store.room_rename(room_id, name, crate::pairing::now()) {
        return Err(bad(StatusCode::NOT_FOUND, "no such room"));
    }
    Ok(Json(json!({ "room_id": room_id, "name": name })))
}

/// `POST /v1/rooms/{room_id}/disband` on a direct host: hide the room, keep its log.
pub async fn disband(st: &Arc<AppState>, room_id: &str) -> Result<Json<Value>, Fail> {
    if st.store.room_get(room_id).is_none() {
        return Err(bad(StatusCode::NOT_FOUND, "no such room"));
    }
    if !st.store.room_disband(room_id, crate::pairing::now()) {
        return Err(bad(StatusCode::CONFLICT, "this room was already disbanded"));
    }
    Ok(Json(json!({ "room_id": room_id, "disbanded": true })))
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    /// A host, and `bots` written as harness-backed bots so `create` accepts them. The binding's
    /// contents are never read on this path — only its existence — so an empty file is enough and
    /// no driver is spawned.
    fn host(tag: &str, bots: &[&str]) -> (Arc<AppState>, std::path::PathBuf) {
        let dir = crate::test_support::scratch(tag);
        let st = Arc::new(crate::test_support::state(&dir));
        for bot in bots {
            let harness = crate::harness::binding::harness_home(&st.home, bot);
            std::fs::create_dir_all(&harness).unwrap();
            std::fs::write(harness.join("binding.json"), "{}").unwrap();
        }
        (st, dir)
    }

    async fn make_room(st: &Arc<AppState>, name: &str, bots: &[&str]) -> crate::store::Room {
        let profiles: Vec<String> = bots.iter().map(|b| (*b).to_string()).collect();
        let body = create(st, name, &profiles).await.expect("room created");
        let id = body.0["room"]["room_id"].as_str().unwrap().to_string();
        st.store.room_get(&id).expect("stored room")
    }

    /// A stub that answers as `<bot>: <prompt length>` — enough to prove order and per-bot lines.
    fn stub() -> impl Fn(String, String) -> std::future::Ready<Result<String, String>> + Clone {
        |bot: String, prompt: String| {
            std::future::ready(Ok(format!("{bot} heard {} chars", prompt.len())))
        }
    }

    #[tokio::test]
    async fn create_stores_the_roster_and_refuses_a_stranger() {
        let (st, dir) = host("rooms-create", &["aria", "cody"]);
        let room = make_room(&st, "Lab", &["aria", "cody"]).await;
        assert_eq!(room.name, "Lab");
        assert_eq!(member_profiles(&room), vec!["aria", "cody"]);
        assert!(room.room_id.starts_with("lab-"), "the id is derived from the name");

        let profiles = vec!["aria".to_string(), "nobody".to_string()];
        let refused = create(&st, "Other", &profiles).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(refused.1.0["detail"].as_str().unwrap().contains("nobody"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn create_refuses_a_duplicate_member() {
        // The duplicate check is `rooms::validated_members`, which the route runs first; this
        // pins that a room cannot be born with one bot twice, which would make it answer its own
        // line twice.
        let (st, dir) = host("rooms-dupe", &["aria", "cody"]);
        let body = crate::rooms::CreateBody {
            name: "Twice".to_string(),
            members: vec![
                crate::rooms::MemberIn { profile: "aria".to_string() },
                crate::rooms::MemberIn { profile: "aria".to_string() },
            ],
        };
        let refused = create(&st, "Twice", &["aria".to_string(), "aria".to_string()])
            .await
            .unwrap_err();
        assert_eq!(refused.0, StatusCode::UNPROCESSABLE_ENTITY);
        // And the shared validator, which is what `rooms.rs` calls first, says the same:
        assert!(crate::rooms::validated_members(&body).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn list_is_newest_first_and_previews_the_last_line() {
        let (st, dir) = host("rooms-list", &["aria", "cody"]);
        let first = make_room(&st, "First", &["aria", "cody"]).await;
        // A distinguishable creation time; the store orders on it, not on insertion order.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let second = make_room(&st, "Second", &["aria", "cody"]).await;
        st.store.room_append(&first.room_id, "e1", "message.member", Some("aria"), "aria",
                             "the last thing said", crate::pairing::now(), None);

        let body = list(&st).await.unwrap().0;
        let rooms = body["rooms"].as_array().unwrap();
        assert_eq!(rooms.len(), 2);
        assert_eq!(rooms[0]["room_id"], json!(second.room_id), "newest first");
        let row = rooms.iter().find(|r| r["room_id"] == json!(first.room_id)).unwrap();
        assert_eq!(row["last_speaker"], json!("aria"));
        assert_eq!(row["last_from_owner"], json!(false));
        assert_eq!(row["last_text"], json!("the last thing said"));
        assert_eq!(row["members"].as_array().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn log_pages_oldest_first_with_before_and_limit() {
        let (st, dir) = host("rooms-log", &["aria", "cody"]);
        let room = make_room(&st, "Paged", &["aria", "cody"]).await;
        for n in 0..5 {
            st.store.room_append(&room.room_id, &format!("e{n}"), "message.user", None, "you",
                                 &format!("line {n}"), crate::pairing::now(), None);
        }
        let page = log(&st, &room.room_id, None, None, Some(3)).await.unwrap().0;
        let texts: Vec<&str> = page["events"].as_array().unwrap().iter()
            .map(|e| e["text"].as_str().unwrap()).collect();
        assert_eq!(texts, vec!["line 2", "line 3", "line 4"], "the newest page, oldest first");
        assert_eq!(page["latest_seq"], json!(5));

        let older = log(&st, &room.room_id, None, Some(3), Some(2)).await.unwrap().0;
        let texts: Vec<&str> = older["events"].as_array().unwrap().iter()
            .map(|e| e["text"].as_str().unwrap()).collect();
        assert_eq!(texts, vec!["line 0", "line 1"], "paging back stays oldest-first");

        let delta = log(&st, &room.room_id, Some(3), None, Some(10)).await.unwrap().0;
        let texts: Vec<&str> = delta["events"].as_array().unwrap().iter()
            .map(|e| e["text"].as_str().unwrap()).collect();
        assert_eq!(texts, vec!["line 3", "line 4"]);

        let unknown = log(&st, "nope", None, None, None).await.unwrap_err();
        assert_eq!(unknown.0, StatusCode::NOT_FOUND);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn send_appends_the_owner_then_each_member_in_roster_order() {
        let (st, dir) = host("rooms-send", &["aria", "cody"]);
        let room = make_room(&st, "Talk", &["aria", "cody"]).await;
        let _ = send_with(&st, &room, "hello room", Some("client-1".into()), stub()).await.unwrap();

        let events = st.store.room_events(&room.room_id, None, None, 50);
        let spoken: Vec<(&str, &str)> = events.iter()
            .map(|e| (e.kind.as_str(), e.label.as_str())).collect();
        assert_eq!(spoken, vec![
            ("message.user", "you"),
            ("message.member", "aria"),
            ("message.member", "cody"),
        ], "the owner speaks first, then the roster in order");
        assert_eq!(events[0].event_id, "client-1", "the app's event id is kept");
        assert_eq!(events[1].speaker.as_deref(), Some("aria"));
        assert!(events[1].text.starts_with("aria heard"), "the bot's text is its own line");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_failing_member_writes_one_system_line_and_the_rest_still_answer() {
        let (st, dir) = host("rooms-fail", &["aria", "cody"]);
        let room = make_room(&st, "Mixed", &["aria", "cody"]).await;
        let turn = |bot: String, _prompt: String| {
            let failed = bot == "aria";
            async move {
                if failed { Err("the driver exited with status 7".to_string()) }
                else { Ok("cody is here".to_string()) }
            }
        };
        let _ = send_with(&st, &room, "anyone?", None, turn).await.unwrap();

        let events = st.store.room_events(&room.room_id, None, None, 50);
        let system: Vec<&crate::store::RoomEvent> =
            events.iter().filter(|e| e.kind == "message.system").collect();
        assert_eq!(system.len(), 1, "one line per failure, never a silent skip");
        assert!(system[0].text.contains("aria"), "the line names the bot");
        assert!(system[0].text.contains("status 7"), "and says why");
        assert!(!system[0].text.contains('\n'), "one line means one line");
        assert_eq!(events.last().unwrap().kind, "message.member");
        assert_eq!(events.last().unwrap().label, "cody");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_member_that_overruns_its_slice_does_not_hold_the_send() {
        // Two bots whose turns never finish. With the slice shrunk to 20 ms, the send must still
        // return, and each bot must leave exactly one system line — the bound is the promise, not
        // an implementation detail.
        let (st, dir) = host("rooms-bound", &["aria", "cody"]);
        let room = make_room(&st, "Slow", &["aria", "cody"]).await;
        let turn = |_bot: String, _prompt: String| {
            std::future::pending::<Result<String, String>>()
        };
        let started = tokio::time::Instant::now();
        let body = send_with_bounds(
            &st,
            &room,
            "ping",
            None,
            turn,
            Duration::from_millis(20),
            Duration::from_secs(5),
        )
        .await
        .unwrap()
        .0;
        assert!(started.elapsed() < Duration::from_secs(2), "the call is bounded, not the turn");
        assert_eq!(body["latest_seq"], json!(3), "owner + one system line per silent bot");
        let events = st.store.room_events(&room.room_id, None, None, 10);
        let system: Vec<&str> = events.iter()
            .filter(|e| e.kind == "message.system")
            .map(|e| e.text.as_str())
            .collect();
        assert_eq!(system.len(), 2, "one line each, naming each bot");
        assert!(system[0].contains("aria") && system[1].contains("cody"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn rename_and_disband_hide_but_keep_the_log() {
        let (st, dir) = host("rooms-lifecycle", &["aria", "cody"]);
        let room = make_room(&st, "Old name", &["aria", "cody"]).await;
        st.store.room_append(&room.room_id, "e1", "message.user", None, "you", "kept",
                             crate::pairing::now(), None);

        let _ = rename(&st, &room.room_id, "New name").await.unwrap();
        assert_eq!(st.store.room_get(&room.room_id).unwrap().name, "New name");

        let _ = disband(&st, &room.room_id).await.unwrap();
        assert!(list(&st).await.unwrap().0["rooms"].as_array().unwrap().is_empty(),
                "a disbanded room leaves the list");
        let kept = log(&st, &room.room_id, None, None, None).await.unwrap().0;
        assert_eq!(kept["events"].as_array().unwrap().len(), 1, "the log is kept");
        assert_eq!(kept["events"][0]["text"], json!("kept"));

        // A hidden room cannot be renamed back into sight or spoken in.
        assert_eq!(rename(&st, &room.room_id, "Again").await.unwrap_err().0, StatusCode::CONFLICT);
        assert_eq!(send(&st, &room.room_id, "hi", None).await.unwrap_err().0, StatusCode::CONFLICT);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_room_survives_a_restart() {
        let dir = crate::test_support::scratch("rooms-restart");
        let room_id;
        {
            let st = Arc::new(crate::test_support::state(&dir));
            for bot in ["aria", "cody"] {
                let harness = crate::harness::binding::harness_home(&st.home, bot);
                std::fs::create_dir_all(&harness).unwrap();
                std::fs::write(harness.join("binding.json"), "{}").unwrap();
            }
            let room = make_room(&st, "Durable", &["aria", "cody"]).await;
            st.store.room_append(&room.room_id, "e1", "message.user", None, "you", "before",
                                 crate::pairing::now(), None);
            room_id = room.room_id;
        }
        // A second `Store` over the same file is the restart: nothing is cached in the first.
        let store = Store::open(&dir.join("bridge.db")).expect("reopened");
        let room = store.room_get(&room_id).expect("room survived");
        assert_eq!(room.name, "Durable");
        assert_eq!(store.room_events(&room_id, None, None, 10)[0].text, "before");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A line a bot writes in a room is not a line in its direct chat: the room's turn speaks in a
    /// conversation of the room's own, one per `(room, member)`, and the chat the apps open is left
    /// with exactly the rows it had.
    ///
    /// This drives the real member path (`ask_member` → `fire_room_turn` → `drive_turn`). Each
    /// binding names a real driver and the test image has no such binary, so every turn ends in an
    /// error at the spawn — after the user row is written, which is the row this test reads without
    /// an ACP child.
    #[tokio::test]
    async fn a_room_turn_answers_in_the_rooms_conversation_not_the_bots_chat() {
        let (st, dir) = host("rooms-isolated", &["zoned", "zoro"]);
        // A binding that names a real driver the image does not have: the turn fails at the spawn,
        // which is after `drive_turn` wrote its rows.
        for bot in ["zoned", "zoro"] {
            let harness = crate::harness::binding::harness_home(&st.home, bot);
            std::fs::write(harness.join("binding.json"), r#"{"harness":"opencode"}"#).unwrap();
        }
        // A room needs two members, so this one has a second bot whose chat is never seeded: the
        // assertions below are about `zoned`, and `zoro` must be untouched in the same way.
        let first = make_room(&st, "First", &["zoned", "zoro"]).await;
        let second = make_room(&st, "Second", &["zoned", "zoro"]).await;
        let chat = st.store.conversation_ensure("zoned");
        st.store.append_harness_message_to(
            "zoned", &chat.id, &chat.id, "turn-chat", "user", "hello zoned",
        );

        for room in [&first, &second] {
            for bot in ["zoned", "zoro"] {
                let said = ask_member(
                    Arc::clone(&st),
                    &room.room_id,
                    bot.to_string(),
                    "hello room".to_string(),
                )
                .await;
                assert!(said.is_err(), "a bot whose driver cannot start does not answer");
            }
        }

        let in_first = st.store.room_conversation(&first.room_id, "zoned").expect("minted");
        let in_second = st.store.room_conversation(&second.room_id, "zoned").expect("minted");
        assert_ne!(in_first.id, in_second.id, "two rooms with one member use two conversations");
        assert_ne!(
            in_first.id,
            st.store.room_conversation(&first.room_id, "zoro").unwrap().id,
            "and two members of one room use two more",
        );
        assert_eq!(in_first.id, st.store.room_conversation(&first.room_id, "zoned").unwrap().id,
                   "a second send reuses the room's own");

        assert_eq!(st.store.conversation_current("zoned").expect("still has a chat").id, chat.id,
                   "the room's conversation never becomes the bot's current one");
        assert_eq!(st.store.conversation_total("zoned", &chat.id), 1, "the chat gained nothing");
        // Each failed room turn leaves the user's line and one reason row in the room's own
        // conversation — never an empty transcript, and never anything in the chat.
        assert_eq!(st.store.conversation_total("zoned", &in_first.id), 2);
        assert_eq!(st.store.conversation_total("zoned", &in_second.id), 2);
        let page = st.store.harness_page("zoned", None, 50);
        assert_eq!(page.len(), 1, "the chat's transcript is exactly what it was");
        assert_eq!(page[0].content, "hello zoned");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn room_attachment_is_claimed_once_and_a_member_receives_its_actual_bytes() {
        let (st, dir) = host("rooms-attach", &["aria", "cody"]);
        let room = make_room(&st, "Files", &["aria", "cody"]).await;
        let body = b"the unique secret 8f3c";
        let digest = crate::auth::sha256_hex(body);
        let dir_att = crate::room_attachments::directory(&st, &room.room_id);
        std::fs::create_dir_all(&dir_att).unwrap();
        std::fs::write(dir_att.join("obj-test"), body).unwrap();
        let now = crate::pairing::now();
        let att = crate::store::RoomAttachmentRow {
            attachment_id: "att-test".into(), room_id: room.room_id.clone(),
            upload_id: "ios-up-1".into(), name: "notes.txt".into(),
            media_type: "text/plain".into(), byte_count: body.len() as i64,
            sha256: digest.clone(), kind: "file".into(), storage_name: "obj-test".into(),
            status: "staged".into(), created_at: now, expires_at: now + 60.0,
            event_id: None, position: 0,
        };
        assert!(st.store.room_attachment_insert(&att));
        assert!(st.store.room_attachment_insert(&att) == false, "same upload row never inserts twice");
        let members = member_profiles(&room);
        let fp = send_fingerprint(&st, &room.room_id, "", &["att-test".to_string()]);
        let claimed = st.store.room_send_claim(&room.room_id, "ios-send-1", &fp, "", &["att-test".to_string()], &members, now);
        let crate::store::RoomSendClaim::Created { owner_seq, .. } = claimed else {
            panic!("expected a fresh claim: {claimed:?}");
        };
        assert_eq!(owner_seq, 1);
        let duplicate = st.store.room_send_claim(&room.room_id, "ios-send-1", &fp, "", &["att-test".to_string()], &members, now + 1.0);
        assert!(matches!(duplicate, crate::store::RoomSendClaim::Existing { .. }), "same id + fingerprint is idempotent");
        assert_eq!(st.store.room_latest_seq(&room.room_id), 1, "replay inserted no second owner event");
        let conflict = st.store.room_send_claim(&room.room_id, "ios-send-1", &send_fingerprint(&st, &room.room_id, "different", &[]),
                                                "different", &[], &members, now + 2.0);
        assert!(matches!(conflict, crate::store::RoomSendClaim::Conflict), "same id + different payload conflicts");

        // Event log exposes the manifest while the owner row itself is the empty-text attachment row.
        let rows = st.store.room_events(&room.room_id, Some(0), None, 200);
        let values = event_rows(&st, &room.room_id, &rows);
        assert_eq!(values[0]["text"], "");
        assert_eq!(values[0]["attachments"][0]["id"], "att-test");
        assert_eq!(values[0]["attachments"][0]["name"], "notes.txt");

        // A real member turn receives a scoped readable copy of the bytes, not just a filename.
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
        let seen_turn = std::sync::Arc::clone(&seen);
        let data_home = st.data_home.clone();
        let ok = run_fan_out(&st, &room, "ios-send-1", owner_seq,
            move |bot, prompt| {
                let seen_turn = std::sync::Arc::clone(&seen_turn);
                let data_home = data_home.clone();
                async move {
                    let marker = format!("@file:profiles/{bot}/attachments/");
                    let line = prompt.lines().find(|l| l.starts_with(&marker))
                        .ok_or_else(|| "no attachment reference in prompt".to_string())?;
                    let rel = line.strip_prefix("@file:").unwrap().to_string();
                    let path = data_home.join(&rel);
                    let bytes = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                    seen_turn.lock().unwrap().push((bot.clone(), bytes));
                    Ok::<String, String>(format!("{bot} read it"))
                }
            },
            Duration::from_secs(5), Duration::from_secs(10)).await;
        assert!(ok, "both members completed");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        for (_, content) in seen.iter() {
            assert_eq!(content, "the unique secret 8f3c");
        }
        let send = st.store.room_send_get(&room.room_id, "ios-send-1").unwrap();
        assert_eq!(send.status, "completed");
        let member_rows = st.store.room_send_members(&room.room_id, "ios-send-1");
        assert!(member_rows.iter().all(|m| m.status == "done"));
        let events = st.store.room_events(&room.room_id, Some(0), None, 200);
        let replies: Vec<_> = events.iter().filter(|e| e.kind == "message.member").collect();
        assert_eq!(replies.len(), 2);
        assert!(replies.iter().all(|e| e.in_reply_to.as_deref() == Some("ios-send-1")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn attachment_filename_and_media_type_are_sanitised() {
        assert_eq!(crate::room_attachments::safe_filename_for_tests("../../etc/passwd"), "passwd");
        assert_eq!(crate::room_attachments::safe_filename_for_tests("my report (final).pdf"), "my-report-_final_.pdf");
        assert_eq!(crate::room_attachments::media_type_for_tests("photo.PNG", None), "image/png");
        assert_eq!(crate::room_attachments::media_type_for_tests("notes.txt", None), "text/plain");
        assert_eq!(crate::room_attachments::media_type_for_tests("x.bin", Some("text/html")),
                   "application/octet-stream", "untrusted active types fall back to opaque bytes");
    }


    #[tokio::test]
    async fn restart_marks_interrupted_sends_without_reexecuting_member_turns() {
        let (st, dir) = host("rooms-interrupt", &["aria", "cody"]);
        let room = make_room(&st, "Restart", &["aria", "cody"]).await;
        let now = crate::pairing::now();
        let members = member_profiles(&room);
        let fp = send_fingerprint(&st, &room.room_id, "hello", &[]);
        let claim = st.store.room_send_claim(&room.room_id, "ios-restart-1", &fp, "hello", &[], &members, now);
        assert!(matches!(claim, crate::store::RoomSendClaim::Created { .. }));
        // One member turn already claimed; another worker/restart must not claim it again.
        assert!(st.store.room_send_member_claim(&room.room_id, "ios-restart-1", "aria", now));
        assert!(!st.store.room_send_member_claim(&room.room_id, "ios-restart-1", "aria", now + 1.0));
        recover_interrupted_sends(&st).await;
        let send = st.store.room_send_get(&room.room_id, "ios-restart-1").unwrap();
        assert_eq!(send.status, "interrupted");
        let rows = st.store.room_send_members(&room.room_id, "ios-restart-1");
        assert!(rows.iter().all(|m| m.status == "interrupted"));
        let events = st.store.room_events(&room.room_id, Some(0), None, 200);
        assert_eq!(events.iter().filter(|e| e.kind == "message.member").count(), 0,
                   "restart never repeats a possibly completed member turn");
        assert!(events.iter().any(|e| e.kind == "message.system" && e.text.contains("host restarted")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn staging_insert_is_atomic_for_duplicate_upload_id_and_quota() {
        let (st, dir) = host("rooms-stage-quota", &["aria"]);
        let now = crate::pairing::now();
        let row = crate::store::RoomAttachmentRow {
            attachment_id: "att-atomic".into(), room_id: "r1".into(), upload_id: "up-1".into(),
            name: "a.txt".into(), media_type: "text/plain".into(), byte_count: 12,
            sha256: "h".into(), kind: "file".into(), storage_name: "obj-1".into(),
            status: "staged".into(), created_at: now, expires_at: now + 60.0,
            event_id: None, position: 0,
        };
        let first = st.store.room_attachment_insert_checked(&row, 32, 64 * 1024 * 1024, now);
        assert!(matches!(first, crate::store::RoomAttachmentInsert::Inserted));
        let second = st.store.room_attachment_insert_checked(&row, 32, 64 * 1024 * 1024, now);
        assert!(matches!(second, crate::store::RoomAttachmentInsert::Existing(_)));
        let mut other = row.clone();
        other.attachment_id = "att-atomic-2".into();
        other.upload_id = "up-2".into();
        other.byte_count = 65 * 1024 * 1024;
        let full = st.store.room_attachment_insert_checked(&other, 32, 64 * 1024 * 1024, now);
        assert!(matches!(full, crate::store::RoomAttachmentInsert::Full));
        let _ = std::fs::remove_dir_all(dir);
    }

}
