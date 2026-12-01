//! Bot computer: the `/v1/display/*` routes plus the viewer socket.
//!
//! **Where the screen comes from is decided once, at boot** (`display_host::choose`), and there are
//! three answers:
//!
//! * [`Backend::Host`] — this process starts Xvfb + x11vnc itself (`display_host.rs`). This is the
//!   default on a host with no engine: a harness-only Dunebot host *is* the machine, so its bots'
//!   screen is its own business. Nothing here dials an engine on that path, which is the 502 the
//!   pane used to show — `engine unreachable … Connection refused` — on a host that never had one.
//! * [`Backend::Container`] — one bot desktop container per screen (`display_container.rs`), for a
//!   host whose own image has no X.
//! * [`Backend::Engine`] — `display.*` JSON-RPC over the engine socket, translated as before.
//!
//! On the engine path one thing is NOT a plain translate-and-forget:
//!
//! **`viewer_id` is minted per engine connection.** `display.lease.acquire` refuses an id the calling
//! connection never minted ("viewer_id was not minted for this connection; call display.observe
//! first"), and the app's flow is observe → lease with the id observe returned. A per-call connection
//! would therefore mint an id on socket A and be refused on socket B — the takeover would never work.
//! So display calls ride ONE long-lived engine socket (`DisplayHub`), while idle stateless routes keep
//! using short-lived ones.

use crate::display_container as sandbox;
use crate::display_host::{self, Backend};
use crate::routes::{require_device, AppState};
use axum::extract::ws::{Message as Ax, WebSocket, WebSocketUpgrade};
use tokio_tungstenite::tungstenite::Message as Tg;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

type Fail = (StatusCode, Json<Value>);

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({"detail": msg.into()})))
}

fn valid_profile(profile: &str) -> bool {
    !profile.is_empty()
        && profile.len() <= 64
        && profile.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

type Reply = oneshot::Sender<Result<Value, String>>;

/// One serialised connection to the engine, so every display call shares a socket identity.
pub struct DisplayHub {
    tx: mpsc::Sender<(String, Value, Reply)>,
}

impl DisplayHub {
    /// `token_file: None` means the probe found the engine accepting a tokenless upgrade at boot:
    /// this socket is dialled with no credential, and no file is read. See `engine_auth`.
    pub fn spawn(engine_ws: String, token_file: Option<PathBuf>) -> Arc<Self> {
        let (tx, rx) = mpsc::channel::<(String, Value, Reply)>(32);
        tokio::spawn(actor(engine_ws, token_file, rx));
        Arc::new(Self { tx })
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send((method.to_string(), params, reply_tx))
            .await
            .map_err(|_| "display hub is not running".to_string())?;
        reply_rx.await.map_err(|_| "display hub dropped the call".to_string())?
    }
}

/// The URL this socket dials; the token rides it only when `engine_auth` said the engine wants one.
fn ws_url(engine_ws: &str, token: Option<&str>) -> String {
    crate::engine_client::engine_url(engine_ws, token)
}

async fn actor(
    engine_ws: String,
    token_file: Option<PathBuf>,
    mut rx: mpsc::Receiver<(String, Value, Reply)>,
) {
    let mut socket: Option<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    > = None;
    let mut next_id: i64 = 1;

    while let Some((method, params, reply)) = rx.recv().await {
        // The engine may restart under us (a rebuild, a crash). The hub holds one long-lived socket,
        // so the first call after that lands on a dead connection: retry ONCE on a fresh socket
        // instead of failing the request the user just made.
        let mut attempt = 0;
        let answer = loop {
            if socket.is_none() {
                // Re-read per (re)connect — the engine mints a fresh token each boot — but only when
                // a token was wanted at all.
                let token = token_file
                    .as_ref()
                    .and_then(|path| std::fs::read_to_string(path).ok())
                    .map(|s| s.trim().to_string());
                match tokio_tungstenite::connect_async(ws_url(&engine_ws, token.as_deref())).await {
                    Ok((s, _)) => socket = Some(s),
                    Err(e) => break Err(format!("engine unreachable: {e}")),
                }
            }
            let ws = socket.as_mut().expect("socket just ensured");
            let id = next_id;
            next_id += 1;
            let request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
            if ws.send(Tg::Text(request.to_string().into())).await.is_err() {
                socket = None;
                attempt += 1;
                if attempt < 2 {
                    continue;
                }
                break Err("engine connection lost".to_string());
            }
            let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
            // `socket` is borrowed by `ws`, so a dead connection is recorded as a flag and applied
            // after the loop instead of assigning through the borrow.
            let mut lost = false;
            let mut outcome: Option<Result<Value, String>> = None;
            while outcome.is_none() {
                match tokio::time::timeout_at(deadline, ws.next()).await {
                    Err(_) => outcome = Some(Err(format!("engine timeout on {method}"))),
                    Ok(None) => {
                        lost = true;
                        outcome = Some(Err("engine closed the display socket".to_string()));
                    }
                    Ok(Some(Err(e))) => {
                        lost = true;
                        outcome = Some(Err(format!("engine ws error: {e}")));
                    }
                    Ok(Some(Ok(Tg::Text(text)))) => {
                        let Ok(msg) = serde_json::from_str::<Value>(&text) else { continue };
                        // Events and broadcasts interleave with answers; only our id is the answer.
                        if msg.get("id").and_then(|v| v.as_i64()) != Some(id) {
                            continue;
                        }
                        outcome = Some(match msg.get("error") {
                            Some(err) if !err.is_null() => Err(err
                                .get("message")
                                .and_then(|m| m.as_str())
                                .unwrap_or("the engine refused")
                                .to_string()),
                            _ => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                        });
                    }
                    Ok(Some(Ok(Tg::Close(_)))) => {
                        lost = true;
                        outcome = Some(Err("engine closed the display socket".to_string()));
                    }
                    Ok(Some(Ok(_))) => continue,
                }
            }
            let result = outcome.unwrap_or_else(|| Err("no answer".to_string()));
            if lost {
                socket = None;
                attempt += 1;
                if attempt < 2 {
                    continue; // the next pass reconnects and resends once
                }
            }
            break result;
        };
        let _ = reply.send(answer);
    }
}

/// Engine snapshot → the `BotComputerStatus` the pane decodes.
fn status_view(snapshot: &Value) -> Value {
    let lease = snapshot.get("lease").cloned().filter(|l| !l.is_null()).map(|l| {
        json!({
            "holder": l.get("holder"),
            "epoch": l.get("epoch"),
            "since": l.get("since"),
            "viewerHash": l.get("viewer_hash").or_else(|| l.get("viewerHash")),
        })
    });
    json!({
        "profile": snapshot.get("profile"),
        "running": snapshot.get("running").and_then(|r| r.as_bool()).unwrap_or(false),
        "installed": snapshot.get("installed").and_then(|i| i.as_bool()).unwrap_or(true),
        "display": snapshot.get("display"),
        "geometry": snapshot.get("geometry"),
        "blocker": snapshot.get("blocker"),
        "lease": lease,
    })
}

#[derive(Deserialize)]
pub struct ProfileQuery {
    pub profile: String,
}

/// Run a blocking display call off the async runtime.
///
/// Starting a screen waits for Xvfb and for the RFB banner, and a frame is a TCP read of a few
/// megabytes: both are blocking by nature, and doing either on a runtime thread would stall every
/// other request on the host for the duration.
async fn blocking<T, F>(work: F) -> Result<T, Fail>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, format!("the display task ended early: {e}")))
}

