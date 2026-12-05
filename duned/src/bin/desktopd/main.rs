//! `desktopd` — the desktop sidecar.
//!
//! A real X desktop behind six HTTP endpoints, so a bot can read the screen the way a person does
//! (through the accessibility tree) instead of through pixels.
//!
//! ```text
//! GET  /health                                   -> {ok, display, agentDesktop, wm}
//! POST /start      {profile}                     -> {ok, display, profile, accessibility, steps}
//! GET  /apps       ?app=                         -> agent-desktop list-apps, verbatim JSON
//! GET  /snapshot   ?app=&skeleton=&compact=      -> agent-desktop snapshot, verbatim JSON
//! POST /act        {ref, action, value?}         -> agent-desktop click|set-value|focus|select
//! GET  /screenshot                               -> image/png of the root window
//! ```
//!
//! **Every** route needs `Authorization: Bearer $DESKTOPD_TOKEN`. The daemon binds `0.0.0.0:8791`
//! because the only caller is another container on a bridge network, and a sidecar that could be
//! reached by anything on that network without a credential would be a remote desktop nobody asked
//! for. `auth.rs` holds the gate; the refusal names the header and the variable.
//!
//! ## It is not the display path
//!
//! `duned/src/desktop.rs` still owns the owner's own desktop on a host with an X server, and
//! `display_host.rs` still chooses between the engine, a container per bot and that host session.
//! This sidecar is *additive*: `duned` reaches it through four `/v1/bots/{bot}/desktop/*` routes that
//! proxy here with the token, and answers `503 desktop_unavailable` when `DUNED_DESKTOP_URL` is not
//! set. Nothing in the existing display path changed.
//!
//! ## Why a subprocess
//!
//! `agent-desktop` is somebody else's pinned release binary (v1.4.0, glibc — see
//! `deploy/docker/Dockerfile.desktop` for the sha256). Linking it would mean tracking its Rust ABI
//! and its version inside our build; a subprocess means the pin is a file in the image and an upgrade
//! is one line in the Dockerfile. `exec.rs` owns the argv mapping and is where the action names are
//! decided.

mod auth;
mod exec;
mod session;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Query, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use session::{Config, Session};

/// The one port, and the one interface it listens on. A sidecar is reached from a Docker network; a
/// loopback bind would be unreachable and a published one would be a remote desktop.
pub const BIND: &str = "0.0.0.0:8791";

/// The actions `POST /act` maps. Named in the refusal, so a caller can fix its verb without a doc.
pub const ACTIONS: [&str; 4] = exec::ACTIONS;

/// How long one proxied call may take. A snapshot of a large Chromium can take seconds; anything
/// past this is a wedged session, and a bot waiting on it is worse than a bot told it failed.
const CALL_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone)]
pub struct App {
    token: String,
    agent: PathBuf,
    cfg: Config,
    session: Arc<Mutex<Session>>,
    /// `agent-desktop --version`, read once. A missing binary is `None`, and `/health` says so.
    version: Arc<OnceLock<Option<String>>>,
}

impl App {
    fn new(token: String, agent: PathBuf, cfg: Config) -> Self {
        Self {
            token,
            agent,
            cfg,
            session: Arc::new(Mutex::new(Session::default())),
            version: Arc::new(OnceLock::new()),
        }
    }

    /// The profile a request is about: `?profile=`, defaulting to `default`.
    fn profile(query: &BTreeMap<String, String>) -> String {
        query
            .get("profile")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(default_profile)
    }

    /// Start the desktop for this profile unless it is already up for it, and answer 503 with the
    /// reason when it cannot come up.
    ///
    /// Every read route goes through here, so a caller's first `/snapshot` after `docker start`
    /// waits for the session it needs instead of failing once and retrying. It is cheap when the
    /// session is up: liveness is a `try_wait` and a `/proc` scan, and the accessibility state is
    /// remembered for [`READY_WINDOW`].
    async fn ensure_started(&self, profile: &str) -> Result<(), Response> {
        let mut session = self.session.lock().await;
        if session.ready_for(&self.cfg, profile) {
            return Ok(());
        }
        session
            .ensure(&self.cfg, profile, &self.agent)
            .await
            .map(|_| ())
            .map_err(|err| refuse(StatusCode::SERVICE_UNAVAILABLE, "start_failed", err))
    }

