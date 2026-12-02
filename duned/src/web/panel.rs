//! The bot panel: the Mac's bot pill, as a page.
//!
//! On the Mac the whole capsule at the top of a conversation opens `MacBotPanel`, whose rows act on
//! the bot on screen. The browser has no panes to slide in, so the pill is a link to this page and the
//! same rows are stacked here in the Mac's order.
//!
//! **Each row writes through the host's own route.** The model link goes to the conversation's picker
//! (the unchanged `POST /app/bots/{bot}/model`); notes, soul/persona, memory, skills, MCP and category
//! call the very handlers the JSON API calls (`PUT …/notes`, `PUT …/instructions`,
//! `PUT …/memory/{name}`, `PATCH …/skills/{name}`, `PATCH|DELETE …/mcp-servers/{name}`,
//! `PUT …/category`), with a ticket minted for this request the way a paired device would mint one.
//! Nothing here re-implements a write, so the page cannot accept something the apps would refuse.
//!
//! Computer and Library are links to their own pages now (`/app/bots/{bot}/computer` and
//! `/app/bots/{bot}/library`), because both are real in the browser; a row whose host answer is
//! read-only is still drawn read-only with a sentence saying so — routines are listed from the
//! host's own store without an editor here. Delete keeps its two-step confirm page
//! (`/app/bots/{bot}/delete`), not a one-press form.

use super::roster;
use super::setup::settings_link;
use super::{gate, Gate};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// The rows this page draws, in the Mac panel's order. `Tests/test_web_nav.py` reads the Mac's own
/// `row("…")` list out of `MacBotPanel.swift` **and** this constant, so a row added to the panel in
/// the app fails the web guard until it is named here.
pub(crate) const ROWS: [&str; 11] = [
    "Computer",
    "Library",
    "Model",
    "Notes",
    "Soul",
    "Memory",
    "Skills",
    "MCP",
    "Routines",
    "Category",
    "Delete",
];

#[derive(serde::Deserialize)]
pub(super) struct PanelQuery {
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// A bearer header for one internal call: a ticket minted for this request and consumed by the host
/// handler it is handed to. It names no device — the handlers only need a caller they can trust, and
/// the web page has already authenticated the person before reaching here.
pub(super) fn as_caller(web: &super::Web) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let token = web
        .app
        .tickets
        .mint_ticket(crate::local_token::LOCAL_PRINCIPAL);
    if let Ok(value) = header::HeaderValue::from_str(&format!("Bearer {token}")) {
        headers.insert(header::AUTHORIZATION, value);
    }
    headers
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

/// One read from a host handler, or an empty object when it refused. A panel row that cannot read
/// says why in its own line; it never takes the page down.
async fn read(
    what: &str,
    call: impl std::future::Future<Output = Result<axum::Json<Value>, (StatusCode, axum::Json<Value>)>>,
) -> Value {
    match call.await {
        Ok(axum::Json(value)) => value,
        Err((status, axum::Json(value))) => {
            let detail = value.get("detail").and_then(Value::as_str).unwrap_or("no answer");
            eprintln!("web panel: {what} answered {status}: {detail}");
            json!({})
        }
    }
}

pub(super) async fn page(
    State(web): State<Arc<super::Web>>,
    Path(bot): Path<String>,
    Query(query): Query<PanelQuery>,
    headers: HeaderMap,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => {
            return Redirect::to(&format!(
                "/app/login?next={}",
                urlencoding::encode(&format!("/app/bots/{bot}/panel"))
            ))
            .into_response()
        }
    };
    let Some(row) = super::find_bot(&web, &bot) else {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    };

    let app = Arc::clone(&web.app);
    // One ticket per call: a ticket is single-use by design, so reusing one would make every read
    // after the first a 401.
    let instructions = read(
        "instructions",
        crate::instructions::list(State(Arc::clone(&app)), as_caller(&web), Path(bot.clone())),
    )
    .await;
    let memory = read(
        "memory",
        crate::bot_docs::memory_get(State(Arc::clone(&app)), as_caller(&web), Path(bot.clone())),
    )
    .await;
    let notes = read(
        "notes",
        crate::bot_docs::notes_get(State(Arc::clone(&app)), as_caller(&web), Path(bot.clone())),
    )
    .await;
    let skills = read(
        "skills",
        crate::bot_skills::list(State(Arc::clone(&app)), as_caller(&web), Path(bot.clone())),
    )
    .await;
    let mcp = read(
        "mcp-servers",
        crate::bot_mcp::list(State(Arc::clone(&app)), as_caller(&web), Path(bot.clone())),
    )
    .await;
    let categories = crate::categories::read(&web.home).unwrap_or_default();
    let current_category = categories.category_of(&bot).map(str::to_string);
    let routines: Vec<crate::routines_host::Routine> = web
        .app
        .routines_host
        .snapshot()
        .into_iter()
        .filter(|routine| routine.bot == bot)
        .collect();
    let roster = roster::read(&web).await;
    let faces = super::face::table(&web.app.store);

