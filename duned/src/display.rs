//! Bot computer: the `/v1/display/*` routes plus the viewer socket.
//!
//! **Where the screen comes from is decided once, at boot** (`display_host::choose`), and there are
//! two answers:
//!
//! * [`Backend::Host`] — this process starts Xvfb + x11vnc itself (`display_host.rs`). This is the
//!   default on a Dunebot host: it *is* the machine, so its bots' screen is its own business.
//! * [`Backend::Container`] — one bot desktop container per screen (`display_container.rs`), for a
//!   host whose own image has no X.
//!
//! Take-over (`lease`) is bookkeeping on the host in both cases: nothing here dials another process.

use crate::display_container as sandbox;
use crate::display_host::{self, Backend};
use crate::routes::{require_device, AppState};
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({"detail": msg.into()})))
}

fn valid_profile(profile: &str) -> bool {
    !profile.is_empty()
        && profile.len() <= 64
        && profile.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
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
    }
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
        // No picture is not an error for the pane: it shows a placeholder.
        Backend::Container => Ok(Json(json!({ "dataUrl": sandbox::thumbnail(&q.profile) }))),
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
    match st.display_backend {
        Backend::Host => {
            let home = st.home.clone();
            let profile = body.profile.clone();
            match blocking(move || display_host::start(&home, &profile)).await? {
                Ok(snapshot) => Ok(Json(snapshot)),
                // The sentence names the cause and the install: a missing display is a fact about
                // the image.
                Err(e) => Err(bad(StatusCode::CONFLICT, e)),
            }
        }
        Backend::Container => match sandbox::start(&body.profile) {
            Ok(snapshot) => Ok(Json(snapshot)),
            Err(e) => Err(bad(StatusCode::CONFLICT, e)),
        },
    }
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
    match st.display_backend {
        Backend::Host => {
            let home = st.home.clone();
            let profile = body.profile.clone();
            Ok(Json(blocking(move || display_host::stop(&home, &profile)).await?))
        }
        Backend::Container => Ok(Json(sandbox::stop(&body.profile))),
    }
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
    // Take-over on this host is bookkeeping, not arbitration: see `display_host::lease`. The
    // container backend answers from the same registry — the screen is this host's either way.
    let lease = display_host::lease(&body.profile, acquire, &viewer);
    Ok(Json(lease))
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
    match st.display_backend {
        Backend::Host => {
            let home = st.home.clone();
            let profile = body.profile.clone();
            let minted = blocking(move || display_host::mint_ticket(&home, &profile)).await?;
            let Some((ticket, profile, _port)) = minted else {
                return Err(bad(
                    StatusCode::CONFLICT,
                    "this bot's screen is not running; POST /v1/display/start first",
                ));
            };
            Ok(Json(json!({
                "ticket": ticket,
                "path": "/v1/display/ws",
                "expires_in": 60,
                // A viewer identity is what the take-over switch names; nothing on this backend
                // binds it to a socket, so a fresh one per observe is right.
                "viewer_id": crate::auth::random_token(12),
                "status": display_host::status(&st.home, &profile),
            })))
        }
        Backend::Container => {
            let Some((ticket, _profile, _port)) = sandbox::mint_ticket(&body.profile) else {
                return Err(bad(StatusCode::CONFLICT, "this profile's bot desktop is not running; start it first"));
            };
            Ok(Json(json!({
                "ticket": ticket,
                "path": "/v1/display/ws",
                "expires_in": 60,
                "viewer_id": crate::auth::random_token(12),
                "status": sandbox::status(&body.profile),
            })))
        }
    }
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
    let ticket = q.display_ticket.clone();
    match st.display_backend {
        Backend::Host => ws.on_upgrade(move |socket| display_host::splice_viewer(socket, ticket)),
        Backend::Container => ws.on_upgrade(move |socket| sandbox::splice_viewer(socket, ticket)),
    }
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
