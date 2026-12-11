//! The web app: the same product in a browser, served by `duned` itself.
//!
//! Everything here is compiled into the daemon. There is no build step in the image beyond
//! `cargo build`, no `node_modules`, no template file read at run time, and no request to any host
//! but the one that served the page: `maud` expands the markup at compile time and the CSS, JS and
//! mark are `include_str!`-embedded, served from `/app/assets/…` by this process.
//!
//! ## Shape
//!
//! * `/` redirects to `/app`; `/app` to the first bot's conversation — the first row the rail draws,
//!   which is where the Mac opens too — or to `/app/bots` (the create form) when this host has no
//!   bots. A signed-out visitor still gets the login page.
//! * A **session** is a cookie this process minted after a username + password sign-in
//!   (`POST /v1/account/login`, the same handler the apps use). Pairing codes are gone: an old
//!   `?code=` link lands on the sign-in page with a sentence saying so, and nothing redeems it.
//! * Every state-changing form carries the session's CSRF token and is refused without it.
//! * A turn runs in this process (`harness::run_turn_with`) and streams to the page over SSE. A
//!   permission request becomes a real form; the turn waits for the answer.
//!
//! ## What is deliberately not here
//!
//! Read `docs/WEB-APP.md`. The short version: this slice talks to the **harness** path, not the
//! engine's JSON-RPC session protocol — and its conversation is the harness transcript
//! (`harness_messages`), the same rows `GET /v1/bots/{bot}/messages` serves the Mac and iOS apps and
//! the same ones a turn writes, so one bot has one history whichever screen it is opened on. It
//! answers the *harness's* owner requests (`ask_owner` — approval, clarify, secret, sudo,
//! vault.code, terminal.read) through the shared `harness::owner::OwnerHub`; the engine's own server
//! requests never reach it, because it is not on the relay.

mod assets;
/// The stylesheet and scripts an operator may replace from `<home>/web/` on a running host.
/// See `overrides.rs`.
mod overrides;
/// The bot's computer in the browser. See `computer.rs`.
mod computer;
/// What a new bot starts from — the host's one default. See `defaults.rs`.
mod defaults;
/// The host's own file store, in the browser. See `files.rs`.
mod files;
/// The owner's categories, created and rearranged in the browser. See `categories.rs`.
mod categories;
/// The host's own scheduled prompts, per bot and host-wide. See `routines.rs`.
mod routines;
/// One bot's skills: list, install a bundled one, remove an installed one. See `skills.rs`.
mod skills;
/// One bot's MCP servers. See `mcp.rs`.
mod mcp;
/// The bot's library in the browser. See `library.rs`.
mod library;
/// Group chats in the browser: the rail's section, a room's conversation, and its three writes.
mod rooms;
mod markdown;
mod migrate;
mod face;
/// The harness version board and its one update verb, on the harness-login page. See
/// `harness_update.rs`.
mod harness_update;
mod panel;
mod pins;
mod rail;
mod roster;
mod search;
mod setup;
mod theme;
mod store;
mod turn;

use crate::credentials;
use crate::harness::binding;
use crate::routes::AppState;
use axum::extract::{ConnectInfo, Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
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
    pub shelf: store::Shelf,
    /// The stylesheet and the two scripts as this host serves them: the compiled copy unless an
    /// operator put a replacement under `<home>/web/`. Read per request, so replacing the file and
    /// refreshing the page is the whole workflow. See `overrides.rs`.
    pub overrides: overrides::Overrides,
    /// The rooms a send is being fanned out for right now, so the page follows the log instead of
    /// waiting on a request that can take most of a minute. See `rooms.rs`.
    pub room_sends: rooms::RoomSends,
    /// What this process is allowed to believe about the tailnet sidecar (`crate::setup::Tailnet`).
    /// Read once at boot from the environment and never re-derived: it describes the deployment this
    /// process is running in, not a setting anyone can change from a page.
    pub tailnet: crate::setup::Tailnet,
    /// One writer at a time through the first-boot wizard. Two tabs pressing Create must not both
    /// see "no users" and both insert.
    pub first_boot: Mutex<()>,
}

impl Web {
    pub fn new(app: Arc<AppState>, home: PathBuf) -> Arc<Self> {
        Self::new_with_tailnet(app, home, crate::setup::Tailnet::from_env())
    }