pub async fn status(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<ProfileQuery>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_profile(&q.profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid profile"));
    }
    match st.display_backend {
        Backend::Host => {
            let home = st.home.clone();
            let profile = q.profile.clone();
            Ok(Json(blocking(move || display_host::status(&home, &profile)).await?))
        }
        Backend::Container => Ok(Json(sandbox::status(&q.profile))),
        Backend::Engine => {
            let snap = st
                .display
                .call("display.status", json!({"profile": q.profile}))
                .await
                .map_err(engine_err_blocking)?;
            Ok(Json(status_view(&snap)))
        }
    }
}

fn engine_err_blocking(e: String) -> Fail {
    bad(StatusCode::BAD_GATEWAY, e)
}

pub async fn thumbnail(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<ProfileQuery>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_profile(&q.profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid profile"));
    }
    match st.display_backend {
        Backend::Host => {
            let home = st.home.clone();
            let profile = q.profile.clone();
            // `None` is not an error for the pane: it draws a placeholder.
            let data_url = blocking(move || display_host::thumbnail(&home, &profile)).await?;
            Ok(Json(json!({ "dataUrl": data_url })))
        }
        Backend::Container => Ok(Json(json!({ "dataUrl": sandbox::thumbnail(&q.profile) }))),
        Backend::Engine => {
            match st.display.call("display.thumbnail", json!({"profile": q.profile})).await {
                Ok(v) => {
                    let data = v
                        .get("dataUrl")
                        .or_else(|| v.get("data_url"))
                        .or_else(|| v.get("thumbnail"))
                        .cloned()
                        .unwrap_or(Value::Null);
                    Ok(Json(json!({ "dataUrl": data })))
                }
                // No picture is not an error for the pane: it shows a placeholder.
                Err(_) => Ok(Json(json!({ "dataUrl": Value::Null }))),
            }
        }
    }
}

#[derive(Deserialize)]
pub struct StartBody {
    pub profile: String,
}