    let persona = instructions
        .get("persona")
        .and_then(|value| value.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let documents: Vec<(String, String)> = instructions
        .get("documents")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|value| {
                    Some((
                        value.get("name")?.as_str()?.to_string(),
                        value.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let notes_text = notes
        .get("notes")
        .and_then(|value| value.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let memory_rows: Vec<(String, String, String)> = [("MEMORY.md", "memory"), ("USER.md", "user")]
        .iter()
        .filter_map(|(file, key)| {
            let document = memory.get(key)?;
            Some((
                (*file).to_string(),
                document.get("label").and_then(Value::as_str).unwrap_or(file).to_string(),
                document.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
            ))
        })
        .collect();
    let memory_missing = memory_rows.is_empty();
    let skill_rows: Vec<(String, String, bool)> = skills
        .get("skills")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|value| {
                    Some((
                        value.get("name")?.as_str()?.to_string(),
                        value.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
                        value.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let server_rows: Vec<(String, String, bool, String)> = mcp
        .get("servers")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|value| {
                    let name = value.get("name")?.as_str()?.to_string();
                    let transport = value.get("transport").and_then(Value::as_str).unwrap_or("stdio");
                    let enabled = value.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                    let target = value
                        .get("url")
                        .or_else(|| value.get("command"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Some((name, transport.to_string(), enabled, target))
                })
                .collect()
        })
        .unwrap_or_default();

    let body = html! {
        div class="topbar" {
            a class="button ghost" href={ "/app/bots/" (bot) } { "Chat" }
            h1 { "Bot panel" }
            span class="spacer" {}
            span class="panel-bot" {
                (super::face::markup(&bot, &super::face::for_bot(&faces, &bot), "face"))
                span class="name" { (bot) }
            }
        }
        div class="page" {
            @if let Some(notice) = &query.notice {
                div class="notice" { (notice) }
            }
            @if let Some(error) = &query.error {
                div class="notice bad" role="alert" { (error) }
            }
            div class="settings" {
                section class="settings-group" aria-labelledby="panel-this-bot" {
                    h2 id="panel-this-bot" { "This bot" }
                    div class="settings-card" {
                        // ---- Computer / Library: real pages, in the browser ----------------
                        // Both exist as pages of their own, so the row is a link rather than the
                        // dead badge it used to be.
                        (settings_link(
                            "Computer",
                            "The bot's own desktop: what it can see and drive on this machine, with its status, Start and Stop, and the newest frame.",
                            &format!("/app/bots/{bot}/computer"),
                            "Open",
                        ))
                        (settings_link(
                            "Library",
                            "This bot's files in its harness home, with their sizes and times.",
                            &format!("/app/bots/{bot}/library"),
                            "Open",
                        ))
                        // ---- Model -----------------------------------------------------------
                        div class="settings-row" {
                            div class="settings-text" {
                                span class="settings-label" { "Model" }
                                span class="settings-note" {
                                    "What answers this bot's turns: "
                                    strong { (row.model.as_deref().unwrap_or("the driver's default")) }
                                    ". Changing it takes effect on the next turn; a running conversation keeps the one it opened with."
                                }
                            }
                            div class="settings-control" {
                                a class="button ghost small" href={ "/app/bots/" (bot) } { "Change on the conversation" }
                            }
                        }
                        // ---- Notes -----------------------------------------------------------
                        div class="settings-row" {
                            div class="settings-text" {
                                span class="settings-label" { "Notes" }
                                span class="settings-note" {
                                    "Your own plan for this bot. Never injected into a turn."
                                }
                            }
                            div class="settings-control wide" {
                                form class="panel-form" method="post" action={ "/app/bots/" (bot) "/panel/notes" } {
                                    input type="hidden" name="_csrf" value=(session.csrf);
                                    textarea name="text" rows="4" placeholder="What this bot is for…" { (notes_text) }
                                    button type="submit" class="button small" { "Save notes" }
                                }
                            }
                        }
                        // ---- Soul: the persona and every instruction document ------------------
                        div class="settings-row" {
                            div class="settings-text" {
                                span class="settings-label" { "Soul" }
                                span class="settings-note" {
                                    "Persona — who this bot is, the text it is told to be on every turn."
                                }
                            }
                            div class="settings-control wide" {
                                form class="panel-form" method="post" action={ "/app/bots/" (bot) "/panel/persona" } {
                                    input type="hidden" name="_csrf" value=(session.csrf);
                                    textarea name="text" rows="5" placeholder="You are…" { (persona) }
                                    button type="submit" class="button small" { "Save persona" }
                                }
                            }
                        }
                        @for (name, text) in &documents {
                            div class="settings-row" {
                                div class="settings-text" {
                                    span class="settings-label" { "Soul — " (name) }
                                    span class="settings-note" { "An instruction document replayed into every turn." }
                                }
                                div class="settings-control wide" {
                                    form class="panel-form" method="post"
                                         action={ "/app/bots/" (bot) "/panel/instructions/" (name) } {
                                        input type="hidden" name="_csrf" value=(session.csrf);
                                        textarea name="text" rows="4" { (text) }
                                        button type="submit" class="button small" { "Save " (name) }
                                    }
                                }
                            }
                        }
                        // ---- Memory -----------------------------------------------------------
                        @if memory_missing {
                            (read_only("Memory",
                                "What the bot remembers in MEMORY.md and USER.md.",
                                "This bot has no memory documents on this host yet."))
                        } @else {
                            @for (file, label, text) in &memory_rows {
                                div class="settings-row" {
                                    div class="settings-text" {
                                        span class="settings-label" { "Memory" }
                                        span class="settings-note" { (file) " · " (label) }
                                    }
                                    div class="settings-control wide" {
                                        form class="panel-form" method="post"
                                             action={ "/app/bots/" (bot) "/panel/memory/" (file) } {
                                            input type="hidden" name="_csrf" value=(session.csrf);
                                            textarea name="text" rows="4" { (text) }
                                            button type="submit" class="button small" { "Save " (file) }
                                        }
                                    }
                                }
                            }
                        }
                        // ---- Skills -----------------------------------------------------------
                        div class="settings-row" {
                            div class="settings-text" {
                                span class="settings-label" { "Skills" }
                                span class="settings-note" {
                                    @if skill_rows.is_empty() {
                                        "This bot has no skills of its own."
                                    } @else {
                                        "The skills this bot's harness loads. Off is reversible: the file is renamed, not deleted."
                                    }
                                }
                            }
                            div class="settings-control wide" {
                                @if skill_rows.is_empty() {
                                    span class="settings-disabled" { "None installed" }
                                } @else {
                                    ul class="panel-list" {
                                        @for (name, description, enabled) in &skill_rows {
                                            li class="panel-item" {
                                                span class="panel-item-text" {
                                                    span class="panel-item-name" { (name) }
                                                    @if !description.is_empty() {
                                                        span class="panel-item-note" { (description) }
                                                    }
                                                }
                                                form method="post" action={ "/app/bots/" (bot) "/panel/skills/" (name) } {
                                                    input type="hidden" name="_csrf" value=(session.csrf);
                                                    input type="hidden" name="enabled" value=(if *enabled { "false" } else { "true" });
                                                    button type="submit" class="button ghost small" {
                                                        (if *enabled { "Turn off" } else { "Turn on" })
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        // ---- MCP -------------------------------------------------------------
                        div class="settings-row" {
                            div class="settings-text" {
                                span class="settings-label" { "MCP" }
                                span class="settings-note" {
                                    @if server_rows.is_empty() {
                                        "No MCP servers are configured for this bot."
                                    } @else {
                                        "The servers this bot's next session is given. Removing one deletes its entry from the host's file."
                                    }
                                }
                            }
                            div class="settings-control wide" {
                                @if server_rows.is_empty() {
                                    span class="settings-disabled" { "None configured" }
                                } @else {
                                    ul class="panel-list" {
                                        @for (name, transport, enabled, target) in &server_rows {
                                            li class="panel-item" {
                                                span class="panel-item-text" {
                                                    span class="panel-item-name" { (name) }
                                                    span class="panel-item-note" {
                                                        (transport)
                                                        @if !target.is_empty() { " · " (target) }
                                                    }
                                                }
                                                span class="panel-actions" {
                                                    form method="post" action={ "/app/bots/" (bot) "/panel/mcp/" (name) } {
                                                        input type="hidden" name="_csrf" value=(session.csrf);
                                                        input type="hidden" name="enabled" value=(if *enabled { "false" } else { "true" });
                                                        button type="submit" class="button ghost small" {
                                                            (if *enabled { "Turn off" } else { "Turn on" })
                                                        }
                                                    }
                                                    form method="post" action={ "/app/bots/" (bot) "/panel/mcp/" (name) "/delete" } {
                                                        input type="hidden" name="_csrf" value=(session.csrf);
                                                        button type="submit" class="button danger small" { "Remove" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        // ---- Routines: read-only here -----------------------------------------
                        div class="settings-row" {
                            div class="settings-text" {
                                span class="settings-label" { "Routines" }
                                span class="settings-note" {
                                    "Scheduled prompts for this bot. The host serves the list; editing a schedule is the apps' sheet."
                                }
                            }
                            div class="settings-control wide" {
                                @if routines.is_empty() {
                                    span class="settings-disabled" { "No routines" }
                                } @else {
                                    ul class="panel-list" {
                                        @for routine in &routines {
                                            li class="panel-item" {
                                                span class="panel-item-text" {
                                                    span class="panel-item-name" { (routine.name) }
                                                    span class="panel-item-note" {
                                                        (routine.schedule)
                                                        @if routine.enabled { " · on" } @else { " · off" }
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
                // ---- Category ------------------------------------------------------------
                section class="settings-group" aria-labelledby="panel-group" {
                    h2 id="panel-group" { "Group" }
                    div class="settings-card" {
                        div class="settings-row" {
                            div class="settings-text" {
                                span class="settings-label" { "Category" }
                                span class="settings-note" {
                                    "Which heading this bot is filed under in the sidebar. The roster reads the host's file on every page load."
                                }
                            }
                            div class="settings-control" {
                                form class="panel-form" method="post" action={ "/app/bots/" (bot) "/panel/category" } {
                                    input type="hidden" name="_csrf" value=(session.csrf);
                                    select name="category" {
                                        option value="" selected[current_category.is_none()] { "Uncategorized" }
                                        @for category in categories.arranged() {
                                            option value=(category.name)
                                                   selected[current_category.as_deref() == Some(category.name.as_str())] {
                                                (category.name)
                                            }
                                        }
                                    }
                                    button type="submit" class="button small" { "Move" }
                                }
                            }
                        }
                    }
                }
                // ---- Delete --------------------------------------------------------------
                section class="settings-group" aria-labelledby="panel-danger" {
                    h2 id="panel-danger" { "Danger" }
                    div class="settings-card" {
                        div class="settings-row" {
                            div class="settings-text" {
                                span class="settings-label" { "Delete" }
                                span class="settings-note" {
                                    "Removes the binding, the harness home and the conversation from this host. It is a question first, and a press second."
                                }
                            }
                            div class="settings-control" {
                                a class="button danger small" href={ "/app/bots/" (bot) "/delete" } { "Delete this bot…" }
                            }
                        }
                    }
                }
            }
        }
    };
    Html(super::shell(
        &web,
        &session,
        &roster,
        "Bot panel",
        Some(&bot),
        super::Section::Bots,
        body,
    ))
    .into_response()
}

/// A row with no browser path: named, explained, and never drawn as a control that does nothing.
fn read_only(label: &str, note: &str, reason: &str) -> Markup {
    html! {
        div class="settings-row" {
            div class="settings-text" {
                span class="settings-label" { (label) }
                span class="settings-note" { (note) }
            }
            div class="settings-control" {
                span class="settings-disabled" title=(reason) aria-disabled="true" { "Native only" }
            }
        }
    }
}

/// One panel write: the gate, the CSRF token, the host call, and the sentence it answers with. Every
/// POST below is this shape, so a new row cannot forget the token or the redirect.
async fn write(
    web: &super::Web,
    session: &super::Session,
    form: &HashMap<String, String>,
    bot: &str,
    event: &str,
    call: impl std::future::Future<Output = Result<axum::Json<Value>, (StatusCode, axum::Json<Value>)>>,
) -> Response {
    if !super::csrf_ok(session, form) {
        return super::csrf_failure();
    }
    match call.await {
        Ok(_) => {
            web.audit(session, event, bot, "ok", "");
            Redirect::to(&format!("/app/bots/{bot}/panel")).into_response()
        }
        Err(fail) => {
            let message = refusal(fail);
            web.audit(session, event, bot, "refused", &message);
            Redirect::to(&format!(
                "/app/bots/{bot}/panel?error={}",
                urlencoding::encode(&message)
            ))
            .into_response()
        }
    }
}

fn gate_post(web: &super::Web, headers: &HeaderMap, next: &str) -> Result<super::Session, Response> {
    match gate(web, headers) {
        Gate::Ok(_, session) => Ok(session),
        Gate::Unset => Err(Redirect::to("/setup").into_response()),
        Gate::Anonymous => Err(Redirect::to(&format!(
            "/app/login?next={}",
            urlencoding::encode(next)
        ))
        .into_response()),
    }
}

pub(super) async fn save_persona(
    State(web): State<Arc<super::Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let next = format!("/app/bots/{bot}/panel");
    let session = match gate_post(&web, &headers, &next) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let text = form.get("text").cloned().unwrap_or_default();
    let call = crate::instructions::put_persona(
        State(Arc::clone(&web.app)),
        as_caller(&web),
        Path(bot.clone()),
        axum::Json(crate::instructions::InstructionPut { text }),
    );
    write(&web, &session, &form, &bot, "web.panel.persona", call).await
}

pub(super) async fn save_instruction(
    State(web): State<Arc<super::Web>>,
    Path((bot, name)): Path<(String, String)>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let next = format!("/app/bots/{bot}/panel");
    let session = match gate_post(&web, &headers, &next) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let text = form.get("text").cloned().unwrap_or_default();
    let call = crate::instructions::put_one(
        State(Arc::clone(&web.app)),
        as_caller(&web),
        Path((bot.clone(), name)),
        axum::Json(crate::instructions::InstructionPut { text }),
    );
    write(&web, &session, &form, &bot, "web.panel.instructions", call).await
}

pub(super) async fn save_notes(
    State(web): State<Arc<super::Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let next = format!("/app/bots/{bot}/panel");
    let session = match gate_post(&web, &headers, &next) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let text = form.get("text").cloned().unwrap_or_default();
    let call = crate::bot_docs::notes_put(
        State(Arc::clone(&web.app)),
        as_caller(&web),
        Path(bot.clone()),
        axum::Json(crate::bot_docs::NotesPut { text }),
    );
    write(&web, &session, &form, &bot, "web.panel.notes", call).await
}

pub(super) async fn save_memory(
    State(web): State<Arc<super::Web>>,
    Path((bot, name)): Path<(String, String)>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let next = format!("/app/bots/{bot}/panel");
    let session = match gate_post(&web, &headers, &next) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let text = form.get("text").cloned().unwrap_or_default();
    let call = crate::bot_docs::memory_put(
        State(Arc::clone(&web.app)),
        as_caller(&web),
        Path((bot.clone(), name)),
        axum::Json(crate::bot_docs::MemoryPut { text }),
    );
    write(&web, &session, &form, &bot, "web.panel.memory", call).await
}

pub(super) async fn toggle_skill(
    State(web): State<Arc<super::Web>>,
    Path((bot, name)): Path<(String, String)>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let next = format!("/app/bots/{bot}/panel");
    let session = match gate_post(&web, &headers, &next) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let enabled = form.get("enabled").map(String::as_str) == Some("true");
    let call = crate::bot_skills::set_enabled(
        State(Arc::clone(&web.app)),
        as_caller(&web),
        Path((bot.clone(), name)),
        axum::Json(crate::bot_skills::SkillEnabled { enabled }),
    );
    write(&web, &session, &form, &bot, "web.panel.skill", call).await
}

pub(super) async fn toggle_mcp(
    State(web): State<Arc<super::Web>>,
    Path((bot, name)): Path<(String, String)>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let next = format!("/app/bots/{bot}/panel");
    let session = match gate_post(&web, &headers, &next) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let enabled = form.get("enabled").map(String::as_str) == Some("true");
    let call = crate::bot_mcp::set_enabled(
        State(Arc::clone(&web.app)),
        as_caller(&web),
        Path((bot.clone(), name)),
        axum::Json(crate::bot_mcp::ServerEnabled { enabled }),
    );
    write(&web, &session, &form, &bot, "web.panel.mcp", call).await
}

pub(super) async fn delete_mcp(
    State(web): State<Arc<super::Web>>,
    Path((bot, name)): Path<(String, String)>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let next = format!("/app/bots/{bot}/panel");
    let session = match gate_post(&web, &headers, &next) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let call = crate::bot_mcp::delete(
        State(Arc::clone(&web.app)),
        as_caller(&web),
        Path((bot.clone(), name)),
    );
    write(&web, &session, &form, &bot, "web.panel.mcp_delete", call).await
}

pub(super) async fn save_category(
    State(web): State<Arc<super::Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let next = format!("/app/bots/{bot}/panel");
    let session = match gate_post(&web, &headers, &next) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let picked = form.get("category").map(|value| value.trim()).unwrap_or("");
    let call = crate::categories::legacy_put_bot_category(
        State(Arc::clone(&web.app)),
        as_caller(&web),
        Path(bot.clone()),
        axum::Json(json!({ "category_id": picked })),
    );
    write(&web, &session, &form, &bot, "web.panel.category", call).await
}
