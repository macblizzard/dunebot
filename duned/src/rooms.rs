//! Rooms (group chats). Two hosts, one set of routes.
//!
//! An **engine** host keeps its rooms on the engine: `groups.create/list/log/send/rename/disband`
//! own the log and route to members, so this module is a translator — exactly the production
//! bridge's job. A **direct** host (installed from `dunebot.app/install`, no engine) owns the room
//! itself: `rooms_host.rs` stores the roster and the log in `bridge.db` and asks each member's
//! harness for a turn.
//!
//! Which one answers is the question `/v1/categories` already asks — an engine home with profiles
//! under `profiles/` owns the host — so a host behaves one way or the other, never a mixture. The
//! engine path is unchanged; the apps' decoders were written against it.
//!
//! Shapes mirror `Bridge/dune_bridge/rooms.py` field-for-field, because the app's decoders were
//! written against that.

use crate::auth::random_token;
use crate::engine_client::rpc;
use crate::routes::{require_device, AppState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);
pub(crate) const MIN_MEMBERS: usize = 2;
pub(crate) const MAX_MEMBERS: usize = 6;

#[derive(Deserialize)]
pub struct LogQuery {
    pub since_seq: Option<i64>,
    /// Only lines older than this — paging back. A direct host answers it; the engine's `groups.log`
    /// has no equivalent, so the engine path ignores it (the apps page back with `since_seq` only).
    pub before: Option<i64>,
    /// Page size. Defaults to 200, the number the engine path has always asked for.
    pub limit: Option<i64>,
}

#[derive(Deserialize)]
pub struct CreateBody {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub members: Vec<MemberIn>,
}

#[derive(Deserialize)]
pub struct MemberIn {
    pub profile: String,
}

#[derive(Deserialize)]
pub struct SendBody {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub event_id: Option<String>,
}

#[derive(Deserialize)]
pub struct RenameBody {
    #[serde(default)]
    pub name: String,
}

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({"detail": msg.into()})))
}

/// The checks both hosts make before anything is created: 2–6 members, no bot twice, a name that
/// is not empty and not a paragraph. Shared so a local room and an engine room cannot be born under
/// different rules — and so the sentence the app shows is the same on either host.
pub(crate) fn validated_members(body: &CreateBody) -> Result<(String, Vec<String>), Fail> {
    if body.members.len() < MIN_MEMBERS || body.members.len() > MAX_MEMBERS {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("a group chat has {MIN_MEMBERS}-{MAX_MEMBERS} bots"),
        ));
    }
    let name = if body.name.trim().is_empty() {
        "Group chat".to_string()
    } else {
        body.name.trim().to_string()
    };
    if name.chars().count() > 80 {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "name is too long"));
    }
    let mut seen = std::collections::HashSet::new();
    let mut profiles = Vec::with_capacity(body.members.len());
    for member in &body.members {
        if !seen.insert(member.profile.clone()) {
            return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "a bot is in the list twice"));
        }
        profiles.push(member.profile.clone());
    }
    Ok((name, profiles))
}


