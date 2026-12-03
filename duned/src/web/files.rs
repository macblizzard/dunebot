//! `/app/files` — the host's own file store in the browser.
//!
//! The same rows `GET /v1/files` serves the apps: every file a bot saved, newest first, with its
//! size, when it arrived, the signed link the host minted for **this** request's origin, and the
//! two verbs that matter — copy the link, open it. Delete is a page of its own, because a link
//! already handed over stops working when the file goes and a one-click row is too easy to press.
//!
//! Nothing here invents an address. A link is built with `files::signed_path` on the request's own
//! origin, or on the host's configured public base when that origin is loopback. With neither, the
//! row carries the host's `reason` sentence and no link — never a `127.0.0.1` one.

use super::{gate, Gate, Section, Session, Web};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Deserialize)]
pub(super) struct FilesQuery {
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// One row as the page draws it: the stored row, and the signed link when the host could mint one.
struct Row {
    bot: String,
    name: String,
    size: i64,
    created: String,
    url: Option<String>,
    /// Why there is no link, when there is none. The host's sentence, not a second paraphrase.
    reason: Option<String>,
}

fn human_size(bytes: i64) -> String {
    let mut value = bytes.max(0) as f64;
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} B", value as i64)
    } else if value < 10.0 {
        format!("{value:.1} {}", units[unit])
    } else {
        format!("{value:.0} {}", units[unit])
    }
}

/// The host's rows, filtered to files whose bytes are still there, with a fresh link each.
fn rows(web: &Web, headers: &HeaderMap) -> Result<Vec<Row>, String> {
    let origin = crate::files::origin_for(&web.app.store, headers);
    let key = crate::files::host_key(&web.app.home)?;
    let exp = crate::pairing::now() as i64 + crate::files::LINK_TTL_SECONDS;
    let mut out = Vec::new();
    for file in web.app.store.host_files(None) {
        if !crate::files::stored_path(&web.home, &file.bot, &file.name).is_file() {
            continue;
        }
        let url = origin.base.as_ref().map(|base| {
            format!(
                "{base}{}",
                crate::files::signed_path(&file.bot, &file.name, &key, exp)
            )
        });
        let reason = if url.is_none() { origin.reason.clone() } else { None };
        out.push(Row {
            bot: file.bot,
            name: file.name,
            size: file.size,
            created: crate::backup::iso_at(file.created_at.max(0.0) as u64)
                .chars()
                .take(16)
                .collect::<String>()
                .replace('T', " "),
            url,
            reason,
        });
    }
    Ok(out)
}

fn require_session(web: &Web, headers: &HeaderMap) -> Result<Session, Response> {
    match gate(web, headers) {
        Gate::Ok(_, session) => Ok(session),
        Gate::Unset => Err(Redirect::to("/setup").into_response()),
        Gate::Anonymous => Err(Redirect::to(&format!(
            "/app/login?next={}",
            urlencoding::encode("/app/files")
        ))
        .into_response()),
    }
}

pub(super) async fn page(
    State(web): State<Arc<Web>>,
    Query(query): Query<FilesQuery>,
    headers: HeaderMap,
) -> Response {
    let session = match require_session(&web, &headers) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let listing = rows(&web, &headers);
    let roster = super::roster::read(&web).await;
    Html(super::shell(
        &web,
        &session,
        &roster,
        "Files",
        None,
        Section::Files,
        body(&listing, &query),
    ))
    .into_response()
}

