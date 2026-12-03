//! HTTP surface: /v1/health, /v1/token, /v1/devices and the account routes. The retired pairing
//! routes still answer, with `410 Gone` and the sentence that names `duned user add`.
//!
//! ## Removing a device takes two verbs, and they mean different things
//!
//! `DELETE /v1/devices/{device_id}` **revokes**: the record stays, the refresh token is nulled, the
//! device's session dies and its open conversations are closed. That is the way to cut a device
//! off, and it is the only way — a removal never revokes.
//!
//! `DELETE /v1/devices/{device_id}/revoked` **forgets** an already-revoked device: its `devices`
//! row, its session, its attachments and its banner target all go, so the owner's list stops
//! filling with tombstones. A live device is refused with the sentence that names the first verb;
//! an id this host has never had is a 404 on both routes.
//!
//! The second verb is its own path rather than `?purge=1` on the first on purpose: a query flag is
//! the kind of option a client forgets to send, and the two answers are a revoke's and a delete's —
//! different statuses, different bodies, different consequences. An account session has no
//! `devices` row, so the same pair exists per session at
//! `DELETE /v1/account/sessions/{session_id}[/revoked]` (`accounts.rs`), and both call the one
//! [`purge_id`] below.

use crate::auth::{hash_refresh, random_token, Tickets};
use crate::pairing::{now, Pairing};
use crate::store::Store;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_DEVICES: i64 = 32;
pub const PAIRING_CODE_TTL_SECONDS: f64 = 600.0;

pub struct AppState {
    /// Macs that offered themselves as computers, and the revoke list.
    pub local_computers: crate::local_computers::Registry,
    /// Browser fill targets: the sign-in extension's socket registry.
    pub browsers: crate::browser::Registry,
    /// One serialised engine socket: display viewer ids are minted per connection, so observe and
    /// the takeover that follows it must ride the same one.
    pub display: Arc<crate::display::DisplayHub>,
    /// Where the bot's computer comes from: the engine, a container per bot, or this host's own
    /// Xvfb (`display_host`). Decided once at boot — a host with no engine serves the screen itself
    /// — and read by every `/v1/display/*` route instead of guessing per request.
    pub display_backend: crate::display_host::Backend,
    /// The bot's **desktop sidecar** (`desktop_sidecar.rs`): a `desktopd` container on this Docker
    /// network that owns a real X session, a Chromium and the AT-SPI tree.
    ///
    /// `None` on a host that does not run one — which is every host today, including the standalone
    /// container — and every `/v1/bots/{bot}/desktop/*` route then answers `503 desktop_unavailable`
    /// naming `DUNED_DESKTOP_URL`. It is deliberately *additive*: the display backend above still
    /// owns `/v1/display/*` and `desktop.rs` still owns the owner's own screen.
    pub desktop: Option<crate::desktop_sidecar::Sidecar>,
    /// Open app-facing relays, grouped by device, so `DELETE /v1/devices/{id}` can close the
    /// conversations a revoked device already has open, and so the upgrade path can enforce
    /// `relay::MAX_SOCKETS_PER_DEVICE` / `relay::MAX_SOCKETS_TOTAL` by evicting (see
    /// `relay::Registry`).
    pub relay_sockets: crate::relay::Registry,
    /// Reactions, one emoji per message per conversation, agreed by every device.
    ///
    /// The host is the only place a Mac and a phone can meet, so they live here (`reactions.rs`):
    /// one JSON document beside `bridge.db`, and a live frame on `relay_sockets` whenever one
    /// changes.
    pub reactions: crate::reactions::Registry,
    pub store: Store,
    pub pairing: Pairing,
    /// Username + password sign-in: the per-host throttles and the session policy in one place
    /// (`accounts.rs`). The credential rows themselves are in `store`, so a session survives a
    /// restart and `duned user reset` can revoke it while the daemon is running.
    pub accounts: Arc<crate::accounts::Accounts>,
    pub tickets: Tickets,
    pub limiter: crate::auth::RateLimiter,
    pub salt: String,
    pub public_host: String,
    /// Engine's loopback WS endpoint, e.g. `ws://127.0.0.1:9121/api/ws`.
    pub engine_ws: String,
    /// File holding the engine's per-boot token (written by run-engine.sh). Still the credential
    /// when one is needed; `engine_auth` decides whether it is.
    pub engine_token_file: std::path::PathBuf,
    /// What the engine's `/api/health` said about needing a token, probed once at boot.
    /// [`AppState::engine_token`] is the only reader that has to care.
    pub engine_auth: crate::engine_auth::EngineAuth,
    /// Whether an engine answers on [`AppState::engine_ws`] right now, cached for a few seconds.
    /// The address is a setting every host has; this is the socket that either exists or does not,
    /// and it is what `/v1/health` answers `ws` from (`engine_probe.rs`).
    pub engine_probe: crate::engine_probe::EngineProbe,
    /// The engine's home (HERMES_HOME): profiles, memories, skills live under it.
    pub engine_home: std::path::PathBuf,
    /// Where uploaded bytes live. Metadata in SQLite, bytes on disk.
    pub attachments_dir: std::path::PathBuf,
    /// The service's own state directory — what `state_home()` resolved. Self-update keeps its
    /// record (`update-state.json`) here, beside `bridge.db` and `audit.jsonl`.
    pub home: std::path::PathBuf,
    /// The service-owned bearer on-host scripts read from `<state>/local.token`. Accepted by
    /// `require_device`, under `local_token::LOCAL_PRINCIPAL`. See `local_token.rs`.
    pub local_token: Arc<crate::local_token::LocalToken>,
    /// The structured audit stream: one bounded JSON-lines file, scalars only. See `audit.rs`.
    pub audit: Arc<crate::audit::AuditLog>,
    /// The host's own routines: one JSON document the routes and the scheduler share.
    pub routines_host: Arc<crate::routines_host::RoutineStore>,
}

impl AppState {
    /// The bearer to put on an engine connection, or `None` when the engine said it wants none.
    ///
    /// Read per call, not at startup: the engine mints a fresh token on every boot. Read at all only
    /// when the boot probe found the socket refusing a tokenless upgrade — otherwise the file is not
    /// a credential, it is a leftover, and appending it would be a query string the engine never
    /// asked for.
    pub fn engine_token(&self) -> Option<String> {
        if !self.engine_auth.send_token() {
            return None;
        }
        std::fs::read_to_string(&self.engine_token_file)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }
}

/// 25 MiB. Deliberately small enough that a phone photo fits after downscaling and a runaway upload
/// cannot fill the host. The client applies its own ceiling too; both sides say the limit out loud.
pub const MAX_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;

/// Strip a client-supplied filename down to something that cannot leave the attachment directory:
/// no separators, no leading dots, no control characters, bounded length.
fn safe_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' })
        .collect();
    let cleaned = cleaned.trim_matches(|c| c == '.' || c == ' ').to_string();
    if cleaned.is_empty() {
        "file".to_string()
    } else {
        cleaned.chars().take(120).collect()
    }
}