    /// `agent-desktop <arg>` run with the session's environment, as text.
    async fn cli(&self, argv: &[String]) -> Result<exec::Run, Response> {
        let env = self.session.lock().await.env(&self.cfg);
        exec::run(&self.agent, &env, argv, CALL_TIMEOUT)
            .await
            .map_err(|err| refuse(StatusCode::BAD_GATEWAY, "agent_failed", err))
    }

    /// Pass the CLI's JSON through unchanged. The tree is the tool's schema, not ours: reshaping it
    /// here would mean every `agent-desktop` field had a second, lossy definition in this repo.
    async fn cli_json(&self, argv: &[String]) -> Result<Json<Value>, Response> {
        let run = self.cli(argv).await?;
        if !run.ok {
            return Err(refuse(
                StatusCode::BAD_GATEWAY,
                "agent_failed",
                format!(
                    "`agent-desktop {}` exited non-zero: {}",
                    argv.first().map(String::as_str).unwrap_or(""),
                    first_line(&run.stderr).or_else(|| first_line(&run.stdout)).unwrap_or("no output")
                ),
            ));
        }
        match serde_json::from_str::<Value>(&run.stdout) {
            Ok(value) => Ok(Json(value)),
            Err(err) => Err(refuse(
                StatusCode::BAD_GATEWAY,
                "agent_failed",
                format!("`agent-desktop {}` did not answer JSON: {err}", argv[0]),
            )),
        }
    }

    async fn version(&self) -> Option<String> {
        if let Some(cached) = self.version.get() {
            return cached.clone();
        }
        let env = self.session.lock().await.env(&self.cfg);
        let argv = ["--version".to_string()];
        let found = match exec::run(&self.agent, &env, &argv, Duration::from_secs(10)).await {
            Ok(run) if run.ok => run
                .stdout
                .split_whitespace()
                .last()
                .map(|version| version.trim().to_string()),
            _ => None,
        };
        let _ = self.version.set(found.clone());
        found
    }
}

fn refuse(status: StatusCode, code: &'static str, detail: impl Into<String>) -> Response {
    (status, Json(json!({ "detail": detail.into(), "code": code }))).into_response()
}

fn first_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|line| !line.is_empty())
}

/// The bearer gate, as middleware rather than a line in each handler: a route added later cannot
/// forget it.
async fn guard(State(app): State<App>, request: Request, next: Next) -> Response {
    if let Err((status, body)) = auth::require(request.headers(), &app.token) {
        let mut response = (status, body).into_response();
        response.headers_mut().insert(
            axum::http::header::WWW_AUTHENTICATE,
            axum::http::HeaderValue::from_static("Bearer realm=\"desktopd\""),
        );
        return response;
    }
    next.run(request).await
}

// ------------------------------------------------------------------------------------------------
// GET /health
// ------------------------------------------------------------------------------------------------

async fn health(State(app): State<App>) -> Response {
    // `/health` never *waits* for the session lock: a `/start` that is bringing up X and Chromium
    // holds it for up to a minute, and a healthcheck that blocks for a minute reads as a dead
    // container. Busy means "still starting", which is 503 with the parts that are knowable without
    // the lock — and the reason is in `docker logs` either way.
    let health = match app.session.try_lock() {
        Ok(session) => Some(session.health(&app.cfg, &app.agent).await),
        Err(_) => None,
    };
    let (ok, wm, display) = match &health {
        Some(health) => (health.ok, health.wm, health.display.clone()),
        None => (
            false,
            session::proc_running("openbox"),
            app.cfg.display.clone(),
        ),
    };
    if let Some(health) = &health {
        if !health.ok {
            // One line per unhealthy probe, because a 503 that says nothing is what makes an
            // operator start guessing which of the three pieces is down.
            eprintln!(
                "desktopd: /health not ok — xvfb={} wm={} accessibility={:?}",
                health.xvfb,
                health.wm,
                health.accessibility.as_deref().unwrap_or("unanswered")
            );
        }
    }
    let status = if ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    // `App::version` takes the lock too, so when the session is busy only the cached answer is used.
    let version = match (&health, app.version.get()) {
        (Some(_), _) => app.version().await,
        (None, Some(cached)) => cached.clone(),
        (None, None) => None,
    };
    (
        status,
        Json(json!({
            // Healthy means all three: X is up, a window manager is up, and `agent-desktop` says the
            // accessibility bus is granted. Two out of three is a screenshot, not a desktop.
            "ok": ok,
            "display": display,
            "agentDesktop": version.unwrap_or_else(|| "absent".into()),
            "wm": wm,
        })),
    )
        .into_response()
}