fn body(
    listing: &Result<Vec<Row>, String>,
    query: &FilesQuery,
) -> Markup {
    html! {
        div class="topbar" {
            a class="button ghost" href="/app/settings" { "Settings" }
            h1 { "Files" }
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
                h2 { "Files bots shared with you" }
                p class="meta" {
                    "A link downloads on your phone or Mac without a sign-in and lasts seven days. "
                    "A single file may be up to 100 MB. Deleting one stops its link working."
                }
                @match listing {
                    Err(error) => {
                        div class="notice bad" role="alert" {
                            "The list could not be read: " (error)
                        }
                    }
                    Ok(files) if files.is_empty() => {
                        div class="empty" {
                            p { "No files yet." }
                            p class="meta" {
                                "When a bot shares one — a report, a picture, a build — it appears here with its link."
                            }
                        }
                    }
                    Ok(files) => {
                        table {
                            thead {
                                tr {
                                    th { "File" }
                                    th { "Bot" }
                                    th { "Size" }
                                    th { "Added" }
                                    th {}
                                }
                            }
                            tbody {
                                @for file in files {
                                    tr {
                                        td {
                                            span class="settings-label" { (file.name) }
                                        }
                                        td class="meta" { (file.bot) }
                                        td class="meta" { (human_size(file.size)) }
                                        td class="meta" { (file.created) " UTC" }
                                        td {
                                            @match &file.url {
                                                Some(url) => {
                                                    a class="button small" href=(url) { "Open" }
                                                    button type="button" class="button small ghost"
                                                           data-copy-url=(url) { "Copy link" }
                                                }
                                                None => {
                                                    span class="meta" {
                                                        (file.reason.as_deref()
                                                            .unwrap_or("The host answered no link"))
                                                    }
                                                }
                                            }
                                            a class="button small ghost"
                                              href=(format!(
                                                  "/app/files/delete?bot={}&name={}",
                                                  urlencoding::encode(&file.bot),
                                                  urlencoding::encode(&file.name)
                                              )) { "Delete" }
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
}

// ---------------------------------------------------------------------------------------------
// GET /app/files/delete — the question
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize)]
pub(super) struct DeleteQuery {
    #[serde(default)]
    bot: String,
    #[serde(default)]
    name: String,
}

pub(super) async fn confirm(
    State(web): State<Arc<Web>>,
    Query(query): Query<DeleteQuery>,
    headers: HeaderMap,
) -> Response {
    let session = match require_session(&web, &headers) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !crate::files::valid_bot(&query.bot) || !crate::files::valid_name(&query.name) {
        return Redirect::to(&format!(
            "/app/files?error={}",
            urlencoding::encode("That is not a file this host stores.")
        ))
        .into_response();
    }
    let roster = super::roster::read(&web).await;
    let markup = html! {
        div class="topbar" {
            a class="button ghost" href="/app/files" { "Files" }
            h1 { "Delete file" }
            span class="spacer" {}
        }
        div class="page" {
            section class="card" {
                h2 { "Delete " (query.name) "?" }
                p {
                    "The file is removed from this host, and any link already handed to someone "
                    "stops working. This cannot be undone."
                }
                form method="post" action="/app/files/delete" {
                            input type="hidden" name="bot" value=(query.bot);
                    input type="hidden" name="name" value=(query.name);
                    button type="submit" class="button" { "Delete the file" }
                    a class="button ghost" href="/app/files" { "Keep it" }
                }
            }
        }
    };
    Html(super::shell(&web, &session, &roster, "Delete file", None, Section::Files, markup))
        .into_response()
}

// ---------------------------------------------------------------------------------------------
// POST /app/files/delete — the answer
// ---------------------------------------------------------------------------------------------

pub(super) async fn delete(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match require_session(&web, &headers) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let bot = form.get("bot").cloned().unwrap_or_default();
    let name = form.get("name").cloned().unwrap_or_default();
    // The same handler the apps call, so the row, the bytes and the audit line cannot disagree.
    let answer = crate::files::delete(
        State(Arc::clone(&web.app)),
        axum::extract::Path((bot.clone(), name.clone())),
        super::panel::as_caller(&web),
    )
    .await;
    match answer {
        Ok(_) => {
            web.audit(&session, "web.files", &name, "deleted", "");
            Redirect::to(&format!(
                "/app/files?notice={}",
                urlencoding::encode(&format!("Deleted {name}. Its link no longer works."))
            ))
            .into_response()
        }
        Err((_status, axum::Json(value))) => {
            let message = value
                .get("detail")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("the host refused the delete")
                .to_string();
            web.audit(&session, "web.files", &name, "refused", &message);
            Redirect::to(&format!(
                "/app/files?error={}",
                urlencoding::encode(&message)
            ))
            .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session {
            device: "device".to_string(),
            csrf: "token".to_string(),
            created: 0.0,
        }
    }

    #[test]
    fn a_row_draws_its_link_and_the_three_verbs() {
        let listing = Ok(vec![Row {
            bot: "mo".to_string(),
            name: "2026-12-03-report.pdf".to_string(),
            size: 47104,
            created: "2026-12-03 09:25".to_string(),
            url: Some("https://dune.example/files/mo/2026-12-03-report.pdf?sig=ab&exp=1".to_string()),
            reason: None,
        }]);
        let markup = body(&listing, &FilesQuery { notice: None, error: None }).into_string();
        assert!(markup.contains("2026-12-03-report.pdf"), "{markup}");
        assert!(markup.contains("46 KB"), "the size is human: {markup}");
        assert!(markup.contains("data-copy-url="), "there is a copy verb: {markup}");
        assert!(markup.contains("href=\"https://dune.example/files/mo/"), "{markup}");
        assert!(markup.contains("/app/files/delete?bot=mo"), "{markup}");
    }

    #[test]
    fn a_row_without_a_link_says_so_rather_than_inventing_one() {
        let listing = Ok(vec![Row {
            bot: "mo".to_string(),
            name: "kept.bin".to_string(),
            size: 12,
            created: "2026-12-03 09:25".to_string(),
            url: None,
            reason: Some(crate::files::NO_PUBLIC_URL_REASON.to_string()),
        }]);
        let markup = body(&listing, &FilesQuery { notice: None, error: None }).into_string();
        assert!(markup.contains("no public address set"), "{markup}");
        assert!(markup.contains("Public address"), "{markup}");
        assert!(!markup.contains("data-copy-url="), "{markup}");
        assert!(!markup.contains("/files/mo/kept"), "{markup}");
    }

    #[test]
    fn an_empty_store_is_an_empty_state_not_an_error() {
        let markup = body(&Ok(Vec::new()), &FilesQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("No files yet"), "{markup}");
    }

    #[test]
    fn a_size_is_a_person_reads_it() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(46 * 1024), "46 KB");
        assert_eq!(human_size(2_621_440), "2.5 MB");
    }
}
