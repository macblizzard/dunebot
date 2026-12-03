//! The harness version board, for the browser.
//!
//! `/app/providers` is the web app's harness-login page. It already draws one card per driver and
//! writes a login where the CLI reads it; what it could not say was **which version** that CLI is,
//! whether the image's pin is newer, or how to move it forward. The host has answered all three since
//! `GET /v1/harness` and the two update routes landed, but a browser holds a session cookie rather
//! than a device bearer, so it cannot call `/v1` itself. These three routes are the same work behind
//! the page's own gate, and the card's version line is drawn from the same `update::rows` the apps
//! read — one board, not a second one that could disagree.
//!
//! Nothing here reads a credential. A driver id, a job id and the session's CSRF token are the whole
//! input; the output is a version, a package name, a sentence the host wrote, and a job's state.

use super::{gate, Gate, Session, Web};
use crate::harness::update;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use maud::{html, Markup};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

/// The signed-in caller, or the one sentence a script can print. A JSON route answers JSON: a login
/// redirect would be followed by `fetch` and parsed as a job, which is how a refusal becomes a code.
fn session_or_refusal(web: &Web, headers: &HeaderMap) -> Result<Session, Response> {
    match gate(web, headers) {
        Gate::Ok(_, session) => Ok(session),
        Gate::Unset => Err(json_refusal(StatusCode::CONFLICT, "This host is not set up yet.")),
        Gate::Anonymous => Err(json_refusal(StatusCode::UNAUTHORIZED, "Sign in first.")),
    }
}

/// One sentence, in the same `detail` shape the `/v1` refusals use, so the script has one place to
/// read a reason from and never has to invent one out of a status code.
fn json_refusal(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "detail": message.into() }))).into_response()
}

/// `GET /app/harness` — the board the apps read, behind the browser's session.
///
/// The page renders the same rows server-side on its first paint; the script reads this again after
/// an install so the number it shows is the binary's new answer, not a guess from the job.
pub(super) async fn board(State(web): State<Arc<Web>>, headers: HeaderMap) -> Response {
    let _session = match session_or_refusal(&web, &headers) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let path_env = std::env::var_os("PATH");
    update::refresh_upstream().await;
    let rows = update::rows(path_env.as_deref());
    Json(json!({
        "drivers": rows,
        "packageManager": {
            "program": update::PACKAGE_MANAGER,
            "installed": update::package_manager_installed(path_env.as_deref()),
        },
        "installPrefix": update::install_prefix().to_string_lossy(),
        "installBin": update::install_bin(&update::install_prefix()).to_string_lossy(),
    }))
    .into_response()
}

/// `POST /app/harness/{driver}/update` — start one install, answer its job.
///
/// The form body carries the session's CSRF token, the same token every other write on this page
/// carries. A refusal is the host's own sentence in `detail`: the route that knows why a driver
/// cannot be updated is `update::start`, and this handler does not paraphrase it.
pub(super) async fn start(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Path(driver): Path<String>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match session_or_refusal(&web, &headers) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !super::csrf_ok(&session, &form) {
        return json_refusal(
            StatusCode::FORBIDDEN,
            "This request did not carry the page's session token; reload the page and try again.",
        );
    }
    match update::start(&driver) {
        Ok(job) => {
            web.audit(&session, "harness.update", &driver, "started", &job.id);
            (StatusCode::ACCEPTED, Json(json!({ "job": job }))).into_response()
        }
        Err((status, code, message)) => {
            web.audit(&session, "harness.update", &driver, "refused", code);
            (status, Json(json!({ "detail": message, "code": code }))).into_response()
        }
    }
}

/// `GET /app/harness/{driver}/update/{job}` — poll one job.
pub(super) async fn job(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Path((driver, job)): Path<(String, String)>,
) -> Response {
    if let Err(response) = session_or_refusal(&web, &headers) {
        return response;
    }
    match update::read_job(&driver, &job) {
        Ok(job) => Json(json!({ "job": job })).into_response(),
        Err((status, code, message)) => {
            (status, Json(json!({ "detail": message, "code": code }))).into_response()
        }
    }
}

/// The version block on one driver's card.
///
/// `None` is a host that did not list the driver: one sentence, and no number it cannot stand
/// behind. A null `update_available` is drawn as *unknown*, never as *up to date* — the host says
/// there is no image pin to compare against, and this line says exactly that.
///
/// The installed number is printed **once**, from `version_number`. `version` is the raw
/// `--version` line and can carry the tool's name (`opencode v2.4.3`, `omp/19.4.0`), so it is the
/// normalised number that gets a `v` — never the raw line, which used to read `vopencode v2.4.3`.
pub(super) fn versions(row: Option<&update::Row>, driver: &str, csrf: &str) -> Markup {
    html! {
        div class="harness-version" data-harness-version=(driver) {
            @if let Some(row) = row {
                p class="harness-numbers" {
                    span class="harness-installed" data-harness-installed=(driver) {
                        @if let Some(number) = &row.version_number {
                            "v" (number)
                        } @else if let Some(raw) = &row.version {
                            (raw)
                        } @else {
                            "no version"
                        }
                    }
                    " · "
                    @if let Some(built) = &row.built_version {
                        span class="meta" { "image " code { (built) } }
                    } @else {
                        span class="meta" { "no image version" }
                    }
                    // The vendor's newest version beside the image's pin, only when it says
                    // something the pin does not. An upstream that matches the pin is the same
                    // number twice; an upstream that could not be learned prints nothing, never a
                    // guess.
                    span class="harness-upstream" data-harness-upstream=(driver) {
                        @if let Some(upstream) = &row.upstream_version {
                            @if row.built_version.as_deref() != Some(upstream.as_str()) {
                                " → "
                                code { (upstream) }
                            }
                        }
                    }
                }
                @if row.update_available == Some(true) {
                    p class="harness-marker available" data-harness-marker=(driver) {
                        "Update available"
                        @if row.relation == "behind-upstream" {
                            @if let Some(upstream) = &row.upstream_version {
                                " — " code { (upstream) }
                            }
                        } @else if let Some(built) = &row.built_version {
                            " — " code { (built) }
                        }
                    }
                } @else if row.update_available == Some(false) {
                    p class="harness-marker current" data-harness-marker=(driver) { "Up to date" }
                } @else {
                    p class="harness-marker unknown" data-harness-marker=(driver) {
                        "No image version to compare against"
                    }
                }
                // A control is drawn only where there is something to press: a driver in step has
                // no marker, no note and no button. An update that is available is either an npm
                // install (button) or image-baked (the host's sentence and no button) — never a
                // button the host would refuse.
                @if row.update_available == Some(true) {
                    @if row.updatable {
                        div class="harness-actions" {
                            button type="button" class="button small" data-harness-update
                                   data-driver=(row.id) data-csrf=(csrf) { "Update" }
                            p class="harness-progress meta" data-harness-progress=(driver) hidden {}
                        }
                    } @else if let Some(note) = &row.note {
                        p class="harness-note meta" data-harness-note=(driver) { (note) }
                    }
                }
            } @else {
                p class="harness-note meta" {
                    "This host did not report a version for this harness."
                }
            }
        }
    }
}