pub async fn start(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<StartBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_profile(&body.profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid profile"));
    }
    if st.display_backend == Backend::Host {
        let home = st.home.clone();
        let profile = body.profile.clone();
        return match blocking(move || display_host::start(&home, &profile)).await? {
            Ok(snapshot) => Ok(Json(snapshot)),
            // The sentence names the cause and the install — on this backend a missing display is a
            // fact about the image, not an unreachable engine.
            Err(e) => Err(bad(StatusCode::CONFLICT, e)),
        };
    }
    if st.display_backend == Backend::Container {
        return match sandbox::start(&body.profile) {
            Ok(snapshot) => Ok(Json(snapshot)),
            Err(e) => Err(bad(StatusCode::CONFLICT, e)),
        };
    }
    let snap = st
        .display
        .call("display.start", json!({"profile": body.profile}))
        .await
        .map_err(engine_err_blocking)?;
    Ok(Json(status_view(&snap)))
}

#[derive(Deserialize)]
pub struct StopBody {
    pub profile: String,
    #[serde(default)]
    pub confirm: bool,
}

pub async fn stop(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<StopBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_profile(&body.profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid profile"));
    }
    // Signalling without confirm is a user error, not a host error: answer before touching the screen.
    if !body.confirm {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "stopping the bot computer ends whatever is on screen; pass confirm: true",
        ));
    }
    if st.display_backend == Backend::Host {
        let home = st.home.clone();
        let profile = body.profile.clone();
        return Ok(Json(blocking(move || display_host::stop(&home, &profile)).await?));
    }
    if st.display_backend == Backend::Container {
        return Ok(Json(sandbox::stop(&body.profile)));
    }
    let snap = st
        .display
        .call(
            "display.stop",
            json!({"profile": body.profile, "force": true}),
        )
        .await
        .map_err(engine_err_blocking)?;
    Ok(Json(status_view(&snap)))
}

#[derive(Deserialize)]
pub struct LeaseBody {
    pub profile: String,
    /// The apps send `action: "acquire" | "release"`. Reading a boolean `acquire` here instead made
    /// every takeover call `display.lease.release` (absent field → serde default `false`), so the
    /// lease answered 200 and never changed hands. Kept as a fallback for older builds.
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub acquire: Option<bool>,
    #[serde(default)]
    pub viewer_id: Option<String>,
}

/// Which way the pane wants the lease to move: `Some(true)` = take over, `Some(false)` = hand back,
/// `None` = the request named neither a valid action nor the legacy flag (a 422, never a guess).
///
/// This is a named function, not an inline match, because the mapping is the bug that shipped: a
/// body the apps really send (`{action: "acquire"}`) decoded to "release" and the UI reported a
/// successful takeover that had not happened.
fn lease_transition(action: Option<&str>, legacy_acquire: Option<bool>) -> Option<bool> {
    match action.map(|a| a.trim().to_ascii_lowercase()).as_deref() {
        Some("acquire") => Some(true),
        Some("release") => Some(false),
        // An unrecognised string is a client bug: refuse it rather than fall through to release.
        Some(_) => None,
        None => legacy_acquire,
    }
}

pub async fn lease(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<LeaseBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_profile(&body.profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid profile"));
    }
    let Some(acquire) = lease_transition(body.action.as_deref(), body.acquire) else {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "action must be acquire or release"));
    };
    let Some(viewer) = body.viewer_id.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) else {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "viewer_id is required"));
    };
    if st.display_backend == Backend::Host {
        // Take-over on this host is bookkeeping, not arbitration: see `display_host::lease`.
        let profile = body.profile.clone();
        let lease = display_host::lease(&profile, acquire, &viewer);
        return Ok(Json(lease));
    }
    let method = if acquire { "display.lease.acquire" } else { "display.lease.release" };
    let mut params = json!({"profile": body.profile, "viewer_id": viewer});
    if !acquire {
        // Without an explicit force a release is the holder's own hand-back, never an eviction.
        params["force"] = json!(false);
    }
    match st.display.call(method, params.clone()).await {
        Ok(v) => Ok(Json(json!({"lease": status_view(&v).get("lease").cloned().unwrap_or(Value::Null)}))),
        // The engine binds a viewer id to the socket that minted it. After an engine restart (or a
        // hub reconnect on its one retry) the id is no longer ours on the new socket, and takeover
        // fails with "was not minted" while the viewer is otherwise healthy. Re-observing with the
        // SAME id re-mints it on this connection without changing who the viewer is.
        Err(e) if acquire && e.contains("minted") => {
            let profile = params
                .get("profile")
                .and_then(|p| p.as_str())
                .unwrap_or_default()
                .to_string();
            let viewer_id = params.get("viewer_id").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            st.display
                .call("display.observe", json!({"profile": profile, "viewer_id": viewer_id}))
                .await
                .map_err(|e| bad(StatusCode::CONFLICT, e))?;
            match st.display.call(method, params).await {
                Ok(v) => Ok(Json(json!({"lease": status_view(&v).get("lease").cloned().unwrap_or(Value::Null)}))),
                Err(e) => Err(bad(StatusCode::CONFLICT, e)),
            }
        }
        Err(e) => Err(bad(StatusCode::CONFLICT, e)),
    }
}

