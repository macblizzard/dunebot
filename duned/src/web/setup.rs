//! `/setup` — first boot — and `/app/settings`, the page that reads what setup recorded.
//!
//! ## The wizard
//!
//! Served only while the store holds no user ([`crate::setup::needs_setup`]); every other page
//! redirects here in that state (`super::gate`). Once a user exists both the GET and the POST answer
//! `404`, so there is no re-run: the first boot happens once, and this file has no path that creates
//! a second first owner.
//!
//! ## The CSRF token without a session
//!
//! Every other form on this site carries a token derived from a signed-in session's cookie. The
//! wizard runs before any session can exist, so it mints its own short-lived cookie — random 192
//! bits, `HttpOnly`, `SameSite=Strict`, scoped to `Path=/setup` — and derives the form token from it
//! with the same one-way function the rest of the app uses ([`super::csrf_for`]). A POST with no
//! cookie, or a token that does not match the cookie it carried, changes nothing. That is a CSRF
//! token, not a session: it grants nothing, lives only as long as the form, and is cleared when the
//! account is created.
//!
//! ## What it does not do
//!
//! It does not switch Tailscale on. The daemon cannot join a tailnet (see `crate::setup`), so the
//! page prints what the environment says — the sidecar is running, or an auth key is configured, or
//! neither — and the sentence it prints never claims a join that has not happened.