/// `POST /v1/attachments` — raw bytes in the body, filename in `x-dune-filename`.
/// Raw body (not multipart) on purpose: one code path, no parser to get wrong, trivially scriptable.
pub async fn upload_attachment(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let device = require_device(&st, &headers)?;
    if body.is_empty() {
        return Err((StatusCode::BAD_REQUEST, Json(json!({"detail": "empty body"}))));
    }
    let raw_name = headers
        .get("x-dune-filename")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("file");
    let name = safe_name(raw_name);
    let attachment_id = random_token(16);

    std::fs::create_dir_all(&st.attachments_dir).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": format!("cannot create attachment dir: {e}")})),
        )
    })?;
    let path = st.attachments_dir.join(format!("{attachment_id}-{name}"));
    std::fs::write(&path, &body).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": format!("cannot store attachment: {e}")})),
        )
    })?;

    let record = crate::store::Attachment {
        attachment_id: attachment_id.clone(),
        device_id: device,
        name: name.clone(),
        size: body.len() as i64,
        sha256: crate::auth::sha256_hex(&body),
        created_at: now(),
    };
    st.store.add_attachment(&record);

    Ok(Json(json!({
        "attachment_id": attachment_id,
        "name": name,
        "size": record.size,
        "sha256": record.sha256,
    })))
}

/// `GET /v1/attachments/{id}` — owner-scoped. Another device's id answers 404, not 403: existence is
/// not a fact to leak.
pub async fn download_attachment(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(attachment_id): Path<String>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let device = require_device(&st, &headers)?;
    let record = st
        .store
        .get_attachment(&attachment_id)
        .filter(|a| a.device_id == device)
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"detail": "no such attachment"}))))?;

    let path = st.attachments_dir.join(format!("{}-{}", record.attachment_id, record.name));
    let bytes = std::fs::read(&path).map_err(|_| {
        (StatusCode::NOT_FOUND, Json(json!({"detail": "attachment bytes missing"})))
    })?;

    let mut resp = Response::new(axum::body::Body::from(bytes));
    let h = resp.headers_mut();
    h.insert(axum::http::header::CONTENT_TYPE, "application/octet-stream".parse().unwrap());
    h.insert(
        axum::http::header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"{}\"", record.name).parse().unwrap(),
    );
    h.insert("x-dune-sha256", record.sha256.parse().unwrap());
    Ok(resp)
}

pub async fn delete_attachment(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(attachment_id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let device = require_device(&st, &headers)?;
    // Resolve the record first: the stored filename is `<id>-<sanitised name>`, and guessing it would
    // leave the bytes behind forever.
    let record = st
        .store
        .get_attachment(&attachment_id)
        .filter(|a| a.device_id == device)
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"detail": "no such attachment"}))))?;
    if !st.store.delete_attachment(&attachment_id, &device) {
        return Err((StatusCode::NOT_FOUND, Json(json!({"detail": "no such attachment"}))));
    }
    let _ = std::fs::remove_file(
        st.attachments_dir.join(format!("{}-{}", record.attachment_id, record.name)),
    );
    Ok(Json(json!({"deleted": true, "attachment_id": attachment_id})))
}

#[derive(Deserialize)]
pub struct WsQuery {
    #[serde(default)]
    pub ws_ticket: Option<String>,
    #[serde(default)]
    pub ticket: Option<String>,
}

/// `/v1/ws` — the app-facing socket. A client must hold a ticket minted by `/v1/token`; the ticket is
/// consumed here, so a reconnect needs a fresh one (that is what makes a leaked ticket worthless).
///
/// A **session bearer** is accepted in the ticket's place: an account session is a host credential of
/// the same class (`docs/ACCOUNTS.md` §6), the socket needs a principal and `accounts::authenticate`
/// names one from the same token `require_device` accepts. It is reusable where a ticket is not, so
/// revocation is what ends it — `socket_principal_allowed` is checked below and a revoke closes the
/// socket.
pub async fn ws_upgrade(
    State(st): State<Arc<AppState>>,
    Query(q): Query<WsQuery>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let ticket = q
        .ws_ticket
        .or(q.ticket)
        .or_else(|| bearer(&headers))
        .ok_or_else(|| (StatusCode::UNAUTHORIZED, Json(json!({"detail": "missing ws ticket"}))))?;

    let device = match st.tickets.consume_ticket(&ticket) {
        Some(device) => device,
        None => crate::accounts::authenticate(&st.store, &ticket)
            .map(|session| session.id)
            .ok_or_else(|| {
                (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({"detail": "invalid, expired or already-used ws ticket"})),
                )
            })?,
    };
    // A ticket can outlive the revoke that was meant to end the device: without this check a
    // revoked device reopens a conversation for the rest of the ticket's 30 seconds, undoing the
    // socket close `revoke` just performed. (`proxy.py::test_revoked_device_cannot_open_a_socket`.)
    //
    // A session principal has no `devices` row, so `device_active` alone would refuse every
    // password sign-in. `socket_principal_allowed` answers for both and never lets a paired session
    // bypass a revoked device row.
    if !crate::accounts::socket_principal_allowed(&st.store, &device) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"detail": "device revoked"})),
        ));
    }

    // Read per connection, not at startup: the engine mints a fresh token on every boot. `None`
    // when the probe found the socket accepting a tokenless upgrade, so the relay dials bare.
    let engine_token = st.engine_token();

    // Socket caps, enforced here so a device that is already at its limit has another socket
    // evicted for it instead of being refused (`proxy.py:226-241` refused with 4429; we only refuse
    // when nothing can be closed). Refusing a WebSocket upgrade is an HTTP answer: the app never
    // sees a socket that opens and immediately dies.
    if let Err(refusal) = st.relay_sockets.admit(&device) {
        eprintln!(
            "relay: refused an upgrade for device {}: {}",
            truncate(&device),
            refusal.detail()
        );
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "detail": refusal.detail(), "retry_after": 2 })),
        ));
    }

    let engine_ws = st.engine_ws.clone();
    let relay_sockets = st.relay_sockets.clone();
    let audit = Arc::clone(&st.audit);
    let engine_home = st.engine_home.clone();
    let device_id = device.clone();
    Ok(ws.on_upgrade(move |socket| async move {
        println!("relay: device {} attached", truncate(&device));
        crate::relay::relay_guarded(
            socket,
            engine_ws,
            engine_token,
            Some(device_id),
            relay_sockets,
            crate::relay::Limits::default(),
            Some(audit),
            engine_home,
        )
        .await;
    }))
}

fn truncate(s: &str) -> String {
    if s.len() > 8 { format!("{}…", &s[..8]) } else { s.to_string() }
}


/// The device half of `POST /v1/token`, read out of a body that may not be one.
///
/// Deliberately **not** a typed extractor any more. With `Option<Json<TokenRequest>>` axum parsed
/// the body *before* the handler ran, so a client that authenticated with a session bearer and sent
/// the documented empty object (`{}`, the shape `HostCredential` and the Mac's account sign-in both
/// send) was answered `422 missing field device_id` — the route refused the one caller its own
/// comment said it accepted. A Mac enabling computer use reported it as *the host refused the
/// sign-in (422)*, on a host that had already accepted the session.
#[derive(Deserialize, Default)]
pub struct TokenRequest {
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub refresh_token: String,
}