#[derive(Deserialize)]
pub struct ObserveBody {
    pub profile: String,
    #[serde(default)]
    pub viewer_id: Option<String>,
}

pub async fn observe(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<ObserveBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_profile(&body.profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid profile"));
    }
    if st.display_backend == Backend::Host {
        let home = st.home.clone();
        let profile = body.profile.clone();
        let minted = blocking(move || display_host::mint_ticket(&home, &profile)).await?;
        let Some((ticket, profile, _port)) = minted else {
            return Err(bad(
                StatusCode::CONFLICT,
                "this bot's screen is not running; POST /v1/display/start first",
            ));
        };
        return Ok(Json(json!({
            "ticket": ticket,
            "path": "/v1/display/ws",
            "expires_in": 60,
            // A viewer identity is what the take-over switch names; nothing on this backend binds it
            // to a socket, so a fresh one per observe is right.
            "viewer_id": crate::auth::random_token(12),
            "status": display_host::status(&st.home, &profile),
        })));
    }
    if st.display_backend == Backend::Container {
        let Some((ticket, _profile, _port)) = sandbox::mint_ticket(&body.profile) else {
            return Err(bad(StatusCode::CONFLICT, "this profile's bot desktop is not running; start it first"));
        };
        return Ok(Json(json!({
            "ticket": ticket,
            "path": "/v1/display/ws",
            "expires_in": 60,
            "viewer_id": crate::auth::random_token(12),
            "status": sandbox::status(&body.profile),
        })));
    }
    let mut params = json!({"profile": body.profile});
    if let Some(viewer) = body.viewer_id.clone() {
        params["viewer_id"] = json!(viewer);
    }
    let snap = st
        .display
        .call("display.observe", params)
        .await
        .map_err(|e| engine_err_blocking(e))?;

    let ticket = snap.get("ticket").cloned().unwrap_or(Value::Null);
    if ticket.is_null() {
        return Err(bad(StatusCode::BAD_GATEWAY, "the engine did not mint a viewer ticket"));
    }
    Ok(Json(json!({
        "ticket": ticket,
        "path": "/v1/display/ws",
        // Single use, and the pane re-observes when it lapses.
        "expires_in": 60,
        "viewer_id": snap.get("viewer_id"),
        "status": status_view(&snap),
    })))
}

#[derive(Deserialize)]
pub struct TicketQuery {
    pub display_ticket: String,
}

/// The viewer socket: the app dials `wss://…/v1/display/ws?display_ticket=…` and speaks RFB.
pub async fn display_ws(
    ws: WebSocketUpgrade,
    State(st): State<Arc<AppState>>,
    Query(q): Query<TicketQuery>,
) -> Response {
    if st.display_backend == Backend::Host {
        let ticket = q.display_ticket.clone();
        return ws.on_upgrade(move |socket| display_host::splice_viewer(socket, ticket));
    }
    // The display ticket is the ONLY credential this socket accepts: adding the engine token made
    // the engine refuse the upgrade (measured — ticket alone answers `RFB 003.008`).
    // `engine_ws` already ends in /api/ws, so the display path must be derived from the origin only —
    // appending blindly produced a doubled `/api/ws/api/display/ws` and an instant close.
    let origin = st.engine_ws.split("/api/").next().unwrap_or(&st.engine_ws).to_string();
    let upstream = format!(
        "{origin}/api/display/ws?display_ticket={}",
        urlencoding::encode(&q.display_ticket)
    );
    if st.display_backend == Backend::Container {
        let ticket = q.display_ticket.clone();
        return ws.on_upgrade(move |socket| sandbox::splice_viewer(socket, ticket));
    }
    ws.on_upgrade(move |socket| splice(socket, upstream))
}

/// `POST /v1/display/input` — one pointer or key event, for whoever is driving this bot's screen.
///
/// The apps send their input over the viewer socket (noVNC), which is right for a human: it is a
/// continuous stream of moves. This route is the discrete half — a bot, a script, or a test pressing
/// one key or clicking one point — and it exists so that a Dunebot host can be driven without a
/// human in the loop and without an X client library in the image.
///
/// Body: `{"profile": "bob", "kind": "pointer", "x": 40, "y": 50, "button": 1, "click": true}` or
/// `{"profile": "bob", "kind": "key", "text": "a"}` / `{"…": …, "keysym": 65293}`.
pub async fn input(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let profile = body
        .get("profile")
        .and_then(|p| p.as_str())
        .unwrap_or_default()
        .to_string();
    if !valid_profile(&profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid profile"));
    }
    if st.display_backend == Backend::Engine {
        return Err(bad(
            StatusCode::NOT_IMPLEMENTED,
            "input is delivered by the host's own screen; this host's screen belongs to the engine, \
             which takes input over /v1/display/ws",
        ));
    }
    let event = display_host::InputEvent::parse(&body).map_err(|e| bad(StatusCode::UNPROCESSABLE_ENTITY, e))?;
    if st.display_backend == Backend::Container {
        // The container backend's screen is an RFB port like any other, so the same client sends the
        // event; `display_container` keeps the ticket/port registry this needs.
        let profile_for_call = profile.clone();
        let accepted = blocking(move || -> Result<Value, String> {
            let port = sandbox::rfb_port(&profile_for_call)
                .ok_or_else(|| format!("{profile_for_call}'s bot desktop is not running"))?;
            display_host::inject_on(port, &event)
        })
        .await?;
        return accepted.map(Json).map_err(|e| bad(StatusCode::CONFLICT, e));
    }
    let home = st.home.clone();
    let profile_for_call = profile.clone();
    let accepted = blocking(move || display_host::inject(&home, &profile_for_call, &event)).await?;
    accepted.map(Json).map_err(|e| bad(StatusCode::CONFLICT, e))
}