/// `_actor_label` in the bridge: the transcript shows a handle without its leading '@'.
fn actor_label(actor: &Value) -> Option<String> {
    let kind = actor.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    if kind == "user" {
        return None;
    }
    actor
        .get("display_name")
        .and_then(|v| v.as_str())
        .or_else(|| actor.get("profile").and_then(|v| v.as_str()))
        .or_else(|| actor.get("handle").and_then(|v| v.as_str()))
        .map(|s| s.trim_start_matches('@').to_string())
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

/// Last speaker/text/at, read from the room's own log (a turn marker bumps the room without anybody
/// speaking, so `updated_at` cannot answer this).
async fn last_spoken(st: &AppState, room: &Value) -> Value {
    let room_id = match room.get("room_id").and_then(|v| v.as_str()) {
        Some(id) if !id.is_empty() => id.to_string(),
        _ => return json!({}),
    };
    let latest = room.get("latest_seq").and_then(|v| v.as_i64()).unwrap_or(0);
    if latest == 0 {
        return json!({});
    }
    let params = json!({"room_id": room_id, "since_seq": (latest - 8).max(0), "limit": 20});
    let result = match rpc(&st.engine_ws, st.engine_token(), "groups.log", params).await {
        Ok(v) => v,
        Err(_) => return json!({}),
    };
    let last = result
        .get("events")
        .and_then(|e| e.as_array())
        .and_then(|events| {
            events
                .iter()
                .filter(|e| {
                    let kind = e.get("kind").and_then(|k| k.as_str()).unwrap_or("");
                    let text = e
                        .get("payload")
                        .and_then(|p| p.get("text"))
                        .and_then(|t| t.as_str())
                        .unwrap_or("");
                    (kind == "message.user" || kind == "message.member") && !text.trim().is_empty()
                })
                .next_back()
        });
    match last {
        Some(event) => {
            let actor = event.get("actor").cloned().unwrap_or(json!({}));
            json!({
                "last_speaker": actor_label(&actor),
                "last_from_owner": actor.get("kind").and_then(|k| k.as_str()) == Some("user"),
                "last_text": event.get("payload").and_then(|p| p.get("text")).and_then(|t| t.as_str()).unwrap_or(""),
                "last_at": event.get("created_at"),
            })
        }
        None => json!({}),
    }
}

fn room_row(room: &Value) -> Value {
    let members: Vec<Value> = room
        .get("members")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .map(|m| {
                    let profile = m.get("profile").and_then(|v| v.as_str()).unwrap_or("");
                    json!({
                        "profile": profile,
                        "handle": m.get("handle").and_then(|v| v.as_str()).unwrap_or(profile),
                        "display_name": m.get("display_name").and_then(|v| v.as_str()).unwrap_or(profile),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "room_id": room.get("room_id"),
        "name": room.get("name").and_then(|v| v.as_str()).or_else(|| room.get("room_id").and_then(|v| v.as_str())),
        "members": members,
        "updated_at": room.get("updated_at"),
        "latest_seq": room.get("latest_seq"),
        "disbanded_at": room.get("disbanded_at"),
    })
}

/// `GET /v1/rooms` as a value rather than a response.
///
/// Two surfaces read this list: the route below, and the browser's rail, which draws a Group chats
/// section on every page. Which host answers is still decided in one place
/// (`rooms_host::engine_host`), so the page cannot be shown a different set of rooms from the one
/// `GET /v1/rooms` as a value rather than a response.
///
/// Two surfaces read this list: the route below, and the browser's rail, which draws a Group chats
/// section on every page. Which host answers is still decided in one place
/// (`rooms_host::engine_host`), so the page cannot be shown a different set of rooms from the one
/// the Mac and the phone see.
pub(crate) async fn list_value(st: &Arc<AppState>) -> Result<Value, Fail> {
    if !crate::rooms_host::engine_host(st) {
        return crate::rooms_host::list(st).await.map(|Json(value)| value);
    }
    engine_list(st).await
}

/// The engine's own `groups.list`, as the row shape the apps' decoders were written against.
async fn engine_list(st: &Arc<AppState>) -> Result<Value, Fail> {
    let result = rpc(&st.engine_ws, st.engine_token(), "groups.list", json!({"limit": 50}))
        .await
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    let empty = vec![];
    let rooms = result.get("rooms").and_then(|r| r.as_array()).unwrap_or(&empty);
    let mut out = Vec::with_capacity(rooms.len());
    for room in rooms {
        let mut row = room_row(room);
        if let (Some(row_obj), Value::Object(extra)) = (row.as_object_mut(), last_spoken(st, room).await) {
            for (k, v) in extra {
                row_obj.insert(k, v);
            }
        }
        out.push(row);
    }
    Ok(json!({ "rooms": out }))
}

/// `POST /v1/rooms`: make a room. The name and the roster are already validated by
/// [`validated_members`] — both surfaces call it before they get here, so a browser cannot create a
/// room the apps would refuse.
pub(crate) async fn create_value(
    st: &Arc<AppState>,
    name: &str,
    profiles: &[String],
) -> Result<Value, Fail> {
    if !crate::rooms_host::engine_host(st) {
        return crate::rooms_host::create(st, name, profiles)
            .await
            .map(|Json(value)| value);
    }
    engine_create(st, name, profiles).await
}

async fn engine_create(
    st: &Arc<AppState>,
    name: &str,
    profiles: &[String],
) -> Result<Value, Fail> {
    let mut members = Vec::with_capacity(profiles.len());
    for profile in profiles {
        // `member_id` is required by the engine (code 5111 without it); the bridge uses the profile
        // name as the member id, and the handle without a leading '@'.
        members.push(json!({
            "member_id": profile,
            "profile": profile,
            "handle": profile,
            "display_name": profile,
        }));
    }

    // Room id is derived from the name and made unique: `groups.create` is idempotent on room_id, so
    // a collision would silently reopen the older room.
    let suffix: String = random_token(6)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect::<String>()
        .to_lowercase();
    let room_id = format!("{}-{}", slug(name), if suffix.is_empty() { "id".to_string() } else { suffix });
    let result = rpc(
        &st.engine_ws,
        st.engine_token(),
        "groups.create",
        json!({"room_id": room_id, "name": name, "members": members}),
    )
    .await
    .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;

    let room = result.get("room").cloned().unwrap_or(json!({}));
    Ok(json!({"room": {
        "room_id": room.get("room_id").and_then(|v| v.as_str()).unwrap_or(&room_id),
        "name": room.get("name").and_then(|v| v.as_str()).unwrap_or(name),
        "members": members,
    }}))
}

/// `GET /v1/rooms/{room_id}/log` as a value: the transcript, and the sequence number a poller
/// resumes from. Shared by the route and the browser's room page.
pub(crate) async fn log_value(
    st: &Arc<AppState>,
    room_id: &str,
    since_seq: Option<i64>,
    before: Option<i64>,
    limit: Option<i64>,
) -> Result<Value, Fail> {
    if !crate::rooms_host::engine_host(st) {
        return crate::rooms_host::log(st, room_id, since_seq, before, limit)
            .await
            .map(|Json(value)| value);
    }
    engine_log(st, room_id, since_seq, limit).await
}

async fn engine_log(
    st: &Arc<AppState>,
    room_id: &str,
    since_seq: Option<i64>,
    limit: Option<i64>,
) -> Result<Value, Fail> {
    let mut params = json!({"room_id": room_id, "limit": limit.unwrap_or(200).clamp(1, 200)});
    if let Some(since) = since_seq {
        params["since_seq"] = json!(since);
    }
    let result = rpc(&st.engine_ws, st.engine_token(), "groups.log", params)
        .await
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    let latest = result
        .get("latest_seq")
        .or_else(|| result.get("cursor"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let events = result.get("events").cloned().unwrap_or(json!([]));
    // One log row reduced to what a chat window draws. `turn.*` and `room.*` rows are the driver's
    // bookkeeping — a transcript showing "ops turn cancelled" would read like something Ops said.
    let views: Vec<Value> = events
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|event| {
                    let kind = event.get("kind").and_then(|k| k.as_str()).unwrap_or("");
                    if kind.starts_with("turn.") || kind.starts_with("room.") {
                        return None;
                    }
                    let payload = event.get("payload").cloned().unwrap_or(json!({}));
                    let actor = event.get("actor").cloned().unwrap_or(json!({}));
                    let label = actor
                        .get("display_name")
                        .and_then(|v| v.as_str())
                        .or_else(|| actor.get("profile").and_then(|v| v.as_str()))
                        .or_else(|| actor.get("handle").and_then(|v| v.as_str()))
                        .map(|s| s.trim_start_matches('@').to_string())
                        .or_else(|| actor_label(&actor));
                    Some(json!({
                        "seq": event.get("seq"),
                        "event_id": event.get("event_id"),
                        "kind": kind,
                        "actor": {
                            "kind": actor.get("kind"),
                            "id": actor.get("id"),
                            "profile": actor.get("profile"),
                            "label": label,
                        },
                        "text": payload.get("text").and_then(|t| t.as_str()).unwrap_or(""),
                        "in_reply_to": payload.get("discussion_event_id"),
                        "at": event.get("created_at"),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({"events": views, "latest_seq": latest}))
}

/// `POST /v1/rooms/{room_id}/send`: the owner's line, then each member's answer. Shared by the route
/// and the browser's composer.
pub(crate) async fn send_value(
    st: &Arc<AppState>,
    room_id: &str,
    text: &str,
    event_id: Option<String>,
) -> Result<Value, Fail> {
    if !crate::rooms_host::engine_host(st) {
        return crate::rooms_host::send(st, room_id, text, event_id)
            .await
            .map(|Json(value)| value);
    }
    engine_send(st, room_id, text, event_id).await
}

async fn engine_send(
    st: &Arc<AppState>,
    room_id: &str,
    text: &str,
    event_id: Option<String>,
) -> Result<Value, Fail> {
    let event_id = event_id
        .filter(|e| !e.trim().is_empty())
        .unwrap_or_else(|| format!("app-{}", random_token(8)));
    let result = rpc(
        &st.engine_ws,
        st.engine_token(),
        "groups.send",
        json!({"room_id": room_id, "event_id": event_id, "payload": {"thread_id": "main", "text": text}}),
    )
    .await
    .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    Ok(json!({
        "event": result.get("event").cloned().unwrap_or(json!({})),
        "event_id": result.get("client_event_id").and_then(|v| v.as_str()).unwrap_or(&event_id),
        "at": crate::pairing::now(),
    }))
}

/// `POST /v1/rooms/{room_id}/rename`.
pub(crate) async fn rename_value(st: &Arc<AppState>, room_id: &str, name: &str) -> Result<Value, Fail> {
    if !crate::rooms_host::engine_host(st) {
        return crate::rooms_host::rename(st, room_id, name)
            .await
            .map(|Json(value)| value);
    }
    engine_rename(st, room_id, name).await
}

async fn engine_rename(st: &Arc<AppState>, room_id: &str, name: &str) -> Result<Value, Fail> {
    // `groups.rename` writes an event, and the gateway requires an event_id for it.
    rpc(
        &st.engine_ws,
        st.engine_token(),
        "groups.rename",
        json!({"room_id": room_id, "name": name, "event_id": format!("rename-{}", random_token(8))}),
    )
    .await
    .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    Ok(json!({"room_id": room_id, "name": name}))
}

/// `POST /v1/rooms/{room_id}/disband` — a delete that keeps the log.
pub(crate) async fn disband_value(st: &Arc<AppState>, room_id: &str) -> Result<Value, Fail> {
    if !crate::rooms_host::engine_host(st) {
        return crate::rooms_host::disband(st, room_id)
            .await
            .map(|Json(value)| value);
    }
    engine_disband(st, room_id).await
}

async fn engine_disband(st: &Arc<AppState>, room_id: &str) -> Result<Value, Fail> {
    rpc(
        &st.engine_ws,
        st.engine_token(),
        "groups.disband",
        json!({"room_id": room_id, "event_id": format!("disband-{}", random_token(8))}),
    )
    .await
    .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    Ok(json!({"room_id": room_id, "disbanded": true}))
}

// The routes. Each one asks which host it is on **before** it touches the socket: a direct host has
// no engine to ask, so a route that dialled first would answer `502` on the host the apps install
// into. The browser reaches the same two halves through the `*_value` functions above.

pub async fn list_rooms(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !crate::rooms_host::engine_host(&st) {
        return crate::rooms_host::list(&st).await;
    }
    Ok(Json(engine_list(&st).await?))
}

pub async fn create_room(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<CreateBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let (name, profiles) = validated_members(&body)?;
    if !crate::rooms_host::engine_host(&st) {
        return crate::rooms_host::create(&st, &name, &profiles).await;
    }
    Ok(Json(engine_create(&st, &name, &profiles).await?))
}

pub async fn room_log(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(room_id): Path<String>,
    Query(q): Query<LogQuery>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !crate::rooms_host::engine_host(&st) {
        return crate::rooms_host::log(&st, &room_id, q.since_seq, q.before, q.limit).await;
    }
    Ok(Json(engine_log(&st, &room_id, q.since_seq, q.limit).await?))
}

pub async fn send_room(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(room_id): Path<String>,
    Json(body): Json<SendBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let text = body.text.trim().to_string();
    if text.is_empty() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "text is required"));
    }
    if !crate::rooms_host::engine_host(&st) {
        return crate::rooms_host::send(&st, &room_id, &text, body.event_id).await;
    }
    Ok(Json(engine_send(&st, &room_id, &text, body.event_id).await?))
}

pub async fn rename_room(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(room_id): Path<String>,
    Json(body): Json<RenameBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let name = body.name.trim().to_string();
    if name.is_empty() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "a name is required"));
    }
    if name.chars().count() > 80 {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "name is too long"));
    }
    if !crate::rooms_host::engine_host(&st) {
        return crate::rooms_host::rename(&st, &room_id, &name).await;
    }
    Ok(Json(engine_rename(&st, &room_id, &name).await?))
}