impl TokenRequest {
    /// A body of `{}`, `null`, an empty body, or anything else without a device pair is "no pair
    /// presented" — not a malformed request. The bearer, when there is one, is the whole credential.
    fn from_value(value: Option<Value>) -> Option<Self> {
        let value = value?;
        if !value.is_object() {
            return None;
        }
        let pair = Self {
            device_id: value.get("device_id").and_then(Value::as_str).unwrap_or("").to_string(),
            refresh_token: value.get("refresh_token").and_then(Value::as_str).unwrap_or("").to_string(),
        };
        if pair.device_id.is_empty() && pair.refresh_token.is_empty() {
            None
        } else {
            Some(pair)
        }
    }
}

#[derive(Serialize)]
pub struct Health {
    pub status: &'static str,
    pub protocol_version: u32,
    pub ws: bool,
}

pub async fn health() -> Json<Health> {
    // Unauthenticated: says only that the service is alive. No device count, no versions of anything
    // installed — that was a free fingerprint on the production bridge.
    //
    // This host serves no relay socket — it runs its own bots and owns its own rooms — so `ws` is
    // `false`, always. The field stays because the app's decoder treats a *missing* field as
    // "maybe" (`healthSocket() -> Bool?`), and a host that silently dropped it would restart the
    // retry storm this field exists to prevent.
    Json(Health {
        status: "ok",
        protocol_version: PROTOCOL_VERSION,
        ws: false,
    })
}

pub(crate) fn is_loopback(addr: &SocketAddr) -> bool {
    addr.ip().is_loopback()
}

/// The headers a reverse proxy adds — `tailscale serve`, the documented deployment. Any of them
/// means the peer address is the proxy's loopback address and says nothing about the caller:
/// `is_loopback()` is true for every tailnet peer that arrives that way. One list, shared with
/// `bot_message` (which guards the same way on the bot-message routes) so the two cannot drift.
pub(crate) const PROXY_HEADERS: [&str; 4] =
    ["forwarded", "x-forwarded-for", "x-real-ip", "tailscale-user-login"];

pub(crate) fn proxied(headers: &HeaderMap) -> bool {
    PROXY_HEADERS.iter().any(|name| headers.contains_key(*name))
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(|s| s.trim().to_string())
}

/// The retired pairing surface. `GET /v1/pair/host`, `POST /v1/pair/start` and `POST /v1/pair/claim`
/// all mount here: **410 Gone**, with the one sentence that says where to go instead.
///
/// The handlers are kept as a single function rather than deleted from the router, because an old
/// app or an old script that still calls one must be told *why* it cannot work. A 404 reads as
/// "wrong address"; 410 is the true answer — this existed, and it is gone.
pub async fn pairing_removed() -> (StatusCode, Json<Value>) {
    (
        StatusCode::GONE,
        Json(json!({ "detail": crate::pairing::REMOVED })),
    )
}

pub async fn token(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    // A **session bearer** buys the same two short-lived values a device pair buys. `/v1/token` is
    // the only ticket minter, and a socket needs a single-use ticket even when the credential behind
    // it is an account session — so the door a paired device uses is the door a sign-in uses, and
    // the gate is the same one every `/v1` route runs (`accounts::authenticate`). A device refresh
    // token is still *not* a bearer: `record_paired_session` hashes `pair:<refresh>`, so presenting
    // the refresh token itself finds no session and falls through to the pair below.
    if let Some(session) = bearer(&headers).and_then(|t| crate::accounts::authenticate(&st.store, &t)) {
        let ticket = st.tickets.mint_ticket(&session.id);
        let access = st.tickets.mint_access(&session.id);
        return Ok(Json(json!({
            "access_token": access,
            "ws_ticket": ticket,
            "expires_in": st.tickets.access_ttl(),
        })));
    }
    // Read the pair out of whatever body arrived, rather than letting the extractor refuse the
    // request: a bearer-authenticated call sends `{}` (both the app's `mintTicket` and
    // `HostCredential` do), and that used to be a `422 missing field device_id` before this line.
    let Some(body) = TokenRequest::from_value(body.map(|Json(value)| value)) else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({"detail": "present a device pair or a session bearer"})),
        ));
    };
    // **LEGACY: the pre-account device pair.** A device that was paired before pairing was removed
    // still holds `{device_id, refresh_token}` in its Keychain. Deleting this branch would sign every
    // one of those devices out at the upgrade, so it stays — deliberately, and only for refresh
    // tokens the `devices` table still recognises. Nothing mints a new pair any more
    // (`/v1/pair/claim` answers 410), and `record_paired_session` still writes the `pair:<refresh>`
    // hash that keeps a paired device out of the bearer branch above.
    let presented = hash_refresh(&st.salt, &body.refresh_token);
    let device = st.store.verify_refresh(&body.device_id, &presented).ok_or_else(|| {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"detail": "unknown device or bad refresh token"})),
        )
    })?;
    let ticket = st.tickets.mint_ticket(&device.device_id);
    let access = st.tickets.mint_access(&device.device_id);
    st.store.touch(&device.device_id);
    Ok(Json(json!({
        "access_token": access,
        "ws_ticket": ticket,
        "expires_in": st.tickets.access_ttl(),
    })))
}

pub async fn devices(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    Ok(Json(json!(st.store.list())))
}

pub async fn revoke(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let caller = require_device(&st, &headers)?;
    // **An id this host does not know is a 404, not a success.** This route used to answer 200 to
    // anything it was handed, with `revoked: false`, which is exactly what made the app's Remove
    // look as if it had worked: a screen holding rows the host had forgotten could press them
    // forever and be told, every time, that it had done something.
    if !st.store.knows(&device_id) {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({"detail": format!("this host has no device with the id {device_id}")})),
        ));
    }
    let newly_revoked = st.store.revoke(&device_id);
    // The session row that stands for this device dies with it, so the account device list and the
    // pairing path cannot disagree about whether a device may act.
    let session_revoked = st.store.revoke_session(&device_id, now());
    // A revoked device must stop talking now, not when its next ticket expires: its open
    // conversation would otherwise keep relaying prompts (`proxy.py::LiveSessions`).
    let closed = st.relay_sockets.close_device(&device_id);
    if closed > 0 {
        eprintln!("devices: closed {closed} live socket(s) for revoked device");
    }
    Ok(Json(json!({
        // What this call guarantees: the id cannot act any more, whether or not this call is the
        // one that revoked it. `newly_revoked` and `session_revoked` say which of the two records
        // this request itself changed, and `device_record_revoked` is the `devices` row as it
        // stands now — `null` for an account sign-in, which has no row there.
        "revoked": true,
        "newly_revoked": newly_revoked,
        "device_id": device_id,
        "by": caller,
        "revoked_at": now(),
        "sockets_closed": closed,
        "session_revoked": session_revoked,
        "device_record_revoked": st.store.device_revoked(&device_id),
    })))
}