// ------------------------------------------------------------------------------------------------
// POST /start
// ------------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct StartRequest {
    #[serde(default = "default_profile")]
    profile: String,
}

fn default_profile() -> String {
    "default".to_string()
}

async fn start(State(app): State<App>, body: Option<Json<StartRequest>>) -> Response {
    let profile = body
        .map(|Json(body)| body.profile)
        .unwrap_or_else(default_profile);
    let mut session = app.session.lock().await;
    match session.ensure(&app.cfg, &profile, &app.agent).await {
        Ok(steps) => {
            let accessibility = session
                .accessibility_state(&app.cfg, &app.agent)
                .await
                .unwrap_or_else(|| "unknown".into());
            Json(json!({
                "ok": true,
                "display": app.cfg.display,
                "profile": profile,
                "accessibility": accessibility,
                // Empty on a second identical call: idempotence is visible, not a claim.
                "steps": steps,
            }))
            .into_response()
        }
        Err(err) => refuse(StatusCode::SERVICE_UNAVAILABLE, "start_failed", err),
    }
}

// ------------------------------------------------------------------------------------------------
// GET /apps, /snapshot, /screenshot
// ------------------------------------------------------------------------------------------------

async fn apps(State(app): State<App>, Query(query): Query<BTreeMap<String, String>>) -> Response {
    if let Err(response) = app.ensure_started(&App::profile(&query)).await {
        return response;
    }
    let argv = exec::apps_argv(query.get("app").map(String::as_str));
    match app.cli_json(&argv).await {
        Ok(json) => json.into_response(),
        Err(response) => response,
    }
}

async fn snapshot(State(app): State<App>, Query(query): Query<BTreeMap<String, String>>) -> Response {
    if let Err(response) = app.ensure_started(&App::profile(&query)).await {
        return response;
    }
    let argv = exec::snapshot_argv(
        query.get("app").map(String::as_str),
        exec::query_flag(&query, "skeleton"),
        exec::query_flag(&query, "compact"),
    );
    match app.cli_json(&argv).await {
        Ok(json) => json.into_response(),
        Err(response) => response,
    }
}

/// The root window as PNG, through ImageMagick.
///
/// Not `agent-desktop screenshot`: that needs an app or a window and writes a file. The whole screen
/// is what a bot wants when the tree is thin (a canvas, a video, a modal), and `import -window root
/// png:-` streams it with no temporary file. Pixels are not redacted — the caller is trusted with
/// the token, and the doc says a screenshot after a fill shows what was typed.
async fn screenshot(
    State(app): State<App>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    if let Err(response) = app.ensure_started(&App::profile(&query)).await {
        return response;
    }
    let env = app.session.lock().await.env(&app.cfg);
    let argv = exec::screenshot_argv();
    let (ok, bytes, stderr) = match exec::run_bytes("import", &env, &argv, CALL_TIMEOUT).await {
        Ok(result) => result,
        Err(err) => return refuse(StatusCode::BAD_GATEWAY, "agent_failed", err),
    };
    if !ok || bytes.is_empty() {
        return refuse(
            StatusCode::BAD_GATEWAY,
            "agent_failed",
            format!(
                "`import -window root` produced no PNG: {}",
                first_line(&stderr).unwrap_or("no output")
            ),
        );
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(axum::http::header::CONTENT_TYPE, "image/png")
        .header(axum::http::header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes))
        .unwrap_or_else(|_| refuse(StatusCode::INTERNAL_SERVER_ERROR, "internal", "cannot build response"))
}

// ------------------------------------------------------------------------------------------------
// POST /act
// ------------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ActRequest {
    /// The ref from `GET /snapshot`. `ref_id` is accepted too: that is the field name in the tree,
    /// and a caller copying it should not have to rename it.
    #[serde(rename = "ref", alias = "ref_id")]
    reference: String,
    action: String,
    #[serde(default)]
    value: Option<String>,
}

