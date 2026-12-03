//! The bot's computer, in the browser: the screen this bot can see and drive, as a page.
//!
//! **Nothing about the display is re-implemented here.** Every read and every start and stop is the
//! handler `/v1/display/*` already answers (`crate::display`), called with a ticket minted for this
//! request the way `web/panel.rs` calls a host route. So the browser is offered exactly the screen
//! the apps' pane is offered, `display_host`'s one refusal sentence is the sentence this page
//! prints, and a second implementation of the X/VNC plumbing — which is what "the page grew its own
//! status check" would become — does not exist.
//!
//! **The picture is an `<img>` of the newest frame**, served by `…/computer/frame` from this
//! origin. The page's CSP is `img-src 'self' https:` and deliberately allows no `data:` URL, so the
//! base64 PNG `display_host::thumbnail` returns is decoded here and answered as `image/png`.
//! `assets.rs` swaps that `<img>`'s `src` every two seconds while the tab is visible; with script
//! off the page still shows the frame it was rendered with, which is the honest fallback.
//!
//! **A host that cannot run a screen says so once and draws no controls.** `display_host::refusal`
//! names what is missing and what to install; a Start button beside it would be a promise this
//! host cannot keep.
//!
//! **Take over is the Mac's lease, not a second lock.** The switch posts the same
//! `POST /v1/display/lease` the apps' pane takes, with one viewer id kept in an HttpOnly cookie, so
//! the host records one holder and both surfaces read the same `holder`/`viewerHash`. While this
//! browser holds it the picture forwards presses and keys to `POST /v1/display/input`, gated here
//! against that lease; without it the page answers one sentence instead of dropping the press. The
//! page hands the lease back on Hand back and on unload, and renews it while it is held, because the
//! host expires an abandoned human lease (see `display_host::LEASE_TTL`).

use super::{csrf_failure, csrf_ok, find_bot, gate, Gate, Section, Session, Web};
use crate::display_host::{self, Backend};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Form, Json};
use maud::{html, Markup};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// The sentence this page shows when a start or a stop succeeded: short, and in the past tense.
const STARTED: &str = "Started. The screen is this bot's own; nothing else on this host was touched.";
const STOPPED: &str = "Stopped. Whatever was on the screen is gone with it.";
const TOOK: &str = "This browser has the screen. Press the picture to focus it, then click or type.";
const HANDED_BACK: &str = "Handed back. The screen is free for the next viewer.";

/// This browser's viewer identity, as a cookie.
///
/// The lease names a viewer by a hash of an id, and the Mac mints a fresh id per socket. A browser
/// has no socket, so its id is one cookie: stable across reloads (the page can still say whether it
/// holds the lease) and HttpOnly (nothing on the page can read or forge it). Without a stable id a
/// reload would look at a human lease it cannot recognise as its own and offer Take over on top of
/// itself.
const VIEWER_COOKIE: &str = "dunebot.computer";

/// Whose turn the screen is on, from this browser's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// The single-holder lease names this browser's viewer hash.
    ThisBrowser,
    /// A human holds it, and that human is somewhere else (the Mac, or another browser).
    Elsewhere,
    /// No human holds it: free, whether or not a bot row remains.
    Free,
}

