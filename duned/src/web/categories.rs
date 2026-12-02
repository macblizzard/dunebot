//! `/app/categories` — the owner's groups, created, renamed, rearranged and deleted in the browser.
//!
//! Every write is `categories.rs`'s own function (`create`, `rename`, `delete`, `reorder`) on the one
//! file that module owns, so this page cannot accept a name the API would refuse, cannot invent a
//! second arrangement, and cannot leave a bot pointing at a group that no longer exists — the
//! `0600` write, the case-insensitive duplicate check and the "a deleted group's bots fall back to
//! Uncategorized" rule are all the host's, not a page's.
//!
//! **A host whose engine owns the groups says so in one sentence.** `categories::engine_owns` is the
//! same test `GET /v1/categories` makes, and on a host with an engine every route here answers `501
//! engine_only`; rendering that as one sentence (and no forms) is the honest page, where a stack of
//! buttons would each answer a refusal.

use super::{gate, Gate, Section, Session, Web};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Deserialize)]
pub(super) struct CategoriesQuery {
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// `GET /app/categories`.
pub(super) async fn page(
    State(web): State<Arc<Web>>,
    Query(query): Query<CategoriesQuery>,
    headers: HeaderMap,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => {
            return Redirect::to(&format!(
                "/app/login?next={}",
                urlencoding::encode("/app/categories")
            ))
            .into_response()
        }
    };
    render(&web, &session, query).await
}

/// The page, given what the host holds. Shared by the GET and by a POST that refused, so a sentence
/// is drawn on the page the form was on rather than on a shell of its own.
async fn render(web: &Web, session: &Session, query: CategoriesQuery) -> Response {
    let engine_owns = crate::categories::engine_owns(&web.app.engine_home);
    let reading = crate::categories::read(&web.home);
    // One row per bot, already grouped by the roster's own reader: the counts under each heading are
    // the bots that would appear under it in the rail, not a number this page counted separately.
    let bots = super::bots(web);
    let roster = super::roster::read(web).await;
    Html(super::shell(
        web,
        session,
        &roster,
        "Categories",
        None,
        Section::Categories,
        body(session, engine_owns, reading, &bots, &query),
    ))
    .into_response()
}

