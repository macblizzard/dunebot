//! `/app/defaults` — what a new bot starts from, in the browser.
//!
//! The host keeps exactly one default: the **soul** a bot is seeded with at create time
//! (`bridge_routes::default_soul`, written by `PUT /v1/bot-defaults/soul`). The Mac edits it in
//! Settings ▸ Bots ▸ "What a new bot starts from", and this page is that row's twin — it reads the
//! same document (`GET /v1/bot-defaults`) and writes it through the same handler, so the two
//! surfaces cannot disagree about which text a new bot is born with.
//!
//! **Persona and memory are per bot, and the page says so instead of drawing a dead field.** A
//! persona lives in `bots/<bot>/harness/binding.json` and a memory in the bot's own `MEMORY.md` and
//! `USER.md`; the host stores no host-wide default for either, so a form here would be a control
//! that writes nowhere. Each row names that and links the bot panel, which really edits both.

use super::panel::as_caller;
use super::{gate, Gate, Section, Session, Web};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// What the one form on the page is, said once. The ceiling is `instructions::MAX_DOCUMENT_BYTES`'s
/// when a bot is seeded from it; the page states the rule in words rather than a number nobody can
/// act on.
const SOUL_NOTE: &str = "Every new bot starts with this as its own `soul.md`: one instruction document it is reminded of on every turn. Existing bots keep the soul they already have — this changes what the *next* bot is born with, nothing else. Blank means a new bot starts with no soul: the fleet's shared rules arrive with every turn from the host, not from here.";

