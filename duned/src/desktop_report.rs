//! `GET /v1/desktop` — what desktop this host has, and the one command that changes it.
//!
//! Two things can be called "the desktop", and confusing them is how a user ends up paying 1.3 GB for
//! something their image already carried:
//!
//! * the **bot computer** — an X screen per bot, x11vnc, a Chromium on CDP. It is in the shipping
//!   image; every install has it (`docs/BOT-COMPUTER.md`);
//! * **agent desktop** — the glibc sidecar (`desktopd`, AT-SPI through `agent-desktop`) that lets a
//!   bot address *native* applications by element instead of by pixel. It is opt-in, a second
//!   container, and reached through `/v1/bots/{bot}/desktop/*`.
//!
//! The apps cannot read the host's environment, so this route answers both questions as data, and it
//! answers where the two commands come from: the installer's own flags, quoted from the host rather
//! than retyped in Swift and driven out of date by the next release.
//!
//! Authentication is the same device bearer as every other `/v1` route: `require_device` is called by
//! the handler, not by a layer, so a new route cannot be added here unauthenticated by accident.

use crate::display_host;
use crate::routes::{require_device, AppState};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::sync::Arc;

/// The installer addresses. One page, `https://dunebot.app/install`, and its two flags.
const INSTALL_URL: &str = "https://dunebot.app/install";

/// Whether the image carries the bot computer. Probed, not assumed: the same daemon has to run in a
/// slim image some day, and then this route must say "not installed" rather than "on".
fn has(binary: &str) -> bool {
    display_host::lookup(binary).is_some()
}

/// The body, as a pure function of the facts, so it can be asserted without a live `AppState`.
pub fn payload(xvfb: bool, x11vnc: bool, chromium: bool, agent_desktop: Option<&str>) -> Value {
    json!({
        "botComputer": {
            "installed": xvfb && x11vnc && chromium,
            "xvfb": xvfb,
            "x11vnc": x11vnc,
            "chromium": chromium,
        },
        "agentDesktop": {
            "enabled": agent_desktop.is_some(),
            "address": agent_desktop,
        },
        "commands": {
            "add": format!("curl -fsSL {INSTALL_URL} | sh -s -- --with-agent-desktop"),
            "remove": format!("curl -fsSL {INSTALL_URL} | sh -s -- --without-agent-desktop"),
            "upgrade": format!("curl -fsSL {INSTALL_URL} | sh"),
        },
    })
}

/// The same body, read from the environment alone.
///
/// The web settings page is rendered by a handler that holds `Web`, not `AppState`, and the one fact
/// it needs — is a sidecar wired — is exactly what `Sidecar::from_env` reads. Reading the same
/// variable keeps one source of truth without threading the whole state through the page.
pub fn from_env_payload() -> Value {
    let address = std::env::var("DUNED_DESKTOP_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    payload(has("Xvfb"), has("x11vnc"), has("chromium"), address.as_deref())
}

/// `GET /v1/desktop` — `{botComputer, agentDesktop, commands}`.
pub async fn report(State(st): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Err(fail) = require_device(&st, &headers) {
        return fail.into_response();
    }
    let address = st.desktop.as_ref().map(|sidecar| sidecar.base.as_str());
    Json(payload(
        has("Xvfb"),
        has("x11vnc"),
        has("chromium"),
        address,
    ))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_image_reports_the_bot_computer_installed() {
        let body = payload(true, true, true, None);
        assert_eq!(body["botComputer"]["installed"], true);
        assert_eq!(body["agentDesktop"]["enabled"], false);
        assert_eq!(body["agentDesktop"]["address"], Value::Null);
    }

    #[test]
    fn a_slim_image_says_which_part_is_missing() {
        let body = payload(true, true, false, None);
        assert_eq!(body["botComputer"]["installed"], false);
        assert_eq!(body["botComputer"]["chromium"], false);
        assert_eq!(body["botComputer"]["xvfb"], true);
    }

    #[test]
    fn the_sidecar_is_reported_where_it_is_and_what_it_is() {
        let body = payload(true, true, true, Some("http://dunebot-desktop:8791"));
        assert_eq!(body["agentDesktop"]["enabled"], true);
        assert_eq!(body["agentDesktop"]["address"], "http://dunebot-desktop:8791");
    }

    #[test]
    fn the_commands_are_the_installers_own_flags() {
        let body = payload(true, true, true, None);
        assert_eq!(
            body["commands"]["add"],
            "curl -fsSL https://dunebot.app/install | sh -s -- --with-agent-desktop"
        );
        assert_eq!(
            body["commands"]["remove"],
            "curl -fsSL https://dunebot.app/install | sh -s -- --without-agent-desktop"
        );
        // `sh -s --` matters: without it the flag is eaten by the shell reading the pipeline.
        for key in ["add", "remove", "upgrade"] {
            let value = body["commands"][key].as_str().unwrap_or_default();
            assert!(!value.is_empty(), "{key} is empty");
        }
    }
}