async fn splice(mut client: WebSocket, upstream: String) {
    let Ok((mut server, _)) = tokio_tungstenite::connect_async(&upstream).await else {
        let _ = client.close().await;
        return;
    };
    loop {
        tokio::select! {
            from_client = client.recv() => {
                let Some(Ok(msg)) = from_client else { break };
                let out = match msg {
                    Ax::Binary(b) => Tg::Binary(b.to_vec()),
                    Ax::Text(t) => Tg::Text(t.to_string().into()),
                    Ax::Close(_) => { let _ = server.close(None).await; break; }
                    _ => continue,
                };
                if server.send(out).await.is_err() { break }
            }
            from_server = server.next() => {
                let Some(Ok(msg)) = from_server else { break };
                let out = match msg {
                    Tg::Binary(b) => Ax::Binary(b.into()),
                    Tg::Text(t) => Ax::Text(t.to_string().into()),
                    Tg::Close(_) => { let _ = client.close().await; break }
                    _ => continue,
                };
                if client.send(out).await.is_err() { break }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{lease_transition, LeaseBody};
    use crate::display_host::Backend;
    use crate::routes::AppState;
    use axum::http::StatusCode;
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};

    // ---- a screen that is not X: the RFB server side, so the routes are driven for real ---------

    /// A 4×3 RFB screen (or whatever size is asked for) that records the events it is sent.
    ///
    /// This is the half of `rfb.rs` the daemon never plays: a server. It exists so the route tests
    /// can assert a *frame arrived* and a *click was taken* without an X server in the test image —
    /// which is the whole point of speaking RFB here rather than shelling out to `import`.
    struct FakeScreen {
        port: u16,
        events: Arc<Mutex<Vec<String>>>,
    }

    async fn fake_screen(width: u16, height: u16) -> FakeScreen {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let events = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&events);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                let log = Arc::clone(&log);
                tokio::spawn(async move {
                    let mut scratch = [0u8; 64];
                    let _ = socket.write_all(b"RFB 003.008\n").await;
                    if socket.read_exact(&mut scratch[..12]).await.is_err() {
                        return;
                    }
                    // one security type: None
                    let _ = socket.write_all(&[1, 1]).await;
                    if socket.read_exact(&mut scratch[..1]).await.is_err() {
                        return;
                    }
                    let _ = socket.write_all(&[0, 0, 0, 0]).await; // SecurityResult: OK
                    if socket.read_exact(&mut scratch[..1]).await.is_err() {
                        return;
                    }
                    let mut init = Vec::new();
                    init.extend_from_slice(&width.to_be_bytes());
                    init.extend_from_slice(&height.to_be_bytes());
                    // 32bpp, depth 24, little-endian, true colour, 255/255/255, shifts 16/8/0
                    init.extend_from_slice(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0]);
                    init.extend_from_slice(&0u32.to_be_bytes()); // no name
                    let _ = socket.write_all(&init).await;
                    loop {
                        let mut kind = [0u8; 1];
                        if socket.read_exact(&mut kind).await.is_err() {
                            return;
                        }
                        match kind[0] {
                            2 => {
                                if socket.read_exact(&mut scratch[..3]).await.is_err() {
                                    return;
                                }
                                let count = u16::from_be_bytes([scratch[1], scratch[2]]) as usize;
                                if socket.read_exact(&mut scratch[..0]).await.is_err() {
                                    return;
                                }
                                let mut encodings = vec![0u8; count * 4];
                                if socket.read_exact(&mut encodings).await.is_err() {
                                    return;
                                }
                            }
                            3 => {
                                if socket.read_exact(&mut scratch[..9]).await.is_err() {
                                    return;
                                }
                                let mut update = Vec::new();
                                update.extend_from_slice(&[0u8, 0]); // FramebufferUpdate
                                update.extend_from_slice(&1u16.to_be_bytes()); // one rectangle
                                update.extend_from_slice(&0u16.to_be_bytes()); // x
                                update.extend_from_slice(&0u16.to_be_bytes()); // y
                                update.extend_from_slice(&width.to_be_bytes());
                                update.extend_from_slice(&height.to_be_bytes());
                                update.extend_from_slice(&0u32.to_be_bytes()); // Raw
                                // every pixel the same mid-blue, so the PNG has real content
                                for _ in 0..(width as usize * height as usize) {
                                    update.extend_from_slice(&[0x40, 0x80, 0xc0, 0x00]);
                                }
                                if socket.write_all(&update).await.is_err() {
                                    return;
                                }
                            }
                            5 => {
                                if socket.read_exact(&mut scratch[..5]).await.is_err() {
                                    return;
                                }
                                let buttons = scratch[0];
                                let x = u16::from_be_bytes([scratch[1], scratch[2]]);
                                let y = u16::from_be_bytes([scratch[3], scratch[4]]);
                                log.lock().unwrap().push(format!("pointer {buttons} {x} {y}"));
                            }
                            4 => {
                                if socket.read_exact(&mut scratch[..7]).await.is_err() {
                                    return;
                                }
                                let keysym = u32::from_be_bytes([scratch[3], scratch[4], scratch[5], scratch[6]]);
                                log.lock().unwrap().push(format!("key {} {keysym}", scratch[0]));
                            }
                            _ => return,
                        }
                    }
                });
            }
        });
        FakeScreen { port, events }
    }

    // ---- a state whose screen is the fake one, with no engine anywhere -------------------------

    fn scratch(tag: &str) -> std::path::PathBuf {
        crate::test_support::scratch(tag)
    }

    /// A host backend with no engine: exactly the owner's box, minus the X server.
    fn host_state(dir: &std::path::Path) -> Arc<AppState> {
        let mut state = crate::test_support::state(dir);
        state.display_backend = Backend::Host;
        Arc::new(state)
    }

    /// The events the fake screen has read so far, waiting until it has at least `count`.
    ///
    /// The screen reads on its own task and the route answers once the bytes are **written**, not
    /// once this server has read them, so sampling the vector the instant the answer arrives is a
    /// race: under load the key pair landed one poll later and the test failed on a screen that was
    /// about to be right. A bounded wait makes the assertion about the events, not about scheduling.
    async fn events_at_least(screen: &FakeScreen, count: usize) -> Vec<String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let events = screen.events.lock().unwrap().clone();
            if events.len() >= count || std::time::Instant::now() >= deadline {
                return events;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// A screen the daemon believes it owns: the state file `start` would have written, with pids
    /// that are alive (this test process) and a port that really answers RFB.
    fn adopt(dir: &std::path::Path, profile: &str, port: u16) {
        std::fs::create_dir_all(dir.join("display")).unwrap();
        let pid = std::process::id();
        let record = json!({
            "profile": profile,
            "display": ":90",
            "rfb_port": port,
            "geometry": "4x3",
            "xvfb_pid": pid,
            "vnc_pid": pid,
            "manager_pid": null,
            "started": 0,
        });
        std::fs::write(dir.join("display").join(format!("{profile}.json")), record.to_string()).unwrap();
    }

    async fn serve(st: Arc<AppState>) -> (String, tokio::task::JoinHandle<()>) {
        use axum::routing::{get, post};
        let app = axum::Router::new()
            .route("/v1/display/status", get(super::status))
            .route("/v1/display/thumbnail", get(super::thumbnail))
            .route("/v1/display/start", post(super::start))
            .route("/v1/display/stop", post(super::stop))
            .route("/v1/display/lease", post(super::lease))
            .route("/v1/display/observe", post(super::observe))
            .route("/v1/display/input", post(super::input))
            .with_state(st);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), server)
    }

    /// `(status code, body)` for one request, with the local bearer.
    async fn call(
        base: &str,
        method: &str,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let client = reqwest::Client::new();
        let request = match method {
            "GET" => client.get(format!("{base}{path}")),
            _ => client.post(format!("{base}{path}")).json(&body.unwrap_or(Value::Null)),
        };
        let response = request.bearer_auth(token).send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (status, value)
    }

    /// **The bug this closes.** A host with no engine answered `GET /v1/display/status` with
    /// `502 engine unreachable: … Connection refused`, and the pane sat on "asking the host about the
    /// screen…". Every screen route must answer here, from this host, about this host's screen.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_screen_route_answers_on_a_host_with_no_engine() {
        let _serial = crate::display_host::tests::env_guard();
        let dir = scratch("display-no-engine");
        let st = host_state(&dir);
        let token = st.local_token.value_for_test().to_string();
        let (base, server) = serve(Arc::clone(&st)).await;

        let (status, body) = call(&base, "GET", "/v1/display/status?profile=bob", &token, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["backend"], "host", "the answer says where the screen comes from: {body}");
        assert_eq!(body["running"], false);
        assert_eq!(body["input"], true);
        assert!(!body.to_string().contains("engine unreachable"), "{body}");

        // A stopped screen is not a picture; it is not an error either.
        let (status, body) = call(&base, "GET", "/v1/display/thumbnail?profile=bob", &token, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["dataUrl"].is_null(), "{body}");

        // Attaching to a stopped screen is a 409 with an instruction, never a 502 about a socket.
        let (status, body) =
            call(&base, "POST", "/v1/display/observe", &token, Some(json!({"profile": "bob"}))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert!(body["detail"].as_str().unwrap().contains("start"), "{body}");

        // Take-over and input answer about this host's screen too.
        let (status, body) = call(
            &base,
            "POST",
            "/v1/display/lease",
            &token,
            Some(json!({"profile": "bob", "action": "acquire", "viewer_id": "v1"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["lease"]["holder"], "human", "{body}");
        let (status, body) = call(
            &base,
            "POST",
            "/v1/display/input",
            &token,
            Some(json!({"profile": "bob", "kind": "pointer", "x": 1, "y": 1})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert!(body["detail"].as_str().unwrap().contains("not running"), "{body}");

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A real frame and a real click, through the routes, against an RFB screen.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_thumbnail_is_a_frame_and_input_is_accepted() {
        let _serial = crate::display_host::tests::env_guard();
        let dir = scratch("display-frame");
        let screen = fake_screen(4, 3).await;
        adopt(&dir, "bob", screen.port);
        let st = host_state(&dir);
        let token = st.local_token.value_for_test().to_string();
        let (base, server) = serve(Arc::clone(&st)).await;

        let (status, body) = call(&base, "GET", "/v1/display/status?profile=bob", &token, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["running"], true, "{body}");
        assert_eq!(body["display"], ":90", "{body}");

        // The frame: a PNG data URL of the screen's own size, decoded here so "it is a PNG" is
        // asserted rather than assumed.
        let (status, body) = call(&base, "GET", "/v1/display/thumbnail?profile=bob", &token, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let url = body["dataUrl"].as_str().expect("a data URL");
        let encoded = url.strip_prefix("data:image/png;base64,").expect("a PNG data URL");
        let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded).unwrap();
        assert_eq!(&bytes[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        assert_eq!(&bytes[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]), 4);
        assert_eq!(u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]), 3);
        assert!(bytes.len() > 60, "a frame with pixels, not a signature alone");

        // One click at (2, 1): a move, a press and a release, in that order.
        let (status, body) = call(
            &base,
            "POST",
            "/v1/display/input",
            &token,
            Some(json!({"profile": "bob", "kind": "pointer", "x": 2, "y": 1, "button": 1})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["accepted"], true, "{body}");
        assert_eq!(body["screen"]["width"], 4, "{body}");
        assert_eq!(body["screen"]["height"], 3, "{body}");
        let events = events_at_least(&screen, 3).await;
        assert_eq!(
            events,
            vec!["pointer 0 2 1".to_string(), "pointer 1 2 1".to_string(), "pointer 0 2 1".to_string()],
            "a click is move, press, release — not one event with the button held"
        );

        // A key is a keysym press and release, and a point off the screen is refused before it is sent.
        let (status, _body) = call(
            &base,
            "POST",
            "/v1/display/input",
            &token,
            Some(json!({"profile": "bob", "kind": "key", "text": "a"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let after_key = events_at_least(&screen, 5).await;
        assert!(
            after_key.len() >= 5,
            "the screen never read the key: {after_key:?}"
        );
        assert_eq!(
            &after_key[after_key.len().saturating_sub(2)..],
            ["key 1 97", "key 0 97"],
            "`a` arrives as a press and a release, in that order (log: {after_key:?})"
        );
        let (status, body) = call(
            &base,
            "POST",
            "/v1/display/input",
            &token,
            Some(json!({"profile": "bob", "kind": "pointer", "x": 40, "y": 1})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert!(body["detail"].as_str().unwrap().contains("outside"), "{body}");

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The refusal, as the app receives it: one sentence in `detail`, naming the cause and the
    /// install, on both `status` (the pane's blocker) and `start` (the button).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_host_that_cannot_start_a_screen_says_what_to_install() {
        let _serial = crate::display_host::tests::env_guard();
        let dir = scratch("display-refusal");
        let st = host_state(&dir);
        let token = st.local_token.value_for_test().to_string();
        let (base, server) = serve(Arc::clone(&st)).await;
        // Point both lookups at paths that do not exist: "this image has no display", stated rather
        // than inherited from whatever the test machine happens to have installed.
        std::env::set_var("DUNE_XVFB_BIN", "/nonexistent/Xvfb");
        std::env::set_var("DUNE_X11VNC_BIN", "/nonexistent/x11vnc");

        let (status, body) = call(&base, "GET", "/v1/display/status?profile=bob", &token, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["installed"], false, "{body}");
        let blocker = body["blocker"].as_str().expect("a blocker sentence").to_string();

        let (status, refused) =
            call(&base, "POST", "/v1/display/start", &token, Some(json!({"profile": "bob"}))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{refused}");
        let detail = refused["detail"].as_str().expect("a sentence").to_string();

        std::env::remove_var("DUNE_XVFB_BIN");
        std::env::remove_var("DUNE_X11VNC_BIN");

        assert_eq!(detail, blocker, "one sentence, wherever it is shown");
        assert!(detail.contains("Xvfb") && detail.contains("x11vnc"), "{detail}");
        assert!(detail.contains("not installed") && detail.contains("apk add"), "{detail}");
        assert!(!detail.contains("engine"), "no engine is involved: {detail}");
        assert!(!detail.contains("Connection refused"), "{detail}");
        assert_ne!(status, StatusCode::BAD_GATEWAY);

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The take-over switch on this backend: recorded, never refused — and `resume` (observe again)
    /// reattaches to the same screen rather than starting a second one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn take_over_and_resume_work_on_the_hosts_own_screen() {
        let _serial = crate::display_host::tests::env_guard();
        let dir = scratch("display-resume");
        let screen = fake_screen(4, 3).await;
        adopt(&dir, "bob", screen.port);
        let st = host_state(&dir);
        let token = st.local_token.value_for_test().to_string();
        let (base, server) = serve(Arc::clone(&st)).await;

        let (status, body) = call(
            &base,
            "POST",
            "/v1/display/lease",
            &token,
            Some(json!({"profile": "bob", "action": "acquire", "viewer_id": "v1"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["lease"]["holder"], "human");
        let (_, body) = call(&base, "GET", "/v1/display/status?profile=bob", &token, None).await;
        assert_eq!(body["lease"]["holder"], "human", "status agrees with the take-over: {body}");
        let (_, body) = call(
            &base,
            "POST",
            "/v1/display/lease",
            &token,
            Some(json!({"profile": "bob", "action": "release", "viewer_id": "v1"})),
        )
        .await;
        assert_eq!(body["lease"]["holder"], "bot");

        // `resume` is a second observe: a fresh single-use ticket for the screen that is already up.
        let (status, first) =
            call(&base, "POST", "/v1/display/observe", &token, Some(json!({"profile": "bob"}))).await;
        assert_eq!(status, StatusCode::OK, "{first}");
        assert_eq!(first["path"], "/v1/display/ws");
        assert!(first["ticket"].as_str().unwrap().len() > 10);
        let (status, second) =
            call(&base, "POST", "/v1/display/observe", &token, Some(json!({"profile": "bob"}))).await;
        assert_eq!(status, StatusCode::OK, "{second}");
        assert_ne!(first["ticket"], second["ticket"], "a ticket is single use, so each observe mints one");
        assert_eq!(second["status"]["running"], true, "the screen is the same one, still running");

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The exact body `BotComputerClient.lease` sends. It must decode as a takeover.
    #[test]
    fn client_acquire_body_is_a_takeover() {
        let body: LeaseBody = serde_json::from_str(
            r#"{"profile":"bob","action":"acquire","viewer_id":"v1"}"#,
        )
        .expect("the client's own body must decode");
        assert_eq!(lease_transition(body.action.as_deref(), body.acquire), Some(true));
        assert_eq!(body.viewer_id.as_deref(), Some("v1"));
    }

    #[test]
    fn client_release_body_is_a_hand_back() {
        let body: LeaseBody = serde_json::from_str(
            r#"{"profile":"bob","action":"release","viewer_id":"v1"}"#,
        )
        .unwrap();
        assert_eq!(lease_transition(body.action.as_deref(), body.acquire), Some(false));
    }

    /// A missing action must never default to "release" — that is precisely how a takeover silently
    /// answered 200 without moving the lease.
    #[test]
    fn missing_action_is_refused_not_assumed() {
        let body: LeaseBody = serde_json::from_str(r#"{"profile":"bob","viewer_id":"v1"}"#).unwrap();
        assert_eq!(body.action, None);
        assert_eq!(body.acquire, None);
        assert_eq!(lease_transition(body.action.as_deref(), body.acquire), None);
    }

    #[test]
    fn action_is_case_and_space_insensitive() {
        assert_eq!(lease_transition(Some("  ACQUIRE "), None), Some(true));
        assert_eq!(lease_transition(Some("Release"), None), Some(false));
        assert_eq!(lease_transition(Some("steal"), None), None);
    }

    /// Older builds sent only the boolean; it keeps working, in both directions.
    #[test]
    fn legacy_boolean_still_maps_both_ways() {
        assert_eq!(lease_transition(None, Some(true)), Some(true));
        assert_eq!(lease_transition(None, Some(false)), Some(false));
    }
}
