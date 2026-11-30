//! The web app: the same product in a browser, served by `duned` itself.
//!
//! Everything here is compiled into the daemon. There is no build step in the image beyond
//! `cargo build`, no `node_modules`, no template file read at run time, and no request to any host
//! but the one that served the page: `maud` expands the markup at compile time and the CSS, JS and
//! mark are `include_str!`-embedded, served from `/app/assets/…` by this process.
//!
//! ## Shape
//!
//! * `/` redirects to `/app`; `/app` to `/app/bots`, or to the login page when there is no session.
//! * A **session** is a cookie this process minted after the owner proved they hold a pairing secret.
//!   The secret is the code `duned pair` printed (redeemed through the same `pairing` store the apps
//!   use), the host's local token, or an already-paired device's `device_id` + refresh token. No new
//!   credential type exists: what is new is only that a browser may hold the result in a cookie.
//! * Every state-changing form carries the session's CSRF token and is refused without it.
//! * A turn runs in this process (`harness::run_turn_with`) and streams to the page over SSE. A
//!   permission request becomes a real form; the turn waits for the answer.
//!
//! ## What is deliberately not here
//!
//! Read `docs/WEB-APP.md`. The short version: this slice talks to the **harness** path, not the
//! engine's JSON-RPC session protocol, so it owns its own transcript and does not join the native
//! apps' conversation. It answers the *harness's* owner requests (`ask_owner` — approval, clarify,
//! secret, sudo, vault.code, terminal.read) through the shared `harness::owner::OwnerHub`; the
//! engine's own server requests never reach it, because it is not on the relay.

mod assets;
mod store;
mod turn;

pub use store::Message;

use crate::credentials;
use crate::harness::binding;
use crate::routes::{self, AppState};
use axum::extract::{ConnectInfo, Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use maud::{html, Markup, DOCTYPE};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const COOKIE: &str = "dune_web";
pub const SESSION_TTL_SECONDS: f64 = 7.0 * 24.0 * 3600.0;
/// A browser session is a person, not a fleet: a handful is plenty, and a bound keeps a caller from
/// growing this map with login spam.
const MAX_SESSIONS: usize = 48;
pub const MAX_MESSAGE_CHARS: usize = 24_000;

pub struct Session {
    pub device: String,
    pub csrf: String,
    pub created: f64,
}

pub struct Web {
    pub app: Arc<AppState>,
    /// `$DUNE_HOME` — where the harness bindings (`bots/`) and this app's own records live.
    pub home: PathBuf,
    sessions: Mutex<HashMap<String, Session>>,
    pub turns: Arc<turn::Registry>,
    pub transcript: store::Transcript,
    pub shelf: store::Shelf,
}

impl Web {
    pub fn new(app: Arc<AppState>, home: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            turns: Arc::new(turn::Registry::new(home.clone())),
            transcript: store::Transcript::in_home(&home),
            shelf: store::Shelf::in_home(&home),
            home,
            app,
            sessions: Mutex::new(HashMap::new()),
        })
    }

    fn open_session(&self, device: String) -> (String, Session) {
        let sid = crate::auth::random_token(24);
        let session = Session {
            device,
            csrf: crate::auth::random_token(18),
            created: store::now(),
        };
        let for_map = Session {
            device: session.device.clone(),
            csrf: session.csrf.clone(),
            created: session.created,
        };
        let mut sessions = self.sessions.lock().unwrap();
        let now = store::now();
        sessions.retain(|_, s| now - s.created < SESSION_TTL_SECONDS);
        while sessions.len() >= MAX_SESSIONS {
            // Oldest out. A person with 48 open browsers is not the case this bounds.
            let oldest = sessions
                .iter()
                .min_by(|a, b| a.1.created.partial_cmp(&b.1.created).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    sessions.remove(&k);
                }
                None => break,
            }
        }
        sessions.insert(sid.clone(), for_map);
        (sid, session)
    }

    fn session(&self, headers: &HeaderMap) -> Option<(String, Session)> {
        let sid = cookie_value(headers, COOKIE)?;
        // A browser that paired with a code holds an in-memory session keyed by a random id. Its
        // device is a real registry row, so a revoked device must lose its browser too — otherwise
        // "revoke a device" would leave the widest surface (a page that runs turns) still open.
        {
            let mut sessions = self.sessions.lock().unwrap();
            let now = store::now();
            sessions.retain(|_, s| now - s.created < SESSION_TTL_SECONDS);
            if let Some(session) = sessions.get(&sid) {
                if session.device == crate::local_token::LOCAL_PRINCIPAL
                    || self.app.store.device_active(&session.device)
                {
                    return Some((
                        sid.clone(),
                        Session {
                            device: session.device.clone(),
                            csrf: session.csrf.clone(),
                            created: session.created,
                        },
                    ));
                }
                return None;
            }
        }
        // Not in memory: a cookie minted by a username + password sign-in, which *is* a session row
        // with a 30-day absolute expiry, checked here by the same `authenticate` the JSON routes use.
        let row = crate::accounts::authenticate(&self.app.store, &sid)?;
        Some((
            sid.clone(),
            Session {
                device: row.id,
                // The cookie is the secret; a token derived from it is stable across requests, so a
                // page reload keeps its form valid, and only the holder of the cookie can compute it.
                csrf: csrf_for(&sid),
                created: row.created_at,
            },
        ))
    }

    /// One audit record for a write made from this page.
    ///
    /// The browser's principal is the session's device; the record carries the driver, the provider
    /// id and the outcome, and — like every `audit::Event` — has no field a value could travel in.
    /// The JSON routes audit themselves, from the caller `require_device` returned; this is the same
    /// stream from the same daemon, so one file answers "who set the login".
    fn audit(&self, session: &Session, event: &str, driver: &str, outcome: &str, reason: &str) {
        self.app.audit.emit(
            event,
            crate::audit::Event {
                device: Some(session.device.as_str()),
                method: Some(driver),
                outcome: Some(outcome),
                reason: Some(reason),
                ..Default::default()
            },
        );
    }

    fn close_session(&self, sid: &str) {
        self.sessions.lock().unwrap().remove(sid);
    }
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn cookie_header(sid: &str) -> String {
    format!("{COOKIE}={sid}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}", SESSION_TTL_SECONDS as u64)
}

/// The page's CSRF token for a session whose secret is the cookie itself: a stable, one-way
/// derivation, so it survives a reload and cannot be produced by anyone who has not got the cookie.
fn csrf_for(cookie: &str) -> String {
    crate::auth::sha256_hex(format!("dunebot-csrf:{cookie}").as_bytes())[..32].to_string()
}

/// Where a sign-in may land: a path this app serves, never another origin and never a scheme. A
/// `next` that is anything else falls back to the bot list, so the login page cannot be turned into
/// an open redirect.
fn safe_next(next: Option<&str>) -> String {
    match next {
        Some(path)
            if path.starts_with("/app")
                && !path.starts_with("//")
                && !path.contains("\\")
                && !path.contains("://") =>
        {
            path.to_string()
        }
        _ => "/app/bots".to_string(),
    }
}