    /// The same app around a stated reading of the environment, so a test can describe the
    /// deployment it is testing instead of mutating the process's own environment (which would race
    /// every other test in the binary).
    pub fn new_with_tailnet(
        app: Arc<AppState>,
        home: PathBuf,
        tailnet: crate::setup::Tailnet,
    ) -> Arc<Self> {
        // What the volume offers for the stylesheet and the scripts, read once here. A host with no
        // `<home>/web` answers exactly the compiled bytes it always did (`overrides.rs`).
        let overrides = overrides::Overrides::in_home(home.clone());
        overrides.warm();
        Arc::new(Self {
            turns: Arc::new(turn::Registry::new(Arc::clone(&app), home.clone())),
            shelf: store::Shelf::in_home(&home),
            overrides,
            room_sends: rooms::RoomSends::default(),
            home,
            app,
            sessions: Mutex::new(HashMap::new()),
            tailnet,
            first_boot: Mutex::new(()),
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

/// Whether this request reached the process over TLS. There is no TLS listener here: the only HTTPS
/// deployment is the trusted proxy in front of it (`tailscale serve`), so its header is believed only
/// when the deployment says a proxy exists. A loopback HTTP request keeps an ordinary cookie — a
/// `Secure` one minted there would never come back and sign-in would loop on itself.
fn secure_transport(tailnet_sidecar: bool, headers: &HeaderMap) -> bool {
    tailnet_sidecar && crate::files::forwarded_proto(headers) == Some("https")
}

fn cookie_header(sid: &str, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!(
        "{COOKIE}={sid}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{secure}",
        SESSION_TTL_SECONDS as u64
    )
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
        .route("/app/bots/{bot}/send", post(send))
        .route("/app/bots/{bot}/stop", post(stop_turn))
        .route("/app/bots/{bot}/react", post(react))
        // The composer's model picker. A form post, not a script: the page's CSP allows no inline
        // handler, and a picker that works with the browser's own controls is one fewer thing that
        // can fail. The refusal is the same sentence `PATCH /v1/bots/{bot}` answers with.
        .route("/app/bots/{bot}/model", post(set_model))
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
        // The version board the harness-login cards draw, and the install its Update button starts.
        // A browser has a session, not a device bearer, so these are the `/v1/harness` routes behind
        // the page's own gate; `harness_update.rs` says why the work is shared rather than copied.
        .route("/app/harness", get(harness_update::board))
        .route(
            "/app/harness/{driver}/update",
            post(harness_update::start),
        )
        .route(
            "/app/harness/{driver}/update/{job}",
            get(harness_update::job),
        )
        // The two integration keys, on the same page as the harness logins: one form to set, one
        // press to remove. The value is posted once and never written back into the markup.
        .route("/app/integrations/{name}", post(set_integration_key))
        .route("/app/integrations/{name}/delete", post(delete_integration_key))
        .route("/app/cards", get(cards_page))
        .route("/app/cards/{id}/answer", post(card_answer))
        .route("/app/cards/{id}/cancel", post(card_cancel))
        // A card a bot wrote beside its transcript, for the page's own renderer. The apps fetch
        // `GET /v1/cards/{id}?session=…` with a device ticket; a browser has a cookie and a bot
        // name, so this is the same document behind the same gate, resolved by bot instead of by
        // session (`cards::read_for_bot` runs the identical guards).
        .route("/app/bots/{bot}/cards/{id}", get(card_json))
        // The first-boot wizard. Both verbs answer 404 the moment a user exists; while none does,
        // every `/app` page redirects here (`gate`).
        .route("/setup", get(setup::page).post(setup::submit))
        // What setup recorded: the mode this host runs, and the only control that may rewrite it.
        .route("/app/settings", get(setup::settings_page))
        .route("/app/settings/exposure", post(setup::save_exposure))
        .route("/app/settings/public-url", post(setup::save_public_url))
        .route("/app/settings/name", post(setup::save_name))
        // A palette is a browser's preference, not a host setting: this writes a cookie and nothing
        // else, so two browsers on one host can wear two themes.
        .route("/app/settings/theme", post(setup::save_theme))
        // The five BOTS rows Settings used to draw disabled. Each page writes through the host's own
        // implementation: the defaults document the Mac's "What a new bot starts from" pane edits,
        // `categories.rs`'s four verbs, `routines_host`'s three handlers, `bot_skills`'s folder and
        // `bot_mcp`'s record. See `web/defaults.rs`, `web/categories.rs`, `web/routines.rs`,
        // `web/skills.rs` and `web/mcp.rs`.
        .route("/app/defaults", get(defaults::page))
        .route("/app/defaults/soul", post(defaults::save_soul))
        .route("/app/files", get(files::page))
        .route("/app/files/delete", get(files::confirm).post(files::delete))
        .route("/app/categories", get(categories::page).post(categories::create))
        .route("/app/categories/rename", post(categories::rename))
        .route("/app/categories/delete", post(categories::delete))
        // One slot at a time, rewritten whole by `categories::reorder` — the same verb a move in the
        // apps writes, so the two arrangements cannot fork.
        .route("/app/categories/move", post(categories::move_group))
        .route("/app/routines", get(routines::page).post(routines::create))
        .route("/app/routines/update", post(routines::update))
        .route("/app/routines/toggle", post(routines::toggle))
        .route("/app/routines/delete", post(routines::delete))
        .route("/app/bots/{bot}/routines", get(routines::bot_page))
        .route("/app/bots/{bot}/skills", get(skills::page))
        .route("/app/bots/{bot}/skills/install", post(skills::install))
        .route("/app/bots/{bot}/skills/remove", post(skills::remove))
        .route("/app/bots/{bot}/skills/toggle", post(skills::toggle))
        .route("/app/bots/{bot}/mcp", get(mcp::page))
        .route("/app/bots/{bot}/mcp/add", post(mcp::add))
        .route("/app/bots/{bot}/mcp/toggle", post(mcp::toggle))
        .route("/app/bots/{bot}/mcp/remove", post(mcp::remove))
        // The bot's own desktop and its files, in the browser. Both call what the apps already
        // call (`crate::display::*` for the screen, `harness::binding::harness_home` for the files)
        // rather than a second implementation of either. See `web/computer.rs` and
        // `web/library.rs`.
        .route("/app/bots/{bot}/computer", get(computer::page))
        .route("/app/bots/{bot}/computer/start", post(computer::start))
        .route("/app/bots/{bot}/computer/stop", post(computer::stop))
        // The take-over switch and the presses it forwards: the same `POST /v1/display/lease`
        // the Mac's pane calls, so one holder record serves both. See `web/computer.rs`.
        .route("/app/bots/{bot}/computer/lease", post(computer::lease))
        .route("/app/bots/{bot}/computer/input", post(computer::input))
        // The newest frame as an `<img>` source: the page's CSP allows no `data:` URL, so the PNG
        // `display_host::thumbnail` returns is decoded and answered from this origin.
        .route("/app/bots/{bot}/computer/frame", get(computer::frame))
        .route("/app/bots/{bot}/library", get(library::page))
        // The bytes behind the Library's PDF viewer. Same session, same path walk as the listing;
        // only an explicit `.pdf` whose head is one is served, with a fixed type (see `library.rs`).
        .route("/app/bots/{bot}/library/pdf", get(library::pdf))
        // The bot pill's panel: the Mac's rows for one bot, each writing through the host's own
        // implementation. See `web/panel.rs`.
        .route("/app/bots/{bot}/panel", get(panel::page))
        .route("/app/bots/{bot}/panel/persona", post(panel::save_persona))
        .route("/app/bots/{bot}/panel/instructions/{name}", post(panel::save_instruction))
        .route("/app/bots/{bot}/panel/memory/{name}", post(panel::save_memory))
        .route("/app/bots/{bot}/panel/notes", post(panel::save_notes))
        .route("/app/bots/{bot}/panel/skills/{name}", post(panel::toggle_skill))
        .route("/app/bots/{bot}/panel/mcp/{name}", post(panel::toggle_mcp))
        .route("/app/bots/{bot}/panel/mcp/{name}/delete", post(panel::delete_mcp))
        .route("/app/bots/{bot}/panel/category", post(panel::save_category))
        // Search over the host's own message store, across every bot this host serves. The sidebar's
        // floor control is a link here; the page is a plain GET so a query is a link that can be
        // shared and reloaded.
        .route("/app/search", get(search::page))
        // Group chats. The list is in the rail on every page (resolved once by the header layer);
        // these are the room itself, its composer, its two edits, and the stream that tails its log.
        // Every read and write goes through `crate::rooms`'s own value functions, which are the
        // bodies of the `/v1/rooms` routes — a browser cannot create or say something the apps
        // would refuse. See `web/rooms.rs`.
        .route("/app/rooms/new", get(rooms::new_page))
        .route("/app/rooms", post(rooms::create))
        .route("/app/rooms/{room}", get(rooms::page))
        .route("/app/rooms/{room}/send", post(rooms::send))
        .route("/app/rooms/{room}/rename", post(rooms::rename))
        // Two steps, like a bot's delete: a GET asks, a POST with `confirm=delete` answers.
        .route("/app/rooms/{room}/delete", get(rooms::delete_confirm).post(rooms::delete))
        .route("/app/rooms/{room}/events", get(rooms::events))
        // A pin and a fold are this browser's preferences, like the palette: each writes one cookie
        // and nothing else. Both carry the CSRF token, so a cross-site form cannot rewrite them.
        .route("/app/pins", post(set_pin))
        .route("/app/rail", post(set_rail))
        .route("/app/assets/{file}", get(asset))
        // Re-stat the volume overrides and say what is in force, for a deploy script that wants a
        // confirmation instead of a guess. Writes nothing. See `overrides.rs`.
        .route("/v1/web/assets/reload", post(reload_asset_overrides))
        // The layer carries the `Web` itself: the rail's group chats are resolved per page render,
        // and that read belongs beside the palette and the fold, not inside twenty handlers.
        .layer(axum::middleware::from_fn_with_state(Arc::clone(&web), headers_layer))
        .with_state(web)
}

#[cfg(test)]
mod tests;

/// Security headers on every page this app serves. The CSP is the machine-checked version of "no
/// CDN": nothing may load, fetch or post anywhere but this origin. `frame-ancestors 'none'` plus
/// `X-Frame-Options` keeps the conversation out of somebody else's frame.
async fn headers_layer(
    State(web): State<Arc<Web>>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    // The palette this request is answered in, resolved once from the cookie before the handler runs
    // and scoped around it: every page — including the refusals that re-render one — then asks
    // `theme::current()` instead of threading a parameter through twenty builders.
    let theme = theme::chosen(req.headers());
    let pins = pins::chosen(req.headers());
    let folded = rail::chosen(req.headers());
    // Group chats are the same shape of decision: the rail draws them on every page, so the list is
    // resolved here, outside the handler, and carried the way the palette is. The path is read
    // before the request moves, because only a page needs the answer — an asset does not.
    let path = req.uri().path().to_string();
    let mut response = rail::CURRENT
        .scope(
            folded,
            pins::CURRENT.scope(
                pins,
                theme::CURRENT.scope(theme, rooms::with_rooms(&web, &path, next.run(req))),
            ),
        )
        .await;
    let headers = response.headers_mut();
    // A route may narrow these two for a document it is deliberately meant to frame. The Library's
    // PDF viewer is the only such response: it says `frame-ancestors 'self'` and `SAMEORIGIN`, so
    // the Library can embed it while every ordinary page still refuses a frame outright.
    if !headers.contains_key(header::CONTENT_SECURITY_POLICY) {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            header::HeaderValue::from_static(
                // `img-src 'self' https:` and nothing wider: a block may name a real photo, the
                // host refuses any url that is not https (`cards::validate_blocks`), and no other
                // scheme or host reaches this page — no http, no data:, no blob:, no other origin
                // for a script. `frame-src 'self'` is the Library's PDF viewer: a same-origin
                // document the host serves itself, behind the same session, and never a frame from
                // anywhere else.
                "default-src 'none'; img-src 'self' https:; style-src 'self'; script-src 'self'; \
                 connect-src 'self'; form-action 'self'; frame-src 'self'; base-uri 'none'; \
                 frame-ancestors 'none'",
            ),
        );
    }
    if !headers.contains_key("X-Frame-Options") {
        headers.insert("X-Frame-Options", header::HeaderValue::from_static("DENY"));
    }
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
    /// No account exists on this host at all. Every page is the wizard's until setup is done — and
    /// the wizard is the only way in from a browser, so the sign-in page redirects too.
    Unset,
}

fn gate(web: &Web, headers: &HeaderMap) -> Gate {
    match web.session(headers) {
        Some((sid, session)) => Gate::Ok(sid, session),
        // Checked only for an anonymous caller: a host that already has a user pays one COUNT(*)
        // per signed-out request, never per page render.
        None if crate::setup::needs_setup(&web.app.store) => Gate::Unset,
        None => Gate::Anonymous,
    }
}

/// A page. Anonymous callers are redirected, never shown a shell.
macro_rules! page_or_login {
    ($web:expr, $headers:expr, $next:expr) => {
        match gate($web, $headers) {
            Gate::Ok(_sid, session) => session,
            Gate::Unset => return Redirect::to("/setup").into_response(),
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
    /// A link from the retired pairing flow (`/app?code=…`). Accepted only so the login page can say
    /// that pairing is gone; it is never redeemed.
    #[serde(default)]
    code: Option<String>,
    /// Alias for `code`, so a link that calls it a token still gets the sentence rather than a 400.
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    next: Option<String>,
    /// What the login page prints when a sign-in did not work. It is the sentence the route
    /// produced, not a credential, so it is safe in a URL.
    #[serde(default)]
    error: Option<String>,
}

/// Where a signed-in `GET /app` sends the browser.
///
/// The first page after signing in is the owner's work, so it is the first bot's conversation — the
/// same row the rail draws first, because the rail's order is the product's order and a second sort
/// here would land somewhere the sidebar does not point. Two states are still not a chat: a host
/// with no bots belongs on the create form, and a first bot this host cannot open belongs on the
/// roster, with the host's own sentence about why.
enum Landing {
    Chat(String),
    Create,
    /// The first bot's row carries the host's problem sentence; the roster page prints it.
    Unreadable(String),
}

fn landing(roster: &roster::Roster) -> Landing {
    match roster.first() {
        None => Landing::Create,
        Some(row) => match &row.problem {
            Some(reason) => Landing::Unreadable(reason.clone()),
            None => Landing::Chat(row.id.clone()),
        },
    }
}

/// `/app` — the one entry point. There is no code to redeem any more: a link that still carries one
/// is sent to the sign-in page with the one sentence that says where the account comes from.
async fn app_root(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Query(query): Query<EntryQuery>,
) -> Response {
    match gate(&web, &headers) {
        Gate::Ok(_sid, session) => {
            let roster = roster::read(&web).await;
            return match landing(&roster) {
                Landing::Chat(bot) => Redirect::to(&format!("/app/bots/{bot}")).into_response(),
                // No bots at all: the create form is still the right first screen for an empty
                // host, and the rail's + is one tap away on every page after this one.
                Landing::Create => Redirect::to("/app/bots").into_response(),
                // A bot whose conversation cannot be opened must not become the landing page: the
                // roster is drawn instead, carrying the host's own sentence about the bot.
                Landing::Unreadable(reason) => {
                    bot_list_page(&web, &session, Some((StatusCode::OK, reason))).await
                }
            };
        }
        // Nothing is set up: the wizard comes before any sentence about a retired link.
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => {}
    }
    let asked = query.code.or(query.token).map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    match asked {
        Some(_) => {
            let target = format!("/app/login?error={}", urlencoding::encode(crate::pairing::REMOVED));
            Redirect::to(&target).into_response()
        }
        None => Redirect::to("/app/login").into_response(),
    }
}

/// The sign-in page: one card, a username and a password, and — when the host has no account yet —
/// the command that makes one. There is deliberately no pairing card: this is the only way in.
///
/// One function so the page a GET shows and the page a failure re-renders cannot drift — and so
/// there is exactly one place that could ever vary its wording by *why* a sign-in failed. It must
/// not: `accounts::LOGIN_FAILED` is the one sentence for every credential failure.
fn login_form(error: Option<&str>, next: &str) -> Markup {
    html! {
        section class="card" {
            img class="mark" src="/app/assets/mark-blink.svg" alt="" width="56" height="56";
            h1 class="title" { "Dunebot" }
            p class="meta" { "This browser is served by the host itself. Sign in with your username and password." }
            @if let Some(message) = error {
                div class="notice bad" { (message) }
            }
            form method="post" action="/app/login" {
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
            p class="meta" {
                "No account yet? The host's first boot creates it: open " code { "/setup" }
                " on this machine — one screen, and it is never served again. A host with no browser \
                 near it uses " code { "duned user add <name>" }
                " instead. There is no default account and no password to look up."
            }
        }
    }
}

async fn login_page(
    State(web): State<Arc<Web>>,
    Query(query): Query<EntryQuery>,
    headers: HeaderMap,
) -> Response {
    match gate(&web, &headers) {
        Gate::Ok(..) => return Redirect::to("/app/bots").into_response(),
        // The sign-in page redirects too: with no user there is nothing to sign in to, and the
        // wizard is where the first account is made.
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => {}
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
fn signed_in(target: &str, cookie: &str, secure: bool) -> Response {
    let mut response = Redirect::to(target).into_response();
    if let Ok(value) = header::HeaderValue::from_str(&cookie_header(cookie, secure)) {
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
    let next = safe_next(form.get("next").map(String::as_str));
    // The form on the sign-in page cannot create the first owner any more: `/setup` is where that
    // happens, so a direct POST to this route — or an old form still open on it — goes there.
    if crate::setup::needs_setup(&web.app.store) {
        return Redirect::to("/setup").into_response();
    }
    // The same function the JSON route calls (`POST /v1/account/login`), so the page and an API
    // client cannot disagree about throttling, hashing or what a failure says. Pairing codes are
    // gone: there is no other mode to dispatch on.
    let username = form.get("username").map(|s| s.trim()).unwrap_or("");
    let password = form.get("password").map(String::as_str).unwrap_or("");
    let label = form.get("label").map(String::as_str).unwrap_or("Web (browser)");
    // The per-IP counter applies here too: this form is one of the two ways a password is guessed,
    // and a limiter that only watched the JSON route would be the way round it.
    if let Err(retry) = web.app.accounts.ip_gate(&peer.ip().to_string()) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Html(shell_plain_with(
                "Sign in",
                None,
                login_form(
                    Some(&format!(
                        "{} — try again in {retry}s",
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
        Ok(issued) => signed_in(
            &next,
            &issued.token,
            secure_transport(web.tailnet.sidecar, &headers),
        ),
        Err(crate::accounts::LoginError::Credentials) => (
            StatusCode::UNAUTHORIZED,
            Html(shell_plain_with(
                "Sign in",
                None,
                login_form(Some(crate::accounts::LOGIN_FAILED), &next),
            )),
        )
            .into_response(),
        Err(crate::accounts::LoginError::Throttled(retry)) => (
            StatusCode::TOO_MANY_REQUESTS,
            Html(shell_plain_with(
                "Sign in",
                None,
                login_form(
                    Some(&format!(
                        "{} — try again in {retry}s",
                        crate::accounts::LOGIN_THROTTLED
                    )),
                    &next,
                ),
            )),
        )
            .into_response(),
        Err(crate::accounts::LoginError::BadRequest(detail)) => (
            StatusCode::BAD_REQUEST,
            Html(shell_plain_with("Sign in", None, login_form(Some(detail), &next))),
        )
            .into_response(),
    }
}

async fn logout(State(web): State<Arc<Web>>, headers: HeaderMap, Form(form): Form<HashMap<String, String>>) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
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
    /// The warm harness session is loaded — true across an idle gap, so **not** a thinking badge.
    pub live: bool,
    /// A turn is in flight right now: what the row's dot means.
    pub answering: bool,
    /// A binding file exists. Without one the bot still runs the default harness, and the list says
    /// so rather than pretending the default was chosen.
    pub bound: bool,
    pub problem: Option<String>,
    /// The host's group for this bot, written by [`roster::group`] from the categories document it
    /// was handed. `None` is Uncategorized — or a list that has not been grouped (the bots table on
    /// `/app/bots` does not need it).
    pub category: Option<String>,
    /// The last thing this bot said, one line, for the sidebar's second line. Read from the same
    /// transcript the conversation draws — a preview is not a second store.
    pub preview: Option<String>,
    /// When that line was written (the row's own `timestamp`), for the row's stamp.
    pub at: Option<f64>,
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
    push_dir(&web.app.data_home.join("profiles"), &mut ids);
    ids.sort();

    let active = web
        .turns
        .active_bots();
    let warm = crate::harness::warm::Pool::shared();
    ids.iter()
        .map(|id| {
            let bound = web.home.join("bots").join(id).join("harness").join(binding::BINDING_FILE).is_file();
            // The row's second line and its stamp: the newest row of the same transcript the
            // conversation pages (`Store::harness_page`), asked for a handful at a time so an answer
            // still being written — an empty row — is skipped rather than shown as a blank preview.
            let (preview, at) = latest(&web.app.store, id);
            match binding::load(&web.home, id) {
                Ok(bot) => BotRow {
                    id: id.clone(),
                    harness: bot.driver.id.to_string(),
                    // The same rule the roster uses: a model from a harness this bot no longer runs
                    // is not shown, because it is not what will answer.
                    model: crate::model_catalogue::reported_model(
                        &web.home,
                        bot.driver.id,
                        bot.binding.model.as_deref(),
                    ),
                    live: warm.is_warm(id),
                    answering: active.contains(id),
                    bound,
                    problem: None,
                    category: None,
                    preview,
                    at,
                },
                Err(error) => BotRow {
                    id: id.clone(),
                    harness: "—".to_string(),
                    model: None,
                    live: warm.is_warm(id),
                    answering: active.contains(id),
                    bound,
                    problem: Some(error.message),
                    category: None,
                    preview,
                    at,
                },
            }
        })
        .collect()
}

/// The newest words in a bot's current conversation, as one line, and when they were written.
///
/// The reader is `Store::harness_page` — the same one the conversation and `GET /v1/bots/{bot}/messages`
/// use — so a preview cannot describe a conversation the page would not draw. A reply still being
/// written has a row with no text yet; it is skipped, and the last complete line stands.
fn latest(store: &crate::store::Store, bot: &str) -> (Option<String>, Option<f64>) {
    let rows = store.harness_page(bot, None, 8);
    for row in rows.iter().rev() {
        // The prose the bubble would draw, not the raw row: a reply that carries a card has a
        // `::card{…}` line in it, and a row preview is not the place to read that grammar. A message
        // that is only cards has nothing to preview, so the line before it stands.
        let prose = scan_cards(&row.content);
        let line = one_line(prose.prose.trim());
        if line.is_empty() {
            continue;
        }
        return (Some(line), Some(row.timestamp));
    }
    (None, None)
}

/// A preview is one line: the first line of the message, collapsed whitespace, cut at a word where
/// there is one. The cut is done once, here, so the CSS only has to ellipsise what is left.
fn one_line(text: &str) -> String {
    const LIMIT: usize = 160;
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= LIMIT {
        return flat;
    }
    let cut: String = flat.chars().take(LIMIT).collect();
    match cut.rfind(' ') {
        Some(at) if at > LIMIT / 2 => format!("{}…", &cut[..at]),
        _ => format!("{cut}…"),
    }
}

fn find_bot(web: &Web, id: &str) -> Option<BotRow> {
    bots(web).into_iter().find(|b| b.id == id)
}

/// Remove what the browser app kept about a bot that no longer exists: its attachment shelf, the marks
/// beside it, and any legacy conversation log (imported or not). All are keyed by the bot's name and
/// live beside the state directory rather than inside the bot's home, so `bot_admin::delete` calls
/// this after it removes the home. The transcript itself is the daemon's: `bot_admin::delete` removes
/// that with the rest of the bot's rows.
pub(crate) fn forget_bot(home: &FsPath, bot: &str) {
    if !binding::valid_bot_id(bot) {
        return;
    }
    store::Legacy::in_home(home).forget(bot);
    store::Shelf::in_home(home).forget(bot);
}

async fn bot_list(State(web): State<Arc<Web>>, headers: HeaderMap) -> Response {
    let session = page_or_login!(&web, &headers, "%2Fapp%2Fbots");
    bot_list_page(&web, &session, None).await
}

/// The bots page: the roster, the new-bot form, and the way to each bot's delete question.
///
/// The form posts to `POST /app/bots`, which is `bot_admin::create` — the same implementation the
/// API route calls, so the form cannot accept a name or a driver the API refuses.
///
/// A refusal is drawn on this same page with the status the API would have answered: the person is
/// still looking at the form they need to correct.
async fn bot_list_page(web: &Web, session: &Session, notice: Option<(StatusCode, String)>) -> Response {
    let rows = bots(web);
    let drivers = crate::harness::drivers::ids();
    let status = notice.as_ref().map(|(status, _)| *status).unwrap_or(StatusCode::OK);
    let roster = roster::read(web).await;
    let body = Html(shell(
        web,
        session,
        &roster,
        "Bots",
        None,
        Section::Bots,
        html! {
            div class="topbar" {
                h1 { "Bots" }
                span class="spacer" {}
            }
            div class="page" {
                @if let Some((_, message)) = &notice {
                    div class="notice bad" { (message) }
                }
                section class="card" {
                    h2 { "New bot" }
                    p class="meta" {
                        "A name is a directory on this host: lowercase letters, digits, "
                        code { "-" } " and " code { "_" } ", at most 64 characters. Each bot gets its "
                        "own home for its sessions and workspace; the harness login is the host's, "
                        "shared by every bot that runs that driver (see Agent runtimes)."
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
                                        @if row.answering { span class="dot live" title="answering" {} }
                                        @if !row.bound { span class="meta" { " default" } }
                                    }
                                    td class="mono" { (row.harness) }
                                    td class="mono meta" { (row.model.as_deref().unwrap_or("driver default")) }
                                    td {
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
    match crate::bot_admin::create(&web.home, &web.app.data_home, path_env.as_deref(), &new) {
        Ok(_) => Redirect::to("/app/bots").into_response(),
        Err(error) => bot_list_page(&web, &session, Some((error.status, error.detail))).await,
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
    let roster = roster::read(&web).await;
    Html(shell(
        &web,
        &session,
        &roster,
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
                    @if row.answering {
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

/// `POST /app/pins` — pin one bot to the top of this browser's rail, or unpin it.
///
/// The Mac writes `dunebot.pinnedBots.<host>` to `UserDefaults`; this writes `dunebot.pins` as a
/// cookie. Nothing about the host changes, so two browsers on one host can pin different bots — the
/// same rule the palette follows. A bot this host does not serve is refused rather than written into
/// a cookie that would keep naming something absent.
async fn set_pin(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return forbidden("Sign in before pinning a bot."),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    let bot = form.get("bot").map(|s| s.trim()).unwrap_or("");
    if find_bot(&web, bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let pin = form.get("pin").map(String::as_str) == Some("on");
    let pins = pins::chosen(&headers).with(bot, pin);
    let next = safe_next(form.get("next").map(String::as_str));
    let mut response = Redirect::to(&next).into_response();
    if let Ok(value) = header::HeaderValue::from_str(&pins::cookie_header(&pins)) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    web.audit(&session, "web.pin", bot, if pin { "pinned" } else { "unpinned" }, "");
    response
}

/// `POST /app/rail` — fold the rail to a strip of faces, or open it again. A cookie, like the
/// palette: this browser's choice, not this account's.
async fn set_rail(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return forbidden("Sign in before folding the bot list."),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    let folded = form.get("fold").map(String::as_str) == Some(rail::COLLAPSED);
    let next = safe_next(form.get("next").map(String::as_str));
    let mut response = Redirect::to(&next).into_response();
    if let Ok(value) = header::HeaderValue::from_str(&rail::cookie_header(folded)) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    web.audit(
        &session,
        "web.rail",
        "sidebar",
        if folded { "folded" } else { "open" },
        "",
    );
    response
}

// ---------------------------------------------------------------------------------------------
// Conversation
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize)]
struct ConversationQuery {
    /// The oldest row on the page already shown; `?before=<id>` asks for the rows older than it. It is
    /// the transcript's own id — the same cursor `GET /v1/bots/{bot}/messages` returns as `cursor`.
    #[serde(default)]
    before: Option<i64>,
    #[serde(default)]
    turn: Option<String>,
    /// A sentence from a redirect — the host's own refusal of a model change, shown where the
    /// change was made. A query parameter rather than a session flash because a redirect must not
    /// need one: the sentence is the whole message and the page is the only reader.
    #[serde(default)]
    notice: Option<String>,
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
    // The browser's old private log, imported the first time this page is opened and then moved aside
    // (`web/migrate.rs`, which logs what it did). After that this is one `stat`: the file is gone from
    // the name it reads.
    if let migrate::Import::Stalled(why) = migrate::import_once(&web.app.store, &web.home, &bot) {
        eprintln!("web: could not import {bot}'s old conversation: {why}");
    }
    // The conversation, from the store every client reads: `harness_messages` for the bot's current
    // conversation. Not a second reader — this is the one `GET /v1/bots/{bot}/messages` calls.
    let rows = web
        .app
        .store
        .harness_page(&bot, query.before, store::PAGE as i64);
    // Older rows exist when the reader has one older than the oldest row on this page. Asking the
    // same reader for the row before it is cheaper to get right than a second count that can disagree
    // with it — and the row must have words, because a placeholder for an answer still being written
    // is not a page anyone can read.
    let older_before = rows.first().and_then(|first| {
        web.app
            .store
            .harness_page(&bot, Some(first.id), 2)
            .iter()
            .any(|row| !row.content.trim().is_empty())
            .then_some(first.id)
    });
    // The attachment labels this browser recorded for rows it sent (the transcript has no column for
    // them, by design): a chip under a message, as before, without writing anything into the words.
    let labels = web.shelf.labels(&bot);
    // A row with no words yet is an answer still being written — its id is known before its text is —
    // so the live stream draws it and the transcript does not.
    let shown: Vec<&crate::store::HarnessRow> =
        rows.iter().filter(|row| !row.content.trim().is_empty()).collect();
    // Opening a conversation is the moment the next message becomes likely, so the harness behind it
    // is warmed here — spawned, never awaited: a page render must not sit behind an agent boot, and
    // its failure is a log line in the daemon, not an error on a page the owner just opened. A
    // browser refresh that lands twice is free: the pool's own check answers "already warm".
    crate::harness_turn::prewarm_in_background(&web.app, &bot);
    let active = match query.turn.as_deref().and_then(|id| web.turns.get(id)).or_else(|| web.turns.active_turn(&bot)) {
        Some(turn) if !turn.state.lock().unwrap().done => Some(turn),
        _ => None,
    };
    let approvals = active.as_ref().map(|t| t.approvals()).unwrap_or_default();
    let attachment_rows = web.shelf.list(&bot);
    // The model line the composer draws: what this host's driver can run, which entry this bot is
    // pinned to, and what the conversation has spent so far. All three come from the host's own
    // records, so the picker and the counter cannot disagree with a native app on the same bot.
    let driver = crate::model_catalogue::resolve_driver(
        &web.home,
        None,
        Some(&bot),
        std::env::var_os("PATH").as_deref(),
    );
    // A page render never spawns the driver: the registry/config/stub are file reads, and the
    // composer only needs the list. See `catalogue_fast`.
    let catalogue = crate::model_catalogue::catalogue_fast(&web.home, &driver, None);
    // Only a pin that belongs to this bot's driver: the binding can carry a model from a harness it
    // used to run, and the pill must not name a provider that will not answer.
    let current = binding::load(&web.home, &bot)
        .ok()
        .and_then(|bound| {
            crate::model_catalogue::reported_model(
                &web.home,
                bound.driver.id,
                bound.binding.model.as_deref(),
            )
        });
    let conversation_id = current_conversation(&web, &bot);
    let spent = usage_for_page(&web, &bot, &conversation_id);
    // The reactions the host already holds for this conversation, keyed by the apps' message half
    // (`row:<id>`). One read per page, so any device's change is drawn on the next load.
    let reactions: HashMap<String, String> = web
        .app
        .reactions
        .conversation(&bot, &conversation_id)
        .into_iter()
        .map(|entry| (entry.message, entry.emoji))
        .collect();

    let roster = roster::read(&web).await;
    // The bot's face, from the one table the rail already read: the pill and the row must not be two
    // different colours for one bot.
    let faces = face::table(&web.app.store);
    Html(shell(
        &web,
        &session,
        &roster,
        &bot,
        Some(&bot),
        Section::Bots,
        html! {
            // The chat header, as the Mac draws it: a floating pill of face and name, not a bar with
            // a title and a harness chip. The harness stays as the pill's tooltip — a fact about the
            // bot, not a second headline. The pill is the Mac's panel door: on the Mac the whole
            // capsule opens the bot's panel, and here it links to the page with the same rows.
            header class="chat-head" {
                // The pill is the Mac's panel door: the Mac's whole capsule opens the bot's panel,
                // and here it is a link to the page that holds the same rows.
                a class="bot-pill" href={ "/app/bots/" (bot) "/panel" } data-harness=(row.harness)
                  title=(format!("{bot} · {}. Bot panel — model, soul, memory, skills, MCP, notes, category.", row.harness))
                  aria-label=(format!("{bot} · bot panel")) {
                    (face::markup(&bot, &face::for_bot(&faces, &bot), "face"))
                    span class="name" { (bot) }
                }
            }
            // The transcript scrolls inside this region and nothing else does, so a long
            // conversation never moves the composer.
            div class="chat-body" id="chat-body" {
                div class="chat-inner" {
                    @if let Some(problem) = &row.problem {
                        div class="notice bad" { (problem) }
                    }
                    @if let Some(notice) = &query.notice {
                        div class="notice bad" role="alert" { (notice) }
                    }
                    div id="approvals" {
                        @for (key, title, kind, options) in &approvals {
                            (approval_markup(&session, &bot, key, title, kind, options))
                        }
                    }
                    div class="thread" id="thread" data-bot=(bot) data-turn=(active.as_ref().map(|t| t.id.clone()).unwrap_or_default()) {
                        @if older_before.is_some() {
                            div class="older" {
                                a href={ "/app/bots/" (bot) "?before=" (older_before.unwrap()) } { "Older messages" }
                            }
                        }
                        // A row with no words yet is an answer still being written (its id is known
                        // before its text is): the live stream draws it, the transcript does not.
                        @if shown.is_empty() {
                            div class="empty" { p { "No messages yet. Say something." } }
                        }
                        @for row in shown.iter().copied() {
                            @if row.kind == crate::store::KIND_BOT_MESSAGE {
                                (bot_message_markup(&row, &faces))
                            } @else {
                                (message_markup(
                                    &bot,
                                    &row.role,
                                    row.id,
                                    &row.content,
                                    row.timestamp,
                                    labels.get(&row.id).map(Vec::as_slice).unwrap_or(&[]),
                                    reactions.get(&format!("row:{}", row.id)).map(String::as_str),
                                    &session.csrf,
                                ))
                            }
                        }
                        @if active.is_some() {
                            // The answer being written is the same shape as an answer already in
                            // the transcript: no bubble, the body on the reading column, with the
                            // caret the stylesheet puts after it while the stream is open.
                            div class="msg assistant stream" id="stream" {
                                div class="msg-head" { span class="who" { "Answering…" } }
                                div id="stream-status" class="sr-only" role="status" aria-live="polite" aria-atomic="true" {}
                                div class="body" id="stream-bubble" {}
                            }
                        }
                    }
                }
            }
            (composer_markup(
                &session,
                &bot,
                active.is_some(),
                &attachment_rows,
                &catalogue,
                current.as_deref(),
                &spent,
            ))
        },
    ))
    .into_response()
}

/// The composer's controls, inline. The app ships no icon font and the CSP allows no second origin;
/// `currentColor` keeps each glyph in its control's own ink. They are the Mac's own verbs: a plus on
/// the attach ring, a chip on the model pill, an up arrow for send, and the two message actions.
const ATTACH_PLUS: &str = r#"<svg class="glyph" viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>"#;
/// The model pill's small tinted chip: the Mac's `cpu` glyph in its round accent field.
const CHIP: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><rect x="7" y="7" width="10" height="10" rx="2"/><path d="M10 3v4M14 3v4M10 17v4M14 17v4M3 10h4M3 14h4M17 10h4M17 14h4"/></svg>"#;
/// The chevron that says the pill opens something. Part of the pill's one control, never a button.
const CHEVRON: &str = r#"<svg class="chevron" viewBox="0 0 24 24" width="7" height="7" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 9l6 6 6-6"/></svg>"#;
/// Send: the Mac's `arrow.up` in its sand circle.
const SEND: &str = r#"<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 19V5M6 11l6-6 6 6"/></svg>"#;
/// The Stop square. A filled square is the same glyph the Mac and phone composers draw while a
/// turn is running; the button it sits in posts `/app/bots/{bot}/stop`, the bot-addressed route.
const STOP: &str = r#"<svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor" aria-hidden="true"><rect x="6" y="6" width="12" height="12" rx="2"/></svg>"#;
/// Copy, the one action every message has: the clipboard glyph the Mac's menu uses.
pub(crate) const COPY: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V5a2 2 0 0 1 2-2h10"/></svg>"#;
/// Reply: put the message back in the composer, quoted.
const REPLY: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 14L4 9l5-5"/><path d="M4 9h10a6 6 0 0 1 6 6v4"/></svg>"#;
/// React: the Mac's `face.smiling` by another name, at the head of the reaction picker.
const REACT: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M8.5 14.5a4 4 0 0 0 7 0"/><path d="M9 9.5h.01M15 9.5h.01"/></svg>"#;
/// Speak: the Mac's `speaker.wave.2`, swapped for a stop square while this message is being read.
const SPEAK: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 9v6h4l5 4V5L8 9H4z"/><path d="M16 8.5a4.5 4.5 0 0 1 0 7"/><path d="M18.5 6a8 8 0 0 1 0 12"/></svg>"#;
/// The dictation control: the composer's one audio verb on the Mac, a microphone here.
const MIC: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0"/><path d="M12 18v3"/></svg>"#;

/// The six reactions both apps offer, in the same order and with the same names as
/// `ReactionEmoji.basic` — so a reaction means the same thing on the page as on the Mac, and the
/// page never offers one the host's own registry would refuse.
const REACTIONS: [(&str, &str); 6] = [
    ("👍", "Thumbs Up"),
    ("❤️", "Heart"),
    ("😂", "Laughing"),
    ("😮", "Surprised"),
    ("😢", "Sad"),
    ("🎉", "Celebrate"),
];

/// The device name a reaction made here carries, so the Mac and the phone can say who reacted.
const REACTION_BY: &str = "Browser";

/// What the page's counter prints: the gauge (`used` of `window`) and the conversation's totals for
/// the tooltip. No unit conversion in Rust — `count_short` is the one formatter.
#[derive(Clone, Copy)]
struct PageUsage {
    /// The newest turn's occupancy of the model's window — the prompt the engine was handed, from
    /// the same host field the apps read (`usage::gauge_for`). Never the turn's spend and never the
    /// conversation's lifetime sum.
    used: i64,
    /// The model's context window, when the driver states one.
    window: Option<u64>,
    total: i64,
    input: i64,
    output: i64,
}

/// The conversation this page is drawing: the store's current row for the bot, or the same fallback
/// `GET /v1/bots/{bot}/messages` reports as `session_id` before the bot has a conversation row — one
/// name for one conversation, whichever surface asks first. Reactions and the usage gauge both key
/// on it, so there is one implementation rather than two that could disagree.
fn current_conversation(web: &Web, bot: &str) -> String {
    web.app
        .store
        .conversation_current(bot)
        .map(|c| c.id)
        .unwrap_or_else(|| crate::harness_turn::transcript_session(bot))
}

/// The gauge and the totals for one page render.
///
/// `used` and `window` come from [`crate::usage::gauge_for`] — the same function `GET
/// /v1/bots/{bot}/usage` answers with — so the page cannot draw a different number from the REST
/// block the apps read. The numerator is the newest turn's prompt (the context the engine was
/// handed), never the turn's prompt plus its answer and never the conversation's lifetime sum.
/// `window` is the model's own from the driver's registry. A conversation with no turn yet reads
/// `0/<window>`: the numerator is a measured zero, the denominator is still a fact about the model.
fn usage_for_page(web: &Web, bot: &str, conversation_id: &str) -> PageUsage {
    // A conversation the harness turn pipeline owns: its id is the one the transcript records and the
    // one this page's own turns record against, so both halves of the number come from one ledger.
    let by_conversation = web.app.store.usage_for_conversation(conversation_id);
    let conversation = if by_conversation.turns > 0 {
        by_conversation
    } else {
        // Nothing recorded against the current conversation yet (a reset, or a host that has never run
        // a turn for this bot): the bot's own total is a measured fact and a better zero than an
        // invented one.
        web.app.store.usage_for_bot(bot)
    };
    let last = web
        .app
        .store
        .latest_turn_usage(bot, Some(conversation_id))
        .and_then(|turn_id| web.app.store.usage_for_turn(&turn_id));
    let (used, window) = crate::usage::gauge_for(&web.home, bot, last.as_ref());
    PageUsage {
        used: used.unwrap_or(0),
        window,
        total: conversation.total_tokens,
        input: conversation.input_tokens,
        output: conversation.output_tokens,
    }
}

/// `1.2k` — the same rule as the apps' `TokenCount.short`: below a thousand the number, above it one
/// decimal of thousands, above a million one decimal of millions. A page that printed `48213 Tokens`
/// would be unreadable beside the composer, and a second formatter is a second answer.
fn count_short(value: i64) -> String {
    let value = value.max(0);
    if value < 1_000 {
        return value.to_string();
    }
    if value < 1_000_000 {
        let thousands = value as f64 / 1_000.0;
        return if thousands >= 100.0 {
            format!("{thousands:.0}k")
        } else {
            format!("{thousands:.1}k").replace(".0k", "k")
        };
    }
    // Rounded to a tenth before deciding: a real window is a power of two (1 048 576), and printing
    // that as `1.0M` beside a `123k` numerator reads as a different unit. `1 048 576` is `1M`.
    let millions = (value as f64 / 1_000_000.0 * 10.0).round() / 10.0;
    format!("{millions:.1}M").replace(".0M", "M")
}

/// The composer, as the Mac draws it: **one row** inside one card.
///
/// Attach, the model pill, the field, the context gauge and the send arrow all sit on one baseline
/// at `Geometry.composerHeight`; the gauge is inside the composer at its right edge, and it reads
/// `used/window` — the host's own numbers, `0/1M` before a turn, never a session total and never a
/// `+N` tail. The field grows by whole lines to `composerTextMaxHeight` and then scrolls inside
/// itself, and the row keeps its place while the transcript above it scrolls.
///
/// Two forms, both plain posts, because the page's CSP allows no inline script:
///
/// * `#composer` posts the message (`/send`), and owns the field and the send arrow;
/// * `#model-form` is the bot's model (`/model`, unchanged). The pill is the visible choice; the
///   `<select>` inside its disclosure is the control, and `Use` submits that form. A listbox cannot
///   post on its own without script, so the pill opens the choice rather than pretending a click
///   on it changes the model.
fn composer_markup(
    session: &Session,
    bot: &str,
    busy: bool,
    shelf: &[store::Attachment],
    catalogue: &crate::model_catalogue::Catalogue,
    current: Option<&str>,
    spent: &PageUsage,
) -> Markup {
    // What the select shows before anything is chosen: the bot's pin, else the driver's default.
    // A pin the catalogue does not list is offered as an option of its own rather than dropped —
    // the bot really is running it, and a select that silently showed another model would lie.
    let selected = current
        .map(str::to_string)
        .or_else(|| catalogue.default.clone());
    let mut options: Vec<(String, String)> = catalogue
        .models
        .iter()
        .map(|model| {
            let label = if model.provider.is_empty() {
                model.model.clone()
            } else {
                format!("{}/{}", model.provider, model.model)
            };
            (model.id(), label)
        })
        .collect();
    if let Some(pin) = selected.as_ref() {
        if !options.iter().any(|(id, _)| id == pin) {
            options.insert(0, (pin.clone(), pin.clone()));
        }
    }
    // **The pill says which model, not the word "model".** The owner picked a provider and a model
    // and the composer kept reading `Model` — a caption where the answer belongs. The pill carries
    // the current choice (`provider/model`), and when the host states none it names the driver
    // instead of nothing.
    let selected_label = selected
        .as_ref()
        .and_then(|id| options.iter().find(|(option, _)| option == id).map(|(_, label)| label.clone()))
        .or_else(|| selected.clone())
        .unwrap_or_else(|| catalogue.driver.clone());
    // The picker is a list of choices, one dense row each: what the model is called, and one line
    // that says something the name does not (whether it is the driver's default, and how much it can
    // hold). A row is marked current by its radio and its tint, so the menu answers "which one am I
    // on" without a second `select` widget.
    let rows: Vec<(String, String, String, bool)> = options
        .iter()
        .map(|(id, label)| {
            let context = catalogue.context_window(id).map(|tokens| count_short(tokens as i64));
            let note = match (catalogue.default.as_deref() == Some(id.as_str()), context) {
                (true, Some(context)) => format!("default · {context}"),
                (true, None) => "driver default".to_string(),
                (false, Some(context)) => format!("{context} context"),
                (false, None) => id
                    .split_once('/')
                    .map(|(provider, _)| format!("from {provider}"))
                    .unwrap_or_else(|| "offered by the driver".to_string()),
            };
            (id.clone(), label.clone(), note, selected.as_deref() == Some(id.as_str()))
        })
        .collect();
    // A search field is clutter in a list of four and a help in a list of forty. Eight is the
    // breakpoint: at that size the eye can still take the list in, above it finding wins.
    let searchable = rows.len() > 8;
    let PageUsage { used, window, total, input, output } = *spent;
    // `0/1M` before any turn, `14k/1M` after one: the gauge, not the conversation's lifetime sum.
    // `window` missing is not a zero — the count is printed alone, with no made-up denominator. A
    // number past the window is drawn at limit (`over 1M`); the exact pair stays in the title.
    let gauge = match window {
        Some(limit) if used > limit as i64 => format!("over {}", count_short(limit as i64)),
        Some(limit) => format!("{}/{}", count_short(used), count_short(limit as i64)),
        None => count_short(used),
    };
    let gauge_title = match window {
        Some(limit) => format!(
            "{used} of {limit} tokens of context in this conversation \
             ({} spent since it started: {input} in, {output} out)",
            count_short(total)
        ),
        None => format!("{used} tokens of context in this conversation (no window stated by the driver)"),
    };
    html! {
        div class="composer" {
            // The model form, outside the message form: a `<select>` and a button inside the row
            // point at it with `form=`, which is how two plain posts share one line without nesting
            // one form in another (which HTML forbids).
            form id="model-form" method="post" action={ "/app/bots/" (bot) "/model" } class="model-form" {
                input type="hidden" name="_csrf" value=(session.csrf);
            }
            // The picker, beside the composer rather than behind a link: `+` used to be an `<a>` to the
            // attachments page, so choosing a file meant leaving the conversation. The file input lives
            // in this form (a form cannot nest inside the composer's), the label below points at it, and
            // `app.js` submits this form the moment a file is chosen.
            form id="attach-form" method="post" action={ "/app/bots/" (bot) "/attachments" }
                 enctype="multipart/form-data" class="attach-form" {
                input type="hidden" name="_csrf" value=(session.csrf);
                input type="hidden" name="next" value={ "/app/bots/" (bot) };
                input type="file" name="file" id="attach-input" required;
            }
            // Stop is its own form: the composer form disables its send button while a turn runs,
            // and a disabled submit cannot also be the stop control. The button in the busy branch
            // below points here with `form=` — one plain post, no script.
            form id="stop-form" method="post" action={ "/app/bots/" (bot) "/stop" } class="stop-form" {
                input type="hidden" name="_csrf" value=(session.csrf);
            }
            form id="composer" method="post" action={ "/app/bots/" (bot) "/send" } class="composer-form" {
                input type="hidden" name="_csrf" value=(session.csrf);
                div class="composer-row" {
                    // The way back to the bot list on a phone, where the rail is a drawer with nothing
                    // outside it to open it. One button, at the bottom beside the field — the header
                    // carried a second copy of the same glyph and the owner asked for it gone.
                    button type="button" class="foot-btn drawer-btn" data-action="drawer"
                           aria-label="Bots" aria-expanded="false" title="Show the bot list" {
                        (maud::PreEscaped(SIDEBAR))
                    }
                    // A label, not a link: pressing it opens the system picker on this page.
                    label class="attach" for="attach-input"
                          aria-label=(if shelf.is_empty() { "Attach a file".to_string() } else { format!("Attach a file, {} already attached", shelf.len()) })
                          title=(if shelf.is_empty() { "Attach a file".to_string() } else { format!("Attach a file ({} attached)", shelf.len()) }) {
                        (maud::PreEscaped(ATTACH_PLUS))
                    }
                    // Dictation: the browser's own SpeechRecognition, revealed by the script only
                    // where the API exists (`hidden` here, so a browser without it never shows a
                    // dead control). It types into the field above the send arrow; Enter still sends.
                    button type="button" class="dictate" data-action="dictate" hidden[true]
                           title="Dictate a message" aria-label="Dictate a message" {
                        (maud::PreEscaped(MIC))
                    }
                    details class="model-pill" data-model=(selected_label.clone()) {
                        summary title=(format!("Model: {selected_label}")) aria-label=(format!("Model: {selected_label}. Opens this bot's model picker.")) {
                            span class="model-glyph" aria-hidden="true" { (maud::PreEscaped(CHIP)) }
                            span class="model-name" { (selected_label) }
                            (maud::PreEscaped(CHEVRON))
                        }
                        // A popover, not a modal: it opens from the pill and is the pill's own size
                        // language — one dense row per model, the current one checked, and one
                        // normal-size primary action in the footer. It never takes the page over.
                        div class="model-menu" role="dialog" aria-label="Choose a model" {
                            div class="model-menu-head" {
                                span class="model-menu-label" { "Model" }
                                @if searchable {
                                    input type="search" class="model-search" id="model-search"
                                          placeholder="Find a model" aria-label="Find a model"
                                          autocomplete="off" spellcheck="false" data-model-search;
                                }
                            }
                            div class="model-list" role="radiogroup" aria-label="Model" {
                                @for (id, label, note, current) in &rows {
                                    label class="model-option" data-model-option
                                          data-search=(format!("{} {note}", label)) {
                                        input type="radio" name="model" value=(id) form="model-form"
                                              checked[*current] disabled[busy];
                                        span class="model-option-name" { (label) }
                                        span class="model-option-note" {
                                            @if *current {
                                                span class="model-option-current" { "Current" }
                                            }
                                            (note)
                                        }
                                    }
                                }
                            }
                            div class="model-menu-foot" {
                                @if !catalogue.source.authoritative() {
                                    // Honest about a stub: the list is not the driver's own answer, and
                                    // the sentence says why, so nobody reads it as "this host can run
                                    // only four".
                                    span class="model-source" title=(crate::model_catalogue::BUILTIN_NOTE) { "built-in list" }
                                } @else {
                                    span class="model-source" {}
                                }
                                button type="submit" form="model-form" class="button small" disabled[busy] { "Use" }
                            }
                        }
                    }
                    @if busy {
                        textarea name="text" rows="1" placeholder="Wait for the current answer to finish…" disabled {}
                    } @else {
                        textarea name="text" rows="1" placeholder=(format!("Message {bot}…")) required autofocus {}
                    }
                    // The gauge, inside the card: used of the model's window, fixed width and
                    // tabular digits so a number landing changes the digits and not the row. The
                    // session total and the turn's own tokens live in the tooltip, not on the row.
                    span class="tokens" id="session-tokens"
                         data-window=(window.unwrap_or(0)) title=(gauge_title) {
                        (gauge)
                    }
                    button type="submit" class="send" disabled[busy] aria-label="Send message" {
                        (maud::PreEscaped(SEND))
                    }
                    @if busy {
                        // The same square the apps draw, and the one control that ends the turn:
                        // `/app/bots/{bot}/stop`, addressed to the bot, so it works before any turn
                        // id has reached this page.
                        button type="submit" form="stop-form" class="send stop" aria-label="Stop answering"
                               title="Stop this turn" {
                            (maud::PreEscaped(STOP))
                        }
                    }
                }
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
            }
        }
    }
}

/// One bot-to-bot message, as both chats draw it: the *other* bot's face, its name, the direction
/// it travelled, and the words without the label the agent reads.
///
/// The other bot is the receiver of an outgoing row and the sender of an incoming one — the chat
/// you are looking at always speaks for itself, and the row always shows the other end. It is a
/// message, not a card: the same reading column, the same head line and stamp as everything else,
/// and the reply (when the exchange had one) under the words in a quieter body.
fn bot_message_markup(row: &crate::store::HarnessRow, faces: &HashMap<String, String>) -> Markup {
    let outgoing = row.bot_direction.as_deref() == Some("out");
    let from = row.bot_from.clone().unwrap_or_default();
    let to = row.bot_to.clone().unwrap_or_default();
    // The bot this row is *about*: the one that is not this transcript's owner.
    let other = if outgoing { to.clone() } else { from.clone() };
    let text = row.bot_text.clone().unwrap_or_default();
    let reply = row.bot_reply.clone().unwrap_or_default();
    html! {
        div class={ "msg bot-msg " (row.bot_direction.as_deref().unwrap_or("in")) }
            data-role="bot-message"
            data-direction=(row.bot_direction.as_deref().unwrap_or("in"))
            data-text=(text.as_str()) {
            div class="msg-head" {
                (face::markup(&other, &face::for_bot(faces, &other), "face mini"))
                span class="who" { (other) }
                span class="bot-route" { (from) " → " (to) }
                span class="bot-tag" { "bot message" }
                (stamp_markup(row.timestamp))
            }
            div class="body bot-body" { (markdown::render(&text)) }
            @if !reply.trim().is_empty() {
                div class="bot-reply" {
                    span class="bot-reply-label" { (to) " answered" }
                    div class="body" { (markdown::render(&reply)) }
                }
            }
        }
    }
}

/// One message, as the Mac draws it.
///
/// The answer is the page's own text — full width on the reading column, no card, no bubble — and
/// only the owner's message sits in a bubble at the right. Each row carries the same head line
/// (who, and when) and an action row under the words: **React** (the Mac's six, from a `<details>`
/// picker that posts a plain form), **Read** (the browser's own `speechSynthesis`, drawn only where
/// the API exists), **Copy**, and **Reply** (the script puts a quoted line back in the composer).
///
/// The words are markdown — the same subset the apps draw — rendered on the host by
/// `web::markdown`, which escapes before it structures anything. A body past the Mac's own clamp
/// (fifty lines, four thousand characters, or forty inline-code spans) is drawn as its preview plus
/// `Show full message · N more lines`; the full body is inside a `<details>`, so the affordance
/// works with the page's script refused. The stored text is never truncated — the clamp is a drawing
/// decision, exactly `TranscriptClamp`'s.
///
/// `text` is also written onto the row as `data-text` (escaped by `maud`): Copy, Reply and Read all
/// speak the *stored* words — the markdown source, which is exactly what the Mac's Read aloud reads
/// — rather than the drawn text with its code labels and table pipes mixed in.
fn message_markup(
    bot: &str,
    role: &str,
    id: i64,
    text: &str,
    at: f64,
    attachments: &[String],
    reaction: Option<&str>,
    csrf: &str,
) -> Markup {
    // A failed turn is the run failing, not the bot talking. It gets a rule and a fold, never a
    // bubble: a reader must be able to tell "the bot said this" from "the turn stopped".
    if role == "error" {
        return html! {
            div class="failure" role="alert" {
                div class="failure-head" {
                    span class="failure-label" { "Turn failed" }
                    (stamp_markup(at))
                }
                details {
                    summary { "details" }
                    pre class="mono" { (text) }
                }
            }
        };
    }
    let who = if role == "user" { "you" } else { bot };
    // A reply's card markers leave the prose and gain one slot each, exactly as the apps draw them:
    // `scan_cards` is the browser's copy of `CardMarker`, so a marker of any kind is taken out once
    // it names a card. `blocks.js` fetches and draws a `blocks` card; a kind the browser has no
    // renderer for keeps its card's "not available" line rather than the grammar the bot wrote.
    let scan = scan_cards(text);
    // The owner's words are a bubble; the answer is text on the page. That is the *only* shape the
    // two roles differ in — the type, the head line, and the actions are the same.
    let shape = if role == "user" { "bubble" } else { "body" };
    let clamped = clamp_body(&scan.prose);
    // The apps' message half of a reaction key: `row:<rowID>` for a row the host persisted.
    let message_key = format!("row:{id}");
    html! {
        div class={ "msg " (role) } data-role=(role) data-text=(scan.prose.as_str()) {
            div class="msg-head" {
                span class="who" { (who) }
                (stamp_markup(at))
            }
            @match &clamped {
                Some(clamp) => {
                    div class={ (shape) " preview" } { (markdown::render(&clamp.preview)) }
                    details class="long" {
                        summary class="long-toggle" {
                            span class="show" { (clamp.show_label()) }
                            span class="less" { "Show less" }
                        }
                        div class={ (shape) " full" } { (markdown::render(&scan.prose)) }
                    }
                }
                None => {
                    div class=(shape) { (markdown::render(&scan.prose)) }
                }
            }
            @for card in &scan.cards {
                (card_slot(bot, card))
            }
            @if !attachments.is_empty() {
                div class="chips" {
                    @for name in attachments { span class="meta" { "📎 " (name) } }
                }
            }
            // The reaction already on this message, as the Mac draws it: the emoji under the words,
            // and a press takes it off. Its own tiny form, so removal is a post like everything else.
            @if let Some(emoji) = reaction {
                form method="post" action={ "/app/bots/" (bot) "/react" } class="reaction-form" {
                    input type="hidden" name="_csrf" value=(csrf);
                    input type="hidden" name="message" value=(message_key);
                    input type="hidden" name="emoji" value="";
                    button type="submit" class="reaction"
                           title=(format!("Remove your {} reaction", reaction_name(emoji)))
                           aria-label=(format!("Remove your {} reaction", reaction_name(emoji))) {
                        (emoji)
                    }
                }
            }
            // The action row: quiet, always drawn (a touch screen has no hover), and every verb is
            // one this page really performs. The data attributes are the script's handles; the
            // words stay in the markup so the row reads with script off.
            div class="actions" role="group" aria-label="Message actions" {
                // React: the six both apps offer, in the same order. A `<details>` opens without
                // script and the buttons are a plain post, so the picker works with script refused.
                details class="react" {
                    summary class="action" title="React to this message" aria-label="React to this message" {
                        (maud::PreEscaped(REACT)) span { "React" }
                    }
                    form method="post" action={ "/app/bots/" (bot) "/react" } class="react-menu" {
                        input type="hidden" name="_csrf" value=(csrf);
                        input type="hidden" name="message" value=(message_key);
                        div class="react-row" {
                            @for (emoji, name) in REACTIONS {
                                button type="submit" name="emoji" value=(emoji)
                                       class="react-pick" title=(name) aria-label=(name)
                                       data-selected[reaction == Some(emoji)] { (emoji) }
                            }
                        }
                        p class="react-note" { "Shared across your devices" }
                    }
                }
                // Read aloud: `speechSynthesis`, which the script only reveals where the API exists.
                // Server-rendered `hidden`, so a browser without it shows nothing rather than a dead
                // control — the Mac's one button, which reads or stops the same stored words.
                button type="button" class="action" data-action="speak" hidden[true]
                       title="Read this message aloud" aria-label="Read this message aloud" {
                    (maud::PreEscaped(SPEAK)) span class="label" { "Read" }
                }
                button type="button" class="action" data-action="copy" title="Copy this message" {
                    (maud::PreEscaped(COPY)) span { "Copy" }
                }
                button type="button" class="action" data-action="reply" title="Reply to this message" {
                    (maud::PreEscaped(REPLY)) span { "Reply" }
                }
            }
        }
    }
}

/// What to call a reaction out loud and in a tooltip — `ReactionEmoji.name`'s names.
fn reaction_name(emoji: &str) -> &'static str {
    REACTIONS
        .iter()
        .find(|(glyph, _)| *glyph == emoji)
        .map(|(_, name)| *name)
        .unwrap_or("React")
}

/// A body longer than the Mac's clamp, reduced to its preview and the count of what is behind the
/// button. `hidden` is whole lines left out, exactly `TranscriptClamp`: a line the preview had to
/// cut in half is not "whole", so it counts as hidden even though its head is drawn.
struct Clamp {
    preview: String,
    hidden: usize,
}

impl Clamp {
    /// "Show full message · 312 more lines", and then "Show less" (drawn by the stylesheet when the
    /// `<details>` is open). The count is the body's own; a body collapsed for span density with
    /// nothing hidden says only what the button does.
    fn show_label(&self) -> String {
        match self.hidden {
            0 => "Show full message".to_string(),
            1 => "Show full message · 1 more line".to_string(),
            n => format!("Show full message · {n} more lines"),
        }
    }
}

/// `TranscriptClamp`'s three numbers, stated once. Fifty lines of body — the newlines the message
/// was written with, not the lines it wraps to — or four thousand characters, or forty inline-code
/// spans. A message is long because of what is in it, not because of the window it is read in.
const CLAMP_LINES: usize = 50;
const CLAMP_CHARS: usize = 4_000;
const CLAMP_SPANS: usize = 40;

/// The fast half of `TranscriptClamp.measure`: nothing here parses markdown, and the scan stops at
/// the first budget it breaks.
fn clamp_body(text: &str) -> Option<Clamp> {
    if text.is_empty() {
        return None;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let characters = text.chars().count();
    let spans = inline_code_spans(text);
    if lines.len() <= CLAMP_LINES && characters <= CLAMP_CHARS && spans < CLAMP_SPANS {
        return None;
    }
    // The first `CLAMP_LINES` whole lines that fit the character budget. One line longer than the
    // whole budget is cut rather than dropped: drawing nothing would look like an empty message.
    let mut drawn: Vec<&str> = Vec::new();
    let mut used = 0usize;
    let mut whole = 0usize;
    for line in &lines {
        if drawn.len() >= CLAMP_LINES {
            break;
        }
        let cost = if drawn.is_empty() { line.chars().count() } else { line.chars().count() + 1 };
        if used + cost <= CLAMP_CHARS {
            drawn.push(line);
            used += cost;
            whole += 1;
            continue;
        }
        if drawn.is_empty() {
            drawn.push(truncate_at(line, CLAMP_CHARS));
        }
        break;
    }
    Some(Clamp {
        preview: drawn.join("\n"),
        hidden: lines.len().saturating_sub(whole),
    })
}

/// The first `budget` characters of one line, on a character boundary (not a byte one).
fn truncate_at(line: &str, budget: usize) -> &str {
    match line.char_indices().nth(budget) {
        Some((cut, _)) => &line[..cut],
        None => line,
    }
}

/// Paired backtick runs, the same delimiter count `TranscriptClamp.inlineCodeSpanCount` makes:
/// stray backticks over-count, which is the safe direction for a clamp.
fn inline_code_spans(text: &str) -> usize {
    let mut runs = 0usize;
    let mut previous_was_backtick = false;
    for character in text.chars() {
        if character == '`' {
            if !previous_was_backtick {
                runs += 1;
            }
            previous_was_backtick = true;
        } else {
            previous_was_backtick = false;
        }
    }
    runs / 2
}

/// One card a reply names: the id the page's route accepts, and the kind the marker claims.
///
/// The kind stays text: the card file is authoritative, and a kind the browser has no renderer for
/// is drawn as the card's own "not available" line instead of putting the marker back in the prose.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CardRef {
    id: String,
    kind: String,
}

/// What a reply's card markers reduce to: the prose without them, and the cards in order.
struct CardsScan {
    prose: String,
    cards: Vec<CardRef>,
}

/// One card's slot in the transcript: the same markup on a bot conversation and in a room, so two
/// surfaces cannot disagree about where a card stands or what its empty state says.
fn card_slot(bot: &str, card: &CardRef) -> Markup {
    // No bot-supplied string reaches an attribute that is parsed as anything but text: the id and
    // the kind are what the marker's own grammar allows, and the card itself is JSON the host
    // validated. `data-bot` is the home the card's file lives beside — a room has no single bot, so
    // the slot carries the speaker rather than reading it off the page's thread.
    html! {
        div class="blocks" data-card=(card.id) data-kind=(card.kind) data-bot=(bot) aria-live="polite" {
            p class="meta" {
                @if browser_draws(&card.kind) {
                    "Drawing the card…"
                } @else {
                    // `blocks.js` has no renderer for this kind (the apps do). The marker is still
                    // gone and the card's own sentence stands where it was, never the raw grammar.
                    "Card not available"
                }
            }
        }
    }
}

/// The card kinds `blocks.js` draws: `blocks` itself, and the three `card.v1` kinds the apps draw.
///
/// One list, because two places need it — the slot's own line, and the test that keeps the script's
/// renderer table from drifting away from the page's promise.
const BROWSER_CARD_KINDS: [&str; 4] = ["blocks", "approval", "task", "draft-email"];

/// Whether the page has a renderer for `kind`, so its slot can say "drawing" rather than "not
/// available" while the fetch is in flight.
fn browser_draws(kind: &str) -> bool {
    BROWSER_CARD_KINDS.contains(&kind)
}

/// `::card{id="c-9b" kind="approval" file="cards/c-9b.json"}`, alone on its line and outside a
/// fenced code block, for **every** kind a bot may write.
///
/// The rules are `Sources/DuneCards/CardMarker.swift`'s, deliberately: a surface that disagreed
/// about which lines are markers would either eat a sentence (`Here: ::card{…}`) or leave the
/// grammar in a message that does have a card. Only the marker's own line is dropped — every other
/// line is kept byte for byte, so a CRLF reply keeps its endings and a blank line around a marker is
/// left exactly where the apps leave it. A line that does not name an id, a kind and a file is not a
/// card and stays as it was typed.
fn scan_cards(text: &str) -> CardsScan {
    let mut prose: Vec<&str> = Vec::new();
    let mut cards: Vec<CardRef> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for line in text.split('\n') {
        let trimmed = line.trim();
        if let Some((marker, count)) = fence {
            prose.push(line);
            if fence_closes(trimmed, marker, count) {
                fence = None;
            }
            continue;
        }
        if let Some(open) = fence_opens(trimmed) {
            fence = Some(open);
            prose.push(line);
            continue;
        }
        if let Some(card) = card_marker(trimmed) {
            cards.push(card);
            continue;
        }
        prose.push(line);
    }
    CardsScan {
        prose: prose.join("\n"),
        cards,
    }
}

/// A fence opens with at least three backticks or tildes at the start of a trimmed line; the rest of
/// the line is an info string and does not matter here.
fn fence_opens(trimmed: &str) -> Option<(char, usize)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|character| *character == first).count();
    (count >= 3).then_some((first, count))
}

/// A closing fence is only its marker character, at least as long as the one that opened it.
fn fence_closes(trimmed: &str, marker: char, count: usize) -> bool {
    !trimmed.is_empty()
        && trimmed.chars().all(|character| character == marker)
        && trimmed.chars().count() >= count
}

/// The card one trimmed line names, or `None` when the line is prose.
fn card_marker(trimmed: &str) -> Option<CardRef> {
    let body = trimmed
        .strip_prefix("::card{")
        .and_then(|rest| rest.strip_suffix('}'))?;
    // A brace inside the attributes would be a second marker or nested data; the marker grammar has
    // none, so the line is prose.
    if body.contains('{') || body.contains('}') {
        return None;
    }
    let attributes = marker_attributes(body);
    let field = |name: &str| {
        attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.trim())
            .filter(|value| !value.is_empty())
    };
    let id = field("id")?;
    let kind = field("kind")?;
    // `file` is part of the marker the apps share; one without it never names a card.
    field("file")?;
    // A marker whose id the route would refuse is left as text — stripping it would hide a line and
    // draw nothing, which is the one mistake worse than showing the syntax.
    if !crate::cards::valid_card_id(id) {
        return None;
    }
    Some(CardRef {
        id: id.to_string(),
        kind: kind.to_string(),
    })
}

/// `name="value"` pairs inside a marker's braces, in the order they were written.
fn marker_attributes(body: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = body.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        while at < chars.len() && (chars[at].is_whitespace() || chars[at] == ',') {
            at += 1;
        }
        let start = at;
        while at < chars.len() && (chars[at].is_ascii_alphanumeric() || chars[at] == '_' || chars[at] == '-') {
            at += 1;
        }
        if at == start {
            break;
        }
        // The apps lowercase the name before they look it up, so `ID=` is the same attribute.
        let name: String = chars[start..at]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase();
        while at < chars.len() && chars[at].is_whitespace() {
            at += 1;
        }
        if at >= chars.len() || chars[at] != '=' {
            continue;
        }
        at += 1;
        while at < chars.len() && chars[at].is_whitespace() {
            at += 1;
        }
        if at >= chars.len() || (chars[at] != '"' && chars[at] != '\'') {
            continue;
        }
        let quote = chars[at];
        at += 1;
        let value_start = at;
        while at < chars.len() && chars[at] != quote {
            at += 1;
        }
        let value: String = chars[value_start..at].iter().collect();
        at += 1;
        out.push((name, value));
    }
    out
}

fn approval_markup(session: &Session, bot: &str, key: &str, title: &str, kind: &str, options: &[(String, String)]) -> Markup {
    html! {
        div class="card" id={ "approval-" (key) } {
            h2 { "Approval needed" }
            p { (title) }
            p class="meta" { "The bot is paused until you answer. Tool kind: " (kind) }
            form method="post" action={ "/app/bots/" (bot) "/approvals/" (key) } {
                input type="hidden" name="_csrf" value=(session.csrf);
                @if options.is_empty() {
                    // A request with no choices wants a value only the owner has (a password, a
                    // one-time code, an answer to a question). Typed, posted, and never echoed.
                    div class="row" {
                        input type="password" name="value" autocomplete="off" placeholder="The value the bot is waiting for";
                        button type="submit" { "Send" }
                    }
                } @else {
                    div class="row" {
                        @for (id, name) in options {
                            button type="submit" name="option" value=(id) { (name) }
                        }
                    }
                }
            }
        }
    }
}

async fn send(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return forbidden("Sign in before sending a message. Setup this host first."),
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

    // Attachments are named, not inlined: the label is recorded beside the transcript row this send
    // writes, and the shelf keeps the bytes. Passing them to the harness as content blocks is a
    // documented gap, not a silent one.
    let shelves: Vec<store::Attachment> = web.shelf.list(&bot);
    let attached: Vec<String> = shelves
        .iter()
        .filter(|a| form.contains_key(&format!("attach_{}", a.id)))
        .map(|a| a.name.clone())
        .collect();

    // One write, one history: the turn registry writes the owner's row and opens the answer's row in
    // the harness transcript — the rows the Mac app and the phone read — before it spawns the child.
    match web.turns.start(&bot, &text, &attached) {
        Ok(turn) => Redirect::to(&format!("/app/bots/{bot}?turn={}", turn.id)).into_response(),
        Err(message) => problem(&message),
    }
}

/// `POST /app/bots/{bot}/stop` — the composer's Stop square.
///
/// It goes through the bot registry's own ladder, which is the same `TurnHandle` ladder the HTTP
/// `/v1/bots/{bot}/stop` route uses: `session/cancel`, the cancel flag, SIGTERM the process group,
/// five seconds, SIGKILL. The page then returns to the conversation, which is idle as soon as the
/// killed turn's task finishes — and is idle already if the host found nothing running, because
/// "there was nothing to stop" must not leave a Stop button spinning.
async fn stop_turn(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return forbidden("Sign in before stopping a turn. Setup this host first."),
        Gate::Anonymous => return forbidden("Sign in before stopping a turn."),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    // The answer is deliberately not shown as a page: the conversation's own stream draws the
    // cancelled turn, and the redirect is how the composer gets its field back. A refusal to kill
    // (nothing running) is still a successful press and still returns to an idle composer.
    let _ = web.turns.stop(&bot).await;
    Redirect::to(&format!("/app/bots/{bot}")).into_response()
}

/// `POST /app/bots/{bot}/react` — set or clear one reaction on one message, from the page.
///
/// The write goes through the host's own reaction registry (`reactions.rs`) and the same validation
/// `PUT /v1/reactions` uses — `plan_put` — so a reaction made in a browser is the one the Mac and the
/// phone see, and one they refuse is refused here with the same sentence. Only the six the picker
/// offers are drawn; the registry's own rule still decides what it will store.
async fn react(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return forbidden("Sign in before reacting to a message. Setup this host first."),
        Gate::Anonymous => return forbidden("Sign in before reacting to a message."),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    // `emoji` absent or empty clears the reaction, exactly the host route's contract; the picker
    // always names one and the chip's own form sends the empty string.
    let body = crate::reactions::PutBody {
        bot: bot.clone(),
        session: current_conversation(&web, &bot),
        message: form.get("message").cloned().unwrap_or_default(),
        emoji: form.get("emoji").cloned().unwrap_or_default(),
        by: REACTION_BY.to_string(),
    };
    let plan = match crate::reactions::plan_put(&body) {
        Ok(plan) => plan,
        Err((_, axum::Json(value))) => {
            let detail = value["detail"].as_str().unwrap_or("That reaction was not accepted.");
            return problem(detail);
        }
    };
    if web
        .app
        .reactions
        .record(&plan.bot, &plan.session, &plan.message, plan.emoji.as_deref(), &plan.by, crate::pairing::now())
        .is_err()
    {
        return problem("The host could not store the reaction.");
    }
    // After the write, so a device that sees the event and reloads finds the same value.
    crate::harness_turn::publish_reaction(
        &plan.bot,
        &plan.session,
        &plan.message,
        plan.emoji.as_deref(),
        &plan.by,
    );
    Redirect::to(&format!("/app/bots/{bot}")).into_response()
}

/// `POST /app/bots/{bot}/model` — pin the model the next turn uses, from the page's picker.
///
/// One implementation, two surfaces: this goes through `bot_admin::edit`, the same write
/// `PATCH /v1/bots/{bot}` performs, so the page cannot set something the apps would not see. A
/// refusal is the host's own sentence, carried back to the page in `?notice=` (a redirect, because
/// the form is a normal form and the page it returns to is the conversation).
async fn set_model(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return forbidden("Sign in before changing a bot's model."),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let model = form.get("model").map(|m| m.trim().to_string()).unwrap_or_default();
    let back = format!("/app/bots/{bot}");
    if model.is_empty() {
        return Redirect::to(&back).into_response();
    }
    let edit = crate::bot_admin::BotEdit {
        model: Some(Some(model)),
        ..Default::default()
    };
    match crate::bot_admin::edit(&web.home, &bot, &edit) {
        Ok(value) => {
            web.audit(&session, "bot.model", "web", "ok", "");
            let _ = value;
            Redirect::to(&back).into_response()
        }
        Err(error) => {
            web.audit(&session, "bot.model", "web", "refused", error.code);
            // The host's sentence, in the page, beside the picker that caused it.
            Redirect::to(&format!(
                "{back}?notice={}",
                urlencoding::encode(&error.detail)
            ))
            .into_response()
        }
    }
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
        Gate::Unset => return forbidden("Sign in to answer. Setup this host first."),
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
        Gate::Unset => return forbidden("Sign in to answer. Setup this host first."),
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
    let roster = roster::read(&web).await;
    Html(shell(
        &web,
        &session,
        &roster,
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
        Gate::Unset => return forbidden("Sign in to upload. Setup this host first."),
        Gate::Anonymous => return forbidden("Sign in to upload."),
    };
    if find_bot(&web, &bot).is_none() {
        return not_found(&format!("There is no bot called `{bot}` on this host."));
    }

    let mut csrf: Option<String> = None;
    // Where to go afterwards. A composer uploads from the conversation it belongs to, so the page
    // comes back instead of dumping the reader on the attachment list.
    let mut next: Option<String> = None;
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
        if name == "next" {
            next = field.text().await.ok();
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
        // Back where the file was chosen from — the composer, usually — and only to a path this app
        // serves: `next` is a form field, so it is a string a page cannot be trusted to have written.
        // Back to the page the file was chosen from, through the same guard the sign-in uses: a
        // `next` from a form is attacker-supplied text, never a redirect to another origin.
        Ok(_record) => Redirect::to(&safe_next(next.as_deref())).into_response(),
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
    let roster = roster::read(&web).await;
    Html(shell(
        &web,
        &session,
        &roster,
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
    // The same countdown the apps draw. The host owns the clock, so a page left open shows the
    // card's real remaining life instead of nothing until the submit fails.
    let expires = card.get("expires_at").and_then(Value::as_f64).unwrap_or(0.0);
    let left = (expires - crate::credentials::now_epoch()).max(0.0) as i64;

    html! {
        section class="card" {
            h2 { (site) }
            p { (note) }
            p class="meta" {
                @if asked_by.is_empty() { "asked by a bot" } @else { "asked by " (asked_by) }
                " · " (kind)
                @if expires > 0.0 { " · expires in " (left) "s" }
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
        Gate::Unset => return forbidden("Sign in to answer. Setup this host first."),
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
        Gate::Unset => return forbidden("Sign in to answer. Setup this host first."),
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

/// `GET /app/bots/{bot}/cards/{id}` — one card, as JSON, for the page's block renderer.
///
/// The body is the shape the apps already receive from `GET /v1/cards/{id}`
/// (`{card, mtime, final}`), because a card is a document and a second shape would be a second
/// contract. A refusal carries the host's own sentence in `detail`, which the page prints where the
/// card would have been drawn — a broken block card is a sentence, never an empty space.
async fn card_json(
    State(web): State<Arc<Web>>,
    Path((bot, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    match gate(&web, &headers) {
        Gate::Ok(..) => {}
        Gate::Unset => {
            return (
                StatusCode::CONFLICT,
                Json(json!({"error": "no_account", "detail": "This host has no account yet. Set it up first."})),
            )
                .into_response()
        }
        Gate::Anonymous => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "sign_in", "detail": "Sign in to read a card."})),
            )
                .into_response()
        }
    }
    if find_bot(&web, &bot).is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": "no_such_bot",
                "detail": format!("There is no bot called `{bot}` on this host."),
            })),
        )
            .into_response();
    }
    match crate::cards::read_for_bot(&web.app, &bot, &id) {
        Ok((card, mtime)) => Json(json!({
            "card": card,
            "mtime": mtime,
            "final": crate::cards::is_final(&card),
        }))
        .into_response(),
        Err(error) => (
            error.status(),
            Json(json!({"error": error.code_name(), "detail": error.sentence()})),
        )
            .into_response(),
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
    providers_page_body(&web, &session, None).await
}

async fn providers_page_body(web: &Web, session: &Session, notice: Option<(StatusCode, String)>) -> Response {
    let path_env = std::env::var_os("PATH");
    let drivers = crate::harness::credentials::list(&web.home, path_env.as_deref()).unwrap_or_default();
    // The version board is the host's own (`update::rows`) — the same one the apps read. It is read
    // here, beside the logins, because the two facts belong on one card: what a harness is, and
    // whether the image's pin — or the vendor's newest release — is ahead of it. No credential is
    // touched on this path.
    crate::harness::update::refresh_upstream().await;
    let board = crate::harness::update::rows(path_env.as_deref());
    let writable: Vec<_> = drivers.iter().filter(|d| d.supported).collect();
    let status = notice.as_ref().map(|(status, _)| *status).unwrap_or(StatusCode::OK);
    let roster = roster::read(web).await;
    let body = Html(shell(
        web,
        session,
        &roster,
        "Agent runtimes",
        None,
        Section::Providers,
        html! {
            div class="topbar" {
                h1 { "Agent runtimes" }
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
                (integration_cards(web, session))
                section class="card" {
                    h2 { "Sign-in per agent runtime" }
                    p class="meta" {
                        "One login per harness for this whole host. A harness with a credential file "
                        "this host knows how to write gets one copy, owner-only, where that CLI "
                        "reads it; a harness that keeps its own store is shown with the paths it "
                        "really reads and the command that writes them. No value is ever shown "
                        "again: this page and the apps only ever see a mask."
                    }
                    @if writable.is_empty() {
                        div class="notice bad" {
                            "No harness on this host has a login file this build knows how to write."
                        }
                    } @else {
                        form method="post" action="/app/providers" autocomplete="off" {
                            input type="hidden" name="_csrf" value=(session.csrf);
                            label class="field" {
                                span { "Agent runtime" }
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
                @if board.is_empty() {
                    // One line and no numbers: a board this page could not read is not a board that
                    // says every harness is current.
                    div class="notice bad" {
                        "This host could not read its harness versions, so no version is shown."
                    }
                }
                @for driver in &drivers {
                    section class="card" data-harness-card=(driver.driver) {
                        h2 { (driver.display_name) }
                        (harness_update::versions(
                            board.iter().find(|row| row.id == driver.driver),
                            &driver.driver,
                            &session.csrf,
                        ))
                        p class="meta" {
                            code { (driver.driver) }
                            " · "
                            @if driver.installed { "installed" } @else { "not installed on this host" }
                            " · file " code { (driver.path) }
                        }
                        // What this harness actually reads, in its own words: a JSON login this
                        // host writes, or the CLI's own agent directory plus provider environment
                        // variables. Rendered from the facts, so a path here is a path the CLI
                        // reads — never a placeholder for one it does not.
                        @for line in &driver.lines {
                            p class="meta" { (line) }
                        }
                        @if driver.supported {
                            @if driver.providers.is_empty() {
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
                        } @else if !driver.auth.env.is_empty() {
                            // Presence only: the panel says which variables are set, never a value.
                            table {
                                thead { tr { th { "Provider key variable" } th { "State" } } }
                                tbody {
                                    @for env in &driver.auth.env {
                                        tr {
                                            td class="mono" { (env.name) }
                                            td {
                                                @if env.present { "set" } @else { "not set" }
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

/// The two integration keys, as cards on the providers page: a secure field when unset, a mask and
/// a Remove when set. Same rule as the harness logins — the value is posted once and never written
/// back into the markup.
fn integration_cards(web: &Web, session: &Session) -> Markup {
    html! {
        @for entry in crate::integration_keys::INTEGRATIONS {
            (integration_card(web, session, entry))
        }
    }
}

fn integration_card(
    web: &Web,
    session: &Session,
    entry: &'static crate::integration_keys::Integration,
) -> Markup {
    let status = crate::integration_keys::status(&web.app, entry.id);
    html! {
        section class="card" id={ "integration-" (entry.id) } {
            h2 { (entry.label) }
            p class="meta" { (entry.purpose) }
            @if let Some(status) = &status {
                @if status.configured {
                    p class="meta" {
                        "Saved key " code { (status.mask.clone().unwrap_or_else(|| "••••".to_string())) }
                        " · source " code { (status.source) }
                    }
                    p class="meta" {
                        "Stored on this host at " code { (status.path) }
                        ", owner-only. It is never shown again."
                    }
                    form method="post" action={ "/app/integrations/" (entry.id) "/delete" } class="inline" {
                        input type="hidden" name="_csrf" value=(session.csrf);
                        button type="submit" class="signout" { "Remove" }
                    }
                } @else {
                    form method="post" action={ "/app/integrations/" (entry.id) } autocomplete="off" {
                        input type="hidden" name="_csrf" value=(session.csrf);
                        label class="field" {
                            span { "API key" }
                            // The only place the value exists in this page: a password field,
                            // posted once, never echoed into the markup.
                            input type="password" name="key" required autocomplete="new-password"
                                  spellcheck="false" placeholder="paste the key";
                        }
                        button type="submit" { "Save key" }
                    }
                    p class="meta" {
                        "Written to " code { (status.path) } ", owner-only, and read by this host only."
                    }
                }
            }
        }
    }
}

/// `POST /app/integrations/{name}` — store one integration key from the browser. Same store the
/// JSON route writes, so the two can never disagree about where a key lives.
async fn set_integration_key(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(&web, &headers, "%2Fapp%2Fproviders");
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    let key = form.get("key").map(String::as_str).unwrap_or("");
    match crate::integration_keys::set(&web.app, &name, key) {
        Ok(status) => {
            web.audit(&session, "integrations.key_set", &name, "stored", status.source);
            providers_page_body(
                &web,
                &session,
                Some((
                    StatusCode::OK,
                    format!(
                        "{}: saved {} (source {}).",
                        status.id,
                        status.mask.clone().unwrap_or_else(|| "••••".to_string()),
                        status.source
                    ),
                )),
            ).await
        }
        Err(error) => {
            web.audit(&session, "integrations.key_set", &name, "refused", error.code);
            providers_page_body(
                &web,
                &session,
                Some((
                    StatusCode::from_u16(error.status).unwrap_or(StatusCode::BAD_REQUEST),
                    error.message,
                )),
            ).await
        }
    }
}

/// `POST /app/integrations/{name}/delete` — remove the stored key.
async fn delete_integration_key(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = page_or_login!(&web, &headers, "%2Fapp%2Fproviders");
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    match crate::integration_keys::remove(&web.app, &name) {
        Ok(removed) => {
            web.audit(&session, "integrations.key_removed", &name,
                      if removed { "removed" } else { "missing" }, "all");
            let message = if removed {
                format!("{name}: the stored key was removed.")
            } else {
                format!("{name}: no key was stored.")
            };
            providers_page_body(&web, &session, Some((StatusCode::OK, message))).await
        }
        Err(error) => {
            web.audit(&session, "integrations.key_removed", &name, "refused", error.code);
            providers_page_body(
                &web,
                &session,
                Some((
                    StatusCode::from_u16(error.status).unwrap_or(StatusCode::BAD_REQUEST),
                    error.message,
                )),
            ).await
        }
    }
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
        ).await;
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
            ).await;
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
    providers_page_body(&web, &session, Some((StatusCode::OK, message))).await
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
            ).await
        }
        Ok(_) => providers_page_body(
            &web,
            &session,
            Some((StatusCode::NOT_FOUND, format!("{driver_id} holds no login for {provider}."))),
        ).await,
        Err(error) => {
            web.audit(&session, "harness.credential_removed", driver_id, "refused", provider);
            providers_page_body(
                &web,
                &session,
                Some((StatusCode::from_u16(error.status).unwrap_or(StatusCode::BAD_REQUEST), error.message)),
            ).await
        }
    }
}

/// `GET /app/assets/{file}` — one compiled web asset, or an operator's replacement from
/// `<home>/web/`.
///
/// The stylesheet and the two scripts go through `overrides::answer`, which stats the volume copy
/// per request (two small files), answers it when it is there, and otherwise answers the compiled
/// bytes. Either way it carries an `ETag` and `Cache-Control: no-cache`, so a replaced file is
/// picked up by a page refresh and `X-Dunebot-Asset` says which copy answered. The brand marks are
/// not overridable and keep the immutable rule below.
async fn asset(
    State(web): State<Arc<Web>>,
    Path(file): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(answer) = web.overrides.answer(&file) {
        return answer.into_response(&headers);
    }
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

/// `POST /v1/web/assets/reload` — re-stat `<home>/web/` and answer what is being served.
///
/// The deploy script's confirmation: `{"reloaded": ["app.css"], "source": "volume"}`. It writes
/// nothing and creates nothing; it only reads files an operator already put there.
///
/// A device credential is required, but a request from this machine's own loopback is allowed
/// without one: the route changes no state, and a script inside the container should not have to
/// find the local token to confirm a file it just copied. A proxied request is not loopback —
/// `tailscale serve` makes every tailnet peer arrive on 127.0.0.1 — so behind the sidecar the
/// bearer is required, exactly as on every other `/v1` route (`routes::proxied`).
async fn reload_asset_overrides(
    State(web): State<Arc<Web>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let on_host = crate::routes::is_loopback(&peer) && !crate::routes::proxied(&headers);
    if !on_host {
        if let Err((status, body)) = crate::routes::require_device(&web.app, &headers) {
            return (status, body).into_response();
        }
    }
    let reloaded = web.overrides.reload();
    Json(json!({
        "reloaded": reloaded.names,
        "source": reloaded.source,
    }))
    .into_response()
}

// ---------------------------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------------------------

/// Which part of the app the current page belongs to. Passed by the handler, never guessed from a
/// URL, so a page cannot light the wrong row.
#[derive(Clone, Copy, PartialEq)]
enum Section {
    Bots,
    Requests,
    /// The host's harness logins — one per driver, for every bot. Host-level like `Requests`, and
    /// deliberately not inside a bot's page: the credential is not a bot's.
    Providers,
    /// Search over the host's own message store, reached from the rail's floor.
    Search,
    /// Group chats: a room's conversation, and the page that makes one. Reached from the rail's own
    /// section, which every page draws.
    Rooms,
    /// The host itself: its name, and the connection mode first boot recorded.
    Settings,
    /// What a new bot starts from. Host-level, reached from Settings ▸ Bots.
    Defaults,
    /// The owner's groups. Host-level, reached from Settings ▸ Bots.
    Categories,
    /// The host's scheduled prompts. Reached from Settings ▸ Bots and from a bot's panel.
    Routines,
    /// One bot's own desktop, in the browser.
    Computer,
    /// One bot's files in its harness home, in the browser.
    Library,
    /// One bot's skills, in the browser.
    Skills,
    /// One bot's MCP servers, in the browser.
    Mcp,
}

/// A roster row's stamp: the clock reading, localised by the page's own script.
///
/// The Mac draws `09:25` today, `Yesterday`, the weekday inside the last six days, else `7 Nov`. The
/// server cannot know the reader's zone, so it prints the UTC clock and the script rewrites the text
/// into that same shape (`data-rel`, in `assets.rs`). With script off the reading is still honest.
fn row_stamp(at: Option<f64>) -> Markup {
    let Some(at) = at else {
        return html! { span class="row-time" {} };
    };
    let Some((year, month, day, hour, minute, second)) = broken_down(at) else {
        return html! { span class="row-time" {} };
    };
    let iso = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z");
    html! {
        time class="row-time" datetime=(iso) data-at=(format!("{}", at.floor() as i64)) data-rel="1" {
            (format!("{hour:02}:{minute:02}"))
        }
    }
}

/// The rail: this host, its bots under the owner's own categories, and the Mac's three floor
/// controls.
///
/// Every heading and every count comes from `roster`, which read the host's categories for **this
/// request** — nothing here is a cached grouping, so a bot moved in an app is moved here on the next
/// render. The group's count is its own length: the apps badge the heading with the number of bots
/// under it, and a count computed anywhere else would eventually disagree with the rows below it.
fn nav(
    web: &Web,
    session: &Session,
    roster: &roster::Roster,
    active: Option<&str>,
    section: Section,
) -> Markup {
    let faces = face::table(&web.app.store);
    let folded = rail::current();
    let pinned = pins::current();
    // The rooms resolved for this request by the header layer (`rooms::with_rooms`). Empty outside
    // a request, which draws no section rather than one that cannot be filled.
    let rooms = rooms::current();
    // Where a pin or a fold comes back to: this page, said in the rail's own terms. The two forms
    // live on every page, and a redirect must land where the press happened rather than at the top.
    let here = match (active, section) {
        // A bot-scoped page comes back to itself: a pin or a fold pressed on the computer, the
        // library, the skills page or the MCP page must land where the press happened, not on the
        // conversation.
        (Some(bot), Section::Computer) => format!("/app/bots/{bot}/computer"),
        (Some(bot), Section::Library) => format!("/app/bots/{bot}/library"),
        (Some(bot), Section::Skills) => format!("/app/bots/{bot}/skills"),
        (Some(bot), Section::Mcp) => format!("/app/bots/{bot}/mcp"),
        (Some(bot), Section::Routines) => format!("/app/bots/{bot}/routines"),
        // A room comes back to itself: a pin or a fold pressed on it must land on the room.
        (Some(room), Section::Rooms) => format!("/app/rooms/{room}"),
        (Some(bot), _) => format!("/app/bots/{bot}"),
        (None, Section::Requests) => "/app/cards".to_string(),
        (None, Section::Providers) => "/app/providers".to_string(),
        (None, Section::Settings) => "/app/settings".to_string(),
        (None, Section::Search) => "/app/search".to_string(),
        (None, Section::Defaults) => "/app/defaults".to_string(),
        (None, Section::Categories) => "/app/categories".to_string(),
        (None, Section::Routines) => "/app/routines".to_string(),
        (None, Section::Bots) => "/app/bots".to_string(),
        // The page that makes one: the only room URL with no room in it.
        (None, Section::Rooms) => "/app/rooms/new".to_string(),
        // Both are bot-scoped pages and always arrive with `active`; the host's own pages come back
        // to the bot list.
        (None, Section::Computer)
        | (None, Section::Library)
        | (None, Section::Skills)
        | (None, Section::Mcp) => "/app/bots".to_string(),
    };
    html! {
        aside class=(if folded { "rail is-folded" } else { "rail" }) aria-label="Bots" {
            div class="brandrow" {
                img src="/app/assets/mark.svg" alt="" width="28" height="28";
                @if !folded {
                    span class="word" { "Dunebot" }
                    // The name setup recorded, when the owner gave one. A generated id is not a name:
                    // it lives in Settings ▸ Host name, where it is useful.
                    @if let Some(name) = recorded_host_name(web) {
                        span class="host meta"
                             title=(format!("this host · this browser's session: {}", session.device)) { (name) }
                    }
                }
                // The Mac's **+**: where a bot is added. Here it opens the page that has the form,
                // so the door is never a dead rectangle.
                a class="foot-btn add" href="/app/bots" title="All bots — create one or delete one"
                  aria-label="All bots"
                  aria-current=(if section == Section::Bots && active.is_none() { "page" } else { "false" }) {
                    (maud::PreEscaped(PLUS))
                }
            }
            nav class="roster" aria-label="Bots, grouped by category"
                data-source=(match roster.source {
                    roster::Source::Host => "host",
                    roster::Source::Engine => "engine",
                    roster::Source::None => "none",
                }) {
                @for group in &roster.groups {
                    section class="group" data-category=(group.name)
                            data-uncategorised=(if group.uncategorised { "true" } else { "false" })
                            data-pinned=(if group.pinned { "true" } else { "false" }) {
                        // Headings and notes are words; the folded rail is faces only, so they are
                        // not drawn there. The rows below are what the strip is for.
                        @if !folded {
                            h2 class="group-head" {
                                span class="group-name" { (group.name.to_uppercase()) }
                                span class="group-count" title=(format!("{} bot(s) in {}", group.bots.len(), group.name)) {
                                    (group.bots.len())
                                }
                            }
                            @if roster.fallback() && group.pinned == false {
                                // The fallback says it is one. A single heading over every bot means
                                // "this host has no categories yet", and the page must not let that
                                // read as a group somebody chose.
                                p class="group-note" data-note="no-categories" { (roster::NO_CATEGORIES) }
                            } @else if group.bots.is_empty() && !group.pinned {
                                p class="group-note" { "No bots here yet." }
                            }
                        }
                        @if !group.bots.is_empty() {
                            ul class="rows" {
                                @for row in &group.bots {
                                    li class="row-item" data-bot=(row.id) {
                                        a class=(if active == Some(row.id.as_str()) { "row is-selected" } else { "row" })
                                          href={ "/app/bots/" (row.id) }
                                          aria-current=(if active == Some(row.id.as_str()) { "page" } else { "false" })
                                          data-bot=(row.id) data-category=(group.name)
                                          data-pinned=(if pinned.contains(&row.id) { "true" } else { "false" })
                                          title=(if folded { row.id.as_str() } else { "" }) {
                                            (face::markup(&row.id, &face::for_bot(&faces, &row.id), "face"))
                                            @if !folded {
                                                span class="row-main" {
                                                    span class="row-top" {
                                                        span class="row-name" { (row.id) }
                                                        (row_stamp(row.at))
                                                    }
                                                    // The second line is what it last said; a bot with
                                                    // nothing said yet falls back to what it runs, so
                                                    // the line is never empty.
                                                    span class="row-preview" {
                                                        (row.preview.as_deref().unwrap_or(row.harness.as_str()))
                                                    }
                                                }
                                            }
                                            @if row.answering {
                                                span class="row-beacon" title="answering" {}
                                            }
                                        }
                                        // The one pin affordance: the same press pins and unpins, and
                                        // the cookie it writes is this browser's alone (the Mac's
                                        // `dunebot.pinnedBots.<host>`, as a cookie).
                                        @if !folded {
                                            form class="row-pin" method="post" action="/app/pins" {
                                                input type="hidden" name="_csrf" value=(session.csrf);
                                                input type="hidden" name="bot" value=(row.id);
                                                input type="hidden" name="next" value=(here);
                                                input type="hidden" name="pin"
                                                       value=(if pinned.contains(&row.id) { "off" } else { "on" });
                                                button type="submit" class="pin-btn"
                                                        aria-pressed=(if pinned.contains(&row.id) { "true" } else { "false" })
                                                        title=(if pinned.contains(&row.id) { "Unpin" } else { "Pin to top" })
                                                        aria-label=(if pinned.contains(&row.id) { format!("Unpin {}", row.id) } else { format!("Pin {} to top", row.id) }) {
                                                    (maud::PreEscaped(PIN))
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                // Group chats, under the owner's bot groups: the same rooms the Mac and the phone
                // list, read once for this request. The folded rail draws only their faces, so an
                // empty list draws nothing at all there.
                @if !rooms.is_empty() || !folded {
                    (rooms::rail_section(&rooms, active, section, folded, &faces))
                }
                // The two host-level destinations. Not categories — a category belongs to a bot —
                // and not on the Mac either, so they are grouped under the host's own heading rather
                // than pretending to be one of the owner's groups. The folded rail has no room for
                // words and neither row is a face, so they are left to the expanded rail.
                @if !folded {
                    section class="group group-host" data-category="Host" {
                        h2 class="group-head" {
                            span class="group-name" { "Host" }
                            span class="group-count" { "2" }
                        }
                        ul class="rows" {
                            li {
                                a class=(if section == Section::Requests { "row is-selected" } else { "row" })
                                  href="/app/cards"
                                  aria-current=(if section == Section::Requests { "page" } else { "false" }) {
                                    span class="row-main" {
                                        span class="row-top" { span class="row-name" { "Requests" } }
                                        span class="row-preview" { "Credential cards waiting on you" }
                                    }
                                }
                            }
                            li {
                                a class=(if section == Section::Providers { "row is-selected" } else { "row" })
                                  href="/app/providers"
                                  aria-current=(if section == Section::Providers { "page" } else { "false" }) {
                                    span class="row-main" {
                                        span class="row-top" { span class="row-name" { "Agent runtimes" } }
                                        span class="row-preview" { "The host's harness logins" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // Settings on the left; search and the panel's toggle on the right — the Mac's floor.
            // Signing out moved to Settings: it ends a session, it is not a place in the app.
            div class="railfoot" {
                a class="foot-btn" href="/app/settings" title="Settings"
                  aria-label="Settings"
                  aria-current=(if section == Section::Settings { "page" } else { "false" }) {
                    (maud::PreEscaped(GEAR))
                }
                // Search is real: a link to the page that queries the host's own message store.
                a class="foot-btn spacer" href="/app/search" title="Search bots and messages"
                  aria-label="Search"
                  aria-current=(if section == Section::Search { "page" } else { "false" }) {
                    (maud::PreEscaped(LUPA))
                }
                // The Mac's sidebar toggle: one press folds the rail to faces, the next unfolds it.
                // The form is a normal POST carrying the session's CSRF token and the page to come
                // back to; the cookie it writes is this browser's (like the theme's).
                form class="foot-form" method="post" action="/app/rail" {
                    input type="hidden" name="_csrf" value=(session.csrf);
                    input type="hidden" name="next" value=(here);
                    // The value is the cookie's own (`rail::COLLAPSED`), not a second spelling:
                    // "folded" here and "collapsed" there meant the press wrote `open` every time.
                    input type="hidden" name="fold" value=(if folded { "open" } else { rail::COLLAPSED });
                    button type="submit" class="foot-btn"
                            aria-expanded=(if folded { "false" } else { "true" })
                            title=(if folded { "Expand the bot list" } else { "Collapse the bot list" })
                            aria-label=(if folded { "Expand the bot list" } else { "Collapse the bot list" }) {
                        (maud::PreEscaped(SIDEBAR))
                    }
                }
            }
        }
    }
}

/// The rail's three glyphs, inline: the app ships no icon font and the CSP allows no second origin.
/// `currentColor` keeps each in its control's own ink.
const GEAR: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .34 1.87l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.7 1.7 0 0 0-1.87-.34 1.7 1.7 0 0 0-1 1.56V21a2 2 0 1 1-4 0v-.11a1.7 1.7 0 0 0-1.11-1.56 1.7 1.7 0 0 0-1.87.34l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.7 1.7 0 0 0 .34-1.87 1.7 1.7 0 0 0-1.56-1H3a2 2 0 1 1 0-4h.11a1.7 1.7 0 0 0 1.56-1.11 1.7 1.7 0 0 0-.34-1.87l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.7 1.7 0 0 0 1.87.34H9a1.7 1.7 0 0 0 1-1.56V3a2 2 0 1 1 4 0v.11a1.7 1.7 0 0 0 1 1.56 1.7 1.7 0 0 0 1.87-.34l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.7 1.7 0 0 0-.34 1.87V9a1.7 1.7 0 0 0 1.56 1H21a2 2 0 1 1 0 4h-.11a1.7 1.7 0 0 0-1.49 1z"/></svg>"#;

const LUPA: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="11" cy="11" r="7"/><path d="M20 20l-3.5-3.5"/></svg>"#;

const SIDEBAR: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16"/></svg>"#;

const PIN: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 17v5"/><path d="M9 3h6l-1 7 3 3H7l3-3z"/></svg>"#;

const PLUS: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>"#;

/// What this host is called: the name first boot recorded, or the one its environment gives it.
/// One function so the rail, the settings page and any later page cannot say three different things.
fn host_name(web: &Web) -> String {
    crate::setup::load(&web.app.store)
        .map(|record| record.host_name)
        .unwrap_or_else(crate::setup::default_host_name)
}

/// The name the owner gave this host, and nothing when they gave none.
///
/// `host_name` falls back to a twelve-hex id derived from the machine, which belongs in Settings
/// (under Host name, where it is needed to tell two hosts apart) and not beside the product name in
/// the rail — a string of digits there reads as a version or a badge, and it is neither.
fn recorded_host_name(web: &Web) -> Option<String> {
    crate::setup::load(&web.app.store)
        .map(|record| record.host_name.trim().to_string())
        .filter(|name| !name.is_empty())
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

fn shell(
    web: &Web,
    session: &Session,
    roster: &roster::Roster,
    title: &str,
    active: Option<&str>,
    section: Section,
    body: Markup,
) -> String {
    let markup = html! {
        (DOCTYPE)
        html lang="en" data-theme=(theme::current().id) {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover";
                meta name="color-scheme" content=(if theme::current().is_light { "light" } else { "dark" });
                title { (title) " · Dunebot" }
                link rel="icon" type="image/svg+xml" href="/app/assets/mark.svg";
                link rel="stylesheet" href={ "/app/assets/app.css?v=" (env!("CARGO_PKG_VERSION")) };
                script src={ "/app/assets/app.js?v=" (env!("CARGO_PKG_VERSION")) } defer {}
                // Block cards are drawn by their own file: a reply that carries one is the only
                // thing on the page that needs it, and it is one `<script>` the browser caches.
                script src={ "/app/assets/blocks.js?v=" (env!("CARGO_PKG_VERSION")) } defer {}
            }
            body {
                div class="shell" data-rail=(if rail::current() { "folded" } else { "open" }) {
                    (nav(web, session, roster, active, section))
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
        html lang="en" data-theme=(theme::current().id) {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover";
                meta name="color-scheme" content=(if theme::current().is_light { "light" } else { "dark" });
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