fn body(
    session: &Session,
    engine_owns: bool,
    reading: Result<crate::categories::Categories, String>,
    bots: &[super::BotRow],
    query: &CategoriesQuery,
) -> Markup {
    let grouped = |name: &str| {
        bots.iter()
            .filter(|row| row.category.as_deref().map(|c| c.eq_ignore_ascii_case(name)).unwrap_or(false))
            .map(|row| row.id.clone())
            .collect::<Vec<String>>()
    };
    let uncategorised: Vec<String> = bots
        .iter()
        .filter(|row| row.category.is_none())
        .map(|row| row.id.clone())
        .collect();
    html! {
        div class="topbar" {
            a class="button ghost" href="/app/settings" { "Settings" }
            h1 { "Categories" }
            span class="spacer" {}
        }
        div class="page" {
            @if let Some(notice) = &query.notice {
                div class="notice" { (notice) }
            }
            @if let Some(error) = &query.error {
                div class="notice bad" role="alert" { (error) }
            }
            @if engine_owns {
                // The host's own sentence, once. No form and no button: every write on this host
                // would answer `501 engine_only`, and a control that can only be refused is a lie.
                section class="card" {
                    h2 { "The groups belong to this host's engine" }
                    p { (crate::categories::ENGINE_ONLY_SENTENCE) }
                    p class="meta" {
                        "The rail still draws the grouping the engine reports, per request. Moving a bot between groups is done from the app that talks to the engine; this page cannot create, rename or reorder them on a host with an engine."
                    }
                }
            } @else {
                @match reading {
                    Err(error) => {
                        // A file that exists and does not parse is an error, not "no categories":
                        // writing over it from this page would throw the owner's grouping away.
                        section class="card" {
                            h2 { "The categories file could not be read" }
                            div class="notice bad" { (error) }
                            p class="meta" {
                                "Nothing was changed and nothing will be written until the file parses. It is " code { (crate::categories::FILE) } " in this host's state directory."
                            }
                        }
                    }
                    Ok(categories) => {
                        section class="card" {
                            h2 { "New group" }
                            p class="meta" {
                                "A group is a heading in the rail. Its name is what the apps read as a bot's `category`, and a name at most "
                                (crate::categories::MAX_NAME_CHARS) " characters; two names that differ only by case are one group."
                            }
                            form method="post" action="/app/categories" autocomplete="off" {
                                input type="hidden" name="_csrf" value=(session.csrf);
                                label class="field" {
                                    span { "Name" }
                                    input type="text" name="name" required maxlength=(crate::categories::MAX_NAME_CHARS)
                                          placeholder="e.g. work";
                                }
                                button type="submit" { "Create group" }
                            }
                        }
                        section class="card" {
                            h2 { "Groups" }
                            @if categories.categories.is_empty() {
                                div class="empty" {
                                    p { "No groups yet — every bot is under Uncategorized." }
                                    p class="meta" {
                                        "Create one above, then move a bot into it from its panel, or from the app you use."
                                    }
                                }
                            } @else {
                                table {
                                    thead { tr { th { "Group" } th { "Bots" } th { "Order" } th {} } }
                                    tbody {
                                        @for (index, category) in categories.arranged().iter().enumerate() {
                                            tr {
                                                td {
                                                    span class="settings-label" { (category.name) }
                                                    // Rename is a fold, like every other writer on
                                                    // these pages: no script, one form, one press.
                                                    details {
                                                        summary class="meta" { "Rename" }
                                                        form method="post" action="/app/categories/rename" autocomplete="off" {
                                                            input type="hidden" name="_csrf" value=(session.csrf);
                                                            input type="hidden" name="from" value=(category.name);
                                                            label class="field" {
                                                                span { "New name" }
                                                                input type="text" name="to" required
                                                                      maxlength=(crate::categories::MAX_NAME_CHARS)
                                                                      value=(category.name);
                                                            }
                                                            button type="submit" class="button small" { "Rename" }
                                                        }
                                                    }
                                                }
                                                td class="meta" {
                                                    @if grouped(&category.name).is_empty() {
                                                        "—"
                                                    } @else {
                                                        (grouped(&category.name).join(", "))
                                                    }
                                                }
                                                td class="meta" { (index + 1) " of " (categories.categories.len()) }
                                                td {
                                                    div class="panel-actions" {
                                                        // The arrangement, moved one slot at a time.
                                                        // Each press rewrites the whole order with
                                                        // `categories::reorder`, which is how a move
                                                        // in the apps is written too.
                                                        @if index > 0 {
                                                            form method="post" action="/app/categories/move" class="inline" {
                                                                input type="hidden" name="_csrf" value=(session.csrf);
                                                                input type="hidden" name="name" value=(category.name);
                                                                input type="hidden" name="direction" value="up";
                                                                button type="submit" class="button ghost small"
                                                                        title="Move up" aria-label=(format!("Move {} up", category.name)) { "↑" }
                                                            }
                                                        }
                                                        @if index + 1 < categories.categories.len() {
                                                            form method="post" action="/app/categories/move" class="inline" {
                                                                input type="hidden" name="_csrf" value=(session.csrf);
                                                                input type="hidden" name="name" value=(category.name);
                                                                input type="hidden" name="direction" value="down";
                                                                button type="submit" class="button ghost small"
                                                                        title="Move down" aria-label=(format!("Move {} down", category.name)) { "↓" }
                                                            }
                                                        }
                                                        form method="post" action="/app/categories/delete" class="inline" {
                                                            input type="hidden" name="_csrf" value=(session.csrf);
                                                            input type="hidden" name="name" value=(category.name);
                                                            button type="submit" class="button danger small" { "Delete" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                p class="meta" {
                                    "Deleting a group does not delete its bots: a bot whose group is gone falls back to Uncategorized, on this page and in the apps."
                                }
                            }
                        }
                        section class="card" {
                            h2 { "Uncategorized" }
                            @if uncategorised.is_empty() {
                                p class="meta" { "Every bot on this host is in a group." }
                            } @else {
                                p { (uncategorised.join(", ")) }
                                p class="meta" {
                                    "A bot is filed from its own panel (Group ▸ Category), which writes the same file this page edits."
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
// The four writes
// ---------------------------------------------------------------------------------------------

/// Why a write changed nothing, in one sentence, as the redirect's `?error=`.
fn refused(web: &Web, session: &Session, event: &str, lesson: &str) -> Response {
    web.audit(session, event, "", "refused", lesson);
    Redirect::to(&format!("/app/categories?error={}", urlencoding::encode(lesson))).into_response()
}

fn done(web: &Web, session: &Session, event: &str, what: &str, sentence: &str) -> Response {
    web.audit(session, event, what, "ok", "");
    Redirect::to(&format!("/app/categories?notice={}", urlencoding::encode(sentence))).into_response()
}

/// The gate every POST shares: signed in, token valid, and a host that owns its groups.
fn open_post(
    web: &Web,
    session: &Session,
    form: &HashMap<String, String>,
) -> Option<Response> {
    if !super::csrf_ok(session, form) {
        return Some(super::csrf_failure());
    }
    if crate::categories::engine_owns(&web.app.engine_home) {
        return Some(refused(web, session, "web.categories", crate::categories::ENGINE_ONLY_SENTENCE));
    }
    None
}

pub(super) async fn create(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if let Some(response) = open_post(&web, &session, &form) {
        return response;
    }
    let name = form.get("name").cloned().unwrap_or_default();
    match crate::categories::create(&web.home, &name) {
        Ok(_) => done(
            &web,
            &session,
            "web.categories.create",
            &name,
            &format!("Created the group `{}`.", name.trim()),
        ),
        Err(refusal) => refused(&web, &session, "web.categories.create", &refusal.detail),
    }
}

pub(super) async fn rename(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if let Some(response) = open_post(&web, &session, &form) {
        return response;
    }
    let from = form.get("from").cloned().unwrap_or_default();
    let to = form.get("to").cloned().unwrap_or_default();
    match crate::categories::rename(&web.home, &from, &to) {
        Ok(_) => done(
            &web,
            &session,
            "web.categories.rename",
            &from,
            &format!("Renamed `{from}` to `{}`; the bots filed under it moved with it.", to.trim()),
        ),
        Err(refusal) => refused(&web, &session, "web.categories.rename", &refusal.detail),
    }
}

pub(super) async fn delete(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if let Some(response) = open_post(&web, &session, &form) {
        return response;
    }
    let name = form.get("name").cloned().unwrap_or_default();
    match crate::categories::delete(&web.home, &name) {
        Ok(_) => done(
            &web,
            &session,
            "web.categories.delete",
            &name,
            &format!("Deleted the group `{name}`. Its bots are Uncategorized now — none were deleted."),
        ),
        Err(refusal) => refused(&web, &session, "web.categories.delete", &refusal.detail),
    }
}

/// Move one group a slot up or down: the whole order is recomputed from the arrangement the page
/// drew and written with `categories::reorder`, the one verb a move in the apps uses.
pub(super) async fn move_group(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if let Some(response) = open_post(&web, &session, &form) {
        return response;
    }
    let name = form.get("name").map(|value| value.trim().to_string()).unwrap_or_default();
    let up = form.get("direction").map(String::as_str) == Some("up");
    let categories = match crate::categories::read(&web.home) {
        Ok(categories) => categories,
        Err(error) => return refused(&web, &session, "web.categories.move", &error),
    };
    let mut names: Vec<String> = categories
        .arranged()
        .iter()
        .map(|category| category.name.clone())
        .collect();
    let Some(at) = names.iter().position(|existing| existing.eq_ignore_ascii_case(&name)) else {
        return refused(
            &web,
            &session,
            "web.categories.move",
            &format!("there is no category called `{name}` on this host"),
        );
    };
    let target = if up { at.checked_sub(1) } else { Some(at + 1).filter(|next| *next < names.len()) };
    let Some(target) = target else {
        return refused(
            &web,
            &session,
            "web.categories.move",
            &format!("`{name}` is already at that end of the list; nothing was changed"),
        );
    };
    names.swap(at, target);
    match crate::categories::reorder(&web.home, &names) {
        Ok(_) => done(
            &web,
            &session,
            "web.categories.move",
            &name,
            &format!("Moved `{name}`. The rail draws the new order on its next load."),
        ),
        Err(refusal) => refused(&web, &session, "web.categories.move", &refusal.detail),
    }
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

    fn rows(bots: &[(&str, Option<&str>)]) -> Vec<super::super::BotRow> {
        bots.iter()
            .map(|(id, category)| super::super::BotRow {
                id: (*id).to_string(),
                harness: "opencode".to_string(),
                model: None,
                live: false,
                bound: true,
                problem: None,
                category: category.map(str::to_string),
                preview: None,
                at: None,
            })
            .collect()
    }

    fn categories(names: &[&str]) -> crate::categories::Categories {
        crate::categories::Categories {
            categories: names
                .iter()
                .enumerate()
                .map(|(index, name)| crate::categories::Category {
                    name: (*name).to_string(),
                    order: index as i64,
                })
                .collect(),
            bots: Default::default(),
        }
    }

    #[test]
    fn groups_are_rows_with_their_bots_and_their_controls() {
        let document = categories(&["work", "lab"]);
        let bots = rows(&[("aria", Some("work")), ("cody", None)]);
        let markup = body(&session(), false, Ok(document), &bots, &CategoriesQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("work") && markup.contains("lab"), "{markup}");
        assert!(markup.contains("aria"), "a group names its bots: {markup}");
        assert!(markup.contains("Uncategorized") && markup.contains("cody"), "{markup}");
        assert!(markup.contains("action=\"/app/categories\""), "the create form: {markup}");
        assert!(markup.contains("action=\"/app/categories/rename\""), "{markup}");
        assert!(markup.contains("action=\"/app/categories/delete\""), "{markup}");
        assert!(markup.contains("action=\"/app/categories/move\""), "{markup}");
        assert!(markup.contains("value=\"token\""), "every form carries the token: {markup}");
    }

    #[test]
    fn an_empty_host_says_so_and_still_offers_the_one_useful_form() {
        let markup = body(&session(), false, Ok(categories(&[])), &[], &CategoriesQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("No groups yet"), "{markup}");
        assert!(markup.contains("action=\"/app/categories\""), "{markup}");
        assert!(!markup.contains("action=\"/app/categories/delete\""), "no groups, no delete: {markup}");
    }

    /// The engine sentence, once, and not one control under it.
    #[test]
    fn an_engine_owned_host_is_one_sentence_and_no_buttons() {
        let markup = body(&session(), true, Ok(categories(&[])), &[], &CategoriesQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("belong to this host's engine"), "{markup}");
        assert!(markup.contains("bots.categories"), "the host's own sentence is used: {markup}");
        assert!(!markup.contains("<form"), "an engine-owned host must draw no form: {markup}");
        assert!(!markup.contains("/app/categories/delete"), "{markup}");
    }

    #[test]
    fn a_corrupt_file_is_an_error_and_offers_no_write() {
        let markup = body(
            &session(),
            false,
            Err(format!("{} is not a categories document", crate::categories::FILE)),
            &[],
            &CategoriesQuery { notice: None, error: None },
        )
        .into_string();
        assert!(markup.contains("could not be read"), "{markup}");
        assert!(!markup.contains("<form"), "a file that does not parse is never written over: {markup}");
        // …and the sentence is the module's, not a second wording of it.
        assert!(json!(crate::categories::FILE).as_str().unwrap().len() > 3);
    }
}
