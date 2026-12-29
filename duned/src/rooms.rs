//! Rooms (group chats), owned by the host.
//!
//! A host runs its own bots, so it owns its rooms: the roster and the transcript live in
//! `bridge.db` (schema 5, `store.rs`) and `rooms_host.rs` is the **only** implementation. There is
//! no engine to translate to and no second store, so no `/v1/rooms*` route can answer
//! `engine unreachable: … Connection refused` — the sentence described a socket this host never
//! had. That is by construction, not by a check: nothing here names a socket.
//!
//! The routes below are the HTTP face of `rooms_host`: authenticate, validate, hand off. Shapes
//! mirror `Bridge/dune_bridge/rooms.py` field-for-field, because the apps' decoders were written
//! against that.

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
    /// Only lines older than this — paging back.
    pub before: Option<i64>,
    /// Page size. Defaults to 200.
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
    /// Staged room attachment ids claimed atomically with this send.
    #[serde(default)]
    pub attachment_ids: Vec<String>,
    /// Modern clients ask for an immediate acceptance receipt and poll the send status route.
    #[serde(rename = "async", default)]
    pub async_send: bool,
}

#[derive(Deserialize)]
pub struct RenameBody {
    #[serde(default)]
    pub name: String,
}

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({"detail": msg.into()})))
}

/// The checks made before anything is created: 2–6 members, no bot twice, a name that is not empty
/// and not a paragraph. Shared by the route and the browser form so the two cannot be born under
/// different rules — and so the sentence the owner sees is the same on either surface.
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

// ---------------------------------------------------------------------------------------------
// As values, for the browser. The routes below and the web pages share these.
// ---------------------------------------------------------------------------------------------

/// `GET /v1/rooms` as a value: one list, read by the route and by the browser's rail, so a page
/// cannot be shown a different set of rooms from the one the Mac and the phone see.
pub(crate) async fn list_value(st: &Arc<AppState>) -> Result<Value, Fail> {
    crate::rooms_host::list(st).await.map(|Json(value)| value)
}

/// `POST /v1/rooms`: make a room. The name and the roster are already validated by
/// [`validated_members`] — both surfaces call it before they get here.
pub(crate) async fn create_value(
    st: &Arc<AppState>,
    name: &str,
    profiles: &[String],
) -> Result<Value, Fail> {
    crate::rooms_host::create(st, name, profiles)
        .await
        .map(|Json(value)| value)
}

/// `GET /v1/rooms/{room_id}/log` as a value: the transcript, and the sequence number a poller
/// resumes from.
pub(crate) async fn log_value(
    st: &Arc<AppState>,
    room_id: &str,
    since_seq: Option<i64>,
    before: Option<i64>,
    limit: Option<i64>,
) -> Result<Value, Fail> {
    crate::rooms_host::log(st, room_id, since_seq, before, limit)
        .await
        .map(|Json(value)| value)
}

/// `POST /v1/rooms/{room_id}/send`: the owner's line, then each member's answer.
pub(crate) async fn send_value(
    st: &Arc<AppState>,
    room_id: &str,
    text: &str,
    event_id: Option<String>,
) -> Result<Value, Fail> {
    crate::rooms_host::send(st, room_id, text, event_id)
        .await
        .map(|Json(value)| value)
}

/// `GET /v1/rooms/{room_id}/sends/{event_id}` — exact idempotent send lookup.
pub async fn room_send_status(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((room_id, event_id)): Path<(String, String)>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    crate::rooms_host::send_status(&st, &room_id, &event_id).await
}

/// `POST /v1/rooms/{room_id}/rename`.
pub(crate) async fn rename_value(st: &Arc<AppState>, room_id: &str, name: &str) -> Result<Value, Fail> {
    crate::rooms_host::rename(st, room_id, name)
        .await
        .map(|Json(value)| value)
}

/// `POST /v1/rooms/{room_id}/disband` — a delete that keeps the log.
pub(crate) async fn disband_value(st: &Arc<AppState>, room_id: &str) -> Result<Value, Fail> {
    crate::rooms_host::disband(st, room_id)
        .await
        .map(|Json(value)| value)
}

// ---------------------------------------------------------------------------------------------
// The routes. Each one validates, then answers from this host's store. There is no second path.
// ---------------------------------------------------------------------------------------------

pub async fn list_rooms(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    crate::rooms_host::list(&st).await
}

pub async fn create_room(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<CreateBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let (name, profiles) = validated_members(&body)?;
    crate::rooms_host::create(&st, &name, &profiles).await
}

pub async fn room_log(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(room_id): Path<String>,
    Query(q): Query<LogQuery>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    crate::rooms_host::log(&st, &room_id, q.since_seq, q.before, q.limit).await
}

pub async fn send_room(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(room_id): Path<String>,
    Json(body): Json<SendBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let text = body.text.trim().to_string();
    if text.is_empty() && body.attachment_ids.is_empty() {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({
            "detail": "a group message needs text or at least one attachment",
            "code": "empty_message"
        }))));
    }
    crate::rooms_host::send_message(&st, &room_id, &text, body.event_id,
                                    &body.attachment_ids, body.async_send).await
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
    crate::rooms_host::rename(&st, &room_id, &name).await
}

pub async fn disband_room(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(room_id): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    crate::rooms_host::disband(&st, &room_id).await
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

    /// A host: `bots` are written as harness bots so `create` accepts them; the file is never read
    /// here. Nothing listens on any socket, and no route may dial one.
    fn host(tag: &str, bots: &[&str]) -> std::path::PathBuf {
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

    /// The whole point: creating and listing a room answers from this host's own store. Before,
    /// every route asked the engine's `groups.create`, so a host with no engine answered
    /// `502 engine unreachable … Connection refused` and a group chat could not exist.
    #[tokio::test]
    async fn a_host_creates_and_lists_rooms_without_dialling_anything() {
        let dir = host("rooms-host", &["aria", "cody"]);
        let st = std::sync::Arc::new(crate::test_support::state(&dir));

        let created = create_room(
            State(std::sync::Arc::clone(&st)),
            auth(),
            Json(body("Lab", &["aria", "cody"])),
        )
        .await
        .expect("a host creates its own room");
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

    /// The outage this ticket fixes: a directory that used to mean "an engine owns this host"
    /// (`<engine home>/profiles/<bot>`) no longer routes rooms anywhere. Stored rooms are the
    /// answer, and creating still works, because nothing on this path reads that directory.
    #[tokio::test]
    async fn a_profile_on_disk_does_not_hide_this_hosts_rooms() {
        let dir = host("rooms-with-profile", &["aria", "cody"]);
        std::fs::create_dir_all(dir.join("engine").join("profiles").join("cody")).unwrap();
        let st = std::sync::Arc::new(crate::test_support::state(&dir));

        let created = create_room(
            State(std::sync::Arc::clone(&st)),
            auth(),
            Json(body("Lab", &["aria", "cody"])),
        )
        .await
        .expect("a profile under engine/profiles must not send the route to a socket");
        let room_id = created.0["room"]["room_id"].as_str().unwrap().to_string();

        let listed = list_rooms(State(std::sync::Arc::clone(&st)), auth()).await.unwrap().0;
        assert_eq!(listed["rooms"].as_array().unwrap().len(), 1);
        assert_eq!(listed["rooms"][0]["room_id"], json!(room_id));
        assert!(!st.store.room_list(10).is_empty(), "the room is in this host's store");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_shared_checks_are_the_ones_the_route_makes() {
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
