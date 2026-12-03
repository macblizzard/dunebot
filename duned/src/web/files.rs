//! The host's file store, in the browser: the delete confirm, and the old list's redirect.
//!
//! Shared files used to have a page of their own at `/app/files`. The owner's ask was that the
//! files a bot shares appear in that bot's Library — the pane every app already has — so the list
//! moved there (`web/library.rs`). `/app/files` now redirects to the bot list rather than showing a
//! second copy of the same rows, and only the delete question and answer stay here.
//!
//! Nothing here invents an address. The listing's links are built by `rows` with
//! `files::signed_path` and the request's own `Host`, so a page opened on the tailnet hands a
//! tailnet link and one opened on `localhost` stays local. A delete lands back on the bot's
//! Library, where the row the owner pressed actually was.

use super::{gate, Gate, Section, Session, Web};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use maud::html;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;

/// One row as the Library draws it: the stored row, and the signed link when the host could mint
/// one.
pub(super) struct Row {
    pub(super) bot: String,
    pub(super) name: String,
    pub(super) size: i64,
    pub(super) created: String,
    pub(super) url: Option<String>,
    /// Why there is no link, when there is none: the host's sentence, not a second paraphrase.
    pub(super) reason: Option<String>,
}

pub(super) fn human_size(bytes: i64) -> String {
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

/// The host's rows, filtered to one bot's files when `bot` is given, with a fresh link each.
pub(super) fn rows(web: &Web, headers: &HeaderMap, bot: Option<&str>) -> Result<Vec<Row>, String> {
    // The same decision the API makes: a real origin is kept, a loopback one is replaced by the
    // host's configured public base, and with neither the row carries the reason instead of a
    // `127.0.0.1` link the owner's phone cannot open.
    let origin = crate::files::origin_for(&web.app.store, headers);
    let key = crate::files::host_key(&web.app.home)?;
    let exp = crate::pairing::now() as i64 + crate::files::LINK_TTL_SECONDS;
    let mut out = Vec::new();
    for file in web.app.store.host_files(bot) {
        if !crate::files::stored_path(&web.home, &file.bot, &file.name).is_file() {
            continue;
        }
        let url = origin.base.as_ref().map(|base| {
            format!(
                "{base}{}",
                crate::files::signed_path(&file.bot, &file.name, &key, exp)
            )
        });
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
            reason: origin.reason.clone(),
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
            urlencoding::encode("/app/bots")
        ))
        .into_response()),
    }
}

/// `/app/files` used to be a second list of the same rows. Shared files now live in each bot's
/// Library, so this address only sends the owner to the bot list rather than showing a duplicate.
pub(super) async fn page(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = require_session(&web, &headers) {
        return response;
    }
    Redirect::to("/app/bots").into_response()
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
            "/app/bots?error={}",
            urlencoding::encode("That is not a file this host stores.")
        ))
        .into_response();
    }
    let roster = super::roster::read(&web).await;
    let library = format!("/app/bots/{}/library", query.bot);
    let markup = html! {
        div class="topbar" {
            a class="button ghost" href=(library) { "Library" }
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
                    a class="button ghost" href=(library) { "Keep it" }
                }
            }
        }
    };
    Html(super::shell(&web, &session, &roster, "Delete file", Some(&query.bot),
                      Section::Library, markup))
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
    if !crate::files::valid_bot(&bot) || !crate::files::valid_name(&name) {
        return Redirect::to(&format!(
            "/app/bots?error={}",
            urlencoding::encode("That is not a file this host stores.")
        ))
        .into_response();
    }
    // The same handler the apps call, so the row, the bytes and the audit line cannot disagree.
    let answer = crate::files::delete(
        State(Arc::clone(&web.app)),
        axum::extract::Path((bot.clone(), name.clone())),
        super::panel::as_caller(&web),
    )
    .await;
    let library = format!("/app/bots/{bot}/library");
    match answer {
        Ok(_) => {
            web.audit(&session, "web.files", &name, "deleted", "");
            Redirect::to(&format!(
                "{library}?notice={}",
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
                "{library}?error={}",
                urlencoding::encode(&message)
            ))
            .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_a_person_reads_it() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(46 * 1024), "46 KB");
        assert_eq!(human_size(2_621_440), "2.5 MB");
    }
}
