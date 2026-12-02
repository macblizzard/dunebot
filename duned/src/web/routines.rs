//! `/app/routines` — the host's own scheduled prompts, in the browser.
//!
//! A routine is three facts: **what the bot is asked** (a prompt), **when it is asked** (a schedule
//! and an optional zone) and **whether it is on**. Those live in `routines.json` under this host's
//! state directory, and `routines_host.rs` is the only writer — every form here calls that module's
//! own handlers (`create_routine`, `patch_routine`, `delete_routine`), so a schedule the page accepts
//! is a schedule the scheduler can fire, and a refusal is the host's sentence rather than a second
//! one written here.
//!
//! The row shape is `routines_host::routine_row`'s — the very document `GET /v1/routines` answers —
//! with the prompt added from the record itself. The wire deliberately omits the prompt (a list of
//! when a bot runs never needs the bot's instructions); the owner's own page needs it to be editable,
//! so it reads the record, not a second store.
//!
//! **The warning is not decoration.** The scheduler is a task inside this process: a routine fires
//! while `duned` is running and nothing fires while it is not. A missed window runs once, late, on
//! boot — so the page says both, plainly, where the routines are, instead of letting an "on" switch
//! read as a promise the host cannot keep with its power off.

use super::{gate, Gate, Section, Session, Web};
use crate::routines_host::{self, Routine, RoutineCreate, RoutinePatch};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Deserialize)]
pub(super) struct RoutinesQuery {
    /// One bot's routines only — the per-bot page, and the same page filtered.
    #[serde(default)]
    bot: Option<String>,
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// The host's own sentence out of a refused handler call.
fn refusal(fail: (StatusCode, axum::Json<Value>)) -> String {
    fail.1
        .0
        .get("detail")
        .and_then(Value::as_str)
        .unwrap_or("the host refused that change")
        .to_string()
}

// ---------------------------------------------------------------------------------------------
// GET /app/routines  and  GET /app/bots/{bot}/routines
// ---------------------------------------------------------------------------------------------

pub(super) async fn page(
    State(web): State<Arc<Web>>,
    Query(query): Query<RoutinesQuery>,
    headers: HeaderMap,
) -> Response {
    serve(&web, &headers, query.bot.clone(), false, query).await
}

/// One bot's routines, at the bot's own address — the door the settings row and the panel open.
pub(super) async fn bot_page(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    Query(query): Query<RoutinesQuery>,
    headers: HeaderMap,
) -> Response {
    serve(&web, &headers, Some(bot), true, query).await
}

/// The shared page. The gate runs **before** the bot is looked up: an anonymous request is sent to
/// the sign-in page even for a bot that does not exist, so the two answers cannot be used to probe
/// which bots a host has.
async fn serve(
    web: &Web,
    headers: &HeaderMap,
    only: Option<String>,
    from_path: bool,
    query: RoutinesQuery,
) -> Response {
    let only = only
        .or(query.bot.clone())
        .map(|bot| bot.trim().to_string())
        .filter(|bot| !bot.is_empty());
    let session = match gate(web, headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => {
            let target = match &only {
                Some(bot) => format!("/app/bots/{bot}/routines"),
                None => "/app/routines".to_string(),
            };
            return Redirect::to(&format!("/app/login?next={}", urlencoding::encode(&target)))
                .into_response();
        }
    };
    // Only the bot's own address is a statement about a bot; a `?bot=` filter on the host page is
    // just a filter and a name it does not know simply matches nothing.
    if from_path {
        if let Some(bot) = &only {
            if super::find_bot(web, bot).is_none() {
                return super::not_found(&format!("There is no bot called `{bot}` on this host."));
            }
        }
    }
    let rows: Vec<(Routine, Value)> = web
        .app
        .routines_host
        .snapshot()
        .into_iter()
        .filter(|routine| only.as_ref().map(|bot| &routine.bot == bot).unwrap_or(true))
        .map(|routine| {
            let row = routines_host::routine_row(&routine);
            (routine, row)
        })
        .collect();
    let bots: Vec<String> = super::bots(web).into_iter().map(|row| row.id).collect();
    let roster = super::roster::read(web).await;
    let title = match &only {
        Some(bot) => format!("Routines · {bot}"),
        None => "Routines".to_string(),
    };
    Html(super::shell(
        web,
        &session,
        &roster,
        &title,
        only.as_deref(),
        Section::Routines,
        body(&session, only.as_deref(), &rows, &bots, &query),
    ))
    .into_response()
}

/// The list, one card per routine: what it is, when it next fires, and its own controls.
fn body(
    session: &Session,
    only: Option<&str>,
    rows: &[(Routine, Value)],
    bots: &[String],
    query: &RoutinesQuery,
) -> Markup {
    let action = match only {
        Some(bot) => format!("/app/bots/{bot}/routines"),
        None => "/app/routines".to_string(),
    };
    html! {
        div class="topbar" {
            a class="button ghost" href="/app/settings" { "Settings" }
            @if let Some(bot) = only {
                a class="button ghost" href={ "/app/bots/" (bot) } { "Chat" }
                a class="button ghost" href={ "/app/bots/" (bot) "/panel" } { "Panel" }
            }
            h1 { @if let Some(bot) = only { "Routines · " (bot) } @else { "Routines" } }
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
                h2 { "A routine only fires while this host is up" }
                p class="meta" {
                    "The scheduler is a task inside duned. While the host is off, stopped or crashed, nothing fires; a window that passed while it was down runs once, late, when it comes back — never once per missed hour."
                }
                p class="meta" {
                    "A routine runs one turn at that bot's harness with the prompt below, in the bot's own conversation. It is not a reminder: the bot answers, and the answer lands in its transcript like any other."
                }
            }
            @if bots.is_empty() {
                section class="card" {
                    h2 { "No bot to schedule" }
                    p class="meta" {
                        "A host routine fires at a bot this host itself runs, so there is nothing to schedule yet. Create a bot on the Bots page first."
                    }
                }
            } @else {
                section class="card" {
                    h2 { "Add a routine" }
                    form method="post" action=(action.clone()) {
                        input type="hidden" name="_csrf" value=(session.csrf);
                        @if let Some(bot) = only {
                            input type="hidden" name="bot" value=(bot);
                            input type="hidden" name="next" value=(action.clone());
                        }
                        label class="field" {
                            span { "Bot" }
                            @if only.is_some() {
                                // Fixed by the address, so the row cannot fire at another bot by a
                                // stray form post.
                                input type="text" name="bot_label" value=(only.unwrap_or("")) disabled;
                            } @else {
                                select name="bot" {
                                    @for bot in bots {
                                        option value=(bot) { (bot) }
                                    }
                                }
                            }
                        }
                        label class="field" {
                            span { "Prompt" }
                            textarea name="prompt" rows="3" required
                                     placeholder="what the bot should do when this fires" {}
                        }
                        label class="field" {
                            span { "Schedule" }
                            input type="text" name="schedule" required
                                  placeholder="daily at 09:00 · every 15 minutes · 0 9 * * * · 2026-12-31T18:00:00";
                        }
                        label class="field" {
                            span { "Timezone (optional)" }
                            input type="text" name="timezone" placeholder="UTC, +02:00, or empty for this host's clock";
                        }
                        label class="field" {
                            span { "Name (optional)" }
                            input type="text" name="name" placeholder="derived from the schedule when empty";
                        }
                        label class="choice" {
                            input type="checkbox" name="paused" value="on";
                            span { "Start paused" }
                        }
                        button type="submit" { "Add the routine" }
                    }
                }
            }
            @if rows.is_empty() {
                div class="empty" {
                    p {
                        @if let Some(bot) = only {
                            (bot) " has no routines."
                        } @else {
                            "No routines on this host yet."
                        }
                    }
                    p class="meta" { "Add one above; it fires at the bot you name, on its schedule." }
                }
            } @else {
                @for (routine, row) in rows {
                    (routine_card(session, only, routine, row, &action))
                }
            }
        }
    }
}