/// Constant-time comparison for the CSRF token: length first (which is public), then every byte
/// accumulated, so a wrong token cannot be found a character at a time by timing the answer.
fn same_token(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_terminal(event: &Value) -> bool {
    matches!(event.get("type").and_then(Value::as_str), Some("turn_done") | Some("error"))
}

// ---------------------------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------------------------

pub fn router(app: Arc<AppState>, home: PathBuf) -> Router {
    router_with(Web::new(app, home))
}

/// The same routes around an existing [`Web`], so a test can hold the session map and the turn
/// registry it is about to drive instead of reaching back through the router's state.
pub(crate) fn router_with(web: Arc<Web>) -> Router {
    Router::new()
        .route("/", get(root))
        .route("/app", get(app_root))
        .route("/app/login", get(login_page).post(login))
        .route("/app/logout", post(logout))
        .route("/app/bots", get(bot_list).post(create_bot))
        .route("/app/bots/{bot}", get(conversation))
        .route("/app/bots/{bot}/edit", get(edit_bot_page).post(edit_bot))
        .route("/app/bots/{bot}/title", post(set_title))
        .route("/app/bots/{bot}/reset", post(reset_conversation))
        .route("/app/bots/{bot}/compact", post(compact_conversation))
        .route("/app/bots/{bot}/cancel", post(cancel_turn))
        .route("/app/bots/{bot}/archive", get(archive_page))
        .route("/app/search", get(search_page))
        .route("/app/settings", get(settings_page))
        .route("/app/unread", get(unread_json))
        .route("/app/bots/{bot}/send", post(send))
        // Two steps on purpose: a GET renders the question, a POST with `confirm=delete` answers it.
        // That is a confirm step with no JavaScript, which is what this app's CSP allows.
        .route("/app/bots/{bot}/delete", get(delete_confirm).post(delete_bot))
        .route("/app/bots/{bot}/events/{turn_id}", get(events))
        .route("/app/bots/{bot}/approvals/{key}", get(approval_form).post(approval_answer))
        .route(
            "/app/bots/{bot}/attachments",
            get(attachments_page).post(upload_attachment),
        )
        .route("/app/bots/{bot}/attachments/{id}", get(download_attachment))
        .route("/app/providers", get(providers_page).post(set_provider))
        .route("/app/providers/delete", post(delete_provider))
        .route("/app/cards", get(cards_page))
        .route("/app/cards/{id}/answer", post(card_answer))
        .route("/app/cards/{id}/cancel", post(card_cancel))
        .route("/app/assets/{file}", get(asset))
        .layer(axum::middleware::from_fn(headers_layer))
        .with_state(web)
}

#[cfg(test)]
mod tests;

/// Security headers on every page this app serves. The CSP is the machine-checked version of "no
/// CDN": nothing may load, fetch or post anywhere but this origin. `frame-ancestors 'none'` plus
/// `X-Frame-Options` keeps the conversation out of somebody else's frame.
async fn headers_layer(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        header::HeaderValue::from_static(
            "default-src 'none'; img-src 'self'; style-src 'self'; script-src 'self'; \
             connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    headers.insert("X-Frame-Options", header::HeaderValue::from_static("DENY"));
    headers.insert("X-Content-Type-Options", header::HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, header::HeaderValue::from_static("no-referrer"));
    response
}

// ---------------------------------------------------------------------------------------------
// Auth plumbing
// ---------------------------------------------------------------------------------------------

enum Gate {
    Ok(String, Session),
    /// A page request with no session: send the browser to the login form.
    Anonymous,
}

fn gate(web: &Web, headers: &HeaderMap) -> Gate {
    match web.session(headers) {
        Some((sid, session)) => Gate::Ok(sid, session),
        None => Gate::Anonymous,
    }
}

/// A page. Anonymous callers are redirected, never shown a shell.
macro_rules! page_or_login {
    ($web:expr, $headers:expr, $next:expr) => {
        match gate($web, $headers) {
            Gate::Ok(_sid, session) => session,
            Gate::Anonymous => return Redirect::to(&format!("/app/login?next={}", $next)).into_response(),
        }
    };
}

fn forbidden(message: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Html(shell_plain("Not signed in", html! {
            div class="notice bad" { (message) }
            p { a href="/app/login" { "Sign in" } }
        })),
    )
        .into_response()
}

fn csrf_ok(session: &Session, form: &HashMap<String, String>) -> bool {
    form.get("_csrf").map(|t| same_token(t, &session.csrf)).unwrap_or(false)
}

fn csrf_failure() -> Response {
    (
        StatusCode::FORBIDDEN,
        Html(shell_plain("That form was stale", html! {
            div class="notice bad" {
                "This form did not carry the page's session token. Reload the page and try again."
            }
            p { a href="/app/bots" { "Back to bots" } }
        })),
    )
        .into_response()
}

// ---------------------------------------------------------------------------------------------
// Entry points and login
// ---------------------------------------------------------------------------------------------

async fn root() -> Redirect {
    Redirect::to("/app")
}

#[derive(Deserialize)]
struct EntryQuery {
    #[serde(default)]
    code: Option<String>,
    /// Alias for `code`, so a link that calls it a token still works.
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    next: Option<String>,
    /// What the login page prints when a one-click `?code=` did not work. It is the sentence the
    /// claim produced, not a code, so it is safe in a URL.
    #[serde(default)]
    error: Option<String>,
}

/// `/app` — the one entry point. With `?code=` it establishes the session first, which is what makes
/// a link from `duned pair` a single click.
async fn app_root(
    State(web): State<Arc<Web>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<EntryQuery>,
) -> Response {
    if matches!(gate(&web, &headers), Gate::Ok(..)) {
        return Redirect::to("/app/bots").into_response();
    }
    let code = query.code.or(query.token).map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    match code {
        Some(code) => {
            match claim(&web, &code, Some(peer.ip().to_string()), None) {
                Ok(device) => {
                    let target = safe_next(query.next.as_deref());
                    let (sid, _session) = web.open_session(device);
                    let mut response = Redirect::to(&target).into_response();
                    if let Ok(value) = header::HeaderValue::from_str(&cookie_header(&sid)) {
                        response.headers_mut().append(header::SET_COOKIE, value);
                    }
                    response
                }
                Err(message) => {
                    let target = format!("/app/login?error={}", urlencoding::encode(&message));
                    Redirect::to(&target).into_response()
                }
            }
        }
        None => Redirect::to("/app/login").into_response(),
    }
}

/// The sign-in page, once: the username + password card, the pairing code card and the "already
/// paired" card. One function so the page a GET shows and the page a failure re-renders cannot
/// drift — and so there is exactly one place that could ever vary its wording by *why* a sign-in
/// failed. It must not: `accounts::LOGIN_FAILED` is the one sentence for every credential failure.
fn login_form(error: Option<&str>, next: &str) -> Markup {
    html! {
        section class="card" {
            img class="mark" src="/app/assets/mark.svg" alt="" width="56" height="56";
            h1 class="title" { "Dunebot" }
            p class="meta" { "This browser is served by the host itself. Sign in with your username and password." }
            @if let Some(message) = error {
                div class="notice bad" { (message) }
            }
            form method="post" action="/app/login" {
                input type="hidden" name="mode" value="account";
                input type="hidden" name="next" value=(next);
                input type="hidden" name="label" value="Web (browser)";
                label class="field" {
                    span { "Username" }
                    input type="text" name="username" autocomplete="username" autocapitalize="none"
                          spellcheck="false" required autofocus;
                }
                label class="field" {
                    span { "Password" }
                    input type="password" name="password" autocomplete="current-password" required;
                }
                button type="submit" { "Sign in" }
            }
        }
        section class="card" {
            h2 { "Pairing code" }
            p class="meta" { "A device that can show a QR pairs this way. Mint a code on the host with " code { "duned pair" } "." }
            form method="post" action="/app/login" {
                input type="hidden" name="mode" value="code";
                input type="hidden" name="next" value=(next);
                label class="field" {
                    span { "Pairing code" }
                    input type="text" name="code" inputmode="numeric" autocomplete="one-time-code"
                          placeholder="123456";
                }
                button type="submit" class="ghost" { "Use code" }
            }
        }
        section class="card" {
            h2 { "Already paired" }
            p class="meta" { "The device id and refresh token are in the pairing response the app kept." }
            form method="post" action="/app/login" {
                input type="hidden" name="mode" value="device";
                input type="hidden" name="next" value=(next);
                label class="field" {
                    span { "Device id" }
                    input type="text" name="device" autocomplete="off";
                }
                label class="field" {
                    span { "Refresh token" }
                    input type="password" name="refresh" autocomplete="off";
                }
                button type="submit" class="ghost" { "Sign in with the device" }
            }
        }
    }
}

async fn login_page(
    State(web): State<Arc<Web>>,
    Query(query): Query<EntryQuery>,
    headers: HeaderMap,
) -> Response {
    if matches!(gate(&web, &headers), Gate::Ok(..)) {
        return Redirect::to("/app/bots").into_response();
    }
    let error = query.error.as_deref().filter(|e| !e.trim().is_empty());
    Html(shell_plain_with(
        "Sign in",
        None,
        login_form(error, &safe_next(query.next.as_deref())),
    ))
    .into_response()
}

/// Set the cookie and redirect. One helper, so every way in (password, code, device) lands the same.
fn signed_in(target: &str, cookie: &str) -> Response {
    let mut response = Redirect::to(target).into_response();
    if let Ok(value) = header::HeaderValue::from_str(&cookie_header(cookie)) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

async fn login(
    State(web): State<Arc<Web>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let mode = form.get("mode").map(String::as_str).unwrap_or("code");
    let next = safe_next(form.get("next").map(String::as_str));

    if mode == "account" {
        // The same function the JSON route calls (`POST /v1/account/login`), so the page and an API
        // client cannot disagree about throttling, hashing or what a failure says.
        let username = form.get("username").map(|s| s.trim()).unwrap_or("");
        let password = form.get("password").map(String::as_str).unwrap_or("");
        let label = form.get("label").map(String::as_str).unwrap_or("Web (browser)");
        // The per-IP counter applies here too: this form is one of the two ways a password is
        // guessed, and a limiter that only watched the JSON route would be the way round it.
        if let Err(retry) = web.app.accounts.ip_gate(&peer.ip().to_string()) {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                Html(shell_plain_with(
                    "Sign in",
                    None,
                    login_form(
                        Some(&format!(
                            "{} — try again in {retry}s, or pair a device with a code",
                            crate::accounts::LOGIN_THROTTLED
                        )),
                        &next,
                    ),
                )),
            )
                .into_response();
        }
        // Bootstrap from this page is allowed only for a request that really came from this host:
        // the page is the one place a first run needs, and a public port must never be claimable by
        // whoever connects first (docs/ACCOUNTS.md).
        let may_create = crate::routes::is_loopback(&peer) && !crate::routes::proxied(&headers)
            || std::env::var("DUNED_ACCOUNT_BOOTSTRAP").is_ok_and(|v| v == "1");
        match crate::accounts::create_or_login(
            &web.app.store,
            &web.app.accounts,
            username,
            password,
            label,
            may_create,
        ) {
            Ok(issued) => return signed_in(&next, &issued.token),
            Err(crate::accounts::LoginError::Credentials) => {
                return (
                    StatusCode::UNAUTHORIZED,
                    Html(shell_plain_with(
                        "Sign in",
                        None,
                        login_form(Some(crate::accounts::LOGIN_FAILED), &next),
                    )),
                )
                    .into_response();
            }
            Err(crate::accounts::LoginError::Throttled(retry)) => {
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    Html(shell_plain_with(
                        "Sign in",
                        None,
                        login_form(
                            Some(&format!(
                                "{} — try again in {retry}s, or pair a device with a code",
                                crate::accounts::LOGIN_THROTTLED
                            )),
                            &next,
                        ),
                    )),
                )
                    .into_response();
            }
            Err(crate::accounts::LoginError::BadRequest(detail)) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Html(shell_plain_with("Sign in", None, login_form(Some(detail), &next))),
                )
                    .into_response();
            }
        }
    }

    let result = if mode == "device" {
        let device = form.get("device").map(|s| s.trim().to_string()).unwrap_or_default();
        let refresh = form.get("refresh").map(|s| s.trim().to_string()).unwrap_or_default();
        if device.is_empty() || refresh.is_empty() {
            Err("a device id and a refresh token are both needed".to_string())
        } else {
            verify_device(&web, &device, &refresh)
        }
    } else {
        let code = form.get("code").map(|s| s.trim().to_string()).unwrap_or_default();
        if code.is_empty() {
            Err("that code is not valid or has expired".to_string())
        } else {
            claim(&web, &code, Some(peer.ip().to_string()), Some(headers.clone()))
        }
    };

    match result {
        Ok(device) => {
            let (sid, _session) = web.open_session(device);
            signed_in(&next, &sid)
        }
        Err(message) => (
            StatusCode::UNAUTHORIZED,
            Html(shell_plain_with("Sign in", None, login_form(Some(&message), &next))),
        )
            .into_response(),
    }
}

/// Prove a pairing secret and answer the principal it belongs to.
///
/// Three ways in, all of them existing credentials:
/// * the host's own local token (`<state>/local.token`) — the same bearer on-host scripts send;
/// * a pairing code, redeemed through `pairing::redeem` and registered as a device, which is what
///   `POST /v1/pair/claim` does for an app;
/// * a paired device's id + refresh token, checked with `store::verify_refresh`.
fn claim(
    web: &Web,
    secret: &str,
    peer: Option<String>,
    headers: Option<HeaderMap>,
) -> Result<String, String> {
    if web.app.local_token.matches(secret) {
        return Ok(crate::local_token::LOCAL_PRINCIPAL.to_string());
    }

    // A 6-digit code is guessable, so the same fixed-window limiter the app-facing claim route uses
    // applies here. The CLI token above is not rate limited: it is 256 bits.
    if let Some(ip) = peer.as_deref() {
        if let Err(retry_after) = web.app.limiter.check(ip) {
            return Err(format!("too many attempts; try again in {retry_after}s"));
        }
    }
    let _ = headers;

    if !web.app.pairing.redeem(secret) {
        return Err("that code is not valid or has expired".to_string());
    }
    if web.app.store.count_active() >= routes::MAX_DEVICES {
        return Err("this host already has the maximum number of paired devices".to_string());
    }
    let device_id = crate::auth::random_token(12);
    let refresh = crate::auth::random_token(32);
    // The registry stores a device's public key as an opaque identifier; a browser has no keypair, so
    // this is a random device secret of the same length, never used for any cryptography.
    let key_material = crate::auth::random_token(32);
    let hashed = crate::auth::hash_refresh(&web.app.salt, &refresh);
    web.app
        .store
        .add_device(&device_id, "Web", "web", &key_material, &hashed);
    // The same row `POST /v1/pair/claim` writes, so this browser shows up in the device list and is
    // revoked from there like any other device.
    crate::accounts::record_paired_session(&web.app.store, &device_id, "Web", "web", &refresh);
    Ok(device_id)
}

fn verify_device(web: &Web, device_id: &str, refresh: &str) -> Result<String, String> {
    let hashed = crate::auth::hash_refresh(&web.app.salt, refresh);
    match web.app.store.verify_refresh(device_id, &hashed) {
        Some(device) if !device.revoked => Ok(device.device_id),
        Some(_) => Err("that device has been revoked".to_string()),
        None => Err("that device id and token do not match".to_string()),
    }
}

async fn logout(State(web): State<Arc<Web>>, headers: HeaderMap, Form(form): Form<HashMap<String, String>>) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if let Some((sid, _)) = web.session(&headers) {
        web.close_session(&sid);
        // A password sign-in's session lives in the database, not this map. Signing out must revoke
        // the row too, or the token would stay valid until it expired.
        if let Some(row) = web
            .app
            .store
            .session_by_token_hash(&crate::accounts::token_hash(&sid))
        {
            web.app.store.revoke_session(&row.id, store::now());
            if row.paired {
                web.app.store.revoke(&row.id);
            }
        }
    }
    let mut response = Redirect::to("/app/login").into_response();
    response.headers_mut().append(
        header::SET_COOKIE,
        header::HeaderValue::from_static("dune_web=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"),
    );
    response
}

// ---------------------------------------------------------------------------------------------
// Bots
// ---------------------------------------------------------------------------------------------

pub struct BotRow {
    pub id: String,
    pub harness: String,
    pub model: Option<String>,
    pub live: bool,
    /// A binding file exists. Without one the bot still runs the default harness, and the list says
    /// so rather than pretending the default was chosen.
    pub bound: bool,
    pub problem: Option<String>,
}

/// Every bot this host can run: `$DUNE_HOME/bots/<id>` (harness bindings) plus the engine's own
/// `profiles/<id>`. A name that is not a valid bot id is skipped — it would become a path segment.
pub fn bots(web: &Web) -> Vec<BotRow> {
    let mut ids: Vec<String> = Vec::new();
    let push_dir = |dir: &FsPath, ids: &mut Vec<String>| {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                if !entry.path().is_dir() {
                    continue;
                }
                if let Some(name) = entry.file_name().to_str() {
                    if binding::valid_bot_id(name) && !ids.iter().any(|id| id == name) {
                        ids.push(name.to_string());
                    }
                }
            }
        }
    };
    push_dir(&web.home.join("bots"), &mut ids);
    push_dir(&web.app.engine_home.join("profiles"), &mut ids);
    ids.sort();

    let live = web
        .turns
        .active_bots();
    ids.iter()
        .map(|id| {
            let bound = web.home.join("bots").join(id).join("harness").join(binding::BINDING_FILE).is_file();
            match binding::load(&web.home, id) {
                Ok(bot) => BotRow {
                    id: id.clone(),
                    harness: bot.driver.id.to_string(),
                    model: bot.binding.model.clone(),
                    live: live.contains(id),
                    bound,
                    problem: None,
                },
                Err(error) => BotRow {
                    id: id.clone(),
                    harness: "—".to_string(),
                    model: None,
                    live: live.contains(id),
                    bound,
                    problem: Some(error.message),
                },
            }
        })
        .collect()
}

fn find_bot(web: &Web, id: &str) -> Option<BotRow> {
    bots(web).into_iter().find(|b| b.id == id)
}