/// `DELETE /v1/devices/{device_id}/revoked` — forget a device that is *already* revoked, so the
/// list does not fill up with tombstones.
///
/// Not a second revoke: a live device answers 409 with the sentence that names `DELETE
/// /v1/devices/{id}`, and an unknown id 404 with the id in it. The work itself is [`purge_id`],
/// shared with the account route because to the owner the two lists are one list.
pub async fn delete_revoked_device(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    purge_id(&st, &device_id, "device")
}

/// Forget one id — its rows, its uploaded bytes and any credential still held for it in memory.
///
/// Two routes call this (a device and an account session) and they must answer alike: the owner's
/// list mixes both kinds of row, so a refusal that read differently for each would be a second
/// vocabulary for one fact.
///
/// The sentences are the API's: `live` names the step that comes first, `missing` names the id, and
/// a refused write says so instead of pretending one of those happened.
pub(crate) fn purge_id(
    st: &AppState,
    id: &str,
    noun: &str,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    // The bytes are indexed only by the rows this purge is about to delete, so read the names
    // first. A missing file is not an error: the record is what the owner asked to be gone.
    let files = st.store.attachment_files(id);
    match st.store.purge(id) {
        "removed" => {
            for name in files {
                let _ = std::fs::remove_file(st.attachments_dir.join(name));
            }
            // A bearer minted before the purge lives in `Tickets` until it expires, not in the row
            // that just went. Forgetting the device means forgetting what it holds.
            st.tickets.forget(id);
            let closed = st.relay_sockets.close_device(id);
            if closed > 0 {
                eprintln!("devices: closed {closed} live socket(s) for a forgotten {noun}");
            }
            Ok(Json(json!({ "removed": true, "id": id })))
        }
        "live" => Err((
            StatusCode::CONFLICT,
            Json(json!({
                "detail": format!(
                    "this {noun} still has access. Revoke it first, then remove it."
                )
            })),
        )),
        "failed" => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "detail": format!("could not remove the {noun} {id}: the database refused the write")
            })),
        )),
        _ => Err((
            StatusCode::NOT_FOUND,
            Json(json!({"detail": format!("this host has no {noun} with the id {id}")})),
        )),
    }
}

pub(crate) fn require_device(st: &AppState, headers: &HeaderMap) -> Result<String, (StatusCode, Json<Value>)> {
    let token = bearer(headers).ok_or_else(|| {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"detail": "missing bearer token"})),
        )
    })?;
    // The local CLI token first: one constant-time comparison against memory, no map touched, and a
    // service-owned principal that no device can impersonate. It exists so a bundled script on this
    // host can call the same routes the apps do without the routes being open to every local process.
    if st.local_token.matches(&token) {
        return Ok(crate::local_token::LOCAL_PRINCIPAL.to_string());
    }
    // Production semantics: the apps mint a FRESH 30s single-use ticket per request and send it as the
    // bearer. So a ticket is the primary credential here — consumed on use, worthless afterwards.
    // A reusable access token stays supported for long-lived callers (scripts, the relay).
    if let Some(device) = st.tickets.consume_ticket(&token) {
        return Ok(device);
    }
    if let Some(device) = st.tickets.verify_access(&token) {
        return Ok(device);
    }
    // The account path, in the same gate: a session minted by a username + password sign-in (or by a
    // pairing code, which writes the same row) is checked here and nowhere else. `authenticate`
    // applies both expiries and moves the idle clock, so "checked on every authenticated request" is
    // this one call rather than a second middleware that could drift. The principal is the session
    // id, which for a paired device is the device id it already had.
    if let Some(session) = crate::accounts::authenticate(&st.store, &token) {
        return Ok(session.id);
    }
    Err((
        StatusCode::UNAUTHORIZED,
        Json(json!({"detail": "unknown, expired or already-used token"})),
    ))
}

/// Whose `X-Forwarded-For` this process believes: nobody's, unless an operator names a proxy.
///
/// Default `Off`, and `Off` is what every existing deployment gets by not setting anything — the
/// peer address stays the client address, exactly as before this flag existed. `tailscale` is for
/// one shape only: `duned` with no published port, behind the `tailscale serve` sidecar
/// (`deploy/docker/compose.tailnet.yaml`), where *every* request arrives from the sidecar and the
/// only address that distinguishes two callers is the one the sidecar wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProxyTrust {
    Off,
    /// `DUNED_TRUST_PROXY=tailscale` — the immediate peer is a `tailscale serve` sidecar.
    Tailnet,
}

impl ProxyTrust {
    pub(crate) fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim).unwrap_or("").to_ascii_lowercase().as_str() {
            "tailscale" | "tailnet" | "1" | "true" | "yes" => ProxyTrust::Tailnet,
            _ => ProxyTrust::Off,
        }
    }

    pub(crate) fn from_env() -> Self {
        ProxyTrust::parse(std::env::var("DUNED_TRUST_PROXY").ok().as_deref())
    }

    pub(crate) fn is_tailnet(self) -> bool {
        matches!(self, ProxyTrust::Tailnet)
    }
}

/// Is this address one only a local network could hand us — loopback, RFC 1918, link-local, ULA?
/// A sidecar container is; a caller on the public internet is not. This is the guard that makes
/// trusting `X-Forwarded-For` safe: a direct public peer cannot name itself as a private one.
fn local_peer(peer: &SocketAddr) -> bool {
    match peer.ip() {
        std::net::IpAddr::V4(v4) => {
            v4.is_loopback() || v4.is_private() || v4.is_link_local()
        }
        std::net::IpAddr::V6(v6) => {
            // `is_unique_local` / `is_unicast_link_local` are unstable on older toolchains; the
            // prefixes are fixed and three lines each, so they are written out.
            let first = v6.octets()[0];
            let second = v6.octets()[1];
            v6.is_loopback()
                || (first & 0xfe) == 0xfc // fc00::/7 unique-local
                || (first == 0xfe && (second & 0xc0) == 0x80) // fe80::/10 link-local
        }
    }
}

/// The address in `X-Forwarded-For` that a single trusted proxy appended: the **last** hop.
///
/// Not the first: `tailscale serve` appends the address it saw to whatever the client sent, so
/// anything to the left of the last entry is client-supplied text. Reading the last hop is what
/// makes a forged `X-Forwarded-For` from a tailnet device harmless.
fn forwarded_client(headers: &HeaderMap) -> Option<std::net::IpAddr> {
    let raw = headers.get("x-forwarded-for")?.to_str().ok()?;
    let hop = raw.rsplit(',').next()?.trim().trim_matches('"');
    if let Ok(ip) = hop.parse::<std::net::IpAddr>() {
        return Some(ip);
    }
    if let Ok(sock) = hop.parse::<SocketAddr>() {
        return Some(sock.ip());
    }
    None
}

