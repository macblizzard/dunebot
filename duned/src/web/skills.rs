//! `/app/bots/{bot}/skills` — the skills this bot's harness loads, and the verbs that change which
//! ones are there.
//!
//! The list is `bot_skills::list`'s answer (the same document `GET /v1/bots/{bot}/skills` serves the
//! apps), the install is `bot_skills::install_bundled` (the bytes `skills::install` writes at boot,
//! for one name) and the removal is `bot_skills::remove`. Nothing is re-implemented here: a skill
//! this page says it installed is a `SKILL.md` in the directory the driver actually reads, and one it
//! says it removed is gone from that directory.
//!
//! **A bundled skill is read-only on this page, and the page uses that word.** The host writes every
//! bundled skill from the binary at each boot (`skills::install`), so editing or deleting one here
//! would be a change the next restart silently undoes — the row names the rule instead of offering a
//! button that lies. A skill the owner added is theirs: it can be switched off (a rename of its
//! marker file, reversible) or removed outright.

use super::{find_bot, gate, Gate, Section, Session, Web};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// One installed skill, as the host's list names it.
struct Installed {
    name: String,
    description: String,
    enabled: bool,
}

fn installed_from(document: &Value) -> Vec<Installed> {
    document
        .get("skills")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    Some(Installed {
                        name: row.get("name")?.as_str()?.to_string(),
                        description: row
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        enabled: row.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn is_bundled(name: &str) -> bool {
    crate::skills::BUNDLED_SKILLS.iter().any(|skill| skill.name == name)
}

/// The sentence a POST redirected here with.
#[derive(Default, Deserialize)]
pub(super) struct Note {
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// `GET /app/bots/{bot}/skills`.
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
                urlencoding::encode(&format!("/app/bots/{bot}/skills"))
            ))
            .into_response()
        }
    };
    if find_bot(&web, &bot).is_none() {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let listing = crate::bot_skills::list(
        State(Arc::clone(&web.app)),
        super::panel::as_caller(&web),
        Path(bot.clone()),
    )
    .await;
    let (installed, read_error) = match listing {
        Ok(axum::Json(value)) => (installed_from(&value), None),
        Err((status, axum::Json(value))) => {
            let detail = value
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("the host would not list this bot's skills")
                .to_string();
            eprintln!("web skills: list answered {status}: {detail}");
            (Vec::new(), Some(detail))
        }
    };
    let roster = super::roster::read(&web).await;
    Html(super::shell(
        &web,
        &session,
        &roster,
        "Skills",
        Some(&bot),
        Section::Skills,
        body(&session, &bot, &installed, read_error.as_deref(), &note),
    ))
    .into_response()
}