/// Remove what the browser app recorded about a bot that no longer exists: its conversation file and
/// its attachment shelf. Both are keyed by the bot's name and both live beside the state directory
/// rather than inside the bot's home, so `bot_admin::delete` calls this after it removes the home.
pub(crate) fn forget_bot(home: &FsPath, bot: &str) {
    if !binding::valid_bot_id(bot) {
        return;
    }
    store::Transcript::in_home(home).forget(bot);
    store::Shelf::in_home(home).forget(bot);
}

async fn bot_list(State(web): State<Arc<Web>>, headers: HeaderMap) -> Response {
    let session = page_or_login!(&web, &headers, "%2Fapp%2Fbots");
    bot_list_page(&web, &session, None)
}

/// The bots page: the roster, the new-bot form, and the way to each bot's delete question.
///
/// The form posts to `POST /app/bots`, which is `bot_admin::create` — the same implementation the
/// API route calls, so the form cannot accept a name or a driver the API refuses.
///
/// A refusal is drawn on this same page with the status the API would have answered: the person is
/// still looking at the form they need to correct.
fn bot_list_page(web: &Web, session: &Session, notice: Option<(StatusCode, String)>) -> Response {
    let rows = bots(web);
    let drivers = crate::harness::drivers::ids();
    let status = notice.as_ref().map(|(status, _)| *status).unwrap_or(StatusCode::OK);
    let body = Html(shell(
        web,
        session,
        "Bots",
        None,
        Section::Bots,
        html! {
            header class="topbar" {
                h1 { "Bots" }
                span class="spacer" {}
                span class="meta" { (rows.len()) " on this host" }
            }
            div class="transcript" {
                div class="reading" {
                @if let Some((_, message)) = &notice {
                    div class="notice bad" { (message) }
                }
                section class="card" {
                    h2 { "New bot" }
                    p class="meta" {
                        "A name is a directory on this host: lowercase letters, digits, "
                        code { "-" } " and " code { "_" } ", at most 64 characters. Each bot gets its "
                        "own home for its sessions and workspace; the harness login is the host's, "
                        "shared by every bot that runs that driver (see Providers)."
                    }
                    form method="post" action="/app/bots" {
                        input type="hidden" name="_csrf" value=(session.csrf);
                        label class="field" {
                            span { "Name" }
                            input type="text" name="name" required autocomplete="off" spellcheck="false" placeholder="aria";
                        }
                        label class="field" {
                            span { "Harness" }
                            select name="harness" {
                                option value="" { "First installed driver" }
                                @for id in &drivers {
                                    option value=(id) { (id) }
                                }
                            }
                        }
                        label class="field" {
                            span { "Model" }
                            input type="text" name="model" autocomplete="off" placeholder="optional — the driver decides";
                        }
                        label class="field" {
                            span { "Persona" }
                            textarea name="persona" rows="3" placeholder="optional instructions this bot always follows" {}
                        }
                        button type="submit" { "Create bot" }
                    }
                }
                @if rows.is_empty() {
                    div class="empty" {
                        p { "No bots on this host yet." }
                        p class="meta" {
                            "Create one above. A bot is a directory under " code { "bots/" } " with a
                             harness binding, or a profile in the engine home. "
                            code { "duned harness probe opencode" } " checks that a harness itself is installed."
                        }
                    }
                } @else {
                    table {
                        thead { tr { th { "Bot" } th { "Harness" } th { "Model" } th {} } }
                        tbody {
                            @for row in &rows {
                                tr {
                                    td {
                                        a href={ "/app/bots/" (row.id) } { (row.id) }
                                        @if row.live { span class="dot live" title="answering" {} }
                                        @if !row.bound { span class="meta" { " default" } }
                                    }
                                    td class="mono" { (row.harness) }
                                    td class="mono meta" { (row.model.as_deref().unwrap_or("driver default")) }
                                    td {
                                        a class="meta" href={ "/app/bots/" (row.id) "/edit" } { "Edit" }
                                        " · "
                                        a class="meta" href={ "/app/bots/" (row.id) "/delete" } { "Delete" }
                                    }
                                }
                                @if let Some(problem) = &row.problem {
                                    tr { td colspan="4" class="notice bad" { (problem) } }
                                }
                            }
                        }
                    }
                }
                }
            }
        },
    ));
    (status, body).into_response()
}

/// `POST /app/bots` — the new-bot form. Validates through `bot_admin::create`, then returns to the
/// list, where the new bot is its first row.
async fn create_bot(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(&web, &headers, "%2Fapp%2Fbots");
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    let new = crate::bot_admin::NewBot {
        name: form.get("name").cloned().unwrap_or_default(),
        persona: form.get("persona").cloned().filter(|p| !p.trim().is_empty()),
        harness: form.get("harness").cloned().filter(|h| !h.trim().is_empty()),
        model: form.get("model").cloned().filter(|m| !m.trim().is_empty()),
    };
    let path_env = std::env::var_os("PATH");
    match crate::bot_admin::create(&web.home, &web.app.engine_home, path_env.as_deref(), &new) {
        Ok(_) => Redirect::to("/app/bots").into_response(),
        Err(error) => bot_list_page(&web, &session, Some((error.status, error.detail))),
    }
}

/// `GET /app/bots/{bot}/delete` — the question. The only thing that can answer it is the form below,
/// so a link, a prefetch or a crawler can never delete a bot.
async fn delete_confirm(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
) -> Response {
    let session = page_or_login!(
        &web,
        &headers,
        &urlencoding::encode(&format!("/app/bots/{bot}/delete"))
    );
    let Some(row) = find_bot(&web, &bot) else {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    };
    Html(shell(
        &web,
        &session,
        "Delete bot",
        Some(&bot),
        Section::Bots,
        html! {
            div class="topbar" {
                a class="button ghost" href="/app/bots" { "Bots" }
                h1 { "Delete bot" }
            }
            div class="page" {
                section class="card" {
                    h2 { "Delete " (bot) "?" }
                    p {
                        "Its binding, its harness home and its conversation are removed from this "
                        "host. That cannot be undone."
                    }
                    @if row.live {
                        div class="notice bad" {
                            "It is answering a turn right now. Wait for the turn, or cancel it, then delete."
                        }
                    }
                    form method="post" action={ "/app/bots/" (bot) "/delete" } {
                        input type="hidden" name="_csrf" value=(session.csrf);
                        input type="hidden" name="confirm" value="delete";
                        button type="submit" { "Delete bot" }
                    }
                    p class="meta" { a href={ "/app/bots/" (bot) } { "Keep it" } }
                }
            }
        },
    ))
    .into_response()
}

/// `POST /app/bots/{bot}/delete` — the answer. `confirm=delete` is required in addition to the CSRF
/// token: one names the action, the other proves the form came from this session.
async fn delete_bot(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(
        &web,
        &headers,
        &urlencoding::encode(&format!("/app/bots/{bot}/delete"))
    );
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if form.get("confirm").map(String::as_str) != Some("delete") {
        return problem("That delete was not confirmed. Open the bot's Delete page and try again.");
    }
    match crate::bot_admin::delete(&web.home, &web.app.store, &bot) {
        Ok(_) => Redirect::to("/app/bots").into_response(),
        Err(error) if error.status == StatusCode::NOT_FOUND => not_found(&error.detail),
        Err(error) => fail(error.status, &error.detail),
    }
}

// ---------------------------------------------------------------------------------------------
// Conversation
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize)]
struct ConversationQuery {
    #[serde(default)]
    before: Option<u64>,
    #[serde(default)]
    turn: Option<String>,
    #[serde(default)]
    queued: Option<String>,
    #[serde(default)]
    reset: Option<String>,
    #[serde(default)]
    cancelled: Option<String>,
    #[serde(default)]
    compacted: Option<String>,
    #[serde(default)]
    kept: Option<String>,
}

/// The one line a control leaves behind: what the press did, in the page's own voice.
fn notice_for(query: &ConversationQuery) -> Option<String> {
    if query.queued.is_some() {
        return Some("Queued. It will be sent the moment the current turn ends.".to_string());
    }
    if query.reset.is_some() {
        return Some("Fresh conversation. The previous one is in the archive.".to_string());
    }
    if query.cancelled.is_some() {
        return Some("Stopping the turn. Whatever it said so far is kept.".to_string());
    }
    if let Some(folded) = &query.compacted {
        let kept = query.kept.clone().unwrap_or_default();
        return Some(format!(
            "Context compressed: {folded} older messages folded into the archive, {kept} kept here."
        ));
    }
    None
}

async fn conversation(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    Query(query): Query<ConversationQuery>,
    headers: HeaderMap,
) -> Response {
    let session = page_or_login!(&web, &headers, &urlencoding::encode(&format!("/app/bots/{bot}")));
    let Some(row) = find_bot(&web, &bot) else {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    };
    let page = web.transcript.page(&bot, query.before, store::PAGE);
    let active = match query.turn.as_deref().and_then(|id| web.turns.get(id)).or_else(|| web.turns.active_turn(&bot)) {
        Some(turn) if !turn.state.lock().unwrap().done => Some(turn),
        _ => None,
    };
    let approvals = active.as_ref().map(|t| t.approvals()).unwrap_or_default();
    let attachment_rows = web.shelf.list(&bot);
    let title = web.transcript.title(&bot).unwrap_or_else(|| bot.clone());
    let queued = web.turns.pending(&bot);
    // `needsYou` outranks `running`: a bot waiting on an answer is not working, it is waiting.
    let presence = if !approvals.is_empty() {
        "needsYou"
    } else if active.is_some() {
        "running"
    } else {
        "idle"
    };
    // Opening the conversation is reading it — the roster's dot for this bot is already clear.
    web.transcript.mark_read(&bot);

    Html(shell(
        &web,
        &session,
        &title,
        Some(&bot),
        Section::Bots,
        html! {
            // The header is a pill, not a bar: face, name, what answers, how it is, and one menu.
            header class="chathead" {
                a class="chatback" href="/app/bots" aria-label="All bots" title="All bots" {
                    (maud::PreEscaped(ICON_BACK))
                }
                div class="chatwho" {
                    span class="chatface" { (face(&bot, presence, 28)) }
                    div class="chatname" {
                        h1 title=(title) { (title) }
                        span class="chatmeta" {
                            (row.harness)
                            @if let Some(model) = &row.model { " · " (model) }
                        }
                    }
                }
                span class={ "status " (presence) } {
                    span class="dot" {}
                    @if presence == "needsYou" { "needs you" } @else if presence == "running" { "working" } @else { "ready" }
                }
                span class="spacer" {}
                details class="menu" id="chat-menu" {
                    summary aria-label="Conversation actions" title="Conversation actions" { "⋯" }
                    div class="menupane" {
                        form method="post" action={ "/app/bots/" (bot) "/title" } class="menuform" {
                            input type="hidden" name="_csrf" value=(session.csrf);
                            label class="menulabel" { span { "Title" }
                                input type="text" name="title" value=(title) autocomplete="off" maxlength="80";
                            }
                            button type="submit" class="ghost small" { "Save title" }
                        }
                        form method="post" action={ "/app/bots/" (bot) "/compact" } class="menuform" {
                            input type="hidden" name="_csrf" value=(session.csrf);
                            button type="submit" class="ghost small" { "Compress context" }
                        }
                        form method="post" action={ "/app/bots/" (bot) "/reset" } class="menuform" {
                            input type="hidden" name="_csrf" value=(session.csrf);
                            button type="submit" class="ghost small" { "Reset conversation" }
                        }
                        a class="menulink" href={ "/app/bots/" (bot) "/archive" } { "Archive" }
                        a class="menulink" href={ "/app/bots/" (bot) "/attachments" } { "Attachments" }
                        a class="menulink" href={ "/app/bots/" (bot) "/edit" } { "Edit bot" }
                        a class="menulink danger" href={ "/app/bots/" (bot) "/delete" } { "Delete bot" }
                    }
                }
            }
            // The transcript is the only scroller. The header and the composer are the pane's fixed
            // ends, so a long conversation can never move the thing you type into.
            div class="transcript" id="chat-body" tabindex="-1" {
                div class="reading" {
                    @if let Some(notice) = notice_for(&query) {
                        div class="notice" role="status" { (notice) }
                    }
                    @if let Some(problem) = &row.problem {
                        div class="notice bad" { (problem) }
                    }
                    div id="approvals" aria-live="polite" {
                        @for (key, title, kind, options) in &approvals {
                            (approval_markup(&session, &bot, key, title, kind, options))
                        }
                    }
                    div class="thread" id="thread" data-bot=(bot) data-turn=(active.as_ref().map(|t| t.id.clone()).unwrap_or_default()) {
                        @if page.older_before.is_some() {
                            div class="older" {
                                a href={ "/app/bots/" (bot) "?before=" (page.older_before.unwrap()) } { "Older messages" }
                            }
                        }
                        @if page.items.is_empty() {
                            div class="empty" {
                                p { "No messages yet." }
                                p class="meta" { "Say something below — this is " (title) "'s conversation." }
                            }
                        }
                        @for message in &page.items {
                            (message_markup(&bot, message, &attachment_rows))
                        }
                        @if active.is_some() {
                            div class="turn bot streaming" id="stream" aria-live="polite" {
                                div class="bubble" id="stream-bubble" {}
                                div class="rowmeta" {
                                    span class="whoface" { (face(&bot, "running", 20)) }
                                    span class="who" { (title) }
                                    span class="msgtime" { "answering…" }
                                }
                            }
                            div class="toolslot" id="stream-tools" {}
                        }
                    }
                }
            }
            (composer_markup(&session, &bot, active.is_some(), &attachment_rows, &queued))
        },
    ))
    .into_response()
}