use super::{
    cookie_header, cookie_value, csrf_for, same_token, secure_transport, shell, shell_plain,
    shell_plain_with, stamp, Session, Web,
};
use crate::setup::{self, Exposure, Tailnet};
use axum::extract::{Form, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{html, Markup};
use std::collections::HashMap;
use std::sync::Arc;

/// The wizard's own cookie. Scoped to `/setup` so it is never sent to a page that does real work.
pub(super) const SETUP_COOKIE: &str = "dune_setup";

/// One hour: long enough to read the two choices and type a password twice, short enough that an
/// abandoned tab's token is worthless by tomorrow.
const SETUP_COOKIE_MAX_AGE: u64 = 3600;

fn setup_cookie(token: &str, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!(
        "{SETUP_COOKIE}={token}; Path=/setup; HttpOnly; SameSite=Strict; \
         Max-Age={SETUP_COOKIE_MAX_AGE}{secure}"
    )
}

fn clear_setup_cookie() -> header::HeaderValue {
    header::HeaderValue::from_static("dune_setup=; Path=/setup; HttpOnly; SameSite=Strict; Max-Age=0")
}

/// `404` once setup is done — for the GET, the POST, and anything else that reaches this module.
fn settled() -> Response {
    super::not_found("Setup is finished on this host.")
}

fn stale_form() -> Response {
    (
        StatusCode::FORBIDDEN,
        Html(shell_plain(
            "Set up",
            html! {
                section class="card" {
                    h1 class="title" { "That form was stale" }
                    div class="notice bad" {
                        "This form did not carry the page's token. Reload the setup page and try \
                         again — nothing was created."
                    }
                    p { a href="/setup" { "Back to setup" } }
                }
            },
        )),
    )
        .into_response()
}

/// What a failed POST re-renders: everything the owner typed except the password, which is never
/// carried into markup, never logged, and never stored before it is hashed.
struct Draft {
    username: String,
    host_name: String,
    /// The address a phone can open. Prefilled from the origin the wizard was reached on when that
    /// is a real origin; empty when the wizard was opened on loopback, because copying `127.0.0.1`
    /// into the public setting is the bug this field exists to prevent.
    public_url: String,
    exposure: Exposure,
    refusal: Option<setup::Refusal>,
}

// ---------------------------------------------------------------------------------------------
// GET /setup
// ---------------------------------------------------------------------------------------------

pub(super) async fn page(State(web): State<Arc<Web>>, headers: HeaderMap) -> Response {
    if !setup::needs_setup(&web.app.store) {
        return settled();
    }
    let existing = cookie_value(&headers, SETUP_COOKIE).filter(|value| value.len() >= 16);
    let (token, minted) = match existing {
        Some(token) => (token, false),
        None => (crate::auth::random_token(24), true),
    };

    let draft = Draft {
        username: String::new(),
        host_name: setup::default_host_name(),
        // The origin the wizard was actually reached on — but only when it is one a phone could
        // open. `resolve_origin` returns no base for loopback, so the common localhost setup leaves
        // this empty rather than writing the one address that cannot work off the host.
        public_url: crate::files::resolve_origin(&headers, None)
            .base
            .unwrap_or_default(),
        exposure: web.tailnet.observed(),
        refusal: None,
    };
    let mut response =
        Html(render(&web, &token, &draft)).into_response();
    if minted {
        let secure = secure_transport(web.tailnet.sidecar, &headers);
        if let Ok(value) = header::HeaderValue::from_str(&setup_cookie(&token, secure)) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    response
}

/// The page, given the wizard's **cookie value**. What the form carries is the token derived from it
/// — never the cookie itself: the cookie is the secret, the form field is the one-way proof of it,
/// and `submit` compares the two the same way.
fn render(web: &Web, cookie: &str, draft: &Draft) -> String {
    let token = csrf_for(cookie);
    let body = html! {
        section class="card wide" {
            img class="mark" src="/app/assets/mark.svg" alt="" width="56" height="56";
            h1 class="title" { "Set up Dunebot" }
            p class="meta" {
                "One screen: the account you will sign in with, and how this host is reached. \
                 It is shown once — after this page there is no way back to it."
            }
            @if let Some(refusal) = &draft.refusal {
                div class="notice bad" { (refusal.message) }
            }
            form method="post" action="/setup" autocomplete="off" {
                input type="hidden" name="_csrf" value=(token);

                h2 { "Your account" }
                label class="field" {
                    span { "Username" }
                    input type="text" name="username" value=(draft.username) required autofocus
                          autocapitalize="none" spellcheck="false" maxlength="64";
                }
                label class="field" {
                    span { "Password" }
                    input type="password" name="password" autocomplete="new-password"
                          minlength="8" maxlength="1024" required;
                }
                label class="field" {
                    span { "Password again" }
                    input type="password" name="confirmation" autocomplete="new-password"
                          minlength="8" maxlength="1024" required;
                }
                // The honest note. Not a warning that can be dismissed and not a promise this build
                // cannot keep: there is no mailer, no recovery question and no second factor.
                p class="meta" {
                    "This password is the only way in. There is no email reset and no recovery \
                     question — if it is lost, the only fix is "
                    code { "duned user reset <name>" }
                    " on the host itself."
                }

                h2 { "How will you reach this host?" }
                (choices(draft.exposure))
                (tailnet_note(&web.tailnet))

                h2 { "This host's name" }
                p class="meta" {
                    "What the app calls this host. It is only a label; it changes nothing about \
                     how the host is reached."
                }
                label class="field" {
                    span { "Display name" }
                    input type="text" name="host_name" value=(draft.host_name)
                          maxlength=(setup::MAX_HOST_NAME_CHARS) placeholder="e.g. studio-mac";
                }

                h2 { "The address your phone can open" }
                p class="meta" {
                    "Links a bot shares are built on this address. It is the name or LAN address \
                     you reach this host on from another device, not this machine's own \
                     localhost. Leave it empty if you are not sure yet: a bot will then save the \
                     file without a link rather than hand out one that only opens here, and you \
                     can set it later under Settings."
                }
                label class="field" {
                    span { "Public address" }
                    input type="text" name="public_url" value=(draft.public_url)
                          placeholder="studio.example.ts.net"
                          autocapitalize="none" spellcheck="false";
                }

                button type="submit" { "Create the account" }
            }
        }
    };
    // The sign-in page's frame: same head, same one stylesheet, same brand mark. The wizard needs no
    // script of its own, and the only script the page loads is the app's own file from this origin —
    // nothing inline runs on this page, which is what the CSP's `script-src 'self'` allows.
    shell_plain_with("Set up", None, body)
}

/// The two choices, one sentence each. The classes are the ones the stylesheet already has; nothing
/// new is invented for this page and no script runs on it.
fn choices(selected: Exposure) -> Markup {
    html! {
        label class="choice" {
            input type="radio" name="exposure" value="lan" checked[selected == Exposure::Lan];
            strong { (Exposure::Lan.label()) }
            span class="meta" {
                "Works right now: plain HTTP on port 8788. Anyone who can reach that port gets a \
                 password prompt — and the password is the whole perimeter. No TLS, no client \
                 certificate, no second factor."
            }
        }
        label class="choice" {
            input type="radio" name="exposure" value="tailscale" checked[selected == Exposure::Tailscale];
            strong { (Exposure::Tailscale.label()) }
            span class="meta" {
                "Tailnet-only HTTPS, in front of this host by a tailscale sidecar. Recommended \
                 when the host is reachable from more than this machine."
            }
        }
    }
}

/// What the environment says about the tailnet, in the words the reading supports and no further.
/// Three states, three sentences: the sidecar is running; an auth key is configured but the sidecar
/// is not up; neither. Never "configured for you".
fn tailnet_note(tailnet: &Tailnet) -> Markup {
    html! {
        @if tailnet.sidecar {
            div class="notice" {
                strong { "The tailscale sidecar is running. " }
                @if let Some(url) = tailnet.https_url() {
                    "Open " code { (url) } " — that is the address on your tailnet. "
                } @else {
                    "Open the tailnet HTTPS address that " code { "tailscale serve status" }
                    " prints. "
                }
                "The port this page is on stays reachable until it is unpublished; this record says \
                 which way in you mean to keep, it does not close the other."
            }
        } @else if tailnet.authkey {
            div class="notice bad" {
                strong { "An auth key is configured, but the sidecar is not running here. " }
                "Start the profile that runs it, then reload this page — it will say the sidecar is \
                 running and give you the tailnet address. This wizard cannot join a tailnet for \
                 you; the key is used by the sidecar, not by this process."
            }
        } @else {
            div class="notice bad" {
                strong { "No tailnet is configured on this host. " }
                "To use one: put a tailscale auth key in " code { "TS_AUTHKEY" } " and start the \
                 compose profile that runs the sidecar, then reload this page. Nothing here joins a \
                 tailnet — the sidecar does that, and this page will say when it is running."
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// POST /setup
// ---------------------------------------------------------------------------------------------

pub(super) async fn submit(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if !setup::needs_setup(&web.app.store) {
        return settled();
    }
    // The token is bound to the cookie this browser was given. No cookie, or a token that is not the
    // one derived from it, is a form this process did not hand out.
    let Some(cookie) = cookie_value(&headers, SETUP_COOKIE) else {
        return stale_form();
    };
    let presented = form.get("_csrf").map(String::as_str).unwrap_or("");
    if !same_token(presented, &csrf_for(&cookie)) {
        return stale_form();
    }

    let field = |name: &str| form.get(name).map(|v| v.trim().to_string()).unwrap_or_default();
    let username = field("username");
    let public_url_raw = field("public_url");
    let mut draft = Draft {
        username: username.clone(),
        host_name: field("host_name"),
        public_url: public_url_raw.clone(),
        exposure: Exposure::parse(&field("exposure")).unwrap_or_else(|| web.tailnet.observed()),
        refusal: None,
    };
    if draft.host_name.is_empty() {
        draft.host_name = setup::default_host_name();
    }
    if !setup::valid_host_name(&draft.host_name) {
        draft.refusal = Some(setup::Refusal {
            field: "host_name",
            message: "The display name must be 1-64 characters and on one line.".to_string(),
        });
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Html(render(&web, &cookie, &draft)),
        )
            .into_response();
    }
    // Validate before creating anything: a bad public address must not leave the owner with an
    // account and no way to fix the field on the wizard they can never see again.
    let public_url = if public_url_raw.is_empty() {
        None
    } else {
        match crate::files::validate_public_url(&public_url_raw) {
            Ok(cleaned) => Some(cleaned),
            Err(message) => {
                draft.refusal = Some(setup::Refusal {
                    field: "public_url",
                    message,
                });
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Html(render(&web, &cookie, &draft)),
                )
                    .into_response();
            }
        }
    };

    // One writer at a time: two tabs pressing Create must not both find zero users.
    let _one_at_a_time = web.first_boot.lock().unwrap();
    if !setup::needs_setup(&web.app.store) {
        return settled();
    }

    let password = form.get("password").map(String::as_str).unwrap_or("");
    let confirmation = form.get("confirmation").map(String::as_str).unwrap_or("");
    let user_id = match setup::create_owner(&web.app.store, &username, password, confirmation) {
        Ok(id) => id,
        Err(refusal) => {
            // The password is dropped here, not carried into the re-rendered page.
            draft.refusal = Some(refusal);
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Html(render(&web, &cookie, &draft)),
            )
                .into_response();
        }
    };

    let record = setup::Record {
        exposure: draft.exposure,
        observed: web.tailnet.observed(),
        host_name: draft.host_name.clone(),
        tailnet_name: web.tailnet.dns_name.clone(),
        completed_at: super::store::now(),
    };
    let recorded = setup::save(&web.app.store, &record);
    if !recorded {
        // The account exists and setup is therefore over; only the record is missing, and saying so
        // is better than a page that claims a write that did not land.
        eprintln!("setup: the account was created but the setup record could not be written");
    }
    if let Some(value) = &public_url {
        // Setup is already over, so a failure here must not undo the account; it is a setting, and
        // the owner can set it on the Settings page. Say so in the log rather than in the wizard.
        if let Err(message) = crate::files::set_public_url(&web.app.store, Some(value.as_str())) {
            eprintln!("setup: the public address was not recorded: {message}");
        }
    }

    let issued = crate::accounts::issue(&web.app.store, Some(&user_id), "Web (first boot)");
    let session = Session {
        device: issued.session_id.clone(),
        csrf: String::new(),
        created: super::store::now(),
    };
    web.audit(
        &session,
        "setup.completed",
        draft.exposure.as_str(),
        if recorded { "recorded" } else { "account_only" },
        &draft.host_name,
    );
    eprintln!(
        "setup: owner {:?} created — reachable by {}",
        username.trim(),
        draft.exposure.as_str()
    );

    let mut response = Redirect::to("/app/bots").into_response();
    let secure = secure_transport(web.tailnet.sidecar, &headers);
    if let Ok(value) = header::HeaderValue::from_str(&cookie_header(&issued.token, secure)) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response.headers_mut().append(header::SET_COOKIE, clear_setup_cookie());
    response
}

// ---------------------------------------------------------------------------------------------
// /app/settings — the record, and the one control that may change it
// ---------------------------------------------------------------------------------------------

pub(super) async fn settings_page(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let session = match super::gate(&web, &headers) {
        super::Gate::Ok(_, session) => session,
        super::Gate::Unset => return Redirect::to("/setup").into_response(),
        super::Gate::Anonymous => {
            return Redirect::to(&format!("/app/login?next={}", urlencoding::encode("/app/settings")))
                .into_response()
        }
    };
    // The palette form answers with a redirect, so the page it lands on is a plain GET: `saved` is
    // the one bit it carries, and the sentence is built here from the palette this browser now wears.
    let notice = query.get("saved").map(|_| {
        (
            StatusCode::OK,
            format!("Saved. This browser now wears {}.", super::theme::current().name),
        )
    });
    settings_body(&web, &session, notice).await
}

/// The Appearance row: the apps' eight palettes, as a list of radios.
///
/// A set of labelled swatches: the page repaints when the form is posted, and the palette name stays
/// available to screen readers while the sample colors make the choice easier to preview.
fn appearance_control(session: &Session) -> Markup {
    let picked = super::theme::current();
    html! {
        form method="post" action="/app/settings/theme" class="theme-form" {
            input type="hidden" name="_csrf" value=(session.csrf);
            @for option in super::theme::ALL {
                label class="theme-option" data-theme=(option.id) {
                    input type="radio" name="theme" value=(option.id)
                          checked[option.id == picked.id];
                    span class="theme-swatch" aria-hidden="true" {}
                    span class="theme-name" { (option.name) }
                }
            }
            button type="submit" class="button small" { "Use this palette" }
        }
    }
}

/// The Desktop rows: what this host actually has, and the command that changes the half it can.
///
/// Two different things are called "the desktop" and mixing them costs the user 1.3 GB for something
/// the image already carries, so they are two rows, each with its own state word. The command is
/// rendered from the host's own `desktop_report` module, never retyped here.
fn desktop_rows() -> Markup {
    let report = crate::desktop_report::from_env_payload();
    let installed = report["botComputer"]["installed"].as_bool().unwrap_or(false);
    let agent_on = report["agentDesktop"]["enabled"].as_bool().unwrap_or(false);
    let command = report["commands"]
        [if agent_on { "remove" } else { "add" }]
        .as_str()
        .unwrap_or_default()
        .to_string();
    // The rows say their state and nothing else: the sentence explaining each was ambient text.
    let bot_note = if installed { "" } else { "A bot's screen will not start." };
    html! {
        (settings_row(
            "Bot computer",
            bot_note,
            html! { span class=(if installed { "settings-state ok" } else { "settings-state warn" }) {
                (if installed { "Installed" } else { "Not installed" })
            }},
        ))
        (settings_row(
            "Agent desktop",
            "",
            html! { span class=(if agent_on { "settings-state ok" } else { "settings-state" }) {
                (if agent_on { "On" } else { "Off" })
            }},
        ))
        div class="settings-row" {
            div class="settings-text" {
                // Titled with the pane's own name so the row for the Mac's `Desktop` pane is
                // findable by the same word in both apps (`web::tests` holds the lists together).
                span class="settings-label" { "Desktop" }
            }
            div class="settings-control" {
                code class="settings-command" { (command) }
            }
        }
    }
}

/// One settings row: its label and the one control that does it. The note is optional — a row that
/// has nothing to add prints its label alone rather than a sentence about the host.
fn settings_row(label: &str, note: &str, control: Markup) -> Markup {
    html! {
        div class="settings-row" {
            div class="settings-text" {
                span class="settings-label" { (label) }
                @if !note.is_empty() {
                    span class="settings-note" { (note) }
                }
            }
            div class="settings-control" { (control) }
        }
    }
}

/// A row whose feature has no browser path: drawn, named, and disabled with the reason in its
/// title — never omitted, so the page cannot claim the app has fewer settings than it has.
fn settings_disabled(label: &str, note: &str, reason: &str) -> Markup {
    settings_row(
        label,
        note,
        html! { span class="settings-disabled" title=(reason) aria-disabled="true" { "Not in the browser" } },
    )
}

/// The two rows that open a bot's own pages: its computer, and its library.
///
/// Settings is the host's page and both pages belong to a bot, so each row says which bot it opens —
/// the first by id, which is the order the bots page lists them in, because there is no bot in
/// context here. A bot's own panel links its own pages, so this is the host-wide way in rather than
/// the only one. With no bot on the host there is nothing to open, and the rows say that instead of
/// linking to a page that would 404.
fn bot_pages_rows(first_bot: Option<&str>) -> Markup {
    let named = match first_bot {
        Some(bot) => format!(" Opens `{bot}`."),
        None => String::new(),
    };
    html! {
        (bot_page_row("Computer", &named, first_bot, "computer", "Open"))
        (bot_page_row("Library", &named, first_bot, "library", "Open"))
    }
}

/// The two bot-level settings whose page belongs to a bot: its skills and its MCP servers.
///
/// Same rule as [`bot_pages_rows`]: the row opens the first bot by id and says so, because this is
/// the host's page and the page it opens is one bot's. With no bot on the host each row says why
/// instead of linking to a 404.
fn bot_level_rows(first_bot: Option<&str>) -> Markup {
    let named = match first_bot {
        Some(bot) => format!(" Opens `{bot}`."),
        None => String::new(),
    };
    html! {
        (bot_page_row("Skills", &named, first_bot, "skills", "Open"))
        (bot_page_row("MCP servers", &named, first_bot, "mcp", "Open"))
    }
}

/// One bot-scoped row: a link to `…/{page}` when there is a bot, and a disabled row that says why
/// when there is not. Never a link to a page that cannot exist.
fn bot_page_row(label: &str, note: &str, bot: Option<&str>, page: &str, verb: &str) -> Markup {
    match bot {
        Some(bot) => settings_link(label, note, &format!("/app/bots/{bot}/{page}"), verb),
        None => settings_disabled(
            label,
            note,
            "There is no bot on this host yet, so there is nothing of a bot's to open — create one \
             on the Bots page first.",
        ),
    }
}

/// A row that opens another page which really performs the setting.
///
/// `pub(super)` because the bot panel draws the same row for a bot's own pages: one helper, so a
/// panel link and a settings link cannot be two different shapes.
pub(super) fn settings_link(label: &str, note: &str, href: &str, verb: &str) -> Markup {
    settings_row(
        label,
        note,
        html! { a class="button ghost small" href=(href) { (verb) } },
    )
}

async fn settings_body(web: &Web, session: &Session, notice: Option<(StatusCode, String)>) -> Response {
    let record = setup::load(&web.app.store);
    let running = web.tailnet.observed();
    let username = web.app.store.list_users().first().map(|u| u.username.clone());
    let status = notice.as_ref().map(|(status, _)| *status).unwrap_or(StatusCode::OK);
    let roster = super::roster::read(web).await;
    // The bot a bot-scoped row opens on this host-wide page: the first by id, which is the order
    // the bots page lists them in, so the row and the list cannot disagree about which bot is first.
    let first_bot = super::bots(web).first().map(|row| row.id.clone());
    let host_name = record
        .as_ref()
        .map(|r| r.host_name.clone())
        .unwrap_or_else(setup::default_host_name);
    // The machine-derived id, which the rail no longer shows: it is how two hosts on one tailnet are
    // told apart, so it belongs here, next to the name the owner chose.
    let generated_id = setup::default_host_name();
    // The one address bots' links are minted on when their request arrives over loopback. The
    // environment wins, so the page shows both what is stored and what is actually in force.
    let public_url_stored = crate::files::stored_public_url(&web.app.store);
    let public_url_env = crate::files::env_public_url();
    let body = Html(shell(
        web,
        session,
        &roster,
        "Settings",
        None,
        super::Section::Settings,
        html! {
            div class="topbar" {
                h1 { "Settings" }
                span class="spacer" {}
            }
            div class="page" {
                @if let Some((status, message)) = &notice {
                    @if status.is_success() {
                        div class="notice" { (message) }
                    } @else {
                        div class="notice bad" { (message) }
                    }
                }
                div class="settings" {
                    // ---- Conversations ------------------------------------------------
                    section class="settings-group" aria-labelledby="settings-conversations" {
                        h2 id="settings-conversations" { "Conversations" }
                        div class="settings-card" {
                            (settings_disabled(
                                "Chat",
                                "",
                                "Chat behaviour is a device-local setting in the apps (AppStorage); the browser has no device profile to store it in.",
                            ))
                            (settings_link("Bots", "", "/app/bots", "All bots"))
                            (settings_link("Approvals", "", "/app/cards", "Requests"))
                        }
                    }
                    // ---- Bots ----------------------------------------------------------
                    section class="settings-group" aria-labelledby="settings-bots" {
                        h2 id="settings-bots" { "Bots" }
                        div class="settings-card" {
                            // The bot-level settings the apps keep in their bot panel, each with a
                            // page of its own in the browser now. The three host-level ones link
                            // straight to the page that performs the setting; the two bot-scoped
                            // ones open the first bot and say which, exactly as Computer and
                            // Library do below.
                            (settings_link("Bot defaults — persona, soul, memory", "", "/app/defaults", "Open"))
                            (settings_link("Categories", "", "/app/categories", "Open"))
                            (settings_link("Routines", "", "/app/routines", "Open"))
                            (bot_level_rows(first_bot.as_deref()))
                        }
                    }
                    // ---- Host ----------------------------------------------------------
                    section class="settings-group" aria-labelledby="settings-host" {
                        h2 id="settings-host" { "Host" }
                        div class="settings-card" {
                            (settings_link("Agent runtimes", "", "/app/providers", "Agent runtimes"))
                            (settings_link("Integrations", "", "/app/providers", "Integrations"))
                            // The address a bot's file link is minted on when the request came from
                            // inside the box. This is the setting that stops a phone receiving
                            // `127.0.0.1`; it belongs beside Connection, not hidden in a config file.
                            div class="settings-row" {
                                div class="settings-text" {
                                    span class="settings-label" { "Public address" }
                                    span class="settings-note" {
                                        @if let Some(env) = &public_url_env {
                                            "Set by " code { "DUNED_PUBLIC_URL" } " to " code { (env) }
                                            ". The environment wins over this page."
                                        } @else if let Some(stored) = &public_url_stored {
                                            "Bot file links use " code { (stored) } "."
                                        } @else {
                                            "Not set. A bot saving a file from inside this host gets no link \
                                             rather than one that only opens here."
                                        }
                                    }
                                }
                                div class="settings-control" {
                                    details {
                                        summary class="button ghost small" { "Change" }
                                        form method="post" action="/app/settings/public-url" autocomplete="off" {
                                            input type="hidden" name="_csrf" value=(session.csrf);
                                            label class="field" {
                                                span { "Public address" }
                                                input type="text" name="public_url"
                                                      value=(public_url_stored.clone().unwrap_or_default())
                                                      placeholder="https://studio.example.ts.net"
                                                      autocapitalize="none" spellcheck="false";
                                            }
                                            p class="settings-note" {
                                                "The name or LAN address another device reaches this host \
                                                 on, with no path. Leave it empty and save to clear it."
                                            }
                                            button type="submit" class="ghost" { "Save the address" }
                                        }
                                    }
                                }
                            }
                            // The Mac's Desktop pane, as a group of its own: the state and the
                            // command, from the same `desktop_report` payload the apps read.
                            section class="settings-group" aria-labelledby="settings-desktop" {
                                h2 id="settings-desktop" { "Desktop" }
                                div class="settings-card" {
                                    (desktop_rows())
                                }
                            }
                            // Computer and Library are real pages in this browser now, so they link
                            // rather than carrying a "native only" badge.
                            (bot_pages_rows(first_bot.as_deref()))
                            (settings_disabled(
                                "Vault",
                                "",
                                "Vault setup is a native flow (1Password or the host's own vault); the browser has no vault client.",
                            ))
                            // Connection: the record, the running mode, and the one control that
                            // may rewrite it. A `<details>` is the Change control — it opens
                            // without a line of script, and the form inside it is the only thing
                            // that writes.
                            div class="settings-row" {
                                div class="settings-text" {
                                    span class="settings-label" { "Connection" }
                                    span class="settings-note" {
                                        @if let Some(record) = &record {
                                            "Recorded: " strong { (record.exposure.label()) }
                                            " · what this host is running now: " strong { (running.label()) }
                                        } @else {
                                            "This host is running on " strong { (running.label()) } "."
                                        }
                                    }
                                    @if let Some(record) = &record {
                                        @if record.exposure != running {
                                            span class="settings-note" {
                                                @if record.exposure == Exposure::Tailscale {
                                                    "The record and the running host disagree: Tailscale was chosen \
                                                     but no sidecar is running, so the host is on its plain port."
                                                } @else {
                                                    "The record and the running host disagree: the LAN was chosen \
                                                     but this host is behind the tailscale sidecar."
                                                }
                                            }
                                        }
                                    }
                                }
                                div class="settings-control" {
                                    details {
                                        summary class="button ghost small" { "Change" }
                                        p class="settings-note" {
                                            "This page records what the host is running; it cannot switch it. To \
                                             move to Tailscale, put a key in " code { "TS_AUTHKEY" } " and start \
                                             the compose profile that runs the sidecar."
                                        }
                                        form method="post" action="/app/settings/exposure" {
                                            input type="hidden" name="_csrf" value=(session.csrf);
                                            (choices(record.as_ref().map(|r| r.exposure).unwrap_or(running)))
                                            button type="submit" { "Record this mode" }
                                        }
                                    }
                                }
                            }
                            // No second Desktop row here: the state and the command are drawn once,
                            // by `desktop_rows()` above, from the same `desktop_report` payload the
                            // apps read. A disabled copy would contradict it.
                            // The host's own name: the one setup recorded, editable here.
                            div class="settings-row" {
                                div class="settings-text" {
                                    span class="settings-label" { "Host name" }
                                    span class="settings-note" {
                                        "Called " strong { (host_name.clone()) }
                                        @if !generated_id.is_empty() {
                                            " · this host's id is " code { (generated_id.clone()) }
                                        }
                                        @if let Some(username) = &username {
                                            " · you sign in as " code { (username) }
                                        }
                                        @if let Some(record) = &record {
                                            " · set up " (stamp(record.completed_at)) " UTC."
                                        }
                                    }
                                }
                                div class="settings-control" {
                                    details {
                                        summary class="button ghost small" { "Rename" }
                                        form method="post" action="/app/settings/name" autocomplete="off" {
                                            input type="hidden" name="_csrf" value=(session.csrf);
                                            label class="field" {
                                                span { "Display name" }
                                                input type="text" name="host_name" maxlength=(setup::MAX_HOST_NAME_CHARS)
                                                      required value=(host_name.clone());
                                            }
                                            button type="submit" class="ghost" { "Save the name" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    // ---- Account -------------------------------------------------------
                    section class="settings-group" aria-labelledby="settings-account" {
                        h2 id="settings-account" { "Account" }
                        div class="settings-card" {
                            (settings_row(
                                "Appearance",
                                "The eight palettes the apps ship, in the same order. Midnight is the house one; the choice follows this browser.",
                                appearance_control(session),
                            ))
                            (settings_disabled(
                                "Notifications",
                                "",
                                "Notifications are delivered to the native apps' devices; a browser tab has no push registration on this host.",
                            ))
                            (settings_disabled(
                                "Caching",
                                "",
                                "Cache settings live in the bot's harness configuration, which the browser does not edit.",
                            ))
                            (settings_disabled(
                                "Jobs",
                                "",
                                "Scheduled jobs live in the native apps' Jobs hub; the browser lists bots and chats but does not run or pause jobs.",
                            ))
                            div class="settings-row" {
                                div class="settings-text" {
                                    span class="settings-label" { "Sign out" }
                                    span class="settings-note" {
                                        "Signed in as " code { (username.clone().unwrap_or_else(|| "—".to_string())) }
                                    }
                                }
                                div class="settings-control" {
                                    form method="post" action="/app/logout" class="inline" {
                                        input type="hidden" name="_csrf" value=(session.csrf);
                                        button type="submit" class="ghost signout" { "Sign out of this browser" }
                                    }
                                }
                            }
                        }
                    }
                    // ---- This Mac ------------------------------------------------------
                    section class="settings-group" aria-labelledby="settings-thismac" {
                        h2 id="settings-thismac" { "This Mac" }
                        div class="settings-card" {
                            @if record.is_none() {
                                div class="settings-row" {
                                    div class="settings-text" {
                                        span class="settings-label" { "No setup record yet" }
                                        span class="settings-note" {
                                            "Set up from the command line (" code { "duned user add" } ")."
                                        }
                                    }
                                }
                            }
                            (settings_disabled(
                                "Shortcuts",
                                "",
                                "A browser owns its own keyboard; there is no host shortcut table to edit from here.",
                            ))
                            (settings_row(
                                "About",
                                "",
                                html! { span class="meta" { (host_name.clone()) } },
                            ))
                        }
                    }
                }
            }
        },
    ));
    (status, body).into_response()
}

/// `POST /app/settings/theme` — the palette this browser wears.
///
/// A cookie and nothing else. A theme is device-local on the apps too (`ThemeRuntime.defaultsKey` is
/// a `UserDefaults` key), so this writes no record, touches no account, and cannot change what
/// another browser on this host sees. An id this build does not publish is refused with a sentence
/// rather than silently written, and the page keeps the palette it was wearing.
pub(super) async fn save_theme(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match super::gate(&web, &headers) {
        super::Gate::Ok(_, session) => session,
        super::Gate::Unset => return Redirect::to("/setup").into_response(),
        super::Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let wanted = form.get("theme").map(|id| id.trim()).unwrap_or("");
    let Some(theme) = super::theme::find(wanted) else {
        return settings_body(
            &web,
            &session,
            Some((
                StatusCode::BAD_REQUEST,
                format!(
                    "Nothing was changed: `{}` is not one of the eight palettes this build ships.",
                    if wanted.is_empty() { "(no palette chosen)" } else { wanted }
                ),
            )),
        )
        .await;
    };
    let mut response = Redirect::to("/app/settings?saved=1").into_response();
    if let Ok(value) = header::HeaderValue::from_str(&super::theme::cookie_header(theme.id)) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

pub(super) async fn save_exposure(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match super::gate(&web, &headers) {
        super::Gate::Ok(_, session) => session,
        super::Gate::Unset => return Redirect::to("/setup").into_response(),
        super::Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let wanted = form
        .get("exposure")
        .and_then(|value| Exposure::parse(value))
        .unwrap_or_else(|| web.tailnet.observed());
    let running = web.tailnet.observed();

    // The one rule: the record follows what the process can see. A mode it cannot see is refused
    // with the reason, so a switch is never recorded silently and "Tailscale" can never be written
    // down while the host is still on a plain port.
    if wanted != running {
        web.audit(&session, "setup.exposure_refused", wanted.as_str(), "refused", running.as_str());
        return settings_body(
            &web,
            &session,
            Some((
                StatusCode::CONFLICT,
                format!(
                    "Nothing was changed: this host is running {}. Switch the deployment first \
                     (start the tailnet profile, or unpublish the port), then record it here — this \
                     page records what is running, it does not switch it.",
                    running.label()
                ),
            )),
        ).await;
    }

    let existing = setup::load(&web.app.store);
    let record = setup::Record {
        exposure: wanted,
        observed: running,
        host_name: existing
            .as_ref()
            .map(|r| r.host_name.clone())
            .unwrap_or_else(setup::default_host_name),
        tailnet_name: web.tailnet.dns_name.clone(),
        completed_at: existing.map(|r| r.completed_at).unwrap_or_else(super::store::now),
    };
    let saved = setup::save(&web.app.store, &record);
    web.audit(
        &session,
        "setup.exposure_recorded",
        wanted.as_str(),
        if saved { "recorded" } else { "refused" },
        running.as_str(),
    );
    if !saved {
        return settings_body(
            &web,
            &session,
            Some((StatusCode::INTERNAL_SERVER_ERROR, "The record could not be written.".to_string())),
        ).await;
    }
    settings_body(
        &web,
        &session,
        Some((
            StatusCode::OK,
            format!("Recorded: {}. That is what this host is running.", wanted.label()),
        )),
    ).await
}

/// `POST /app/settings/public-url` — the one address file links may be minted on.
///
/// Empty clears the setting; a bad value is refused with the reason and nothing is written. If
/// `DUNED_PUBLIC_URL` is set the page says so, because the environment wins and pretending
/// otherwise would make the form look broken.
pub(super) async fn save_public_url(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match super::gate(&web, &headers) {
        super::Gate::Ok(_, session) => session,
        super::Gate::Unset => return Redirect::to("/setup").into_response(),
        super::Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let raw = form.get("public_url").map(|v| v.trim()).unwrap_or("");
    match crate::files::set_public_url(&web.app.store, Some(raw)) {
        Ok(Some(saved)) => {
            web.audit(&session, "setup.public_url", "", "recorded", &saved);
            let suffix = if crate::files::env_public_url().is_some() {
                " DUNED_PUBLIC_URL is also set and takes precedence until it is removed."
            } else {
                ""
            };
            settings_body(
                &web,
                &session,
                Some((
                    StatusCode::OK,
                    format!("Saved. Bot file links now use {saved}.{suffix}"),
                )),
            )
            .await
        }
        Ok(None) => {
            web.audit(&session, "setup.public_url", "", "cleared", "");
            settings_body(
                &web,
                &session,
                Some((
                    StatusCode::OK,
                    "Cleared. Until an address is set, a bot saving a file from inside this host \
                     gets no link rather than a 127.0.0.1 one."
                        .to_string(),
                )),
            )
            .await
        }
        Err(message) => {
            web.audit(&session, "setup.public_url", "", "refused", &message);
            settings_body(
                &web,
                &session,
                Some((StatusCode::UNPROCESSABLE_ENTITY, message)),
            )
            .await
        }
    }
}

pub(super) async fn save_name(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match super::gate(&web, &headers) {
        super::Gate::Ok(_, session) => session,
        super::Gate::Unset => return Redirect::to("/setup").into_response(),
        super::Gate::Anonymous => return Redirect::to("/app/login").into_response(),
    };
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let name = form.get("host_name").map(|v| v.trim().to_string()).unwrap_or_default();
    if !setup::valid_host_name(&name) {
        return settings_body(
            &web,
            &session,
            Some((
                StatusCode::UNPROCESSABLE_ENTITY,
                "The name must be 1-64 characters and on one line. Nothing was changed.".to_string(),
            )),
        ).await;
    }
    let existing = setup::load(&web.app.store);
    let record = setup::Record {
        exposure: existing
            .as_ref()
            .map(|r| r.exposure)
            .unwrap_or_else(|| web.tailnet.observed()),
        observed: web.tailnet.observed(),
        host_name: name.clone(),
        tailnet_name: web.tailnet.dns_name.clone(),
        completed_at: existing.map(|r| r.completed_at).unwrap_or_else(super::store::now),
    };
    if !setup::save(&web.app.store, &record) {
        return settings_body(
            &web,
            &session,
            Some((StatusCode::INTERNAL_SERVER_ERROR, "The name could not be written.".to_string())),
        ).await;
    }
    web.audit(&session, "setup.host_name", "", "recorded", &name);
    settings_body(
        &web,
        &session,
        Some((StatusCode::OK, format!("This host is called {name:?} now."))),
    ).await
}