impl Turn {
    fn of(status: &Value, viewer_hash: &str) -> Self {
        let lease = status.get("lease").filter(|lease| !lease.is_null());
        let holder = lease
            .and_then(|lease| lease.get("holder"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if holder != "human" {
            return Turn::Free;
        }
        let held_by = lease
            .and_then(|lease| lease.get("viewerHash"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !held_by.is_empty() && held_by == viewer_hash {
            Turn::ThisBrowser
        } else {
            Turn::Elsewhere
        }
    }

    fn sentence(self) -> &'static str {
        match self {
            Turn::ThisBrowser => "This browser has the screen.",
            Turn::Elsewhere => "The Mac has it.",
            Turn::Free => "Free — nobody is holding the screen.",
        }
    }
}

/// The refusal a press gets when this browser is not the holder: one sentence, never a silent drop.
///
/// Tested as a value rather than through a display, because the point is the answer a person reads
/// and not the RFB write that follows an allowed press.
fn input_refusal(status: &Value, viewer_hash: &str) -> Option<String> {
    match Turn::of(status, viewer_hash) {
        Turn::ThisBrowser => None,
        Turn::Elsewhere => Some(
            "Another viewer has the screen. Press Take over here first, then try again.".to_string(),
        ),
        Turn::Free => Some("This browser does not have the screen. Press Take over, then try again.".to_string()),
    }
}

/// This browser's viewer id and whether the page has to mint one. Minting is a cookie write on the
/// response, so the caller knows to set the header rather than only using the value.
fn viewer_for(headers: &HeaderMap) -> (String, bool) {
    match super::cookie_value(headers, VIEWER_COOKIE) {
        Some(id) => (id, false),
        None => (crate::auth::random_token(18), true),
    }
}

fn viewer_cookie_header(id: &str) -> String {
    format!(
        "{VIEWER_COOKIE}={id}; Path=/app; HttpOnly; SameSite=Strict; Max-Age={}",
        super::SESSION_TTL_SECONDS as u64
    )
}

/// Add the viewer cookie to a response when this request had to mint one.
fn with_viewer(mut response: Response, id: &str, minted: bool) -> Response {
    if minted {
        if let Ok(value) = header::HeaderValue::from_str(&viewer_cookie_header(id)) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    response
}

/// The real screen size out of the status's `1440x900`, for turning a scaled press into a screen
/// point. `None` means the page falls back to the frame's own pixel size.
fn geometry_size(geometry: &str) -> Option<(u32, u32)> {
    let (width, height) = geometry.split_once('x')?;
    Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
}

#[derive(Deserialize)]
pub(super) struct ComputerQuery {
    /// A sentence the POST that redirected here produced. It is the page's own notice, never a
    /// credential, so it may ride the query the way the panel's does.
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// A bearer header for one internal call — the panel's own ticket helper, so a browser page has one
/// way of calling a host route rather than two.
fn caller(web: &Web) -> HeaderMap {
    super::panel::as_caller(web)
}

/// What the page draws, read from the very document `GET /v1/display/status?profile=` answers.
///
/// Split out of the handler so both halves of the refusal — this host can run a screen, and this
/// host cannot — are testable without an X server on the test machine.
struct Screen {
    running: bool,
    /// The X display number (`:90`) or the container name, as the status route reports it.
    display: String,
    geometry: String,
    /// Whether a press or a keystroke sent to this host would reach this screen.
    input: bool,
    /// Why this host cannot run a screen, when it cannot. `None` means the Start button is real.
    blocker: Option<String>,
}

impl Screen {
    fn from_status(status: &Value, backend: Backend) -> Self {
        let flag = |key: &str, fallback: bool| {
            status.get(key).and_then(Value::as_bool).unwrap_or(fallback)
        };
        let text = |key: &str| {
            status
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let running = flag("running", false);
        let installed = flag("installed", true);
        // The host backend says `input: true`; an engine takes input over its own viewer socket and
        // the discrete route answers 501 there, so a screen that belongs to an engine has no input
        // from this host. Either way a stopped screen has nothing to click on.
        let accepts = flag("input", backend != Backend::Engine);
        let stated = text("blocker");
        let blocker = if !stated.is_empty() {
            Some(stated)
        } else if installed {
            None
        } else {
            Some(blocked_sentence())
        };
        Self {
            running,
            display: text("display"),
            geometry: text("geometry"),
            input: running && accepts,
            blocker,
        }
    }

    /// One line: is it up, where, how big, and can anything be sent to it.
    ///
    /// The refusal itself is drawn under the picture, where the picture would have been: repeating
    /// it here would print the same sentence twice on one screen.
    fn summary(&self) -> String {
        if self.blocker.is_some() {
            return "Not running on this host.".to_string();
        }
        let size = if self.geometry.is_empty() {
            "its configured size".to_string()
        } else {
            self.geometry.clone()
        };
        if self.running {
            let at = if self.display.is_empty() {
                String::new()
            } else {
                format!(" on {}", self.display)
            };
            let input = if self.input {
                "input available".to_string()
            } else {
                "no input from this host — this bot's screen belongs to its engine, which takes \
                 input over its own viewer socket"
                    .to_string()
            };
            format!("Running{at} · {size} · {input}.")
        } else {
            format!("Stopped · {size} configured · input waits for the screen.")
        }
    }
}

/// `display_host` writes its sentences for a log line — lower case, no full stop. In a card they
/// are the only sentence a person reads, so the first letter is raised; nothing else is touched.
fn capitalised(sentence: &str) -> String {
    let mut chars = sentence.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// The refusal sentence, from `display_host`'s own words.
///
/// `refusal` is what the apps show, and re-typing it here is how the two drift apart. The empty
/// case is not reachable through `display_host` (it sets a blocker whenever it reports a host that
/// cannot start a screen), so it gets a sentence that claims nothing more than the state.
fn blocked_sentence() -> String {
    let absent = display_host::missing();
    if absent.is_empty() {
        "this host cannot run a bot's screen right now".to_string()
    } else {
        display_host::refusal(&absent)
    }
}

/// The status document `/v1/display/status?profile=` answers, or `None` when the host refused.
///
/// Called through the route rather than through `display_host` directly, so the page and the apps
/// cannot disagree about which backend is serving the screen.
async fn display_status(web: &Web, bot: &str) -> Option<Value> {
    match crate::display::status(
        State(Arc::clone(&web.app)),
        caller(web),
        Query(crate::display::ProfileQuery { profile: bot.to_string() }),
    )
    .await
    {
        Ok(axum::Json(value)) => Some(value),
        Err((status, axum::Json(value))) => {
            eprintln!("web computer: status answered {status}: {}", detail(&value));
            None
        }
    }
}

/// Whether the screen has produced a frame this instant. `false` is not an error — a screen that is
/// starting has no picture yet, and the page says "starting…" rather than drawing a broken image.
async fn has_frame(web: &Web, bot: &str) -> bool {
    match crate::display::thumbnail(
        State(Arc::clone(&web.app)),
        caller(web),
        Query(crate::display::ProfileQuery { profile: bot.to_string() }),
    )
    .await
    {
        Ok(axum::Json(value)) => value
            .get("dataUrl")
            .and_then(Value::as_str)
            .is_some_and(|url| !url.is_empty()),
        Err(_) => false,
    }
}

/// The host's own sentence out of a refused display call.
fn detail(value: &Value) -> String {
    value
        .get("detail")
        .and_then(Value::as_str)
        .unwrap_or("the host refused that")
        .to_string()
}

// ---------------------------------------------------------------------------------------------
// GET /app/bots/{bot}/computer
// ---------------------------------------------------------------------------------------------

pub(super) async fn page(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    Query(query): Query<ComputerQuery>,
    headers: HeaderMap,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => {
            return Redirect::to(&format!(
                "/app/login?next={}",
                urlencoding::encode(&format!("/app/bots/{bot}/computer"))
            ))
            .into_response()
        }
    };
    if find_bot(&web, &bot).is_none() {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    }

    // The same call the apps' pane makes, behind the same gate, with the same answer.
    let snapshot = display_status(&web, &bot).await.unwrap_or_default();
    let screen = Screen::from_status(&snapshot, web.app.display_backend);
    // The lease names a viewer by hash; this browser's identity is the cookie, so it can tell
    // "mine" from "the Mac's" without ever holding the id on the page.
    let (viewer, minted) = viewer_for(&headers);
    let viewer_hash = display_host::viewer_hash(&viewer);
    let turn = Turn::of(&snapshot, &viewer_hash);
    // One capture, only to answer "is there a picture yet". The `<img>` then fetches its own copy
    // from `…/computer/frame`, which is the copy the script swaps: embedding this one would need a
    // `data:` URL the page's CSP refuses.
    let drawn = screen.running && has_frame(&web, &bot).await;
    let roster = super::roster::read(&web).await;

    let response = Html(super::shell(
        &web,
        &session,
        &roster,
        "Computer",
        Some(&bot),
        Section::Computer,
        body(&session, &bot, &screen, drawn, turn, &query),
    ))
    .into_response();
    with_viewer(response, &viewer, minted)
}

/// The page, given what the host answered. Separate from the handler so a test can draw both the
/// running and the refused screen without a display on the machine.
fn body(
    session: &Session,
    bot: &str,
    screen: &Screen,
    has_frame: bool,
    turn: Turn,
    query: &ComputerQuery,
) -> Markup {
    // The real screen size, when the status named one. The script uses it to turn a press on the
    // scaled picture into a point on the screen; an absent size falls back to the frame's own pixels.
    let (screen_width, screen_height) = match geometry_size(&screen.geometry) {
        Some((width, height)) => (width.to_string(), height.to_string()),
        None => (String::new(), String::new()),
    };
    let held = turn == Turn::ThisBrowser;
    let input_hint = match turn {
        Turn::ThisBrowser => "This browser has the screen. Click or type on the picture.",
        Turn::Elsewhere => "The Mac has it. Input from this browser is refused until you press Take over.",
        Turn::Free => "Free. Press Take over to drive the screen from this browser.",
    };
    html! {
        div class="topbar" {
            a class="button ghost" href={ "/app/bots/" (bot) } { "Chat" }
            a class="button ghost" href={ "/app/bots/" (bot) "/panel" } { "Panel" }
            h1 { "Computer" }
            span class="spacer" {}
        }
        div class="page" {
            @if let Some(notice) = &query.notice {
                div class="notice" { (notice) }
            }
            @if let Some(error) = &query.error {
                div class="notice bad" role="alert" { (error) }
            }
            section class="card" {
                h2 { "This bot's desktop" }
                p class="meta" { (screen.summary()) }
                @if screen.blocker.is_some() {
                    // Nothing to press: a Start button on a host with no X is a button that can
                    // only fail, and the sentence above already says what to install.
                    p class="meta" {
                        "The apps' Computer pane shows the same sentence; this page cannot offer a \
                         screen this host does not have."
                    }
                } @else {
                    div class="row" {
                        @if screen.running {
                            form method="post" action={ "/app/bots/" (bot) "/computer/stop" } {
                                input type="hidden" name="_csrf" value=(session.csrf);
                                button type="submit" { "Stop" }
                            }
                        } @else {
                            form method="post" action={ "/app/bots/" (bot) "/computer/start" } {
                                input type="hidden" name="_csrf" value=(session.csrf);
                                button type="submit" { "Start" }
                            }
                        }
                        a class="button ghost small" href={ "/app/bots/" (bot) "/computer" } { "Refresh the status" }
                    }
                    p class="meta" {
                        @if screen.running {
                            "Stopping ends whatever is on screen. The screen is the bot's own — no \
                             other bot and nothing else on this host is affected."
                        } @else {
                            "Starting gives this bot a screen of its own. It is a real X display \
                             with a window manager: what it opens stays between visits."
                        }
                    }
                }
            }
            section class="card screen-card" {
                h2 { "The screen" }
                // The take-over switch is the same single-holder lease the Mac's pane takes: one
                // `POST /v1/display/lease`, this browser's viewer id, no second lock. It is drawn
                // only when input can actually reach this screen from this host — a switch beside a
                // screen that belongs to an engine would promise input this page cannot send.
                @if screen.input {
                    div class="row screen-turn" {
                        p class="meta" { (turn.sentence()) }
                        span class="spacer" {}
                        @if held {
                            form method="post" action={ "/app/bots/" (bot) "/computer/lease" } {
                                input type="hidden" name="_csrf" value=(session.csrf);
                                input type="hidden" name="action" value="release";
                                button type="submit" { "Hand back" }
                            }
                        } @else {
                            form method="post" action={ "/app/bots/" (bot) "/computer/lease" } {
                                input type="hidden" name="_csrf" value=(session.csrf);
                                input type="hidden" name="action" value="acquire";
                                button type="submit" { "Take over" }
                            }
                        }
                    }
                }
                @if let Some(blocker) = &screen.blocker {
                    div class="screen-note" { (capitalised(blocker)) }
                } @else if !screen.running {
                    div class="screen-note" {
                        "Not running. Press Start — the picture appears here once the screen is up."
                    }
                } @else if screen.input {
                    // One wrapper for both "starting…" and the picture: the frame swap replaces the
                    // note *inside* it, so the keyboard and pointer listeners bound to the wrapper
                    // survive the first frame instead of needing a reload.
                    div class="screen-input" id="screen-input"
                        data-input-url={ "/app/bots/" (bot) "/computer/input" }
                        data-lease-url={ "/app/bots/" (bot) "/computer/lease" }
                        data-csrf=(session.csrf)
                        data-holds=(if held { "1" } else { "0" })
                        data-width=(screen_width)
                        data-height=(screen_height)
                        tabindex="0" {
                        @if has_frame {
                            img class="screen" src={ "/app/bots/" (bot) "/computer/frame" }
                                data-screen={ "/app/bots/" (bot) "/computer/frame" }
                                alt="The bot's screen. Press it to focus, then click or type.";
                        } @else {
                            div class="screen-note" data-screen-wait={ "/app/bots/" (bot) "/computer/frame" } {
                                "starting… the screen is up and has not drawn its first frame yet."
                            }
                        }
                        // The script writes the refusal here; with script off this is the honest
                        // starting line.
                        p class="meta" id="screen-input-state" { (input_hint) }
                    }
                    // The script writes here when a frame cannot be fetched; with script off the
                    // line stays empty and the picture above is the one that was rendered.
                    p class="meta" id="screen-state" {}
                } @else if has_frame {
                    img class="screen" src={ "/app/bots/" (bot) "/computer/frame" }
                        data-screen={ "/app/bots/" (bot) "/computer/frame" }
                        alt="The bot's screen, as of this page load";
                    // The script writes here when a frame cannot be fetched; with script off the
                    // line stays empty and the picture above is the one that was rendered.
                    p class="meta" id="screen-state" {}
                } @else {
                    // Up, but not drawing yet. A `<div>` rather than an `<img>` with no frame: an
                    // image whose source answers 404 is a broken glyph, and "starting…" is the
                    // truth. The script probes the frame route and swaps this for the picture.
                    div class="screen-note" data-screen-wait={ "/app/bots/" (bot) "/computer/frame" } {
                        "starting… the screen is up and has not drawn its first frame yet."
                    }
                    p class="meta" id="screen-state" {}
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// POST …/computer/start and …/computer/stop
// ---------------------------------------------------------------------------------------------

pub(super) async fn start(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if find_bot(&web, &bot).is_none() {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let answer = crate::display::start(
        State(Arc::clone(&web.app)),
        caller(&web),
        axum::Json(crate::display::StartBody { profile: bot.clone() }),
    )
    .await;
    let outcome = match answer {
        Ok(_) => Ok(STARTED.to_string()),
        Err((_, axum::Json(value))) => Err(detail(&value)),
    };
    web.audit(
        &session,
        "display.start",
        "",
        if outcome.is_ok() { "started" } else { "refused" },
        &bot,
    );
    back_to(&bot, outcome)
}

pub(super) async fn stop(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if find_bot(&web, &bot).is_none() {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    // The press *is* the confirmation: the note beside the button says what stopping ends, so this
    // does not ask the API's "pass confirm: true" question a second time in front of the owner.
    let answer = crate::display::stop(
        State(Arc::clone(&web.app)),
        caller(&web),
        axum::Json(crate::display::StopBody { profile: bot.clone(), confirm: true }),
    )
    .await;
    let outcome = match answer {
        Ok(_) => Ok(STOPPED.to_string()),
        Err((_, axum::Json(value))) => Err(detail(&value)),
    };
    web.audit(
        &session,
        "display.stop",
        "",
        if outcome.is_ok() { "stopped" } else { "refused" },
        &bot,
    );
    back_to(&bot, outcome)
}

/// Redirect to the page with the sentence this press produced — the panel's shape, so a reload can
/// never repeat the write and a notice cannot be mistaken for state.
fn back_to(bot: &str, outcome: Result<String, String>) -> Response {
    let location = match outcome {
        Ok(sentence) => format!("/app/bots/{bot}/computer?notice={}", urlencoding::encode(&sentence)),
        Err(sentence) => format!("/app/bots/{bot}/computer?error={}", urlencoding::encode(&sentence)),
    };
    Redirect::to(&location).into_response()
}

// ---------------------------------------------------------------------------------------------
// POST …/computer/lease — take over, hand back, or renew
// ---------------------------------------------------------------------------------------------

/// The same `POST /v1/display/lease` the Mac's pane calls, with this browser's cookie as the viewer.
///
/// A form press and the page's own heartbeat use the same route: `acquire` takes or renews the
/// single-holder lease, `release` hands it back. Nothing here invents a second lock — the host's
/// lease record is the one the apps read, so "whose turn" cannot differ between them.
pub(super) async fn lease(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if !csrf_ok(&session, &form) {
        return csrf_failure();
    }
    if find_bot(&web, &bot).is_none() {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let action = form.get("action").map(String::as_str).unwrap_or("");
    let acquire = match action {
        "acquire" => true,
        "release" => false,
        _ => {
            return back_to(
                &bot,
                Err("That control did not say whether to take over or hand back.".to_string()),
            )
        }
    };
    let (viewer, minted) = viewer_for(&headers);
    let answer = crate::display::lease(
        State(Arc::clone(&web.app)),
        caller(&web),
        Json(crate::display::LeaseBody {
            profile: bot.clone(),
            action: Some(action.to_string()),
            acquire: None,
            viewer_id: Some(viewer.clone()),
        }),
    )
    .await;
    let outcome = match answer {
        Ok(Json(value)) => {
            if !acquire {
                Ok(HANDED_BACK.to_string())
            } else {
                // Believe the host's answer, not the press: a lease that landed on another viewer
                // is not this browser's to claim.
                let holder = value.pointer("/lease/holder").and_then(Value::as_str).unwrap_or("");
                let held_by = value
                    .pointer("/lease/viewerHash")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if holder == "human" && held_by == display_host::viewer_hash(&viewer) {
                    Ok(TOOK.to_string())
                } else {
                    Err("The host did not hand over the screen.".to_string())
                }
            }
        }
        Err((_, Json(value))) => Err(detail(&value)),
    };
    web.audit(
        &session,
        if acquire { "display.lease.acquire" } else { "display.lease.release" },
        "web",
        if outcome.is_ok() { "accepted" } else { "refused" },
        &bot,
    );
    with_viewer(back_to(&bot, outcome), &viewer, minted)
}

/// `POST …/computer/input` — one pointer or key event from a browser that holds the lease.
///
/// The check is the point: the host's own `POST /v1/display/input` does not arbitrate, because the
/// apps' input rides the viewer socket and a bot's script is allowed to press its own screen. A
/// browser page is a *second* discrete caller, so the page gates it here against the same lease the
/// switch shows. Not holding it answers one sentence, never a silent drop: a click that did nothing
/// is indistinguishable from a broken screen.
pub(super) async fn input(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return json_refusal(StatusCode::CONFLICT, "This host is not set up yet."),
        Gate::Anonymous => return json_refusal(StatusCode::UNAUTHORIZED, "Sign in first."),
    };
    if find_bot(&web, &bot).is_none() {
        return json_refusal(
            StatusCode::NOT_FOUND,
            format!("There is no bot called `{bot}` on this host."),
        );
    }
    let token = body.get("_csrf").and_then(Value::as_str).unwrap_or("");
    if !super::same_token(token, &session.csrf) {
        return json_refusal(
            StatusCode::FORBIDDEN,
            "This press did not carry the page's session token. Reload the page and try again.",
        );
    }
    let (viewer, _) = viewer_for(&headers);
    let viewer_hash = display_host::viewer_hash(&viewer);
    let snapshot = display_status(&web, &bot).await.unwrap_or_default();
    if let Some(sentence) = input_refusal(&snapshot, &viewer_hash) {
        return json_refusal(StatusCode::CONFLICT, sentence);
    }
    if let Some(map) = body.as_object_mut() {
        map.remove("_csrf");
        map.insert("profile".to_string(), json!(bot));
    }
    match crate::display::input(State(Arc::clone(&web.app)), caller(&web), Json(body)).await {
        Ok(Json(value)) => (StatusCode::OK, Json(value)).into_response(),
        Err((status, Json(value))) => (status, Json(value)).into_response(),
    }
}

/// A refusal a script can read: one sentence under `detail`, the same shape the host routes answer.
fn json_refusal(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "detail": message.into() }))).into_response()
}

// ---------------------------------------------------------------------------------------------
// GET …/computer/frame — the newest frame, as the `<img>`'s source
// ---------------------------------------------------------------------------------------------

pub(super) async fn frame(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
) -> Response {
    match gate(&web, &headers) {
        Gate::Ok(..) => {}
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    }
    if find_bot(&web, &bot).is_none() {
        return plain(StatusCode::NOT_FOUND, "there is no such bot");
    }
    let answer = crate::display::thumbnail(
        State(Arc::clone(&web.app)),
        caller(&web),
        Query(crate::display::ProfileQuery { profile: bot.clone() }),
    )
    .await;
    let data_url = match answer {
        Ok(axum::Json(value)) => value
            .get("dataUrl")
            .and_then(Value::as_str)
            .map(str::to_string),
        Err(_) => None,
    };
    let Some(bytes) = data_url.as_deref().and_then(png_bytes) else {
        // No picture is not an error the owner can act on: the page draws "starting…" and the
        // script tries again. Answering with a page here would be a broken image with an essay in
        // it.
        return plain(StatusCode::NOT_FOUND, "the screen has produced no frame yet");
    };
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            // A frame is a moment, not a document: a cached copy would freeze the picture.
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response()
}

fn plain(status: StatusCode, message: &str) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        message.to_string(),
    )
        .into_response()
}

/// The base64 PNG inside `display_host`'s `data:` URL, decoded.
fn png_bytes(data_url: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let encoded = data_url.strip_prefix("data:image/png;base64,")?;
    base64::engine::general_purpose::STANDARD.decode(encoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session() -> Session {
        Session {
            device: "device".to_string(),
            csrf: "token".to_string(),
            created: 0.0,
        }
    }

    /// A host that can run a screen offers both directions of the switch and the picture slot.
    #[test]
    fn a_running_screen_is_a_picture_and_a_stop_button() {
        let status = json!({
            "profile": "aria",
            "running": true,
            "installed": true,
            "display": ":90",
            "geometry": "1440x900",
            "input": true,
        });
        let screen = Screen::from_status(&status, Backend::Host);
        assert!(screen.running);
        assert!(screen.input);
        assert_eq!(screen.blocker, None);
        let markup = body(&session(), "aria", &screen, true, Turn::Free, &ComputerQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("Running on :90"), "{markup}");
        assert!(markup.contains("1440x900"), "{markup}");
        assert!(markup.contains("input available"), "{markup}");
        assert!(markup.contains("action=\"/app/bots/aria/computer/stop\""), "{markup}");
        assert!(!markup.contains("action=\"/app/bots/aria/computer/start\""), "{markup}");
        assert!(markup.contains("data-screen=\"/app/bots/aria/computer/frame\""), "{markup}");
        assert!(markup.contains("value=\"token\""), "the form carries the CSRF token: {markup}");
        // Free is a Take over button, not a Hand back: nobody holds the lease yet.
        assert!(markup.contains(">Take over</button>"), "{markup}");
        assert!(!markup.contains(">Hand back</button>"), "{markup}");
        assert!(markup.contains("data-input-url=\"/app/bots/aria/computer/input\""), "{markup}");
        assert!(markup.contains("data-width=\"1440\""), "the real geometry rides the picture: {markup}");
    }

    /// The page draws the take-over switch, and a press that is not the holder's is refused with a
    /// sentence before it ever reaches the display.
    #[test]
    fn a_free_screen_draws_take_over_and_a_click_without_the_lease_is_refused() {
        let status = json!({
            "profile": "aria",
            "running": true,
            "installed": true,
            "display": ":90",
            "geometry": "1440x900",
            "input": true,
            "lease": null,
        });
        let screen = Screen::from_status(&status, Backend::Host);
        let markup = body(&session(), "aria", &screen, true, Turn::Free, &ComputerQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains(">Take over</button>"), "the control is on the page: {markup}");

        let viewer = display_host::viewer_hash("this-browser");
        let refusal = input_refusal(&status, &viewer).expect("a press without the lease is refused");
        assert!(
            refusal.contains("Press Take over"),
            "the refusal says what to do next, not just no: {refusal}"
        );
        assert!(
            !refusal.contains('\n'),
            "the refusal is one sentence, not a paragraph: {refusal}"
        );
    }

    /// A lease this browser holds turns the switch into Hand back and enables input.
    #[test]
    fn a_lease_this_browser_holds_is_hand_back_and_input_is_allowed() {
        let viewer = "this-browser";
        let status = json!({
            "profile": "aria",
            "running": true,
            "installed": true,
            "display": ":90",
            "geometry": "1440x900",
            "input": true,
            "lease": {"holder": "human", "viewerHash": display_host::viewer_hash(viewer)},
        });
        let screen = Screen::from_status(&status, Backend::Host);
        let turn = Turn::of(&status, &display_host::viewer_hash(viewer));
        assert_eq!(turn, Turn::ThisBrowser);
        assert!(input_refusal(&status, &display_host::viewer_hash(viewer)).is_none());
        let markup = body(&session(), "aria", &screen, true, turn, &ComputerQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains(">Hand back</button>"), "{markup}");
        assert!(!markup.contains(">Take over</button>"), "{markup}");
        assert!(markup.contains("This browser has the screen."), "{markup}");
        assert!(markup.contains("data-holds=\"1\""), "the picture knows it may send input: {markup}");
    }

    /// Someone else's human lease is named, and this browser may not type into it.
    #[test]
    fn another_viewers_lease_says_the_mac_has_it_and_refuses_input() {
        let status = json!({
            "profile": "aria",
            "running": true,
            "installed": true,
            "display": ":90",
            "geometry": "1440x900",
            "input": true,
            "lease": {"holder": "human", "viewerHash": display_host::viewer_hash("the-mac")},
        });
        let screen = Screen::from_status(&status, Backend::Host);
        let ours = display_host::viewer_hash("this-browser");
        assert_eq!(Turn::of(&status, &ours), Turn::Elsewhere);
        assert!(input_refusal(&status, &ours).expect("refused").contains("Another viewer"));
        let markup = body(&session(), "aria", &screen, true, Turn::Elsewhere, &ComputerQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("The Mac has it."), "{markup}");
        assert!(markup.contains(">Take over</button>"), "{markup}");
        assert!(markup.contains("data-holds=\"0\""), "{markup}");
    }

    /// A host with no X: one sentence, and no control that could only fail.
    #[test]
    fn a_host_with_no_display_draws_the_refusal_and_no_controls() {
        let blocker = display_host::refusal(&["Xvfb".to_string(), "x11vnc".to_string()]);
        let status = json!({
            "profile": "aria",
            "running": false,
            "installed": false,
            "display": null,
            "geometry": "1440x900",
            "blocker": blocker,
        });
        let screen = Screen::from_status(&status, Backend::Host);
        let markup = body(&session(), "aria", &screen, false, Turn::Free, &ComputerQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("no display"), "{markup}");
        assert!(markup.contains("Xvfb"), "the refusal names what to install: {markup}");
        assert!(markup.contains("This host has no display"), "the sentence opens the card: {markup}");
        assert_eq!(markup.matches("no display").count(), 1, "the refusal is printed once: {markup}");
        assert!(!markup.contains("computer/start"), "no Start button on a host with no display: {markup}");
        assert!(!markup.contains("computer/stop"), "{markup}");
        assert!(!markup.contains("<img"), "no broken picture: {markup}");
    }

    /// A screen that is up but has not drawn yet says "starting…", never a broken image.
    #[test]
    fn a_screen_without_a_frame_yet_says_starting() {
        let status = json!({
            "profile": "aria",
            "running": true,
            "installed": true,
            "display": ":90",
            "geometry": "1280x800",
            "input": true,
        });
        let screen = Screen::from_status(&status, Backend::Host);
        let markup = body(&session(), "aria", &screen, false, Turn::Free, &ComputerQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("starting…"), "{markup}");
        assert!(markup.contains("data-screen-wait=\"/app/bots/aria/computer/frame\""), "{markup}");
        assert!(!markup.contains("<img"), "a picture that does not exist is not drawn: {markup}");
    }

    /// The engine backend has a screen but no discrete input from this host, and says so instead of
    /// offering input it cannot deliver.
    #[test]
    fn an_engines_screen_says_where_input_goes() {
        let status = json!({
            "profile": "aria",
            "running": true,
            "installed": true,
            "display": ":90",
            "geometry": "1440x900",
        });
        let screen = Screen::from_status(&status, Backend::Engine);
        assert!(!screen.input);
        let markup = body(&session(), "aria", &screen, true, Turn::Free, &ComputerQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("no input from this host"), "{markup}");
    }

    #[test]
    fn a_data_url_is_decoded_and_anything_else_is_not() {
        // "PNG" in base64 — enough to prove the prefix is stripped and the bytes come back.
        assert_eq!(png_bytes("data:image/png;base64,UE5H"), Some(b"PNG".to_vec()));
        assert_eq!(png_bytes("data:image/jpeg;base64,UE5H"), None);
        assert_eq!(png_bytes("not a data url"), None);
    }
}