fn body(
    session: &Session,
    bot: &str,
    installed: &[Installed],
    read_error: Option<&str>,
    note: &Note,
) -> Markup {
    let missing: Vec<(&'static str, String)> = crate::skills::BUNDLED_SKILLS
        .iter()
        .filter(|skill| !installed.iter().any(|row| row.name == skill.name))
        .map(|skill| (skill.name, crate::bot_skills::describe(skill.template)))
        .collect();
    html! {
        div class="topbar" {
            a class="button ghost" href={ "/app/bots/" (bot) } { "Chat" }
            a class="button ghost" href={ "/app/bots/" (bot) "/panel" } { "Panel" }
            h1 { "Skills" }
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
                h2 { "What this bot can load" }
                p class="meta" {
                    "A skill is a folder holding a " code { "SKILL.md" } ", in the directory this bot's harness reads. The rows below are on disk: a skill listed here is one the next turn loads."
                }
                p class="meta" {
                    "A skill bundled with this host is written from the binary at every boot, so it is read-only on this page — editing or deleting one would be undone by the next restart. A skill you added is yours to switch off or remove."
                }
            }
            section class="card" {
                h2 { "Installed" }
                @if installed.is_empty() {
                    div class="empty" {
                        p { "This bot has no skills of its own yet." }
                        p class="meta" {
                            "Install one of the bundled ones below, or add a folder with a "
                            code { "SKILL.md" } " from the app."
                        }
                    }
                } @else {
                    ul class="panel-list" {
                        @for skill in installed {
                            li class="panel-item" {
                                span class="panel-item-text" {
                                    span class="panel-item-name" {
                                        (skill.name)
                                        @if is_bundled(&skill.name) {
                                            span class="settings-disabled"
                                                 title="Bundled with this host: the file is written from the binary at every boot, so it is read-only here."
                                                 aria-disabled="true" { " · Bundled · read-only" }
                                        }
                                    }
                                    span class="panel-item-note" {
                                        @if skill.description.is_empty() {
                                            "No description in its file."
                                        } @else {
                                            (skill.description)
                                        }
                                        " · "
                                        @if skill.enabled { "on" } @else { "off" }
                                    }
                                }
                                span class="panel-actions" {
                                    @if !is_bundled(&skill.name) {
                                        form method="post" action={ "/app/bots/" (bot) "/skills/toggle" } {
                                            input type="hidden" name="_csrf" value=(session.csrf);
                                            input type="hidden" name="name" value=(skill.name);
                                            input type="hidden" name="enabled"
                                                   value=(if skill.enabled { "false" } else { "true" });
                                            button type="submit" class="button ghost small" {
                                                (if skill.enabled { "Turn off" } else { "Turn on" })
                                            }
                                        }
                                        form method="post" action={ "/app/bots/" (bot) "/skills/remove" } {
                                            input type="hidden" name="_csrf" value=(session.csrf);
                                            input type="hidden" name="name" value=(skill.name);
                                            button type="submit" class="button danger small" { "Remove" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            section class="card" {
                h2 { "Bundled with this host" }
                @if missing.is_empty() {
                    p class="meta" { "Every bundled skill is installed for this bot." }
                } @else {
                    p class="meta" {
                        "These ship inside duned. Installing one writes it into this bot's own folder now, rather than at the next restart."
                    }
                    ul class="panel-list" {
                        @for (name, description) in &missing {
                            li class="panel-item" {
                                span class="panel-item-text" {
                                    span class="panel-item-name" { (name) }
                                    span class="panel-item-note" {
                                        @if description.is_empty() {
                                            "No description in its file."
                                        } @else {
                                            (description)
                                        }
                                    }
                                }
                                span class="panel-actions" {
                                    form method="post" action={ "/app/bots/" (bot) "/skills/install" } {
                                        input type="hidden" name="_csrf" value=(session.csrf);
                                        input type="hidden" name="name" value=(name);
                                        button type="submit" class="button small" { "Install" }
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
// The three writes
// ---------------------------------------------------------------------------------------------

fn back(bot: &str, notice: Option<&str>, error: Option<&str>) -> Response {
    let base = format!("/app/bots/{bot}/skills");
    let location = match (notice, error) {
        (Some(notice), _) => format!("{base}?notice={}", urlencoding::encode(notice)),
        (_, Some(error)) => format!("{base}?error={}", urlencoding::encode(error)),
        _ => base,
    };
    Redirect::to(&location).into_response()
}

/// The gate every POST shares: signed in, token valid. The skill's name comes from the form, the
/// bot from the address — a form cannot aim a write at another bot.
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

pub(super) async fn install(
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
    match crate::bot_skills::install_bundled(&web.home, &bot, &name) {
        Ok(_) => {
            web.audit(&session, "web.skills.install", &bot, "installed", &name);
            back(&bot, Some(&format!("Installed `{name}`. Its next turn loads it.")), None)
        }
        Err(sentence) => {
            web.audit(&session, "web.skills.install", &bot, "refused", &name);
            back(&bot, None, Some(&sentence))
        }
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
    match crate::bot_skills::remove(&web.home, &bot, &name) {
        Ok(_) => {
            web.audit(&session, "web.skills.remove", &bot, "removed", &name);
            back(&bot, Some(&format!("Removed `{name}` from this bot's skills.")), None)
        }
        Err(sentence) => {
            web.audit(&session, "web.skills.remove", &bot, "refused", &name);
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
    if is_bundled(&name) {
        return back(
            &bot,
            None,
            Some(
                "A bundled skill is written from the binary at every boot, so switching it here would be undone by the next restart; it is read-only on this page.",
            ),
        );
    }
    let enabled = form.get("enabled").map(String::as_str) == Some("true");
    let call = crate::bot_skills::set_enabled(
        State(Arc::clone(&web.app)),
        super::panel::as_caller(&web),
        Path((bot.clone(), name.clone())),
        axum::Json(crate::bot_skills::SkillEnabled { enabled }),
    )
    .await;
    match call {
        Ok(_) => {
            web.audit(&session, "web.skills.toggle", &bot, if enabled { "on" } else { "off" }, &name);
            back(
                &bot,
                Some(if enabled {
                    "On. The file is back under the name the harness loads."
                } else {
                    "Off. The file is renamed, not deleted — switching it back on restores it."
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

    fn installed(rows: &[(&str, bool)]) -> Vec<Installed> {
        rows.iter()
            .map(|(name, enabled)| Installed {
                name: (*name).to_string(),
                description: "does a thing".to_string(),
                enabled: *enabled,
            })
            .collect()
    }

    #[test]
    fn an_installed_skill_is_a_row_with_its_state_and_its_verbs() {
        let markup = body(&session(), "aria", &installed(&[("mine", true)]), None, &Note::default())
            .into_string();
        assert!(markup.contains("mine"), "{markup}");
        assert!(markup.contains("does a thing"), "{markup}");
        assert!(markup.contains("action=\"/app/bots/aria/skills/toggle\""), "{markup}");
        assert!(markup.contains("action=\"/app/bots/aria/skills/remove\""), "{markup}");
        assert!(markup.contains("value=\"token\""), "the forms carry the token: {markup}");
        // The bundled ones that are not installed are offered as installs.
        assert!(markup.contains("action=\"/app/bots/aria/skills/install\""), "{markup}");
        assert!(markup.contains(crate::skills::SKILL_NAME), "{markup}");
    }

    /// The rule of this page, in the page's own words: a bundled skill is read-only, and it says so.
    #[test]
    fn a_bundled_skill_is_read_only_and_offers_no_edit() {
        let markup = body(
            &session(),
            "aria",
            &installed(&[(crate::skills::SKILL_NAME, true)]),
            None,
            &Note::default(),
        )
        .into_string();
        assert!(markup.contains("read-only"), "{markup}");
        assert!(markup.contains("Bundled"), "{markup}");
        assert!(
            !markup.contains(&format!("/app/bots/aria/skills/remove")),
            "a bundled skill must not offer a Remove: it would be back at the next boot: {markup}"
        );
    }

    #[test]
    fn nothing_installed_is_an_empty_state_with_the_bundled_ones_to_add() {
        let markup = body(&session(), "aria", &[], None, &Note::default()).into_string();
        assert!(markup.contains("no skills of its own yet"), "{markup}");
        assert!(markup.contains("action=\"/app/bots/aria/skills/install\""), "{markup}");
    }

    #[test]
    fn a_refusal_from_the_host_is_drawn_in_its_own_words() {
        let note = Note {
            notice: None,
            error: Some("a skill called `mine` is already in this bot's folder".to_string()),
        };
        let markup = body(&session(), "aria", &installed(&[("mine", true)]), None, &note).into_string();
        assert!(markup.contains("class=\"notice bad\""), "{markup}");
        assert!(markup.contains("already in this bot"), "{markup}");
    }

    /// Every bundled name is one the page can offer, and the primary one is among them.
    #[test]
    fn the_bundled_set_is_what_the_page_offers() {
        assert!(is_bundled(crate::skills::SKILL_NAME));
        assert!(!is_bundled("mine"), "a skill the owner added is not the host's");
        assert!(
            crate::skills::BUNDLED_SKILLS
                .iter()
                .all(|skill| crate::bot_skills::valid_skill_name(skill.name)),
            "a bundled name that the skills route would refuse could never be installed"
        );
    }
}