/// The key the rate limiters use for this request: the client address, or — behind a trusted
/// sidecar — the address the sidecar reported for it.
///
/// Without this, every tailnet device shares the sidecar's one address and therefore one bucket:
/// thirty pairing attempts by one phone would lock out the owner's Mac. With it, `30/min` means
/// thirty per client, which is what `docs/SECURITY.md` promises.
pub(crate) fn client_key(peer: &SocketAddr, headers: &HeaderMap) -> String {
    client_key_with(ProxyTrust::from_env(), peer, headers)
}

fn client_key_with(trust: ProxyTrust, peer: &SocketAddr, headers: &HeaderMap) -> String {
    if trust.is_tailnet() && local_peer(peer) {
        if let Some(ip) = forwarded_client(headers) {
            return ip.to_string();
        }
    }
    peer.ip().to_string()
}

#[cfg(test)]
mod tests {
    // Every socket dialled in this module is `127.0.0.1`, to a listener these tests bind themselves:
    // there is no network between the two ends, so plaintext is correct here. The
    // `detect-insecure-websocket` rule is a regex that cannot see where the address came from, so
    // each construction is marked `nosemgrep` with this note above it — the rule is not switched
    // off for the file, and a plaintext URL built anywhere else in it would still be reported.
    use super::*;
    use axum::extract::ConnectInfo;
    use std::path::{Path, PathBuf};

    const LOCAL: &str = "local-cli-token-0123456789abcdef0123456789abcdef";

    fn scratch(tag: &str) -> PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-routes-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn state(dir: &Path) -> Arc<AppState> {
        state_with_engine(dir, "ws://127.0.0.1:9121/api/ws")
    }

    /// `/v1/health` must never promise a socket. The app dials one when it reads `true` and retries
    /// for as long as the dial fails, so a host that runs its own bots answers `false` — and keeps
    /// the field, because the decoder treats a missing `ws` as "maybe" and would dial anyway.
    #[tokio::test]
    async fn health_never_promises_a_relay_socket() {
        let body = health().await.0;
        assert!(!body.ws, "this host serves no relay socket");
        let value = serde_json::to_value(&body).unwrap();
        assert_eq!(value["ws"], serde_json::json!(false));
        assert!(
            value.get("ws").is_some(),
            "dropping `ws` makes the app treat the host as an older one and dial anyway"
        );
    }

    fn state_with_engine(dir: &Path, engine_ws: &str) -> Arc<AppState> {
        let engine_ws = engine_ws.to_string();
        let token_file = dir.join("engine.token");
        Arc::new(AppState {
            store: Store::open(&dir.join("bridge.db")).expect("store"),
            pairing: Pairing::new(PAIRING_CODE_TTL_SECONDS),
            accounts: crate::accounts::Accounts::new(),
            tickets: Tickets::new(30.0, 300.0),
            limiter: crate::auth::RateLimiter::new(30, 60.0),
            salt: "salt-".repeat(8),
            public_host: "localhost".to_string(),
            engine_ws: engine_ws.clone(),
            engine_token_file: token_file.clone(),
            // Tests keep the pre-detection shape unless they say otherwise: a token file that is
            // read and appended. `no_token_is_read_when_the_engine_wants_none` flips it.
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
            display_backend: crate::display_host::default_backend(&engine_ws),
            // No desktop sidecar in this test's host: the routes answer 503 naming the
            // variable, which is exactly the standalone container's behaviour.
            desktop: None,
            display: crate::display::DisplayHub::spawn(engine_ws, Some(token_file)),
            relay_sockets: Default::default(),
            reactions: crate::reactions::Registry::in_dir(dir),
            routines_host: crate::routines_host::RoutineStore::in_dir(dir),
            audit: Arc::new(crate::audit::AuditLog::in_dir(dir)),
        })
    }

