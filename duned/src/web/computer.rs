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

use super::{csrf_failure, csrf_ok, find_bot, gate, Gate, Section, Session, Web};
use crate::display_host::{self, Backend};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// The sentence this page shows when a start or a stop succeeded: short, and in the past tense.
const STARTED: &str = "Started. The screen is this bot's own; nothing else on this host was touched.";
const STOPPED: &str = "Stopped. Whatever was on the screen is gone with it.";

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
    // One capture, only to answer "is there a picture yet". The `<img>` then fetches its own copy
    // from `…/computer/frame`, which is the copy the script swaps: embedding this one would need a
    // `data:` URL the page's CSP refuses.
    let drawn = screen.running && has_frame(&web, &bot).await;

    let roster = super::roster::read(&web).await;
    Html(super::shell(
        &web,
        &session,
        &roster,
        "Computer",
        Some(&bot),
        Section::Computer,
        body(&session, &bot, &screen, drawn, &query),
    ))
    .into_response()
}

/// The page, given what the host answered. Separate from the handler so a test can draw both the
/// running and the refused screen without a display on the machine.
fn body(
    session: &Session,
    bot: &str,
    screen: &Screen,
    has_frame: bool,
    query: &ComputerQuery,
) -> Markup {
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
                @if let Some(blocker) = &screen.blocker {
                    div class="screen-note" { (capitalised(blocker)) }
                } @else if !screen.running {
                    div class="screen-note" {
                        "Not running. Press Start — the picture appears here once the screen is up."
                    }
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
        let markup = body(&session(), "aria", &screen, true, &ComputerQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("Running on :90"), "{markup}");
        assert!(markup.contains("1440x900"), "{markup}");
        assert!(markup.contains("input available"), "{markup}");
        assert!(markup.contains("action=\"/app/bots/aria/computer/stop\""), "{markup}");
        assert!(!markup.contains("action=\"/app/bots/aria/computer/start\""), "{markup}");
        assert!(markup.contains("data-screen=\"/app/bots/aria/computer/frame\""), "{markup}");
        assert!(markup.contains("value=\"token\""), "the form carries the CSRF token: {markup}");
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
        let markup = body(&session(), "aria", &screen, false, &ComputerQuery { notice: None, error: None })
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
        let markup = body(&session(), "aria", &screen, false, &ComputerQuery { notice: None, error: None })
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
        let markup = body(&session(), "aria", &screen, true, &ComputerQuery { notice: None, error: None })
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