#[derive(Deserialize)]
pub(super) struct DefaultsQuery {
    /// A sentence the POST that redirected here produced — never a credential, so it may ride the
    /// query the way the panel's notices do.
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// The host's own sentence out of a refused internal call.
fn refusal(fail: (StatusCode, axum::Json<Value>)) -> String {
    fail.1
        .0
        .get("detail")
        .and_then(Value::as_str)
        .unwrap_or("the host refused that change")
        .to_string()
}

/// What the page needs from the defaults document.
struct Defaults {
    text: String,
    /// `present` is the host's own reading of the saved text: whitespace alone is not a soul.
    present: bool,
    updated_at: Option<String>,
}

impl Defaults {
    fn from_document(doc: &Value) -> Self {
        let soul = doc.get("soul").cloned().unwrap_or_else(|| json!({}));
        Self {
            text: soul.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
            present: soul.get("present").and_then(Value::as_bool).unwrap_or(false),
            updated_at: soul
                .get("updated_at")
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    }
}

/// The defaults document, or `{}` when the host refused to read it. A page that cannot read says so
/// in its own line; it never takes the shell down.
async fn read_defaults(web: &Web) -> Value {
    match crate::bridge_routes::get_defaults(State(Arc::clone(&web.app)), as_caller(web)).await {
        Ok(axum::Json(value)) => value,
        Err((status, axum::Json(value))) => {
            eprintln!("web defaults: defaults answered {status}: {}", refusal((status, axum::Json(value))));
            json!({})
        }
    }
}

// ---------------------------------------------------------------------------------------------
// GET /app/defaults
// ---------------------------------------------------------------------------------------------

pub(super) async fn page(
    State(web): State<Arc<Web>>,
    Query(query): Query<DefaultsQuery>,
    headers: HeaderMap,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => {
            return Redirect::to(&format!(
                "/app/login?next={}",
                urlencoding::encode("/app/defaults")
            ))
            .into_response()
        }
    };
    let defaults = Defaults::from_document(&read_defaults(&web).await);
    let roster = super::roster::read(&web).await;
    // The bot a per-bot row opens: the first by id, the same one Settings' rows open, because there
    // is no bot in context on a host-level page.
    let first_bot = super::bots(&web).first().map(|row| row.id.clone());
    Html(super::shell(
        &web,
        &session,
        &roster,
        "Bot defaults",
        None,
        Section::Defaults,
        body(&session, &defaults, first_bot.as_deref(), &query),
    ))
    .into_response()
}

fn body(
    session: &Session,
    defaults: &Defaults,
    first_bot: Option<&str>,
    query: &DefaultsQuery,
) -> Markup {
    html! {
        div class="topbar" {
            a class="button ghost" href="/app/settings" { "Settings" }
            h1 { "Bot defaults" }
            span class="spacer" {}
        }
        div class="page" {
            @if let Some(notice) = &query.notice {
                div class="notice" { (notice) }
            }
            @if let Some(error) = &query.error {
                div class="notice bad" role="alert" { (error) }
            }
            div class="settings" {
                section class="settings-group" aria-labelledby="defaults-soul" {
                    h2 id="defaults-soul" { "What a new bot starts from" }
                    div class="settings-card" {
                        div class="settings-row" {
                            div class="settings-text" {
                                span class="settings-label" { "Default soul" }
                                span class="settings-note" { (SOUL_NOTE) }
                                span class="settings-note" {
                                    @if defaults.present {
                                        "Saved: " (defaults.text.chars().count()) " characters"
                                        @if let Some(at) = &defaults.updated_at {
                                            ", last written " code { (at) }
                                        }
                                        "."
                                    } @else {
                                        "Nothing saved yet — a new bot starts with no soul document; the host's rules still apply."
                                    }
                                }
                            }
                            div class="settings-control wide" {
                                form class="panel-form" method="post" action="/app/defaults/soul" {
                                    input type="hidden" name="_csrf" value=(session.csrf);
                                    textarea name="text" rows="8"
                                             placeholder="You are…" { (defaults.text) }
                                    button type="submit" class="button small" { "Save the default soul" }
                                }
                            }
                        }
                    }
                }
                section class="settings-group" aria-labelledby="defaults-per-bot" {
                    h2 id="defaults-per-bot" { "Per bot, not here" }
                    div class="settings-card" {
                        // One sentence each, and a real door where a real editor exists. A form for
                        // either would have nowhere to write: the host stores no host-wide default.
                        (super::setup::settings_link(
                            "Persona",
                            "A persona is one bot's own field in its binding, not a host-wide default: a new bot starts with the persona typed on the New bot form, and after that the bot panel edits it.",
                            &match first_bot {
                                Some(bot) => format!("/app/bots/{bot}/panel"),
                                None => "/app/bots".to_string(),
                            },
                            "Open",
                        ))
                        (super::setup::settings_link(
                            "Memory",
                            "Memory is per bot too: MEMORY.md and USER.md live in the bot's own harness home, so there is no default document a new bot could start from. The bot panel edits both.",
                            &match first_bot {
                                Some(bot) => format!("/app/bots/{bot}/panel"),
                                None => "/app/bots".to_string(),
                            },
                            "Open",
                        ))
                        @if first_bot.is_none() {
                            div class="settings-row" {
                                div class="settings-text" {
                                    span class="settings-label" { "No bot yet" }
                                    span class="settings-note" {
                                        "There is no bot on this host, so there is no panel to open. Create one on the Bots page and its panel will edit the persona and the memory."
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
// POST /app/defaults/soul
// ---------------------------------------------------------------------------------------------

pub(super) async fn save_soul(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let text = form.get("text").cloned().unwrap_or_default();
    // The same ceiling `instructions::seed_soul` applies when it copies this into a new bot: beyond
    // it the seed is refused and a bot would silently start with no soul, so the page refuses the
    // text while the owner is still looking at it.
    if text.len() > crate::instructions::MAX_DOCUMENT_BYTES {
        return Redirect::to(&format!(
            "/app/defaults?error={}",
            urlencoding::encode(&format!(
                "Nothing was saved: that soul is {} bytes, and one instruction document is at most {}.",
                text.len(),
                crate::instructions::MAX_DOCUMENT_BYTES
            ))
        ))
        .into_response();
    }
    // The same handler the Mac's "What a new bot starts from" pane posts to, so the stored document
    // — text, character count, `present` and the ISO stamp — is written by one implementation.
    let answer = crate::bridge_routes::put_defaults_soul(
        State(Arc::clone(&web.app)),
        as_caller(&web),
        axum::Json(json!({ "text": text })),
    )
    .await;
    let location = match answer {
        Ok(axum::Json(doc)) => {
            let saved = Defaults::from_document(&doc);
            web.audit(
                &session,
                "web.bot_defaults",
                "soul",
                if saved.present { "saved" } else { "cleared" },
                "",
            );
            format!(
                "/app/defaults?notice={}",
                urlencoding::encode(if saved.present {
                    "Saved. The next bot you create starts with this soul; existing bots are unchanged."
                } else {
                    "Cleared. A new bot now starts with no soul document — the ones already on this host keep theirs."
                })
            )
        }
        Err(fail) => {
            let message = refusal(fail);
            web.audit(&session, "web.bot_defaults", "soul", "refused", &message);
            format!("/app/defaults?error={}", urlencoding::encode(&message))
        }
    };
    Redirect::to(&location).into_response()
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
    fn the_saved_soul_is_drawn_in_the_field_and_the_count_is_the_hosts() {
        let doc = json!({
            "soul": {"text": "You are Nova.", "chars": 13, "present": true,
                     "updated_at": "2026-12-02T09:00:00Z"},
            "built_in": null,
        });
        let defaults = Defaults::from_document(&doc);
        assert_eq!(defaults.text, "You are Nova.");
        assert!(defaults.present);
        let markup = body(&session(), &defaults, Some("aria"), &DefaultsQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("You are Nova."), "the saved text is in the field: {markup}");
        assert!(markup.contains("13 characters"), "the count is the host's: {markup}");
        assert!(markup.contains("2026-12-02T09:00:00Z"), "{markup}");
        assert!(markup.contains("action=\"/app/defaults/soul\""), "{markup}");
        assert!(markup.contains("value=\"token\""), "the form carries the token: {markup}");
    }

    #[test]
    fn nothing_saved_is_an_empty_state_not_an_empty_field_alone() {
        let defaults = Defaults::from_document(&json!({}));
        assert!(!defaults.present);
        assert_eq!(defaults.text, "");
        let markup = body(&session(), &defaults, None, &DefaultsQuery { notice: None, error: None })
            .into_string();
        assert!(markup.contains("Nothing saved yet"), "{markup}");
        // Persona and memory say where they are edited rather than pretending to be defaults.
        assert!(markup.contains("Persona"), "{markup}");
        assert!(markup.contains("Memory"), "{markup}");
        assert!(markup.contains("No bot yet"), "with no bot the rows say so: {markup}");
    }

    /// The page never draws a form for a setting the host does not have: one POST target, one field.
    #[test]
    fn there_is_one_form_and_it_is_the_soul() {
        let defaults = Defaults::from_document(&json!({}));
        let markup = body(&session(), &defaults, Some("aria"), &DefaultsQuery { notice: None, error: None })
            .into_string();
        assert_eq!(markup.matches("<form").count(), 1, "{markup}");
        assert!(markup.contains("href=\"/app/bots/aria/panel\""), "the per-bot rows link the panel: {markup}");
    }
}