    fn auth(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {value}").parse().unwrap(),
        );
        headers
    }

    /// The defect this closes: a bundled script on this host had no credential, so every route it
    /// called answered 401. The local bearer must be accepted exactly where a device bearer is,
    /// and nowhere does an unauthenticated call start working.
    #[tokio::test]
    async fn the_local_token_is_accepted_where_an_unauthenticated_call_is_refused() {
        let dir = scratch("local");
        let st = state(&dir);

        let missing = devices(State(Arc::clone(&st)), HeaderMap::new()).await;
        assert_eq!(missing.unwrap_err().0, StatusCode::UNAUTHORIZED);

        let wrong = devices(State(Arc::clone(&st)), auth("not-the-local-token")).await;
        assert_eq!(wrong.unwrap_err().0, StatusCode::UNAUTHORIZED);

        let ok = devices(State(Arc::clone(&st)), auth(LOCAL)).await;
        assert!(ok.is_ok(), "the local bearer must be accepted on a device route");

        let principal = require_device(&st, &auth(LOCAL)).expect("local principal");
        assert_eq!(principal, crate::local_token::LOCAL_PRINCIPAL);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The HTTP half of the audit stream, mounted the way `main.rs` mounts it: a real request, a
    /// real layer, a record with the status and duration but no body.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_http_route_log_writes_one_record_per_request() {
        let dir = scratch("http-audit");
        let st = state(&dir);
        let app = axum::Router::new()
            .route("/v1/devices", axum::routing::get(devices))
            .route("/v1/health", axum::routing::get(health))
            .layer(axum::middleware::from_fn_with_state(
                Arc::clone(&st),
                crate::audit::log_http,
            ))
            .with_state(Arc::clone(&st));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let response = reqwest::get(format!("http://{addr}/v1/devices")).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let record = st.audit.last("http").expect("a request is audited");
        assert_eq!(record["method"], "GET");
        assert_eq!(record["path"], "/v1/devices");
        assert_eq!(record["outcome"], "401");
        assert!(record.get("bytes").is_none(), "no body size, no body");
        assert!(record["duration_ms"].as_f64().is_some());

        // Health is polled continuously; it must not fill the file.
        let health_response = reqwest::get(format!("http://{addr}/v1/health")).await.unwrap();
        assert_eq!(health_response.status(), StatusCode::OK);
        assert_eq!(st.audit.all("http").len(), 1, "health is not audited");

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The app dials a socket when it reads `ws: true` and retries until it gives up. A host whose
    /// engine address is configured but has nothing behind it — the direct install — must answer
    /// `false`; otherwise every launch is a reconcile storm against a socket that cannot exist.
    #[tokio::test]
    async fn health_promises_no_socket_when_no_engine_answers() {
        let dir = scratch("health-no-engine");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let st = state_with_engine(&dir, &format!("ws://{address}/api/ws"));

        let body = health(State(Arc::clone(&st))).await;
        assert_eq!(body.0.protocol_version, PROTOCOL_VERSION);
        assert!(!body.0.ws, "a configured address with nothing on it is not a socket");
        assert_eq!(
            body.0.ws,
            crate::rooms_host::engine_host(&st),
            "health and the room routes must branch on the same boolean"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A loopback listener stands in for the engine: the promise is a TCP connect, so a listener
    /// that accepts is exactly what the app would dial. Nothing else in the response changes.
    #[tokio::test]
    async fn health_promises_a_socket_when_a_loopback_engine_answers() {
        let dir = scratch("health-engine");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let st = state_with_engine(
            &dir,
            &format!("ws://{}/api/ws", listener.local_addr().unwrap()),
        );

        let body = health(State(Arc::clone(&st))).await;
        assert!(body.0.ws, "the listener is the socket the app is promised");
        assert_eq!(body.0.status, "ok");
        assert_eq!(
            body.0.ws,
            crate::rooms_host::engine_host(&st),
            "health and the room routes must branch on the same boolean"
        );
        drop(listener);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// "Set but refusing" is the state of every direct host at boot. The address resolves; the
    /// connect is refused; the answer is `false`, not `unreachable` with a `true` beside it.
    #[tokio::test]
    async fn health_refuses_to_promise_an_address_that_refuses_the_connection() {
        let dir = scratch("health-refused");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let st = state_with_engine(&dir, &format!("ws://{address}/api/ws"));

        let body = health(State(Arc::clone(&st))).await;
        assert!(!body.0.ws, "refused is not a socket");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Adding a local principal must not change the device path it rides beside: a WS ticket is
    /// still single-use, and a revoked/unknown token is still refused.
    #[tokio::test]
    async fn the_device_ticket_path_is_unchanged_beside_the_local_token() {
        let dir = scratch("ticket");
        let st = state(&dir);

        let ticket = st.tickets.mint_ticket("device-abc");
        assert_eq!(require_device(&st, &auth(&ticket)).unwrap(), "device-abc");
        assert_eq!(
            require_device(&st, &auth(&ticket)).unwrap_err().0,
            StatusCode::UNAUTHORIZED,
            "a ticket must stay single-use"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The retired pairing surface answers `410 Gone` with one sentence — every verb, including the
    /// read-only host probe. A 404 would read as "wrong address" and send an operator looking for a
    /// typo; the sentence names the replacement.
    #[tokio::test]
    async fn every_pairing_route_is_gone_with_the_replacement_sentence() {
        let (status, body) = pairing_removed().await;
        assert_eq!(status, StatusCode::GONE);
        assert_eq!(body.0.get("detail").and_then(Value::as_str), Some(crate::pairing::REMOVED));
        assert!(crate::pairing::REMOVED.contains("duned user add"));
    }

    /// **The legacy path that must not break.** A device paired before pairing was removed holds a
    /// `{device_id, refresh_token}` pair in its Keychain. `/v1/token` still exchanges it for an
    /// access token, and that token is a bearer on the same gate as a fresh sign-in.
    #[tokio::test]
    async fn a_device_paired_before_the_removal_can_still_mint_a_token() {
        let dir = scratch("legacy-token");
        let st = state(&dir);
        let refresh = "r".repeat(43);
        let stored = hash_refresh(&st.salt, &refresh);
        st.store.add_device("dev-legacy", "Old Pixel", "android", &"k".repeat(64), &stored);

        let answer = token(
            State(Arc::clone(&st)),
            HeaderMap::new(),
            Some(Json(json!({
                "device_id": "dev-legacy",
                "refresh_token": refresh.clone(),
            }))),
        )
        .await
        .expect("a pre-removal device pair must still exchange");
        let access = answer
            .0
            .get("access_token")
            .and_then(Value::as_str)
            .expect("an access token");
        assert_eq!(require_device(&st, &auth(access)).unwrap(), "dev-legacy");

        // And a wrong token is still refused: the legacy branch is not a hole.
        let refused = token(
            State(Arc::clone(&st)),
            HeaderMap::new(),
            Some(Json(json!({
                "device_id": "dev-legacy",
                "refresh_token": "not-the-token",
            }))),
        )
        .await;
        assert_eq!(refused.unwrap_err().0, StatusCode::UNAUTHORIZED);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An engine address nothing listens on, so a test can prove an *upgrade* was admitted without
    /// a real engine behind it: the dial is refused immediately and the relay closes 1011.
    fn closed_engine() -> &'static str {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        // nosemgrep: javascript.lang.security.detect-insecure-websocket.detect-insecure-websocket
        Box::leak(format!("ws://{addr}/api/ws").into_boxed_str())
    }

    /// Serve the real upgrade handler, exactly as `main.rs` mounts it.
    async fn serve(st: Arc<AppState>) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let app = axum::Router::new()
            .route("/v1/ws", axum::routing::get(ws_upgrade))
            .with_state(st);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (addr, server)
    }

    /// Fill a device's registry with sockets whose control queue is already full: they can never be
    /// closed, so `admit` cannot free a slot.
    fn wedged_sockets(
        st: &AppState,
        device: &str,
    ) -> Vec<tokio::sync::mpsc::Receiver<crate::relay::Control>> {
        let mut keep = Vec::new();
        for _ in 0..crate::relay::MAX_SOCKETS_PER_DEVICE {
            let (tx, rx) = tokio::sync::mpsc::channel::<crate::relay::Control>(1);
            tx.try_send(crate::relay::Control::Close(1000, "noise".into()))
                .expect("the queue is empty");
            st.relay_sockets.register(device, tx);
            keep.push(rx);
        }
        keep
    }

    /// `proxy.py:525-529` refused a fifth socket outright. Here the refusal only happens when no
    /// socket can be closed — and then it is an HTTP answer, not a socket that opens and dies.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_upgrade_is_refused_when_no_socket_can_be_evicted() {
        let dir = scratch("cap-refuse");
        let st = state_with_engine(&dir, closed_engine());
        st.store
            .add_device("device-a", "phone", "ios", &"k".repeat(40), "stored");
        let _keep = wedged_sockets(&st, "device-a");
        let ticket = st.tickets.mint_ticket("device-a");
        let (addr, server) = serve(st.clone()).await;

        let result =
            // nosemgrep: javascript.lang.security.detect-insecure-websocket.detect-insecure-websocket
            tokio_tungstenite::connect_async(format!("ws://{addr}/v1/ws?ws_ticket={ticket}")).await;
        match result {
            Err(tokio_tungstenite::tungstenite::Error::Http(response)) => assert_eq!(
                response.status(),
                StatusCode::TOO_MANY_REQUESTS,
                "the upgrade is refused, not opened and killed"
            ),
            Ok(_) => panic!("a socket opened while no slot could be freed"),
            Err(other) => panic!("unexpected handshake failure: {other}"),
        }
        assert_eq!(
            st.relay_sockets.count("device-a"),
            crate::relay::MAX_SOCKETS_PER_DEVICE,
            "the four conversations that are running keep running"
        );

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The upgrade path itself evicts: a device at its cap gets in, and only its own longest-idle
    /// socket is closed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_upgrade_at_the_cap_evicts_the_oldest_socket_instead_of_refusing() {
        let dir = scratch("cap-evict");
        let st = state_with_engine(&dir, closed_engine());
        st.store
            .add_device("device-a", "phone", "ios", &"k".repeat(40), "stored");
        st.store
            .add_device("device-b", "tablet", "ios", &"j".repeat(40), "stored");

        let mut a = Vec::new();
        for _ in 0..crate::relay::MAX_SOCKETS_PER_DEVICE {
            let (tx, rx) = tokio::sync::mpsc::channel(8);
            st.relay_sockets.register("device-a", tx);
            a.push(rx);
        }
        let (b_tx, mut b_rx) = tokio::sync::mpsc::channel(8);
        st.relay_sockets.register("device-b", b_tx);

        let ticket = st.tickets.mint_ticket("device-a");
        let (addr, server) = serve(st.clone()).await;
        let (_client, _) =
            // nosemgrep: javascript.lang.security.detect-insecure-websocket.detect-insecure-websocket
            tokio_tungstenite::connect_async(format!("ws://{addr}/v1/ws?ws_ticket={ticket}"))
                .await
                .expect("the upgrade is admitted by evicting the oldest socket");

        assert_eq!(
            a.remove(0).try_recv(),
            Ok(crate::relay::Control::Close(
                crate::relay::CLOSE_EVICTED,
                "device_cap".into()
            )),
            "the oldest socket of this device made room"
        );
        for receiver in a.iter_mut() {
            assert!(
                receiver.try_recv().is_err(),
                "a newer socket was cut as well"
            );
        }
        assert!(
            b_rx.try_recv().is_err(),
            "another device's socket must never be evicted for this one"
        );
        assert_eq!(st.relay_sockets.count("device-b"), 1);

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The point of the probe. A token file that exists is not a reason to send it: when the engine
    /// answered `auth_required: false`, `engine_token()` is `None` and every connection — RPC, relay,
    /// display, bot message — is dialled without `?token=`.
    #[tokio::test]
    async fn no_token_is_read_when_the_engine_wants_none() {
        let dir = scratch("engine-auth-off");
        let st = state(&dir);
        std::fs::write(&st.engine_token_file, "left-over-from-a-previous-build").unwrap();

        // Still the strict shape while the decision says "required": the file is read.
        assert_eq!(
            st.engine_token().as_deref(),
            Some("left-over-from-a-previous-build")
        );
        let required_url =
            crate::engine_client::engine_url(&st.engine_ws, st.engine_token().as_deref());
        assert!(
            required_url.contains("token=left-over-from-a-previous-build"),
            "a required engine gets the token: {required_url}"
        );

        let mut off = state(&dir);
        let state_off = Arc::get_mut(&mut off).expect("sole owner in a test");
        state_off.engine_auth = crate::engine_auth::EngineAuth::NotRequired;

        assert_eq!(off.engine_token(), None, "auth_required=false must not send the file");
        let url = crate::engine_client::engine_url(&off.engine_ws, off.engine_token().as_deref());
        assert_eq!(url, "ws://127.0.0.1:9121/api/ws", "the URL carries no token parameter");
        assert!(!url.contains("token="), "{url}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- pairing boundary ----------------------------------------------------------------------
    //
    // Pairing was removed with the account sign-in (`docs/ACCOUNTS.md`): `POST /v1/pair/start` and
    // `/v1/pair/claim` answer 410, and the tests that drove the removed handlers went with them —
    // they could not compile against the routes that are left. What is worth asserting is the
    // contract a caller on an older build actually meets.

    const KEY: &str = "pairing-key-0123456789abcdef0123456789abcdef-pairing-key";

    fn loopback() -> ConnectInfo<SocketAddr> {
        ConnectInfo("127.0.0.1:51000".parse().unwrap())
    }

    fn proxied_headers() -> HeaderMap {
        // One header is enough to prove the guard; `tailscale serve` sends several of them at once.
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "203.0.113.9".parse().unwrap());
        headers.insert("tailscale-user-login", "mo@example.com".parse().unwrap());
        headers
    }

    #[tokio::test]
    async fn the_removed_pairing_routes_answer_gone_with_a_sentence() {
        let (status, Json(body)) = pairing_removed().await;
        assert_eq!(status, StatusCode::GONE);
        let detail = body["detail"].as_str().unwrap_or_default();
        assert!(
            detail.contains("sign in"),
            "the sentence has to name what replaced it: {detail}"
        );
        assert!(detail.contains("duned user add"), "{detail}");
    }

    /// Inconclusive keeps today's behaviour: the probe could not answer, so the token is still read
    /// and still sent. A missing credential must never be *assumed* to be fine.
    #[tokio::test]
    async fn an_inconclusive_probe_still_sends_the_token() {
        let dir = scratch("engine-auth-unknown");
        let mut st = state(&dir);
        std::fs::write(&st.engine_token_file, "per-boot-token").unwrap();
        Arc::get_mut(&mut st).expect("sole owner").engine_auth =
            crate::engine_auth::EngineAuth::Unknown("engine down".to_string());
        assert_eq!(st.engine_token().as_deref(), Some("per-boot-token"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A signed-in app mints its socket ticket with the session as the **bearer** and `{}` as the
    /// body. The route used to deserialize that body into a required device pair *before* the
    /// handler ran, so this exact call was `422 missing field device_id` — the Mac reported it as
    /// "the host refused the sign-in (422)" and never got the socket. This is the regression guard.
    #[tokio::test]
    async fn a_session_bearer_mints_a_ticket_with_an_empty_body() {
        let dir = scratch("token-empty-body");
        let st = state(&dir);
        let session = "session-token-for-the-empty-body";
        assert!(st.store.add_session(
            "sess-empty",
            None,
            &crate::accounts::token_hash(session),
            "test",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0)
                + 3_600.0,
        ));

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {session}").parse().unwrap(),
        );

        let minted = token(State(Arc::clone(&st)), headers.clone(), Some(Json(json!({}))))
            .await
            .expect("a bearer plus {} is a ticket request, not a malformed body");
        assert!(minted.0.get("ws_ticket").and_then(Value::as_str).is_some_and(|t| !t.is_empty()));
        assert!(minted.0.get("access_token").and_then(Value::as_str).is_some());
        assert_eq!(minted.0.get("expires_in").and_then(Value::as_u64), Some(300));

        // No body at all is the same request.
        let again = token(State(Arc::clone(&st)), headers.clone(), None)
            .await
            .expect("a bearer alone is enough");
        assert!(again.0.get("ws_ticket").is_some());

        // And a body that is not a pair (null) is still "no pair", not a 422.
        let null_body = token(State(Arc::clone(&st)), headers, Some(Json(json!(null))))
            .await
            .expect("null is no pair presented, and the bearer is the credential");
        assert!(null_body.0.get("ws_ticket").is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The device path is untouched: a refresh token in the body still mints, and a credential-less
    /// request is still refused — with one sentence, and never a `422` about a missing field.
    #[tokio::test]
    async fn a_device_pair_still_mints_and_nothing_at_all_is_unauthorized() {
        let dir = scratch("token-pair");
        let st = state(&dir);

        let nothing = token(State(Arc::clone(&st)), HeaderMap::new(), Some(Json(json!({}))))
            .await
            .expect_err("no bearer and no pair");
        assert_eq!(nothing.0, StatusCode::UNAUTHORIZED);
        assert_eq!(
            nothing.1 .0["detail"].as_str(),
            Some("present a device pair or a session bearer")
        );

        // A pair with the wrong token is unauthorized rather than 422.
        let wrong = token(
            State(Arc::clone(&st)),
            HeaderMap::new(),
            Some(Json(json!({"device_id": "nobody", "refresh_token": "nope"}))),
        )
        .await
        .expect_err("an unknown device");
        assert_eq!(wrong.0, StatusCode::UNAUTHORIZED);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Seed one device row and, when `paired`, the session row a pairing code would have written.
    fn seed_device(st: &AppState, id: &str, revoked: bool) {
        st.store
            .add_device(id, "Old iPad", "ios", &"k".repeat(64), "not-a-real-hash");
        st.store
            .add_session(id, None, "session-hash", "Old iPad (ios)", now() + 86_400.0);
        if revoked {
            st.store.revoke(id);
            st.store.revoke_session(id, now());
        }
    }

    /// **Remove really removes.** The owner's eleven rows were eleven records the host still held —
    /// pressing Remove could not change that, because the route only ever deleted a `devices` row
    /// and left the session, the uploads and the banner target behind. A forgotten device must
    /// leave nothing that answers to its id, and the list must stop showing it.
    #[tokio::test]
    async fn forgetting_a_revoked_device_removes_its_record_and_everything_keyed_to_it() {
        let dir = scratch("purge");
        let st = state(&dir);
        seed_device(&st, "dev-gone", true);
        st.store.set_push_target("dev-gone", "bark", "https://bark.example", "key");
        st.store.add_attachment(&crate::store::Attachment {
            attachment_id: "att-1".to_string(),
            device_id: "dev-gone".to_string(),
            name: "notes.txt".to_string(),
            size: 5,
            sha256: "0".repeat(64),
            created_at: now(),
        });
        // An access token in memory, minted before the purge: forgetting the device has to forget
        // this too, or the next request still works against a record nobody can see.
        let live_token = st.tickets.mint_access("dev-gone");

        let answer = delete_revoked_device(State(Arc::clone(&st)), auth(LOCAL), Path("dev-gone".into()))
            .await
            .expect("a revoked device can be forgotten");
        assert_eq!(answer.0["removed"], json!(true));
        assert_eq!(answer.0["id"], json!("dev-gone"));

        let list = devices(State(Arc::clone(&st)), auth(LOCAL)).await.unwrap().0;
        assert!(
            list.as_array().unwrap().iter().all(|d| d["device_id"] != json!("dev-gone")),
            "the record must be gone from GET /v1/devices, not merely marked revoked: {list}"
        );
        assert!(st.store.session_by_id("dev-gone").is_none(), "its session went with it");
        assert!(st.store.push_target("dev-gone").is_none(), "its banner target went with it");
        assert!(st.store.get_attachment("att-1").is_none(), "its uploads went with it");
        assert!(!st.store.knows("dev-gone"));
        assert!(
            require_device(&st, &auth(&live_token)).is_err(),
            "a bearer minted before the purge must not survive it"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A live device is refused, in a sentence that names the step that comes first. Removal is the
    /// second step; making it also revoke would turn one mis-tap into a lockout with no record.
    #[tokio::test]
    async fn forgetting_a_live_device_is_refused_and_the_device_survives() {
        let dir = scratch("purge-live");
        let st = state(&dir);
        seed_device(&st, "dev-live", false);

        let refused = delete_revoked_device(State(Arc::clone(&st)), auth(LOCAL), Path("dev-live".into()))
            .await
            .expect_err("a live device must be refused");
        assert_eq!(refused.0, StatusCode::CONFLICT);
        let detail = refused.1 .0["detail"].as_str().unwrap_or_default();
        assert!(detail.contains("Revoke it first"), "the sentence names the first step: {detail}");

        assert!(st.store.knows("dev-live"), "a refused removal changes nothing");
        let list = devices(State(Arc::clone(&st)), auth(LOCAL)).await.unwrap().0;
        assert_eq!(list.as_array().unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An id the host has never had is a 404 that names it — on both delete routes. A 200 here is
    /// what let a stale app screen believe it had removed something.
    #[tokio::test]
    async fn an_unknown_id_is_a_404_that_names_it() {
        let dir = scratch("purge-unknown");
        let st = state(&dir);

        let purge = delete_revoked_device(State(Arc::clone(&st)), auth(LOCAL), Path("dev-typo".into()))
            .await
            .expect_err("no such device");
        assert_eq!(purge.0, StatusCode::NOT_FOUND);
        assert!(purge.1 .0["detail"].as_str().unwrap_or_default().contains("dev-typo"));

        // The old delete used to answer 200 to this, with `revoked: false`.
        let revoke_of_a_typo = revoke(State(Arc::clone(&st)), auth(LOCAL), Path("dev-typo".into())).await;
        assert_eq!(
            revoke_of_a_typo.expect_err("an unknown id is not a success").0,
            StatusCode::NOT_FOUND
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The existing delete answers honestly: `revoked` is the state after the call (not "was this
    /// call the one"), the session row says whether *it* changed, and the `devices` row is reported
    /// as it stands — `null` for an account sign-in, which has none.
    #[tokio::test]
    async fn revoking_reports_the_state_it_left_behind_rather_than_a_cheerful_false() {
        let dir = scratch("revoke-honest");
        let st = state(&dir);
        seed_device(&st, "dev-paired", false);
        // A password sign-in: a session row and no `devices` row.
        st.store
            .add_session("session-only", None, "hash", "Phone (ios)", now() + 86_400.0);

        let answer = revoke(State(Arc::clone(&st)), auth(LOCAL), Path("dev-paired".into()))
            .await
            .unwrap();
        assert_eq!(answer.0["revoked"], json!(true));
        assert_eq!(answer.0["newly_revoked"], json!(true));
        assert_eq!(answer.0["session_revoked"], json!(true));
        assert_eq!(answer.0["device_record_revoked"], json!(true));

        // Revoking again changes neither record, and still says the id is revoked.
        let again = revoke(State(Arc::clone(&st)), auth(LOCAL), Path("dev-paired".into()))
            .await
            .unwrap();
        assert_eq!(again.0["revoked"], json!(true));
        assert_eq!(again.0["newly_revoked"], json!(false));
        assert_eq!(again.0["session_revoked"], json!(false));

        let sign_in = revoke(State(Arc::clone(&st)), auth(LOCAL), Path("session-only".into()))
            .await
            .unwrap();
        assert_eq!(sign_in.0["revoked"], json!(true));
        assert_eq!(sign_in.0["session_revoked"], json!(true));
        assert_eq!(
            sign_in.0["device_record_revoked"],
            Value::Null,
            "a password sign-in has no devices row, and the answer says so instead of `false`"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