/// The paperclip beside the composer. Inline because the app ships no icon font and the CSP allows
/// no second origin; `currentColor` keeps it in the control's own colour.
const CLIP: &str = r#"<svg class="clip" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21.4 11.1l-9.2 9.2a6 6 0 0 1-8.5-8.5l9.2-9.2a4 4 0 0 1 5.7 5.7l-9.2 9.2a2 2 0 0 1-2.8-2.8l8.5-8.5"/></svg>"#;

/// The composer: the Mac's bar, in one row. A plus that opens the shelf, a field that grows to a
/// bound, the audio control the browser cannot honour (drawn, disabled, and explained), and the
/// send arrow — which becomes Stop while a turn runs, with send-into-the-turn beside it.
fn composer_markup(
    session: &Session,
    bot: &str,
    busy: bool,
    shelf: &[store::Attachment],
    queued: &[String],
) -> Markup {
    html! {
        div class="composerwrap" {
            @if !queued.is_empty() {
                div class="queued" role="status" aria-live="polite" {
                    span class="queuedlabel" { (queued.len()) " queued" }
                    @for text in queued {
                        span class="queueditem" { (text) }
                    }
                }
            }
            form method="post" action={ "/app/bots/" (bot) "/send" } id="composer" class="composer" {
                input type="hidden" name="_csrf" value=(session.csrf);
                @if !shelf.is_empty() {
                    details class="shelf" {
                        summary { "Attach from this bot's shelf" }
                        div class="chips" {
                            @for a in shelf.iter().take(12) {
                                label {
                                    input type="checkbox" name={ "attach_" (a.id) };
                                    (a.name)
                                }
                            }
                        }
                    }
                }
                div class="composer-row" {
                    a class="composerbtn attach" href={ "/app/bots/" (bot) "/attachments" }
                      aria-label=(if shelf.is_empty() { "Attach a file".to_string() } else { format!("Attach a file, {} on the shelf", shelf.len()) })
                      title="Attach a file" {
                        (maud::PreEscaped(ICON_PLUS))
                    }
                    textarea name="text" rows="1" placeholder=(format!("Message {bot}"))
                              aria-label=(format!("Message {bot}")) autocomplete="off" {}
                    // The one control the browser cannot honour. A tab can record, but confirming
                    // dictation needs the device's voice ticket, which a cookie session does not
                    // mint; it is drawn, disabled and honest rather than missing.
                    button type="button" class="composerbtn voice" aria-disabled="true"
                           title="Dictation needs a paired device: use the desktop or mobile app"
                           aria-label="Dictation needs a paired device" disabled {
                        (maud::PreEscaped(ICON_MIC))
                    }
                    @if busy {
                        button type="submit" class="send stop" formaction={ "/app/bots/" (bot) "/cancel" }
                               formnovalidate aria-label="Stop the turn" title="Stop" {
                            (maud::PreEscaped(ICON_STOP))
                        }
                    }
                    button type="submit" class="send" aria-label="Send message" title="Send — Enter" {
                        (maud::PreEscaped(ICON_SEND))
                    }
                }
            }
        }
    }
}

/// One transcript row. Six kinds, drawn as the Mac draws them: the owner's bubble, the bot's
/// bubble, the folded reasoning row, a tool card, a system line and a failed turn.
fn message_markup(bot: &str, message: &Message, shelf: &[store::Attachment]) -> Markup {
    // A failed turn is the run failing, not the bot talking. It gets a rule and a fold, never a
    // bubble: a reader must be able to tell "the bot said this" from "the turn stopped".
    if message.role == "error" {
        return html! {
            div class="failure" role="alert" {
                div class="failure-head" {
                    span class="failure-label" { "Turn failed" }
                    (stamp_markup(message.at))
                }
                details {
                    summary { "details" }
                    pre class="mono" { (message.text) }
                }
            }
        };
    }

    // The model's reasoning: recessed, quiet, and folded. It explains the answer rather than
    // competing with it, which is why it is a `<details>` and not a bubble.
    if message.role == "reasoning" {
        return html! {
            details class="reasoning" {
                summary {
                    span class="reasonmark" aria-hidden="true" { "✦" }
                    span { "Reasoning" }
                    span class="reasonlen" { (message.text.chars().count()) " chars" }
                }
                div class="reasonbody" { (message.text) }
            }
        };
    }

    // A tool call: what ran and whether it worked. Long output opens folded, the same 12-line rule
    // the Mac's `ToolCard` uses.
    if message.role == "tool" {
        let status = message.status.as_deref().unwrap_or("done");
        let lines = message.text.lines().count();
        return html! {
            details class={ "tool " (status) } open[lines <= 12] {
                summary {
                    span class="tooldot" aria-hidden="true" {}
                    span class="toolname" { (message.text.lines().next().unwrap_or("tool")) }
                    span class="toolstatus" { (status) }
                }
                @if lines > 1 {
                    pre class="toolout" { (message.text) }
                }
            }
        };
    }

    if message.role == "system" {
        return html! {
            div class="sysline" {
                span class="rule" {}
                span { (message.text) }
                (stamp_markup(message.at))
            }
        };
    }

    let user = message.role == "user";
    html! {
        div class={ "turn " (if user { "user" } else { "bot" }) } {
            div class="bubble" {
                @if user {
                    (message.text)
                } @else {
                    div class="prose" { (message.text) }
                }
            }
            @if !message.attachments.is_empty() {
                div class="attachrow" {
                    @for name in &message.attachments {
                        @if let Some(found) = shelf.iter().find(|a| &a.name == name) {
                            @if found.mime.starts_with("image/") {
                                a class="thumb" href={ "/app/bots/" (bot) "/attachments/" (found.id) }
                                  title=(found.name) {
                                    img src={ "/app/bots/" (bot) "/attachments/" (found.id) } alt=(found.name) loading="lazy";
                                }
                            } @else {
                                a class="filechip" href={ "/app/bots/" (bot) "/attachments/" (found.id) } {
                                    span class="paperclip" aria-hidden="true" { "📎" }
                                    span { (found.name) }
                                    span class="meta" { (human_bytes(found.bytes)) }
                                }
                            }
                        } @else {
                            span class="filechip" { (name) }
                        }
                    }
                }
            }
            div class="rowmeta" {
                @if !user {
                    span class="whoface" { (face(bot, "idle", 20)) }
                    span class="who" { (bot) }
                } @else {
                    span class="who" { "you" }
                }
                (stamp_markup(message.at))
            }
        }
    }
}

fn is_refusal(label: &str) -> bool {
    let lowered = label.to_lowercase();
    ["deny", "reject", "cancel", "refuse", "no"].iter().any(|word| {
        lowered == *word || lowered.starts_with(&format!("{word} ")) || lowered.contains(&format!(" {word}"))
    })
}