async fn act(
    State(app): State<App>,
    Query(query): Query<BTreeMap<String, String>>,
    Json(body): Json<ActRequest>,
) -> Response {
    let argv = match exec::act_argv(&body.action, &body.reference, body.value.as_deref()) {
        Ok(argv) => argv,
        // A 400 that names the verb it could not map and the four that exist.
        Err(exec::ArgvRefusal(detail)) => {
            return refuse(StatusCode::BAD_REQUEST, "bad_request", detail)
        }
    };
    // Started *after* the verb is validated: a bad action is a 400 whether or not a desktop exists,
    // and starting a browser to answer "unknown action" would be work nobody asked for.
    if let Err(response) = app.ensure_started(&App::profile(&query)).await {
        return response;
    }
    match app.cli_json(&argv).await {
        Ok(json) => json.into_response(),
        Err(response) => response,
    }
}

// ------------------------------------------------------------------------------------------------
// The daemon
// ------------------------------------------------------------------------------------------------

fn router(app: App) -> axum::Router {
    axum::Router::new()
        .route("/health", get(health))
        .route("/start", post(start))
        .route("/apps", get(apps))
        .route("/snapshot", get(snapshot))
        .route("/screenshot", get(screenshot))
        .route("/act", post(act))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let Ok(token) = std::env::var(auth::TOKEN_ENV) else {
        eprintln!(
            "desktopd: {} is not set. This daemon serves a real X desktop to anything that can reach \
             it; refusing to start without a bearer. Set it to a random string and put the same \
             value in the caller.",
            auth::TOKEN_ENV
        );
        return std::process::ExitCode::FAILURE;
    };
    if token.trim().len() < 16 {
        eprintln!(
            "desktopd: {} is too short. Use at least 16 characters — this token is the only thing \
             between a Docker network and a logged-in browser.",
            auth::TOKEN_ENV
        );
        return std::process::ExitCode::FAILURE;
    }

    let agent = std::env::var("DESKTOPD_AGENT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("agent-desktop"));
    let cfg = Config::from_env();
    let app = App::new(token, agent, cfg);

    let listener = match tokio::net::TcpListener::bind(BIND).await {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("desktopd: cannot bind {BIND}: {err}");
            return std::process::ExitCode::FAILURE;
        }
    };
    eprintln!("desktopd: listening on http://{BIND}");

    let session = Arc::clone(&app.session);
    // Start the desktop in the background at boot, so `/health` is green before the first request.
    // Never inline: a session that takes forty seconds must not make the port open late, and a
    // container whose desktop fails still has to answer `/health` with *why*.
    let boot = app.clone();
    tokio::spawn(async move {
        let profile =
            std::env::var("DESKTOPD_PROFILE").unwrap_or_else(|_| default_profile());
        match boot.ensure_started(&profile).await {
            Ok(()) => eprintln!("desktopd: desktop ready for profile {profile}"),
            Err(_) => eprintln!(
                "desktopd: the desktop did not come up for profile {profile}; /health names the \
                 missing piece and the last /start carries the reason"
            ),
        }
    });

    let served = axum::serve(listener, router(app)).with_graceful_shutdown(async move {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
        eprintln!("desktopd: stopping the desktop");
        session.lock().await.shutdown().await;
    });

    if let Err(err) = served.await {
        eprintln!("desktopd: server error: {err}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header::AUTHORIZATION;

    const TOKEN: &str = "test-token-0123456789";

    fn app() -> App {
        App::new(
            TOKEN.to_string(),
            PathBuf::from("/nonexistent/agent-desktop"),
            Config {
                display: ":99".into(),
                geometry: "1440x900x24".into(),
                state_dir: std::env::temp_dir().join("desktopd-main-test"),
                chromium: "chromium".into(),
                cdp_port: 9222,
                start_url: "about:blank".into(),
                launch_timeout: Duration::from_secs(1),
            },
        )
    }

    /// Serve the real router on a loopback port and drive it with a real HTTP client (`reqwest` is
    /// already this crate's dependency, so the auth gate is tested over the wire, on every route,
    /// without a test-only dependency).
    async fn serve(app: App) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router(app)).await.unwrap();
        });
        format!("http://{addr}")
    }

    fn client() -> reqwest::Client {
        reqwest::Client::new()
    }

    /// The gate is on **every** route — including `/health`, which is the one a healthcheck would
    /// like to be open. A desktop sidecar on a bridge network must not be.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_route_refuses_an_unauthenticated_call() {
        let base = serve(app()).await;
        for (method, path) in [
            ("GET", "/health"),
            ("POST", "/start"),
            ("GET", "/apps"),
            ("GET", "/snapshot"),
            ("GET", "/screenshot"),
            ("POST", "/act"),
        ] {
            let request = match method {
                "GET" => client().get(format!("{base}{path}")),
                _ => client().post(format!("{base}{path}")).body("{}"),
            };
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
            assert_eq!(
                response
                    .headers()
                    .get(axum::http::header::WWW_AUTHENTICATE)
                    .and_then(|value| value.to_str().ok()),
                Some("Bearer realm=\"desktopd\""),
                "a 401 without a challenge is not a 401 a client can act on"
            );
            let body: Value = response.json().await.unwrap();
            let detail = body["detail"].as_str().unwrap();
            assert!(detail.contains("Authorization: Bearer"), "{detail}");
            assert!(detail.contains(auth::TOKEN_ENV), "{detail}");
        }
    }

    /// The token path opens the door; an unknown action is then refused by name, before anything is
    /// run. No desktop is needed for either assertion, which is the point: the refusal *is* the API.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unknown_action_is_refused_by_name_with_a_real_token() {
        let base = serve(app()).await;
        let response = client()
            .post(format!("{base}/act"))
            .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
            .json(&json!({ "ref": "@snap:e1", "action": "teleport" }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body: Value = response.json().await.unwrap();
        let detail = body["detail"].as_str().unwrap();
        assert!(detail.contains("teleport"), "{detail}");
        assert!(detail.contains("click"), "{detail}");
        assert_eq!(body["code"], "bad_request");
    }

    /// A missing `value` is refused for the two verbs that need one — 400, before any desktop is
    /// started — while a valid verb goes on to *start* the session, which on a host without a
    /// desktop fails by name. The second half is the honest one: a route that returned 200 here
    /// would be claiming a desktop it does not have.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_value_short_verb_is_refused_before_the_desktop_starts() {
        let base = serve(app()).await;
        let refused = client()
            .post(format!("{base}/act"))
            .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
            .json(&json!({ "ref": "@snap:e1", "action": "set-value" }))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        let body: Value = refused.json().await.unwrap();
        assert!(body["detail"].as_str().unwrap().contains("needs a value"));

        let reached = client()
            .post(format!("{base}/act"))
            .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
            .json(&json!({ "ref": "@snap:e1", "action": "click" }))
            .send()
            .await
            .unwrap();
        assert_eq!(reached.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body: Value = reached.json().await.unwrap();
        assert_eq!(body["code"], "start_failed");
        let detail = body["detail"].as_str().unwrap();
        // Which piece is missing depends on the host the tests run on (no Xvfb, Xvfb without a window
        // manager, no session bus). The contract is the refusal's shape: it says what could not
        // start, by name, and points at the package that carries it.
        assert!(
            detail.starts_with("cannot start ") && detail.contains("installed?"),
            "the failure must name the piece that is missing: {detail}"
        );
    }

    /// `ref_id` — the field name the snapshot tree actually carries — is accepted as a spelling of
    /// `ref`, so a caller copying the tree does not have to rename what it just read.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ref_id_is_accepted_as_a_name_for_ref() {
        let base = serve(app()).await;
        let response = client()
            .post(format!("{base}/act"))
            .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
            .json(&json!({ "ref_id": "@snap:e1", "action": "teleport" }))
            .send()
            .await
            .unwrap();
        // 400 for the action, not 422 for the body: the ref was parsed.
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body: Value = response.json().await.unwrap();
        assert!(body["detail"].as_str().unwrap().contains("teleport"));
    }

    /// `/health` is honest about a desktop that is not there: 503 and `ok:false`, with the display
    /// it would have used. A 200 here would let a container report healthy while every snapshot
    /// fails.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn health_reports_unhealthy_when_the_desktop_is_absent() {
        let base = serve(app()).await;
        let response = client()
            .get(format!("{base}/health"))
            .header(AUTHORIZATION, format!("Bearer {TOKEN}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["ok"], false);
        assert_eq!(body["display"], ":99");
        assert_eq!(body["wm"], false);
        assert_eq!(body["agentDesktop"], "absent");
    }
}
