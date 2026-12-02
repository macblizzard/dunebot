//! `/app/bots/{bot}/mcp` — the MCP servers this bot's sessions are given.
//!
//! The list, the add, the switch and the delete are all `bot_mcp.rs`'s handlers — the same JSON routes
//! the apps call (`GET|POST …/mcp-servers`, `PATCH|DELETE …/mcp-servers/{name}`), reached with a
//! ticket minted for this request the way `web/panel.rs` reaches them. So a row here is an entry in
//! `bots/{bot}/harness/mcp-servers.json` — the file `harness::mod` reads when it opens a session —
//! and `bot_mcp::session_entries` is why "on" on this page means "given to the next session".
//!
//! **A credential is written once and never drawn.** `env` and `headers` go into the file at `0600`
//! and only their **key names** come back, so the page can say "TOKEN is set" without ever holding
//! the token. The form says that, rather than leaving the owner to wonder where the value went.

use super::{find_bot, gate, Gate, Section, Session, Web};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// One server, as the host's list names it.
struct Server {
    name: String,
    transport: String,
    enabled: bool,
    /// The url (http) or the command (stdio) — what identifies the server to its owner.
    target: String,
    /// `env` or header key names. Never a value.
    keys: Vec<String>,
}

fn servers_from(document: &Value) -> Vec<Server> {
    document
        .get("servers")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let keys = row
                        .get("env_keys")
                        .or_else(|| row.get("header_keys"))
                        .and_then(Value::as_array)
                        .map(|keys| {
                            keys.iter()
                                .filter_map(|key| key.as_str().map(str::to_string))
                                .collect::<Vec<String>>()
                        })
                        .unwrap_or_default();
                    Some(Server {
                        name: row.get("name")?.as_str()?.to_string(),
                        transport: row
                            .get("transport")
                            .and_then(Value::as_str)
                            .unwrap_or("stdio")
                            .to_string(),
                        enabled: row.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                        target: row
                            .get("url")
                            .or_else(|| row.get("command"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        keys,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Default, Deserialize)]
pub(super) struct Note {
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// `GET /app/bots/{bot}/mcp`.
pub(super) async fn page(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    Query(note): Query<Note>,
    headers: HeaderMap,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => {
            return Redirect::to(&format!(
                "/app/login?next={}",
                urlencoding::encode(&format!("/app/bots/{bot}/mcp"))
            ))
            .into_response()
        }
    };
    if find_bot(&web, &bot).is_none() {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let listing = crate::bot_mcp::list(
        State(Arc::clone(&web.app)),
        super::panel::as_caller(&web),
        Path(bot.clone()),
    )
    .await;
    let (servers, read_error) = match listing {
        Ok(axum::Json(value)) => (servers_from(&value), None),
        Err((status, axum::Json(value))) => {
            let detail = value
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("the host would not list this bot's MCP servers")
                .to_string();
            eprintln!("web mcp: list answered {status}: {detail}");
            (Vec::new(), Some(detail))
        }
    };
    let roster = super::roster::read(&web).await;
    Html(super::shell(
        &web,
        &session,
        &roster,
        "MCP servers",
        Some(&bot),
        Section::Mcp,
        body(&session, &bot, &servers, read_error.as_deref(), &note),
    ))
    .into_response()
}

fn body(
    session: &Session,
    bot: &str,
    servers: &[Server],
    read_error: Option<&str>,
    note: &Note,
) -> Markup {
    html! {
        div class="topbar" {
            a class="button ghost" href={ "/app/bots/" (bot) } { "Chat" }
            a class="button ghost" href={ "/app/bots/" (bot) "/panel" } { "Panel" }
            h1 { "MCP servers" }
            span class="spacer" {}
        }
        div class="page" {
            @if let Some(notice) = &note.notice {
                div class="notice" { (notice) }
            }
            @if let Some(error) = &note.error {
                div class="notice bad" role="alert" { (error) }
            }
            @if let Some(error) = read_error {
                div class="notice bad" { (error) }
            }
            section class="card" {
                h2 { "What this bot's sessions are given" }
                p class="meta" {
                    "An MCP server is a tool source the bot's harness can call. The list is this host's own file in the bot's home, and it is what the next session is handed — a switch takes effect then, not in a turn that is already running."
                }
                p class="meta" {
                    "A value in " code { "env" } " or " code { "headers" } " is written to that file (owner-only) and is never shown again: a row names the keys it holds, never the credential."
                }
            }
            section class="card" {
                h2 { "Servers" }
                @if servers.is_empty() {
                    div class="empty" {
                        p { "No MCP servers are configured for this bot." }
                        p class="meta" {
                            "Add one below: a stdio server runs a command on this host, an http server is an address this host calls."
                        }
                    }
                } @else {
                    ul class="panel-list" {
                        @for server in servers {
                            li class="panel-item" {
                                span class="panel-item-text" {
                                    span class="panel-item-name" { (server.name) }
                                    span class="panel-item-note" {
                                        (server.transport)
                                        @if !server.target.is_empty() { " · " (server.target) }
                                        " · "
                                        @if server.enabled { "on" } @else { "off" }
                                        @if !server.keys.is_empty() {
                                            " · holds " (server.keys.join(", "))
                                        }
                                    }
                                }
                                span class="panel-actions" {
                                    form method="post" action={ "/app/bots/" (bot) "/mcp/toggle" } {
                                        input type="hidden" name="_csrf" value=(session.csrf);
                                        input type="hidden" name="name" value=(server.name);
                                        input type="hidden" name="enabled"
                                               value=(if server.enabled { "false" } else { "true" });
                                        button type="submit" class="button ghost small" {
                                            (if server.enabled { "Turn off" } else { "Turn on" })
                                        }
                                    }
                                    form method="post" action={ "/app/bots/" (bot) "/mcp/remove" } {
                                        input type="hidden" name="_csrf" value=(session.csrf);
                                        input type="hidden" name="name" value=(server.name);
                                        button type="submit" class="button danger small" { "Remove" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            section class="card" {
                h2 { "Add a server" }
                form method="post" action={ "/app/bots/" (bot) "/mcp/add" } autocomplete="off" {
                    input type="hidden" name="_csrf" value=(session.csrf);
                    label class="field" {
                        span { "Name" }
                        input type="text" name="name" required autocomplete="off" spellcheck="false"
                              placeholder="e.g. github — lowercase letters, digits and hyphens";
                    }
                    label class="field" {
                        span { "Transport" }
                        select name="transport" {
                            option value="stdio" { "stdio — a command this host runs" }
                            option value="http" { "http — an address this host calls" }
                        }
                    }
                    label class="field" {
                        span { "Command (stdio)" }
                        input type="text" name="command" autocomplete="off" spellcheck="false"
                              placeholder="e.g. npx";
                    }
                    label class="field" {
                        span { "Arguments (stdio)" }
                        input type="text" name="args" autocomplete="off" spellcheck="false"
                              placeholder="one per word, e.g. -y server-github";
                    }
                    label class="field" {
                        span { "URL (http)" }
                        input type="text" name="url" autocomplete="off" spellcheck="false"
                              placeholder="the address this host calls, e.g. mcp.example/mcp";
                    }
                    label class="field" {
                        span { "Environment (stdio, optional)" }
                        textarea name="env" rows="2"
                                 placeholder="one KEY=value per line, e.g. TOKEN=…" {}
                    }
                    label class="field" {
                        span { "Headers (http, optional)" }
                        textarea name="headers" rows="2"
                                 placeholder="one Name: value per line, e.g. Authorization: Bearer …" {}
                    }
                    button type="submit" { "Add the server" }
                }
                p class="meta" {
                    "Exactly one shape: a " code { "stdio" } " server has a command and its " code { "env" } ", an " code { "http" } " server has a url and its headers. The host refuses a mix rather than guessing which you meant."
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The three writes
// ---------------------------------------------------------------------------------------------

fn back(bot: &str, notice: Option<&str>, error: Option<&str>) -> Response {
    let base = format!("/app/bots/{bot}/mcp");
    let location = match (notice, error) {
        (Some(notice), _) => format!("{base}?notice={}", urlencoding::encode(notice)),
        (_, Some(error)) => format!("{base}?error={}", urlencoding::encode(error)),
        _ => base,
    };
    Redirect::to(&location).into_response()
}

fn open_post(
    web: &Web,
    headers: &HeaderMap,
    form: &HashMap<String, String>,
) -> Result<(Session, String), Response> {
    let session = match gate(web, headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Err(Redirect::to("/setup").into_response()),
        Gate::Anonymous => return Err(Redirect::to("/app/login").into_response()),
    };
    if !super::csrf_ok(&session, form) {
        return Err(super::csrf_failure());
    }
    let name = form.get("name").map(|name| name.trim().to_string()).unwrap_or_default();
    Ok((session, name))
}

/// `KEY=value` lines, as the form collects them. A line without `=` is passed on as a key with an
/// empty value and the host's own key rule refuses it, so the sentence the owner reads is the route's.
fn parse_env(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        match line.split_once('=') {
            Some((key, value)) => {
                out.insert(key.trim().to_string(), value.trim().to_string());
            }
            None => {
                out.insert(line.to_string(), String::new());
            }
        }
    }
    out
}

/// `Name: value` lines, for an http server's headers.
fn parse_headers(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        match line.split_once(':') {
            Some((key, value)) => {
                out.insert(key.trim().to_string(), value.trim().to_string());
            }
            None => {
                out.insert(line.to_string(), String::new());
            }
        }
    }
    out
}

pub(super) async fn add(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let (session, name) = match open_post(&web, &headers, &form) {
        Ok(parts) => parts,
        Err(response) => return response,
    };
    if find_bot(&web, &bot).is_none() {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let field = |key: &str| {
        form.get(key)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let call = crate::bot_mcp::create(
        State(Arc::clone(&web.app)),
        super::panel::as_caller(&web),
        Path(bot.clone()),
        axum::Json(crate::bot_mcp::ServerCreate {
            name: name.clone(),
            transport: field("transport"),
            command: field("command"),
            args: field("args")
                .map(|args| args.split_whitespace().map(str::to_string).collect())
                .unwrap_or_default(),
            url: field("url"),
            env: parse_env(form.get("env").map(String::as_str).unwrap_or("")),
            headers: parse_headers(form.get("headers").map(String::as_str).unwrap_or("")),
        }),
    )
    .await;
    match call {
        Ok(_) => {
            web.audit(&session, "web.mcp.add", &bot, "added", &name);
            back(
                &bot,
                Some(&format!(
                    "Added `{name}`. The bot's next session is given it; a turn already running is not."
                )),
                None,
            )
        }
        Err((_, axum::Json(value))) => {
            let sentence = value
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("the host refused that server")
                .to_string();
            web.audit(&session, "web.mcp.add", &bot, "refused", &name);
            back(&bot, None, Some(&sentence))
        }
    }
}

pub(super) async fn toggle(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let (session, name) = match open_post(&web, &headers, &form) {
        Ok(parts) => parts,
        Err(response) => return response,
    };
    if find_bot(&web, &bot).is_none() {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let enabled = form.get("enabled").map(String::as_str) == Some("true");
    let call = crate::bot_mcp::set_enabled(
        State(Arc::clone(&web.app)),
        super::panel::as_caller(&web),
        Path((bot.clone(), name.clone())),
        axum::Json(crate::bot_mcp::ServerEnabled { enabled }),
    )
    .await;
    match call {
        Ok(_) => {
            web.audit(&session, "web.mcp.toggle", &bot, if enabled { "on" } else { "off" }, &name);
            back(
                &bot,
                Some(if enabled {
                    "On. The bot's next session is given it again."
                } else {
                    "Off. The entry stays in the file; the next session is not given it."
                }),
                None,
            )
        }
        Err((_, axum::Json(value))) => back(
            &bot,
            None,
            Some(
                value
                    .get("detail")
                    .and_then(Value::as_str)
                    .unwrap_or("the host refused that change"),
            ),
        ),
    }
}

pub(super) async fn remove(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let (session, name) = match open_post(&web, &headers, &form) {
        Ok(parts) => parts,
        Err(response) => return response,
    };
    if find_bot(&web, &bot).is_none() {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let call = crate::bot_mcp::delete(
        State(Arc::clone(&web.app)),
        super::panel::as_caller(&web),
        Path((bot.clone(), name.clone())),
    )
    .await;
    match call {
        Ok(_) => {
            web.audit(&session, "web.mcp.remove", &bot, "removed", &name);
            back(&bot, Some(&format!("Removed `{name}` from this bot's servers.")), None)
        }
        Err((_, axum::Json(value))) => {
            let sentence = value
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("the host refused that removal")
                .to_string();
            web.audit(&session, "web.mcp.remove", &bot, "refused", &name);
            back(&bot, None, Some(&sentence))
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

    fn servers() -> Vec<Server> {
        servers_from(&serde_json::json!({
            "servers": [
                {"name": "github", "transport": "http", "enabled": true,
                 "url": "https://mcp.example/mcp", "header_keys": ["Authorization"]},
                {"name": "files", "transport": "stdio", "enabled": false,
                 "command": "npx", "env_keys": ["TOKEN"]},
            ]
        }))
    }

    #[test]
    fn a_row_names_the_transport_the_target_and_the_keys_never_a_value() {
        let rows = servers();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].keys, vec!["Authorization".to_string()]);
        let markup = body(&session(), "aria", &rows, None, &Note::default()).into_string();
        assert!(markup.contains("github") && markup.contains("files"), "{markup}");
        assert!(markup.contains("https://mcp.example/mcp"), "{markup}");
        assert!(markup.contains("holds Authorization"), "the key is named: {markup}");
        assert!(markup.contains("holds TOKEN"), "{markup}");
        assert!(markup.contains("action=\"/app/bots/aria/mcp/toggle\""), "{markup}");
        assert!(markup.contains("action=\"/app/bots/aria/mcp/remove\""), "{markup}");
        assert!(markup.contains("value=\"token\""), "the forms carry the token: {markup}");
    }

    #[test]
    fn nothing_configured_is_an_empty_state_with_the_one_form() {
        let markup = body(&session(), "aria", &[], None, &Note::default()).into_string();
        assert!(markup.contains("No MCP servers are configured"), "{markup}");
        assert!(markup.contains("action=\"/app/bots/aria/mcp/add\""), "{markup}");
        assert!(markup.contains("name=\"transport\""), "{markup}");
        assert!(!markup.contains("action=\"/app/bots/aria/mcp/remove\""), "{markup}");
    }

    #[test]
    fn a_credential_form_is_an_env_and_a_headers_box_and_says_it_is_write_only() {
        let markup = body(&session(), "aria", &[], None, &Note::default()).into_string();
        assert!(markup.contains("name=\"env\""), "{markup}");
        assert!(markup.contains("name=\"headers\""), "{markup}");
        assert!(markup.contains("never shown again"), "{markup}");
    }

    /// The parsing the form's two text boxes need, including the line the host will refuse.
    #[test]
    fn a_kv_box_becomes_a_map_and_a_line_without_a_separator_is_still_named() {
        let env = parse_env("TOKEN=abc\n\n  ROOT_DIR = /srv \nBROKEN\n");
        assert_eq!(env.get("TOKEN").map(String::as_str), Some("abc"));
        assert_eq!(env.get("ROOT_DIR").map(String::as_str), Some("/srv"));
        assert_eq!(env.get("BROKEN").map(String::as_str), Some(""));
        let headers = parse_headers("Authorization: Bearer x\nX-Trace: 1\n");
        assert_eq!(headers.get("Authorization").map(String::as_str), Some("Bearer x"));
        assert_eq!(headers.get("X-Trace").map(String::as_str), Some("1"));
    }
}