fn approval_markup(session: &Session, bot: &str, key: &str, title: &str, kind: &str, options: &[(String, String)]) -> Markup {
    html! {
        section class="card" data-card="approval" id={ "approval-" (key) } {
            div class="row" {
                h2 { "Approval needed" }
                span class="spacer" {}
                span class="meta" { (kind) }
            }
            p { (title) }
            p class="meta" { "The bot is paused until you answer." }
            form method="post" action={ "/app/bots/" (bot) "/approvals/" (key) } {
                input type="hidden" name="_csrf" value=(session.csrf);
                @if options.is_empty() {
                    // A request with no choices wants a value only the owner has (a password, a
                    // one-time code, an answer to a question). Typed, posted, and never echoed.
                    div class="row" {
                        input type="password" name="value" autocomplete="off" placeholder="The value the bot is waiting for";
                        button type="submit" { "Send" }
                        button type="submit" class="ghost" formaction={ "/app/bots/" (bot) "/cancel" } formnovalidate { "Deny and stop" }
                    }
                } @else {
                    div class="row" {
                        @for (id, name) in options {
                            @if is_refusal(name) {
                                button type="submit" class="ghost" name="option" value=(id) { (name) }
                            } @else {
                                button type="submit" name="option" value=(id) { (name) }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// `POST /app/bots/{bot}/send` — start one turn, or queue the message when a turn is already
/// running. The Mac's busy policy is "steer, redirect or queue"; the harness turn route has no steer
/// verb, so the honest half of that promise is a queue the page shows above the composer.
async fn send(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Anonymous => return forbidden("Sign in before sending a message."),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let text = form.get("text").map(|t| t.trim().to_string()).unwrap_or_default();
    if text.is_empty() {
        return Redirect::to(&format!("/app/bots/{bot}")).into_response();
    }
    if text.chars().count() > MAX_MESSAGE_CHARS {
        return problem(&format!("A message is at most {MAX_MESSAGE_CHARS} characters."));
    }

    // Attachments are named, not inlined: the transcript keeps the label and the shelf keeps the
    // bytes. Passing them to the harness as content blocks is a documented gap, not a silent one.
    let shelves: Vec<store::Attachment> = web.shelf.list(&bot);
    let attached: Vec<String> = shelves
        .iter()
        .filter(|a| form.contains_key(&format!("attach_{}", a.id)))
        .map(|a| a.name.clone())
        .collect();

    // Busy: hold the message rather than refusing it. It starts the moment the running turn ends.
    let busy = web
        .turns
        .active_turn(&bot)
        .map(|turn| !turn.finished.load(std::sync::atomic::Ordering::SeqCst))
        .unwrap_or(false);
    if busy {
        return match web.turns.queue(&bot, &text) {
            Ok(_) => Redirect::to(&format!("/app/bots/{bot}?queued=1")).into_response(),
            Err(message) => problem(&message),
        };
    }

    match web.turns.start(&bot, &text) {
        Ok(turn) => {
            let _ = web.transcript.append(&bot, "user", &text, Some(&turn.id), attached);
            Redirect::to(&format!("/app/bots/{bot}?turn={}", turn.id)).into_response()
        }
        Err(message) => problem(&message),
    }
}

// ---------------------------------------------------------------------------------------------
// Conversation controls: title, reset, compaction, cancel, archive
// ---------------------------------------------------------------------------------------------

/// `POST /app/bots/{bot}/title` — the name the roster shows, and the header carries.
async fn set_title(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(&web, &headers, &urlencoding::encode(&format!("/app/bots/{bot}")));
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    web.transcript.set_title(&bot, form.get("title").map(String::as_str).unwrap_or(""));
    Redirect::to(&format!("/app/bots/{bot}")).into_response()
}

/// `POST /app/bots/{bot}/reset` — a fresh conversation, the old one archived rather than destroyed.
async fn reset_conversation(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(&web, &headers, &urlencoding::encode(&format!("/app/bots/{bot}")));
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    // A reset while a turn is writing would race the archive with the append; the turn is the one
    // thing that has to stop first, exactly as the Mac refuses a reset mid-answer.
    if let Some(turn) = web.turns.active_turn(&bot) {
        if !turn.finished.load(std::sync::atomic::Ordering::SeqCst) {
            return problem("That bot is answering right now. Stop the turn, then reset.");
        }
    }
    match web.transcript.archive(&bot) {
        Ok(_) => Redirect::to(&format!("/app/bots/{bot}?reset=1")).into_response(),
        Err(error) => problem(&format!("The conversation could not be archived: {error}")),
    }
}

/// `POST /app/bots/{bot}/compact` — fold the older rows into the archive and keep the newest turn's
/// worth in the conversation.
async fn compact_conversation(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(&web, &headers, &urlencoding::encode(&format!("/app/bots/{bot}")));
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    if let Some(turn) = web.turns.active_turn(&bot) {
        if !turn.finished.load(std::sync::atomic::Ordering::SeqCst) {
            return problem("That bot is answering right now. Stop the turn, then compress.");
        }
    }
    match web.transcript.compact(&bot, COMPACT_KEEP) {
        Ok((folded, kept)) => {
            Redirect::to(&format!("/app/bots/{bot}?compacted={folded}&kept={kept}")).into_response()
        }
        Err(error) => problem(&format!("The conversation could not be compressed: {error}")),
    }
}

/// How many rows a compaction leaves in the conversation. Two turns' worth: enough that the reader
/// still has the answer they were looking at when they pressed the button.
pub const COMPACT_KEEP: usize = 8;

/// `POST /app/bots/{bot}/cancel` — Stop. The turn loop answers the agent's own `session/cancel`
/// rather than killing the child, so a cancelled turn still reports a stop reason.
async fn cancel_turn(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(&web, &headers, &urlencoding::encode(&format!("/app/bots/{bot}")));
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    match web.turns.active_turn(&bot) {
        Some(turn) if !turn.finished.load(std::sync::atomic::Ordering::SeqCst) => {
            turn.cancel();
            web.audit(&session, "web.turn_cancelled", &bot, "requested", &turn.id);
            Redirect::to(&format!("/app/bots/{bot}?cancelled=1")).into_response()
        }
        _ => problem("That bot is not answering anything right now."),
    }
}

/// `GET /app/bots/{bot}/archive` — every history a reset or a compaction moved aside, and one of
/// them in full when `?id=` names it.
async fn archive_page(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let session = page_or_login!(&web, &headers, &urlencoding::encode(&format!("/app/bots/{bot}/archive")));
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let title = web.transcript.title(&bot).unwrap_or_else(|| bot.clone());
    let rows = web.transcript.archives(&bot);
    let opened = query
        .get("id")
        .and_then(|id| web.transcript.archive_read(&bot, id).map(|m| (id.clone(), m)));

    Html(shell(
        &web,
        &session,
        &format!("{title} · archive"),
        Some(&bot),
        Section::Bots,
        html! {
            header class="chathead" {
                a class="chatback" href={ "/app/bots/" (bot) } aria-label="Back to the conversation"
                  title="Back to the conversation" { (maud::PreEscaped(ICON_BACK)) }
                div class="chatwho" {
                    div class="chatname" { h1 { "Archive" } span class="chatmeta" { (title) } }
                }
                span class="spacer" {}
            }
            div class="transcript" {
                div class="reading" {
                    @if let Some((id, rows)) = &opened {
                        div class="card" {
                            h2 { "Archived conversation " (id) }
                            p class="meta" { a href={ "/app/bots/" (bot) "/archive" } { "← all archives" } }
                        }
                        div class="thread" {
                            @for message in rows {
                                (message_markup(&bot, message, &[]))
                            }
                        }
                    } @else if rows.is_empty() {
                        div class="empty" {
                            p { "Nothing archived yet." }
                            p class="meta" { "A reset and a compaction both keep what they moved aside, here." }
                        }
                    } @else {
                        p class="sect" { "SAVED HISTORIES" }
                        @for row in &rows {
                            a class="archiverow" href={ "/app/bots/" (bot) "/archive?id=" (row.id) } {
                                span class="rowtext" {
                                    span class="rowtop" {
                                        span class="rowname" { (stamp(row.at)) }
                                        span class="rowtime" { (human_bytes(row.bytes)) }
                                    }
                                    span class="rowpreview" { (row.messages) " messages" }
                                }
                                span class="chev" { "›" }
                            }
                        }
                    }
                }
            }
        },
    ))
    .into_response()
}

// ---------------------------------------------------------------------------------------------
// Bot administration: edit
// ---------------------------------------------------------------------------------------------

/// `GET /app/bots/{bot}/edit` — the bot's own settings: what answers, which model, and the standing
/// instructions. The same `bot_admin::edit` the API route calls writes it, so the form cannot accept
/// a driver or a model the route refuses.
async fn edit_bot_page(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(&web, &headers, &urlencoding::encode(&format!("/app/bots/{bot}/edit")));
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    edit_page_body(&web, &session, &bot, query.get("error").cloned())
}

fn edit_page_body(web: &Web, session: &Session, bot: &str, notice: Option<String>) -> Response {
    let view = crate::bot_admin::view(&web.home, bot).ok();
    let field = |name: &str| {
        view.as_ref()
            .and_then(|v| v.get(name))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let harness = field("harness");
    let model = field("model");
    let persona = field("persona");
    let drivers = crate::harness::drivers::ids();
    let title = web.transcript.title(bot).unwrap_or_else(|| bot.to_string());
    Html(shell(
        web,
        session,
        &format!("Edit {bot}"),
        Some(bot),
        Section::Bots,
        html! {
            header class="chathead" {
                a class="chatback" href={ "/app/bots/" (bot) } aria-label="Back to the conversation"
                  title="Back to the conversation" { (maud::PreEscaped(ICON_BACK)) }
                div class="chatwho" {
                    span class="chatface" { (face(bot, "idle", 28)) }
                    div class="chatname" { h1 { "Edit " (bot) } span class="chatmeta" { (title) } }
                }
                span class="spacer" {}
            }
            div class="transcript" {
                div class="reading" {
                    @if let Some(message) = &notice {
                        div class="notice bad" { (message) }
                    }
                    section class="card" {
                        h2 { "What answers" }
                        p class="meta" {
                            "The harness and the model belong to this bot; the login behind the harness "
                            "is the host's, shared by every bot on it (see Providers)."
                        }
                        form method="post" action={ "/app/bots/" (bot) "/edit" } autocomplete="off" {
                            input type="hidden" name="_csrf" value=(session.csrf);
                            label class="field" {
                                span { "Harness" }
                                select name="harness" {
                                    @for id in &drivers {
                                        option value=(id) selected[id == &harness] { (id) }
                                    }
                                }
                            }
                            label class="field" {
                                span { "Model" }
                                input type="text" name="model" value=(model) spellcheck="false"
                                      placeholder="optional — the driver decides";
                            }
                            label class="field" {
                                span { "Persona" }
                                textarea name="persona" rows="5" placeholder="optional instructions this bot always follows" { (persona) }
                            }
                            button type="submit" { "Save changes" }
                        }
                    }
                    section class="card" {
                        h2 { "This bot's other pages" }
                        p { a href={ "/app/bots/" (bot) "/attachments" } { "Attachments" } " · "
                            a href={ "/app/bots/" (bot) "/archive" } { "Archive" } " · "
                            a class="danger" href={ "/app/bots/" (bot) "/delete" } { "Delete this bot" } }
                    }
                }
            }
        },
    ))
    .into_response()
}

/// `POST /app/bots/{bot}/edit` — through `bot_admin::edit`, which refuses a driver this host does
/// not have, a model that is not a model, and an edit while the bot is answering.
async fn edit_bot(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(&web, &headers, &urlencoding::encode(&format!("/app/bots/{bot}/edit")));
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    let Some(view) = crate::bot_admin::view(&web.home, &bot).ok() else {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    };
    let current = |name: &str| view.get(name).and_then(Value::as_str).map(str::to_string);
    let harness = form.get("harness").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let model = form.get("model").map(|s| s.trim().to_string()).unwrap_or_default();
    let persona = form.get("persona").map(|s| s.trim().to_string()).unwrap_or_default();
    let mut changes = crate::bot_admin::BotEdit::default();
    if harness.is_some() && harness != current("harness") {
        changes.harness = harness;
    }
    // An absent field is "leave it alone"; an emptied field is "the driver decides".
    if model != current("model").unwrap_or_default() {
        changes.model = Some(if model.is_empty() { None } else { Some(model) });
    }
    if persona != current("persona").unwrap_or_default() {
        changes.persona = Some(if persona.is_empty() { None } else { Some(persona) });
    }
    if changes.harness.is_none() && changes.model.is_none() && changes.persona.is_none() {
        return Redirect::to(&format!("/app/bots/{bot}/edit")).into_response();
    }
    match crate::bot_admin::edit(&web.home, &bot, &changes) {
        Ok(_) => Redirect::to(&format!("/app/bots/{bot}/edit")).into_response(),
        Err(error) => edit_page_body(&web, &session, &bot, Some(error.detail)),
    }
}

// ---------------------------------------------------------------------------------------------
// Search and settings
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
}

/// `GET /app/search?q=` — the roster's filter, over bot names and the words in their conversations.
/// The Mac's search does the same two things; this one reads the transcript files it already owns.
async fn search_page(
    State(web): State<Arc<Web>>,
    Query(query): Query<SearchQuery>,
    headers: HeaderMap,
) -> Response {
    let session = page_or_login!(&web, &headers, "%2Fapp%2Fsearch");
    let needle = query.q.trim().to_lowercase();
    let mut hits: Vec<(String, String, f64, String)> = Vec::new();
    if !needle.is_empty() {
        for row in bots(&web) {
            let title = web.transcript.title(&row.id).unwrap_or_else(|| row.id.clone());
            if row.id.to_lowercase().contains(&needle) || title.to_lowercase().contains(&needle) {
                let why = web
                    .transcript
                    .preview(&row.id)
                    .map(|(text, _)| text)
                    .unwrap_or_else(|| "a bot on this host".to_string());
                hits.push((row.id.clone(), title.clone(), 0.0, why));
            }
            for message in web.transcript.read(&row.id) {
                if message.text.to_lowercase().contains(&needle) {
                    let line: String = message.text.split_whitespace().collect::<Vec<_>>().join(" ");
                    hits.push((row.id.clone(), title.clone(), message.at, line.chars().take(180).collect()));
                    break;
                }
            }
        }
    }
    Html(shell(
        &web,
        &session,
        "Search",
        None,
        Section::Bots,
        html! {
            header class="chathead" {
                div class="chatwho" { div class="chatname" { h1 { "Search" }
                    span class="chatmeta" { @if needle.is_empty() { "bots and their conversations" } @else { (hits.len()) " results" } } } }
                span class="spacer" {}
            }
            div class="transcript" {
                div class="reading" {
                    form class="searchbig" method="get" action="/app/search" role="search" {
                        input type="search" name="q" value=(query.q) placeholder="Search bots and messages"
                              aria-label="Search bots and messages" autofocus;
                        button type="submit" { "Search" }
                    }
                    @if needle.is_empty() {
                        div class="empty" { p { "Type something to search bot names and what they have said." } }
                    } @else if hits.is_empty() {
                        div class="empty" { p { "Nothing matched " (query.q) "." } }
                    } @else {
                        @for (bot, title, at, line) in &hits {
                            a class="hitrow" href={ "/app/bots/" (bot) } {
                                span class="facewrap" { (face(bot, "idle", 28)) }
                                span class="rowtext" {
                                    span class="rowtop" {
                                        span class="rowname" { (title) }
                                        @if *at > 0.0 { time class="rowtime" data-at=(format!("{}", at.floor() as i64)) { (stamp(*at)) } }
                                    }
                                    span class="rowpreview" { (line) }
                                }
                            }
                        }
                    }
                }
            }
        },
    ))
    .into_response()
}

/// `GET /app/unread` — the roster's counts as JSON, so a tab that comes back can refresh its dots
/// without reloading the page. There is no Web Push on this host; this is the honest substitute.
async fn unread_json(State(web): State<Arc<Web>>, headers: HeaderMap) -> Response {
    if !matches!(gate(&web, &headers), Gate::Ok(..)) {
        return (StatusCode::UNAUTHORIZED, "sign in to read the roster").into_response();
    }
    let mut counts = Map::new();
    let mut total = 0u64;
    for row in bots(&web) {
        let unread = web.transcript.unread(&row.id);
        if unread > 0 {
            total += unread as u64;
            counts.insert(row.id, json!(unread));
        }
    }
    let body = json!({ "bots": counts, "total": total }).to_string();
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8"), (header::CACHE_CONTROL, "no-store")],
        body,
    )
        .into_response()
}

/// `GET /app/settings` — the sections a host can actually answer for a browser: the logins, the
/// connection this tab is using, how it looks (fixed, and why), what a tab may do about
/// notifications, and the way out.
async fn settings_page(State(web): State<Arc<Web>>, headers: HeaderMap) -> Response {
    let session = page_or_login!(&web, &headers, "%2Fapp%2Fsettings");
    let path_env = std::env::var_os("PATH");
    let drivers = crate::harness::credentials::list(&web.home, path_env.as_deref()).unwrap_or_default();
    let logins: Vec<(String, String, String)> = drivers
        .iter()
        .flat_map(|driver| {
            driver.providers.iter().map(move |entry| {
                (
                    driver.display_name.clone(),
                    entry.provider.clone(),
                    entry.mask.clone(),
                )
            })
        })
        .collect();
    Html(shell(
        &web,
        &session,
        "Settings",
        None,
        Section::Settings,
        html! {
            header class="chathead" {
                div class="chatwho" { div class="chatname" { h1 { "Settings" } span class="chatmeta" { "this browser on this host" } } }
                span class="spacer" {}
            }
            div class="transcript" {
                div class="reading" {
                    section class="card" {
                        h2 { "Providers" }
                        p class="meta" {
                            "One login per harness for the whole host. The page never shows a key, only "
                            "the mask the daemon stores beside it."
                        }
                        @if logins.is_empty() {
                            p { "No harness login is configured yet." }
                        } @else {
                            ul class="plainlist" {
                                @for (driver, provider, mask) in &logins {
                                    li { span class="mono" { (provider) } " on " (driver) span class="mono meta" { " " (mask) } }
                                }
                            }
                        }
                        p { a href="/app/providers" { "Manage providers" } }
                    }
                    section class="card" {
                        h2 { "Connection" }
                        dl class="facts" {
                            dt { "Host" } dd class="mono" { (web.app.public_host) }
                            dt { "This device" } dd class="mono" { (session.device) }
                            dt { "Signed in" } dd { "browser session, " (SESSION_TTL_SECONDS as i64 / 3600) " hours" }
                            dt { "Engine" } dd class="mono" { (web.app.engine_ws) }
                        }
                        p class="meta" {
                            "A browser session is a device on this host: revoke it from the apps like any "
                            "other, and signing out ends it here."
                        }
                    }
                    section class="card" {
                        h2 { "Appearance" }
                        p {
                            "One palette. The web app wears the same tokens as the desktop app — the "
                            "night/sand surfaces, the ember accent and the status eyes — and does not "
                            "follow a system theme, because the palette is the product."
                        }
                        p class="meta" {
                            "Reduce Motion is honoured: with it on, the page stops animating rather than "
                            "animating faster."
                        }
                    }
                    section class="card" {
                        h2 { "Notifications" }
                        p {
                            "A closed tab cannot receive a push: there is no Web Push subscription on this "
                            "host, so the roster's unread dot is the notification. It is refreshed when "
                            "this tab is in front, and the tab's title carries the count."
                        }
                        p class="row" {
                            button type="button" class="ghost" data-action="notify-permission" {
                                "Allow browser notifications"
                            }
                            span class="meta" id="notify-state" {
                                "The browser can raise one while this tab is open."
                            }
                        }
                    }
                    section class="card" {
                        h2 { "This session" }
                        form method="post" action="/app/logout" class="inline" {
                            input type="hidden" name="_csrf" value=(session.csrf);
                            button type="submit" { "Sign out" }
                        }
                        p class="meta" { "Signing out is immediate and there is nothing to remember." }
                    }
                }
            }
        },
    ))
    .into_response()
}

/// SSE. The log is replayed first and the live channel continues from where it stopped, so a page
/// opened after `POST /send` (or reloaded mid-turn) sees the whole turn rather than its tail.
async fn events(
    State(web): State<Arc<Web>>,
    Path((bot, turn_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !matches!(gate(&web, &headers), Gate::Ok(..)) {
        return forbidden("Sign in to follow a turn.");
    }
    let Some(turn) = web.turns.get(&turn_id) else {
        return not_found("That turn is no longer on this host.");
    };
    if turn.bot != bot {
        return not_found("That turn belongs to a different bot.");
    }

    let receiver = turn.events.subscribe();
    let (backlog, done) = turn.snapshot();
    let last = backlog.last().and_then(|v| v["n"].as_u64()).unwrap_or(0);
    let state = StreamState {
        backlog: backlog.into_iter().collect(),
        receiver,
        last,
        done,
    };

    let stream = futures_util::stream::unfold(state, |mut state| async move {
        loop {
            if let Some(event) = state.backlog.pop_front() {
                if let Some(n) = event.get("n").and_then(Value::as_u64) {
                    state.last = n;
                }
                let terminal = is_terminal(&event);
                let item = Ok::<_, std::convert::Infallible>(
                    Event::default().event("turn").data(event.to_string()),
                );
                if terminal {
                    state.done = true;
                }
                return Some((item, state));
            }
            if state.done {
                return None;
            }
            match state.receiver.recv().await {
                Ok(event) => {
                    let n = event.get("n").and_then(Value::as_u64).unwrap_or(0);
                    if n <= state.last {
                        continue;
                    }
                    state.backlog.push_back(event);
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    state
                        .backlog
                        .push_back(json!({"type": "lagged", "skipped": skipped}));
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
            }
        }
    });

    let mut response = Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
        .headers_mut()
        .insert("X-Accel-Buffering", header::HeaderValue::from_static("no"));
    response
}

struct StreamState {
    backlog: VecDeque<Value>,
    receiver: tokio::sync::broadcast::Receiver<Value>,
    last: u64,
    done: bool,
}

async fn approval_form(State(web): State<Arc<Web>>, Path((bot, key)): Path<(String, String)>, headers: HeaderMap) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Anonymous => return forbidden("Sign in to answer."),
    };
    let Some(turn) = web.turns.active_turn(&bot) else {
        return not_found("That request is no longer waiting.");
    };
    let Some(approval) = turn.approval(&key) else {
        return not_found("That request is no longer waiting.");
    };
    if approval.answered.is_some() {
        return Html(html! { div class="card meta" { "That request was already answered." } }.into_string()).into_response();
    }
    Html(approval_markup(&session, &bot, &key, &approval.title, &approval.kind, &approval.options).into_string()).into_response()
}

async fn approval_answer(
    State(web): State<Arc<Web>>,
    Path((bot, key)): Path<(String, String)>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Anonymous => return forbidden("Sign in to answer."),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    let Some(turn) = web.turns.active_turn(&bot) else {
        return problem("That request is no longer waiting — the turn has finished.");
    };
    // A button answer posts `option` (the id the card rendered); a request with no choices posts
    // the typed `value` instead. Both go through the same store, and a stale card is refused either
    // way rather than read as consent.
    if let Some(option) = form.get("option").filter(|o| !o.is_empty()).cloned() {
        return match turn.answer(&key, option) {
            Some(_) => Redirect::to(&format!("/app/bots/{bot}")).into_response(),
            None => problem("That request was already answered or has expired."),
        };
    }
    match form.get("value").filter(|v| !v.is_empty()).cloned() {
        Some(value) => {
            if turn.answer_text(&key, value) {
                Redirect::to(&format!("/app/bots/{bot}")).into_response()
            } else {
                problem("That request was already answered or has expired.")
            }
        }
        None => problem("Pick one of the options the bot offered, or type the value it is waiting for."),
    }
}

// ---------------------------------------------------------------------------------------------
// Attachments
// ---------------------------------------------------------------------------------------------

async fn attachments_page(State(web): State<Arc<Web>>, Path(bot): Path<String>, headers: HeaderMap) -> Response {
    let session = page_or_login!(&web, &headers, &urlencoding::encode(&format!("/app/bots/{bot}/attachments")));
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let rows = web.shelf.list(&bot);
    Html(shell(
        &web,
        &session,
        &format!("{bot} attachments"),
        Some(&bot),
        Section::Bots,
        html! {
            div class="topbar" {
                a class="button ghost" href={ "/app/bots/" (bot) } { "Conversation" }
                h1 { "Attachments" }
            }
            div class="page" {
                section class="card" {
                    h2 { "Add a file" }
                    p class="meta" {
                        "Stored on this host under the bot's own shelf. Up to "
                        (store::MAX_ATTACHMENT_BYTES / (1024 * 1024)) " MB."
                    }
                    form method="post" action={ "/app/bots/" (bot) "/attachments" } enctype="multipart/form-data" {
                        input type="hidden" name="_csrf" value=(session.csrf);
                        label class="field" { span { "File" } input type="file" name="file" required; }
                        button type="submit" { "Upload" }
                    }
                }
                @if rows.is_empty() {
                    div class="empty" { p { "Nothing on this bot's shelf yet." } }
                } @else {
                    table {
                        thead { tr { th { "Name" } th { "Size" } th { "Added" } th {} } }
                        tbody {
                            @for a in &rows {
                                tr {
                                    td {
                                        a href={ "/app/bots/" (bot) "/attachments/" (a.id) } { (a.name) }
                                        div class="meta" { (a.mime) }
                                    }
                                    td class="meta" { (human_bytes(a.bytes)) }
                                    td { (stamp_markup(a.at)) }
                                    td { a class="meta" href={ "/app/bots/" (bot) "/attachments/" (a.id) } { "Download" } }
                                }
                            }
                        }
                    }
                }
            }
        },
    ))
    .into_response()
}

fn human_bytes(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

async fn upload_attachment(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Anonymous => return forbidden("Sign in to upload."),
    };
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }

    let mut csrf: Option<String> = None;
    let mut uploaded: Option<(String, String, Vec<u8>)> = None;
    loop {
        let field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(e) => return problem(&format!("That upload could not be read: {e}")),
        };
        let name = field.name().unwrap_or("").to_string();
        if name == "_csrf" {
            csrf = field.text().await.ok();
            continue;
        }
        if name != "file" {
            continue;
        }
        if uploaded.is_some() {
            return problem("One file per upload.");
        }
        let filename = field.file_name().unwrap_or("attachment").to_string();
        let mime = field.content_type().unwrap_or("application/octet-stream").to_string();
        match field.bytes().await {
            Ok(bytes) if bytes.len() <= store::MAX_ATTACHMENT_BYTES => {
                uploaded = Some((filename, mime, bytes.to_vec()))
            }
            Ok(_) => {
                return problem(&format!(
                    "That file is larger than {} MB.",
                    store::MAX_ATTACHMENT_BYTES / (1024 * 1024)
                ))
            }
            Err(e) => return problem(&format!("That upload was cut short: {e}")),
        }
    }

    // CSRF is checked after the body is read because multipart ordering puts the file wherever it
    // likes; the session is already required above, so this is the second lock, not the only one.
    let form = HashMap::from([("_csrf".to_string(), csrf.unwrap_or_default())]);
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    let Some((filename, mime, bytes)) = uploaded else {
        return problem("No file was attached.");
    };
    match web.shelf.add(&bot, &filename, &mime, &bytes) {
        Ok(_record) => Redirect::to(&format!("/app/bots/{bot}/attachments")).into_response(),
        Err(e) => problem(&format!("The file could not be stored: {e}")),
    }
}

async fn download_attachment(
    State(web): State<Arc<Web>>,
    Path((bot, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !matches!(gate(&web, &headers), Gate::Ok(..)) {
        return forbidden("Sign in to download.");
    }
    let Some((path, record)) = web.shelf.get(&bot, &id) else {
        return not_found("That attachment is not on this bot's shelf.");
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return not_found("That attachment could not be read.");
    };
    // A header value is ASCII by definition. The name is a label a browser shows, so a non-ASCII
    // character becomes `_` rather than a 500 from a header that cannot be encoded.
    let ascii: String = record
        .name
        .chars()
        .map(|c| if c.is_ascii_graphic() && c != '"' && c != '\\' { c } else { '_' })
        .collect();
    let disposition = format!("attachment; filename=\"{ascii}\"");
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, record.mime.clone()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CONTENT_LENGTH, bytes.len().to_string()),
        ],
        bytes,
    )
        .into_response()
}

// ---------------------------------------------------------------------------------------------
// Credential cards: secure entry and clarify
// ---------------------------------------------------------------------------------------------

async fn cards_page(State(web): State<Arc<Web>>, headers: HeaderMap) -> Response {
    let session = page_or_login!(&web, &headers, "%2Fapp%2Fcards");
    let cards = credentials::pending(&web.app);
    Html(shell(
        &web,
        &session,
        "Requests",
        None,
        Section::Requests,
        html! {
            div class="topbar" { h1 { "Requests" } }
            div class="page" {
                @if cards.is_empty() {
                    div class="empty" {
                        p { "Nothing is waiting for you." }
                        p class="meta" {
                            "A bot asks through the same credential card the apps answer: a login, a
                             secret to store, or a question with options."
                        }
                    }
                }
                @for card in &cards { (card_markup(&session, card)) }
            }
        },
    ))
    .into_response()
}

fn field_is_masked(card: &Value, field: &str) -> bool {
    card.get("masked")
        .and_then(Value::as_array)
        .map(|masked| masked.iter().any(|m| m.as_str() == Some(field)))
        .unwrap_or(false)
}

fn card_markup(session: &Session, card: &Value) -> Markup {
    let id = card.get("id").and_then(Value::as_str).unwrap_or("");
    let site = card.get("site").and_then(Value::as_str).unwrap_or("");
    let kind = card.get("kind").and_then(Value::as_str).unwrap_or("login");
    let note = card.get("note").and_then(Value::as_str).unwrap_or("");
    let asked_by = card.get("asked_by").and_then(Value::as_str).unwrap_or("");
    let fields: Vec<String> = card
        .get("fields")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let options: Vec<String> = card
        .get("options")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let submit = card.get("submit").and_then(Value::as_str).unwrap_or("Send");
    let clarify = kind == "clarify" && !options.is_empty();

    html! {
        section class="card" {
            h2 { (site) }
            p { (note) }
            p class="meta" {
                @if asked_by.is_empty() { "asked by a bot" } @else { "asked by " (asked_by) }
                " · " (kind)
            }
            form method="post" action={ "/app/cards/" (id) "/answer" } {
                input type="hidden" name="_csrf" value=(session.csrf);
                @if clarify {
                    div class="row" {
                        @for option in &options {
                            button type="submit" name=(fields.first().cloned().unwrap_or_else(|| "choice".to_string())) value=(option) { (option) }
                        }
                    }
                } @else {
                    @for field in &fields {
                        label class="field" {
                            span { (field) }
                            @if field_is_masked(card, field) {
                                input type="password" name={ "field:" (field) } autocomplete="off" required;
                            } @else {
                                input type="text" name={ "field:" (field) } autocomplete="off" required;
                            }
                        }
                    }
                    div class="row" {
                        button type="submit" { (submit) }
                        button type="submit" class="ghost" formaction={ "/app/cards/" (id) "/cancel" } formnovalidate { "Dismiss" }
                    }
                }
            }
        }
    }
}

async fn card_answer(
    State(web): State<Arc<Web>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Anonymous => return forbidden("Sign in to answer."),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    let card = match credentials::one(&web.app, &id) {
        Ok(card) => card,
        Err((status, message)) => return fail(status, &message),
    };
    let fields: Vec<String> = card
        .get("fields")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let mut values = Map::new();
    for field in &fields {
        let value = form
            .get(field)
            .or_else(|| form.get(&format!("field:{field}")))
            .map(|v| v.trim().to_string())
            .unwrap_or_default();
        if !value.is_empty() {
            values.insert(field.clone(), json!(value));
        }
    }
    if values.is_empty() {
        return problem("Nothing was filled in.");
    }
    match credentials::answer(&web.app, &session.device, &id, values) {
        Ok(_) => Redirect::to("/app/cards").into_response(),
        Err((status, message)) => fail(status, &message),
    }
}

async fn card_cancel(
    State(web): State<Arc<Web>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Anonymous => return forbidden("Sign in to answer."),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    match credentials::cancel(&web.app, &session.device, &id) {
        Ok(_) => Redirect::to("/app/cards").into_response(),
        Err((status, message)) => fail(status, &message),
    }
}

// ---------------------------------------------------------------------------------------------
// Assets
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// Providers — the host's harness login, one per driver
// ---------------------------------------------------------------------------------------------

/// The provider ids a picker offers. Not an allowlist: the text field beside the picker takes any
/// slug, because opencode supports providers this build has never heard of and refusing a new one
/// would be the wrong trade. The route checks the *shape*, never membership.
const PROVIDERS: &[&str] = &[
    "anthropic",
    "openai",
    "google",
    "github-copilot",
    "openrouter",
    "xai",
    "deepseek",
    "groq",
    "mistral",
    "azure",
    // A real `opencode` provider id. The list is a convenience, not a gate: the select beside the
    // text field only saves what the typed id wins to, and any slug opencode accepts is stored.
    "opencode-go",
];

/// `GET /app/providers` — the host's logins, as masks, with the form that adds one.
async fn providers_page(State(web): State<Arc<Web>>, headers: HeaderMap) -> Response {
    let session = page_or_login!(&web, &headers, "%2Fapp%2Fproviders");
    providers_page_body(&web, &session, None)
}

fn providers_page_body(web: &Web, session: &Session, notice: Option<(StatusCode, String)>) -> Response {
    let path_env = std::env::var_os("PATH");
    let drivers = crate::harness::credentials::list(&web.home, path_env.as_deref()).unwrap_or_default();
    let writable: Vec<_> = drivers.iter().filter(|d| d.supported).collect();
    let status = notice.as_ref().map(|(status, _)| *status).unwrap_or(StatusCode::OK);
    let body = Html(shell(
        web,
        session,
        "Providers",
        None,
        Section::Providers,
        html! {
            div class="topbar" {
                h1 { "Providers" }
                span class="spacer" {}
            }
            div class="page" {
                @if let Some((status, message)) = &notice {
                    @if status.is_success() {
                        div class="notice" { (message) }
                    } @else {
                        div class="notice bad" { (message) }
                    }
                }
                section class="card" {
                    h2 { "The harness login" }
                    p class="meta" {
                        "One login per harness for this whole host — the single "
                        code { "opencode" } " account every bot uses. It is written where the CLI "
                        "reads it, owner-only, and it is never shown again: this page and the apps "
                        "only ever see a mask."
                    }
                    @if writable.is_empty() {
                        div class="notice bad" {
                            "No harness on this host has a login file this build knows how to write."
                        }
                    } @else {
                        form method="post" action="/app/providers" autocomplete="off" {
                            input type="hidden" name="_csrf" value=(session.csrf);
                            label class="field" {
                                span { "Harness" }
                                select name="driver" {
                                    @for driver in &writable {
                                        option value=(driver.driver) {
                                            (driver.display_name)
                                            @if !driver.installed { " (not installed)" }
                                        }
                                    }
                                }
                            }
                            label class="field" {
                                span { "Provider" }
                                select name="provider" {
                                    @for id in PROVIDERS {
                                        option value=(id) { (id) }
                                    }
                                    option value="" { "Other — type it below" }
                                }
                            }
                            label class="field" {
                                span { "Or the provider id" }
                                input type="text" name="provider_other" autocomplete="off"
                                      spellcheck="false" placeholder="any provider slug, e.g. zhipu";
                            }
                            label class="field" {
                                span { "API key" }
                                // The only place the value exists in this page: a password field,
                                // posted once, never echoed into the markup.
                                input type="password" name="key" required autocomplete="new-password"
                                      spellcheck="false" placeholder="sk-…";
                            }
                            label class="field" {
                                span { "Label (optional)" }
                                input type="text" name="label" autocomplete="off"
                                      placeholder="e.g. team key";
                            }
                            button type="submit" { "Save login" }
                        }
                    }
                }
                @for driver in &drivers {
                    section class="card" {
                        h2 { (driver.display_name) }
                        p class="meta" {
                            code { (driver.driver) }
                            " · "
                            @if driver.installed { "installed" } @else { "not installed on this host" }
                            " · file " code { (driver.path) }
                        }
                        @if !driver.supported {
                            p class="meta" {
                                "This harness reads no credential file this build knows about, so
                                 there is nowhere to put a login. Configure it with its own CLI."
                            }
                        } @else if driver.providers.is_empty() {
                            p class="meta" { "No login stored for this harness yet." }
                        } @else {
                            table {
                                thead { tr { th { "Provider" } th { "Key" } th { "Label" } th {} } }
                                tbody {
                                    @for entry in &driver.providers {
                                        tr {
                                            td class="mono" { (entry.provider) }
                                            td class="mono" { (entry.mask) }
                                            td class="meta" { (entry.label.as_deref().unwrap_or("")) }
                                            td {
                                                form method="post" action="/app/providers/delete" class="inline" {
                                                    input type="hidden" name="_csrf" value=(session.csrf);
                                                    input type="hidden" name="driver" value=(driver.driver);
                                                    input type="hidden" name="provider" value=(entry.provider);
                                                    button type="submit" class="signout" { "Remove" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
    ));
    (status, body).into_response()
}

/// `POST /app/providers` — the form. Same implementation the API calls, so the page cannot accept a
/// provider the route refuses, and the check after the write is the same check the apps see.
async fn set_provider(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(&web, &headers, "%2Fapp%2Fproviders");
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    let driver_id = form.get("driver").map(|s| s.trim()).unwrap_or("");
    let typed = form.get("provider_other").map(|s| s.trim()).unwrap_or("");
    let picked = form.get("provider").map(|s| s.trim()).unwrap_or("");
    let provider = if typed.is_empty() { picked } else { typed };
    let key = form.get("key").map(String::as_str).unwrap_or("");
    let label = form.get("label").map(|s| s.trim()).filter(|s| !s.is_empty());

    if key.is_empty() {
        return providers_page_body(
            &web,
            &session,
            Some((StatusCode::UNPROCESSABLE_ENTITY, "The key was empty; nothing was changed.".to_string())),
        );
    }

    let entry = match crate::harness::credentials::set(
        &web.home,
        driver_id,
        provider,
        key,
        label,
        false,
    ) {
        Ok(entry) => entry,
        Err(error) => {
            web.audit(&session, "harness.credential_set", driver_id, "refused", provider);
            return providers_page_body(
                &web,
                &session,
                Some((StatusCode::from_u16(error.status).unwrap_or(StatusCode::BAD_REQUEST), error.message)),
            );
        }
    };
    web.audit(&session, "harness.credential_set", driver_id, "stored", &entry.provider);

    // The driver's own check, the same one the JSON route runs: "saved" is not "accepted".
    let check = match crate::harness::credentials::driver(driver_id) {
        Ok(driver) => crate::harness::credentials::verify(&web.home, driver).await,
        Err(error) => crate::harness::credentials::Check {
            ran: false,
            ok: false,
            message: error.message,
        },
    };
    let message = format!(
        "{}: saved {} for {} ({}). {}",
        driver_id,
        entry.provider,
        if label.is_some() { "with a label" } else { "without a label" },
        entry.mask,
        check.message
    );
    providers_page_body(&web, &session, Some((StatusCode::OK, message)))
}

/// `POST /app/providers/delete` — remove one provider's login. A form, because the web app has no
/// inline script and a delete must be a press with the session's CSRF token, like every other write.
async fn delete_provider(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(&web, &headers, "%2Fapp%2Fproviders");
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    let driver_id = form.get("driver").map(|s| s.trim()).unwrap_or("");
    let provider = form.get("provider").map(|s| s.trim()).unwrap_or("");
    match crate::harness::credentials::remove(&web.home, driver_id, Some(provider)) {
        Ok(removed) if removed > 0 => {
            web.audit(&session, "harness.credential_removed", driver_id, "removed", provider);
            providers_page_body(
                &web,
                &session,
                Some((StatusCode::OK, format!("Removed {provider} from {driver_id}."))),
            )
        }
        Ok(_) => providers_page_body(
            &web,
            &session,
            Some((StatusCode::NOT_FOUND, format!("{driver_id} holds no login for {provider}."))),
        ),
        Err(error) => {
            web.audit(&session, "harness.credential_removed", driver_id, "refused", provider);
            providers_page_body(
                &web,
                &session,
                Some((StatusCode::from_u16(error.status).unwrap_or(StatusCode::BAD_REQUEST), error.message)),
            )
        }
    }
}

async fn asset(Path(file): Path<String>) -> Response {
    let (body, mime) = match assets::get(&file) {
        Some(found) => found,
        None => return (StatusCode::NOT_FOUND, "no such asset").into_response(),
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime.to_string()),
            // The URL carries the crate version (`?v=`), so a build's asset never changes under it.
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable".to_string()),
        ],
        body,
    )
        .into_response()
}

// ---------------------------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------------------------

/// Which of the destinations is the current one. Passed by the handler, never guessed from a URL, so
/// a page cannot light the wrong row.
#[derive(Clone, Copy, PartialEq)]
enum Section {
    Bots,
    Requests,
    /// The host's harness logins — one per driver, for every bot. Host-level like `Requests`, and
    /// deliberately not inside a bot's page: the credential is not a bot's.
    Providers,
    /// Where this browser's session, the host's address and the notification preference live.
    Settings,
}

/// One row of the roster, resolved once per page: the name, the last thing said and when, and how
/// much arrived since the reader last had it open. The same four facts the Mac's sidebar row draws.
struct RosterItem {
    id: String,
    title: String,
    preview: String,
    at: f64,
    unread: usize,
    live: bool,
}

fn roster(web: &Web, active: Option<&str>) -> Vec<RosterItem> {
    bots(web)
        .into_iter()
        .map(|row| {
            let preview = web.transcript.preview(&row.id);
            let title = web.transcript.title(&row.id).unwrap_or_else(|| row.id.clone());
            RosterItem {
                unread: if active == Some(row.id.as_str()) { 0 } else { web.transcript.unread(&row.id) },
                title,
                preview: preview.as_ref().map(|(text, _)| text.clone()).unwrap_or_else(|| {
                    if row.harness == "—" { "no harness".to_string() } else { row.harness.clone() }
                }),
                at: preview.map(|(_, at)| at).unwrap_or(0.0),
                live: row.live,
                id: row.id,
            }
        })
        .collect()
}

/// A timestamp the way a roster reads it: `now`, `4m`, `3h`, `2d`. Nothing longer is a relative
/// time any more, so a week-old row says the date the record carries instead.
fn relative(at: f64) -> String {
    if at <= 0.0 {
        return String::new();
    }
    let delta = (store::now() - at).max(0.0);
    if delta < 60.0 {
        "now".to_string()
    } else if delta < 3600.0 {
        format!("{}m", (delta / 60.0) as i64)
    } else if delta < 86_400.0 {
        format!("{}h", (delta / 3600.0) as i64)
    } else if delta < 7.0 * 86_400.0 {
        format!("{}d", (delta / 86_400.0) as i64)
    } else {
        format!("{}w", (delta / (7.0 * 86_400.0)) as i64)
    }
}

/// The bot's face: a dune silhouette and two ember eyes — the brand's one shape, and the eyes are
/// the status light (`docs/brand/brand.md`). Four silhouettes and six sand-family tints, picked by
/// the bot's id so a bot keeps one face for the life of the host. Drawn as SVG on the server, so
/// there is no icon font, no sprite sheet and no second origin.
const DUNE_SHAPES: [&str; 4] = [
    "M4 31c5-12 9-19 16-19s11 8 16 19z",
    "M3 30c5-7 8-19 15-19s8 10 12 14c3 3 5 4 7 5z",
    "M4 32c4-5 8-10 12-10s6 4 8 1c3-5 7-9 12-10v19z",
    "M5 31c6 0 7-10 12-10 3 0 3 5 7 5s5-7 10-7v12z",
];
const DUNE_TINTS: [&str; 6] = ["#E3B77F", "#F8E3C0", "#B87A44", "#F0904A", "#E07A3F", "#F5EFE6"];

fn pick(value: &str, count: usize) -> usize {
    // FNV-1a: stable across builds and hosts, which a `DefaultHasher` is not.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in value.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    (hash % count as u64) as usize
}

/// `idle` ember, `running` hotter, `needsYou` blocked, `done` pale — the eyes say the state.
fn eye_colour(state: &str) -> &'static str {
    match state {
        "running" => "#F0904A",
        "needsYou" => "#C0392B",
        "done" => "#F8E3C0",
        _ => "#E07A3F",
    }
}

fn face(bot: &str, state: &str, size: u32) -> Markup {
    let shape = DUNE_SHAPES[pick(bot, DUNE_SHAPES.len())];
    let tint = DUNE_TINTS[pick(&format!("tint{bot}"), DUNE_TINTS.len())];
    let eyes = eye_colour(state);
    // `path {}` and not `path;`: maud only writes a void tag for HTML void elements, and SVG's
    // `path` is not one — a bare `path;` would open a node and nest the eyes inside it.
    html! {
        svg class="face" viewBox="0 0 40 40" width=(size) height=(size) aria-hidden="true" focusable="false" {
            path d=(shape) fill=(tint) {}
            circle cx="16" cy="25.5" r="1.6" fill=(eyes) {}
            circle cx="24" cy="25.5" r="1.6" fill=(eyes) {}
        }
    }
}

/// The icon set, inline: the CSP allows no icon font and no other origin. Every glyph is a path in
/// the control's own colour, so hover states come from `currentColor`.
const ICON_SEARCH: &str = r#"<svg class="glyph" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5L21 21"/></svg>"#;
const ICON_GEAR: &str = r#"<svg class="glyph" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="3.2"/><path d="M12 2.8v2.4M12 18.8v2.4M4.5 4.5l1.7 1.7M17.8 17.8l1.7 1.7M2.8 12h2.4M18.8 12h2.4M4.5 19.5l1.7-1.7M17.8 6.2l1.7-1.7"/></svg>"#;
const ICON_KEY: &str = r#"<svg class="glyph" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><circle cx="8" cy="8" r="4"/><path d="M11 11l9 9M17 17l2-2M14 14l2-2"/></svg>"#;
const ICON_INBOX: &str = r#"<svg class="glyph" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 13l3-8h12l3 8v6H3z"/><path d="M3 13h5l1.5 2.5h5L16 13h5"/></svg>"#;
const ICON_SEND: &str = r#"<svg class="glyph" viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 19V5M6 11l6-6 6 6"/></svg>"#;
const ICON_PLUS: &str = r#"<svg class="glyph" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>"#;
const ICON_MIC: &str = r#"<svg class="glyph" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5.5 11.5a6.5 6.5 0 0013 0M12 18v3"/></svg>"#;
const ICON_STOP: &str = r#"<svg class="glyph" viewBox="0 0 24 24" width="15" height="15" fill="currentColor" aria-hidden="true"><rect x="7" y="7" width="10" height="10" rx="2.2"/></svg>"#;
const ICON_BACK: &str = r#"<svg class="glyph" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14.5 5.5L8 12l6.5 6.5"/></svg>"#;

/// The rail: a face and a name per bot, the two sections that matter, and the host's own doors at
/// the floor. The Mac's sidebar, in HTML — one list, one search field, one sign-out.
fn nav(web: &Web, session: &Session, active: Option<&str>, section: Section) -> Markup {
    let rows = roster(web, active);
    let waiting = credentials::pending(&web.app).len();
    html! {
        aside class="sidebar" id="sidebar" aria-label="Bots and host" {
            div class="sidebrand" {
                img class="mark" src="/app/assets/mark.svg" alt="" width="26" height="26";
                span class="wordmark" { "Dunebot" }
                span class="hostchip" title="this host" { (truncate(&session.device, 10)) }
            }
            nav class="roster" aria-label="Bots" {
                p class="sect" { "BOTS" }
                @if rows.is_empty() {
                    p class="rosterempty" { "No bots on this host yet." }
                }
                @for row in &rows {
                    a class="botrow" href={ "/app/bots/" (row.id) }
                      aria-current=(if active == Some(row.id.as_str()) { "page" } else { "false" })
                      aria-label=(format!("{}, {}{}", row.title,
                          if row.unread > 0 { format!("{}, ", row.unread) } else { String::new() },
                          if row.preview.is_empty() { "no messages yet" } else { &row.preview })) {
                        span class="facewrap" {
                            (face(&row.id, if row.live { "running" } else { "idle" }, 38))
                            @if row.unread > 0 {
                                span class="count" { (if row.unread > 9 { "9+".to_string() } else { row.unread.to_string() }) }
                            }
                        }
                        span class="rowtext" {
                            span class="rowtop" {
                                span class="rowname" { (row.title) }
                                @if !row.live && row.at > 0.0 {
                                    time class="rowtime" datetime=(iso(row.at)) data-at=(format!("{}", row.at.floor() as i64)) { (relative(row.at)) }
                                }
                            }
                            span class="rowpreview" { (row.preview) }
                        }
                        @if row.live {
                            span class="dot live" title="answering" {}
                        } @else if row.unread > 0 {
                            span class="dot unread" title="unread" {}
                        }
                    }
                }
                @if waiting > 0 {
                    p class="sect" { "WAITING" }
                    a class="botrow waiting" href="/app/cards" {
                        span class="facewrap" { span class="waiticon" { (maud::PreEscaped(ICON_INBOX)) } }
                        span class="rowtext" {
                            span class="rowtop" { span class="rowname" { "Requests" } }
                            span class="rowpreview" {
                                (waiting) " waiting for you"
                            }
                        }
                        span class="dot needsyou" {}
                    }
                }
            }
            div class="sidefoot" {
                form class="search" method="get" action="/app/search" role="search" {
                    label class="searchbox" {
                        span class="searchicon" { (maud::PreEscaped(ICON_SEARCH)) }
                        input type="search" name="q" placeholder="Search" aria-label="Search bots and messages"
                              autocomplete="off" id="search-input";
                    }
                }
                div class="footrow" {
                    a class="footbtn" href="/app/settings" aria-current=(if section == Section::Settings { "page" } else { "false" })
                      title="Settings" { (maud::PreEscaped(ICON_GEAR)) span { "Settings" } }
                    a class="footbtn" href="/app/providers" aria-current=(if section == Section::Providers { "page" } else { "false" })
                      title="Providers" { (maud::PreEscaped(ICON_KEY)) span { "Providers" } }
                    a class="footbtn" href="/app/cards" aria-current=(if section == Section::Requests { "page" } else { "false" })
                      title="Requests" {
                        (maud::PreEscaped(ICON_INBOX)) span { "Requests" }
                        @if waiting > 0 { span class="count" { (waiting) } }
                    }
                }
                form method="post" action="/app/logout" class="inline signoutform" {
                    input type="hidden" name="_csrf" value=(session.csrf);
                    button type="submit" class="signout" { "Sign out" }
                }
            }
        }
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` — the machine-readable half of a stamp.
fn iso(at: f64) -> String {
    match broken_down(at) {
        Some((year, month, day, hour, minute, second)) => {
            format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
        }
        None => String::new(),
    }
}

fn truncate(value: &str, len: usize) -> String {
    value.chars().take(len).collect()
}

/// `YYYY-MM-DD HH:MM` in UTC, from the epoch seconds a record stores. Hand-rolled for the same
/// reason the QR is: a date-formatting crate is a dependency for arithmetic that fits in twenty
/// lines.
pub fn stamp(at: f64) -> String {
    match broken_down(at) {
        Some((year, month, day, hour, minute, _)) => {
            format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
        }
        None => "—".to_string(),
    }
}

/// A stamp as the page carries it: the server's UTC reading, plus `data-at` (the stored epoch
/// seconds) and `datetime` (the same value in ISO 8601) so the script can rewrite the visible text
/// in the reader's own zone without losing what the record actually says. With script off, or
/// before it runs, the text says UTC and is telling the truth.
fn stamp_markup(at: f64) -> Markup {
    match broken_down(at) {
        Some((year, month, day, hour, minute, second)) => {
            let iso = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z");
            html! {
                time class="stamp" datetime=(iso) data-at=(format!("{}", at.floor() as i64)) {
                    (stamp(at)) " UTC"
                }
            }
        }
        None => html! { span class="stamp" { "—" } },
    }
}

/// `(year, month, day, hour, minute, second)` in UTC for an epoch reading, or `None` for the zero
/// a record carries when it was never stamped.
fn broken_down(at: f64) -> Option<(i64, u32, u32, i64, i64, i64)> {
    if at <= 0.0 {
        return None;
    }
    let seconds = at.floor() as i64;
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    Some((year, month, day, rem / 3600, (rem % 3600) / 60, rem % 60))
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 to a proleptic Gregorian date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn shell(web: &Web, session: &Session, title: &str, active: Option<&str>, section: Section, body: Markup) -> String {
    let markup = html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover";
                meta name="color-scheme" content="dark";
                title { (title) " · Dunebot" }
                link rel="icon" type="image/svg+xml" href="/app/assets/mark.svg";
                link rel="stylesheet" href={ "/app/assets/app.css?v=" (env!("CARGO_PKG_VERSION")) };
                script src={ "/app/assets/app.js?v=" (env!("CARGO_PKG_VERSION")) } defer {}
            }
            body {
                // Which pane a narrow screen shows. The Mac narrows to the conversation and keeps
                // its sidebar one gesture away; here the roster is the index and the conversation
                // is what you opened, so the flag is the conversation's existence.
                div class="shell" data-pane=(if active.is_some() { "chat" } else { "roster" }) {
                    (nav(web, session, active, section))
                    main class="main" { (body) }
                }
            }
        }
    };
    markup.into_string()
}

fn shell_plain(title: &str, body: Markup) -> String {
    shell_plain_with(title, None, body)
}

fn shell_plain_with(title: &str, _active: Option<&str>, body: Markup) -> String {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover";
                meta name="color-scheme" content="dark";
                title { (title) " · Dunebot" }
                link rel="icon" type="image/svg+xml" href="/app/assets/mark.svg";
                link rel="stylesheet" href={ "/app/assets/app.css?v=" (env!("CARGO_PKG_VERSION")) };
                script src={ "/app/assets/app.js?v=" (env!("CARGO_PKG_VERSION")) } defer {}
            }
            body {
                div class="login" { (body) }
            }
        }
    }
    .into_string()
}

fn not_found(message: &str) -> Response {
    fail(StatusCode::NOT_FOUND, message)
}

fn problem(message: &str) -> Response {
    fail(StatusCode::BAD_REQUEST, message)
}

fn fail(status: StatusCode, message: &str) -> Response {
    (
        status,
        Html(shell_plain(
            "Not available",
            html! {
                section class="card" {
                    h1 class="title" { "Not available" }
                    div class="notice bad" { (message) }
                    p { a href="/app/bots" { "Back to bots" } }
                }
            },
        )),
    )
        .into_response()
}