pub async fn disband_room(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(room_id): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !crate::rooms_host::engine_host(&st) {
        return crate::rooms_host::disband(&st, &room_id).await;
    }
    Ok(Json(engine_disband(&st, &room_id).await?))
}
// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer test-local-token".parse().unwrap(),
        );
        headers
    }

    /// A direct host: no `profiles/` under the engine home, so `engine_host` is false and the
    /// routes must answer from `bridge.db`. `bots` are written as harness bots so `create` accepts
    /// them; the file is never read here.
    fn direct_host(tag: &str, bots: &[&str]) -> std::path::PathBuf {
        let dir = crate::test_support::scratch(tag);
        for bot in bots {
            let harness = crate::harness::binding::harness_home(&dir, bot);
            std::fs::create_dir_all(&harness).unwrap();
            std::fs::write(harness.join("binding.json"), "{}").unwrap();
        }
        dir
    }

    fn body(name: &str, bots: &[&str]) -> CreateBody {
        CreateBody {
            name: name.to_string(),
            members: bots.iter().map(|b| MemberIn { profile: (*b).to_string() }).collect(),
        }
    }

    /// The whole point: on a host with no engine, creating a room used to answer
    /// `502 engine unreachable … Connection refused` because every route asked `groups.create`.
    /// It must now answer from this host's own store.
    #[tokio::test]
    async fn a_direct_host_creates_and_lists_rooms_without_an_engine() {
        let dir = direct_host("rooms-direct", &["aria", "cody"]);
        let st = std::sync::Arc::new(crate::test_support::state(&dir));
        assert!(!crate::rooms_host::engine_host(&st));

        let created = create_room(
            State(std::sync::Arc::clone(&st)),
            auth(),
            Json(body("Lab", &["aria", "cody"])),
        )
        .await
        .expect("a direct host creates its own room");
        let room_id = created.0["room"]["room_id"].as_str().unwrap().to_string();
        assert_eq!(created.0["room"]["name"], json!("Lab"));
        assert!(created.0["room"]["created_at"].as_f64().unwrap() > 0.0);

        let listed = list_rooms(State(std::sync::Arc::clone(&st)), auth()).await.unwrap().0;
        assert_eq!(listed["rooms"].as_array().unwrap().len(), 1);
        assert_eq!(listed["rooms"][0]["room_id"], json!(room_id));

        // The log of a brand-new room is empty but still names its cursor.
        let log = room_log(
            State(std::sync::Arc::clone(&st)),
            auth(),
            Path(room_id.clone()),
            Query(LogQuery { since_seq: None, before: None, limit: None }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(log["events"], json!([]));
        assert_eq!(log["latest_seq"], json!(0));

        let _ = std::fs::remove_dir_all(dir);
    }

    /// A TCP listener that accepts and immediately closes. Enough for `engine_host` to answer "yes"
    /// (a socket is there) and for `rpc` to fail fast instead of waiting for a real WebSocket
    /// handshake that will never come.
    fn refusing_engine() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/api/ws", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().take(8) {
                drop(stream);
            }
        });
        url
    }

    /// The other half of the branch: an engine host keeps translating. With a socket answering on
    /// the engine address, the route must still try the engine (and answer 502 when it does not
    /// speak the protocol) rather than quietly creating a local room the engine will never know
    /// about.
    #[tokio::test]
    async fn an_engine_host_still_translates_to_the_engine() {
        let dir = crate::test_support::scratch("rooms-engine");
        let st = std::sync::Arc::new({
            let mut st = crate::test_support::state(&dir);
            st.engine_ws = refusing_engine();
            st
        });
        assert!(crate::rooms_host::engine_host(&st));

        let list = list_rooms(State(std::sync::Arc::clone(&st)), auth()).await.unwrap_err();
        assert_eq!(list.0, StatusCode::BAD_GATEWAY, "the translator is still the engine path");
        assert!(list.1.0["detail"].as_str().unwrap().contains("engine unreachable"));

        let created = create_room(
            State(std::sync::Arc::clone(&st)),
            auth(),
            Json(body("Lab", &["aria", "cody"])),
        )
        .await
        .unwrap_err();
        assert_eq!(created.0, StatusCode::BAD_GATEWAY);
        assert!(st.store.room_list(10).is_empty(), "no local room was written on an engine host");

        let _ = std::fs::remove_dir_all(dir);
    }

    /// The owner's host: an engine home with profiles under it, and no engine process. The old
    /// predicate read that directory and answered "engine host", so every room route dialled a
    /// socket that refused and his stored rooms answered `502 engine unreachable` instead of being
    /// listed. A profile on disk must not hide `bridge.db`.
    #[tokio::test]
    async fn a_host_with_profiles_but_no_engine_lists_its_own_rooms() {
        let dir = direct_host("rooms-stale-profiles", &["aria", "cody"]);
        std::fs::create_dir_all(dir.join("engine").join("profiles").join("cody")).unwrap();
        let st = std::sync::Arc::new(crate::test_support::state(&dir));
        assert!(
            !crate::rooms_host::engine_host(&st),
            "a profile directory is not a running engine"
        );

        let created = create_room(
            State(std::sync::Arc::clone(&st)),
            auth(),
            Json(body("Lab", &["aria", "cody"])),
        )
        .await
        .expect("the host path, not the engine");

        let listed = list_rooms(State(std::sync::Arc::clone(&st)), auth())
            .await
            .expect("the rooms in bridge.db are the answer");
        assert_eq!(listed["rooms"][0]["room_id"], created.0["room"]["room_id"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_shared_checks_are_the_ones_both_hosts_make() {
        // 2–6 bots. `create_room` and `rooms_host::create` both begin from this.
        assert_eq!(validated_members(&body("x", &["a"])).unwrap_err().0, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            validated_members(&body("x", &["a", "b", "c", "d", "e", "f", "g"])).unwrap_err().0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        // A duplicate is refused before anything is written.
        assert_eq!(
            validated_members(&body("x", &["a", "a"])).unwrap_err().0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        // An unnamed room is still a room; a paragraph is not a name.
        assert_eq!(validated_members(&body("   ", &["a", "b"])).unwrap().0, "Group chat");
        let long = "x".repeat(81);
        assert_eq!(validated_members(&body(&long, &["a", "b"])).unwrap_err().0, StatusCode::UNPROCESSABLE_ENTITY);
        // And a good one comes back trimmed, with the roster in order.
        let (name, profiles) = validated_members(&body("  Lab  ", &["a", "b"])).unwrap();
        assert_eq!(name, "Lab");
        assert_eq!(profiles, vec!["a".to_string(), "b".to_string()]);
    }

    /// `LocalToken` is named so this module compiles against the same credential the state helper
    /// mints; without the import the test would silently use a different string.
    #[tokio::test]
    async fn the_test_bearer_is_the_state_helpers_local_token() {
        let dir = crate::test_support::scratch("rooms-token");
        let st = crate::test_support::state(&dir);
        assert!(st.local_token.matches("test-local-token"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