/// One routine: the prompt, the schedule, the state, and the four verbs that change them.
fn routine_card(
    session: &Session,
    only: Option<&str>,
    routine: &Routine,
    row: &Value,
    action: &str,
) -> Markup {
    let text = |key: &str| row.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let paused = row.get("paused").and_then(Value::as_bool).unwrap_or(false);
    let completed = row.get("completed").and_then(Value::as_bool).unwrap_or(false);
    let next = row
        .get("next_run_at")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let last = text("last_run_at");
    let last_status = text("last_status");
    let last_error = text("last_error");
    html! {
        section class="card" {
            h2 { (routine.name) }
            p class="meta" {
                code { (routine.bot) } " · " (routine.schedule)
                @if let Some(zone) = &routine.timezone {
                    " · " (zone)
                } @else {
                    " · this host's clock"
                }
                " · "
                @if completed {
                    "finished (a one-shot that has run)"
                } @else if paused {
                    "paused"
                } @else {
                    "on"
                }
                @if !next.is_empty() {
                    " · next " (next)
                }
                @if !last.is_empty() {
                    " · last " (last)
                    @if last_status == "ok" {
                        " (ok)"
                    } @else if !last_status.is_empty() {
                        " (" (last_status) ")"
                    }
                }
            }
            @if last_status != "" && last_status != "ok" && !last_error.is_empty() {
                div class="notice bad" { (last_error) }
            }
            details {
                summary class="meta" { "Prompt" }
                pre class="file-preview" { (routine.prompt) }
            }
            details {
                summary class="meta" { "Edit" }
                form class="panel-form" method="post" action="/app/routines/update" {
                    input type="hidden" name="_csrf" value=(session.csrf);
                    input type="hidden" name="id" value=(routine.id);
                    input type="hidden" name="next" value=(action);
                    label class="field" {
                        span { "Name" }
                        input type="text" name="name" required value=(routine.name);
                    }
                    label class="field" {
                        span { "Prompt" }
                        textarea name="prompt" rows="3" required { (routine.prompt) }
                    }
                    label class="field" {
                        span { "Schedule" }
                        input type="text" name="schedule" required value=(routine.schedule);
                    }
                    label class="field" {
                        span { "Timezone" }
                        input type="text" name="timezone"
                              value=(routine.timezone.clone().unwrap_or_default())
                              placeholder="UTC, +02:00, or empty for this host's clock";
                    }
                    button type="submit" class="button small" { "Save the routine" }
                }
            }
            div class="panel-actions" {
                form method="post" action="/app/routines/toggle" class="inline" {
                    input type="hidden" name="_csrf" value=(session.csrf);
                    input type="hidden" name="id" value=(routine.id);
                    input type="hidden" name="next" value=(action);
                    input type="hidden" name="enabled" value=(if paused { "true" } else { "false" });
                    button type="submit" class="button ghost small" {
                        @if paused { "Turn on" } @else { "Pause" }
                    }
                }
                form method="post" action="/app/routines/delete" class="inline" {
                    input type="hidden" name="_csrf" value=(session.csrf);
                    input type="hidden" name="id" value=(routine.id);
                    input type="hidden" name="next" value=(action);
                    button type="submit" class="button danger small" { "Delete" }
                }
            }
            @if only.is_none() {
                p class="meta" {
                    a href={ "/app/bots/" (routine.bot) "/routines" } { "Only " (routine.bot) "'s routines" }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The four writes
// ---------------------------------------------------------------------------------------------

/// Where a press came from: the per-bot page when it named a bot, the host page otherwise. A
/// `next` is only honoured when it is one of this module's own paths, so a form cannot turn a
/// redirect into an open one.
fn back(form: &HashMap<String, String>, bot: Option<&str>) -> String {
    if let Some(next) = form.get("next").map(|value| value.trim()) {
        if next == "/app/routines" || next.starts_with("/app/bots/") && next.ends_with("/routines") {
            return next.to_string();
        }
    }
    match bot.filter(|bot| !bot.is_empty()) {
        Some(bot) => format!("/app/bots/{bot}/routines"),
        None => "/app/routines".to_string(),
    }
}

fn located(path: &str, notice: Option<&str>, error: Option<&str>) -> Response {
    let location = match (notice, error) {
        (Some(notice), _) => format!("{path}?notice={}", urlencoding::encode(notice)),
        (_, Some(error)) => format!("{path}?error={}", urlencoding::encode(error)),
        _ => path.to_string(),
    };
    Redirect::to(&location).into_response()
}

fn bot_of(form: &HashMap<String, String>) -> Option<String> {
    form.get("bot")
        .map(|bot| bot.trim().to_string())
        .filter(|bot| !bot.is_empty())
        .or_else(|| {
            form.get("next").and_then(|next| {
                let rest = next.trim().strip_prefix("/app/bots/")?;
                Some(rest.strip_suffix("/routines")?.to_string())
            })
        })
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
    let bot = bot_of(&form);
    let path = back(&form, bot.as_deref());
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let Some(bot) = bot else {
        return located(&path, None, Some("A routine needs the bot it fires at."));
    };
    let call = routines_host::create_routine(
        State(Arc::clone(&web.app)),
        super::panel::as_caller(&web),
        axum::Json(RoutineCreate {
            bot,
            name: form.get("name").cloned().filter(|name| !name.trim().is_empty()),
            prompt: form.get("prompt").cloned(),
            schedule: form.get("schedule").cloned().unwrap_or_default(),
            timezone: form.get("timezone").cloned().filter(|zone| !zone.trim().is_empty()),
            // A tick box is present-or-absent in a form post, so "start paused" is the only thing
            // the page has to say; `enabled` follows from it.
            enabled: Some(form.get("paused").map(String::as_str) != Some("on")),
            paused: None,
            skills: None,
            script: None,
        }),
    )
    .await;
    match call {
        Ok(axum::Json(value)) => {
            let name = value
                .get("routine")
                .and_then(|row| row.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("the routine")
                .to_string();
            web.audit(&session, "web.routines.create", "", "created", &name);
            located(&path, Some(&format!("Added `{name}`. It fires only while this host is up.")), None)
        }
        Err(fail) => {
            let message = refusal(fail);
            web.audit(&session, "web.routines.create", "", "refused", &message);
            located(&path, None, Some(&message))
        }
    }
}

pub(super) async fn update(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    let path = back(&form, bot_of(&form).as_deref());
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let id = form.get("id").map(|id| id.trim().to_string()).unwrap_or_default();
    if id.is_empty() {
        return located(&path, None, Some("That form named no routine."));
    }
    let call = routines_host::patch_routine(
        State(Arc::clone(&web.app)),
        super::panel::as_caller(&web),
        Path(id.clone()),
        axum::Json(RoutinePatch {
            enabled: None,
            paused: None,
            name: form.get("name").cloned(),
            schedule: form.get("schedule").cloned(),
            timezone: form.get("timezone").cloned(),
            prompt: form.get("prompt").cloned(),
        }),
    )
    .await;
    match call {
        Ok(_) => {
            web.audit(&session, "web.routines.update", "", "saved", &id);
            located(&path, Some("Saved. The next fire uses the new words or the new schedule."), None)
        }
        Err(fail) => {
            let message = refusal(fail);
            web.audit(&session, "web.routines.update", "", "refused", &message);
            located(&path, None, Some(&message))
        }
    }
}

pub(super) async fn toggle(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    let path = back(&form, bot_of(&form).as_deref());
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let id = form.get("id").map(|id| id.trim().to_string()).unwrap_or_default();
    let enabled = form.get("enabled").map(String::as_str) == Some("true");
    let call = routines_host::patch_routine(
        State(Arc::clone(&web.app)),
        super::panel::as_caller(&web),
        Path(id.clone()),
        axum::Json(RoutinePatch {
            enabled: Some(enabled),
            paused: None,
            name: None,
            schedule: None,
            timezone: None,
            prompt: None,
        }),
    )
    .await;
    match call {
        Ok(_) => {
            web.audit(&session, "web.routines.toggle", "", if enabled { "on" } else { "paused" }, &id);
            located(
                &path,
                Some(if enabled {
                    "On. It fires from this host's scheduler, while this host is up."
                } else {
                    "Paused. Nothing fires until it is turned on again."
                }),
                None,
            )
        }
        Err(fail) => {
            let message = refusal(fail);
            web.audit(&session, "web.routines.toggle", "", "refused", &message);
            located(&path, None, Some(&message))
        }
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
    let path = back(&form, bot_of(&form).as_deref());
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let id = form.get("id").map(|id| id.trim().to_string()).unwrap_or_default();
    let call = routines_host::delete_routine(
        State(Arc::clone(&web.app)),
        super::panel::as_caller(&web),
        Path(id.clone()),
    )
    .await;
    match call {
        Ok(_) => {
            web.audit(&session, "web.routines.delete", "", "deleted", &id);
            located(&path, Some("Deleted. The scheduler will not fire it again."), None)
        }
        Err(fail) => {
            let message = refusal(fail);
            web.audit(&session, "web.routines.delete", "", "refused", &message);
            located(&path, None, Some(&message))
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

    fn routine() -> Routine {
        Routine {
            id: "rtn-1".to_string(),
            bot: "aria".to_string(),
            name: "Morning".to_string(),
            prompt: "summarise the morning".to_string(),
            schedule: "daily at 09:00".to_string(),
            timezone: Some("UTC".to_string()),
            enabled: true,
            created_at: "2026-12-01T08:00:00Z".to_string(),
            last_run_at: None,
            last_result: None,
            runs: Vec::new(),
        }
    }

    fn rows() -> Vec<(Routine, Value)> {
        let routine = routine();
        let row = routines_host::routine_row(&routine);
        vec![(routine, row)]
    }

    fn query() -> RoutinesQuery {
        RoutinesQuery { bot: None, notice: None, error: None }
    }

    #[test]
    fn a_routine_shows_its_prompt_schedule_and_switch() {
        let markup = body(&session(), None, &rows(), &["aria".to_string()], &query()).into_string();
        assert!(markup.contains("Morning"), "{markup}");
        assert!(markup.contains("daily at 09:00"), "the schedule is named: {markup}");
        assert!(markup.contains("summarise the morning"), "the prompt is drawn: {markup}");
        assert!(markup.contains("only fires while this host is up"), "{markup}");
        assert!(markup.contains("action=\"/app/routines/update\""), "{markup}");
        assert!(markup.contains("action=\"/app/routines/toggle\""), "{markup}");
        assert!(markup.contains("action=\"/app/routines/delete\""), "{markup}");
        assert!(markup.contains("value=\"token\""), "every form carries the token: {markup}");
    }

    #[test]
    fn an_empty_host_says_so_and_still_offers_the_form() {
        let markup = body(&session(), None, &[], &["aria".to_string()], &query()).into_string();
        assert!(markup.contains("No routines on this host yet"), "{markup}");
        assert!(markup.contains("name=\"schedule\""), "{markup}");
        assert!(!markup.contains("action=\"/app/routines/delete\""), "{markup}");
    }

    /// With no bot there is nothing to schedule, and the page says that instead of drawing a form
    /// whose select would have no option in it.
    #[test]
    fn no_bot_means_no_form_and_a_sentence() {
        let markup = body(&session(), None, &[], &[], &query()).into_string();
        assert!(markup.contains("No bot to schedule"), "{markup}");
        assert!(!markup.contains("action=\"/app/routines\""), "{markup}");
    }

    /// The per-bot page fixes the bot: no select, so a stray post cannot aim the schedule elsewhere.
    #[test]
    fn the_per_bot_page_has_no_bot_picker() {
        let markup = body(&session(), Some("aria"), &[], &["aria".to_string()], &query()).into_string();
        assert!(markup.contains("action=\"/app/bots/aria/routines\""), "{markup}");
        assert!(!markup.contains("<select name=\"bot\""), "{markup}");
    }

    #[test]
    fn a_next_that_is_not_one_of_these_pages_is_not_followed() {
        let mut form = HashMap::new();
        form.insert("next".to_string(), "https://elsewhere.example/".to_string());
        assert_eq!(back(&form, None), "/app/routines");
        form.insert("next".to_string(), "/app/bots/aria/routines".to_string());
        assert_eq!(back(&form, None), "/app/bots/aria/routines");
        form.remove("next");
        assert_eq!(back(&form, Some("aria")), "/app/bots/aria/routines");
    }
}
