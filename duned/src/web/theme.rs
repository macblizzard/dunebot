//! The eight palettes the apps ship, and how one browser wears one of them.
//!
//! `Sources/DuneUI/Theme.swift` is the catalogue: `ThemeCatalog.all` is the list and its order,
//! `ThemeCatalog.defaultID` is the palette a fresh install wears, and each entry is a table of
//! colours. This module is that catalogue's web mirror — **names and order only**, because the colours
//! are not written here at all: they are CSS custom properties printed into `app.css` from the same
//! Swift file by `Tools/release/web_tokens.py`, and `Tests/test_web_themes.py` fails if this list and
//! `ThemeCatalog.all` disagree.
//!
//! The choice is device-local, exactly as `ThemeRuntime.defaultsKey` is a `UserDefaults` key on the
//! Mac: a cookie beside the session cookie, read on every render and written by Settings. A page whose
//! cookie names a palette this build does not publish wears Midnight, which is what
//! `ThemeCatalog.theme(id:)` does with an unknown id.

use axum::http::{header, HeaderMap};

tokio::task_local! {
    /// The palette the request being answered wears, set once by the header layer from the cookie.
    ///
    /// A task-local rather than a parameter on every page builder: the palette is a property of the
    /// request, and a page is built in dozens of places — every refusal re-renders the page it
    /// refused on, and each of those would otherwise have to thread the cookie down by hand.
    pub static CURRENT: &'static Theme;
}

/// One palette, by the two facts a page needs: the id the CSS block is keyed by, and the name the
/// picker prints.
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    /// Whether this palette is ink on paper. The page tells the browser with `color-scheme`, so form
    /// controls and scrollbars follow the palette instead of staying dark on cream.
    pub is_light: bool,
}

/// `ThemeCatalog.all`, in its order. `Tests/test_web_themes.py` pins this list against `Theme.swift`
/// — id, name and light flag — so a theme added, renamed or reordered in the app fails a web test.
pub const ALL: [Theme; 8] = [
    Theme { id: "midnight", name: "Midnight", is_light: false },
    Theme { id: "graphite", name: "Graphite", is_light: false },
    Theme { id: "parchment", name: "Parchment", is_light: true },
    Theme { id: "gruvbox", name: "Gruvbox", is_light: false },
    Theme { id: "tokyo-night", name: "Tokyo Night", is_light: false },
    Theme { id: "catppuccin", name: "Catppuccin", is_light: false },
    Theme { id: "dracula", name: "Dracula", is_light: false },
    Theme { id: "nord", name: "Nord", is_light: false },
];

/// `ThemeCatalog.defaultID` — the house palette, and what a browser that never chose one wears.
pub const DEFAULT: &str = "midnight";

/// The cookie the reader's choice lives in. Device-local, like `ThemeRuntime.defaultsKey`: it follows
/// this browser, not this account, so a phone and a desktop can differ.
pub const COOKIE: &str = "dunebot.theme";

/// One year: the choice is a preference, not a session, so signing out must not reset the page's face.
const MAX_AGE: u64 = 365 * 24 * 3600;

/// A palette by id, or `None` when this build does not publish it.
pub fn find(id: &str) -> Option<&'static Theme> {
    ALL.iter().find(|theme| theme.id == id)
}

/// The palette of the request being answered. Outside a request — a unit test, a helper called from
/// one — that is Midnight, which is what a browser with no cookie wears anyway.
pub fn current() -> &'static Theme {
    CURRENT.try_with(|theme| *theme).unwrap_or(&ALL[0])
}

/// The palette a page should be drawn in: the cookie's, when it names one this build publishes,
/// otherwise Midnight (the same fallback `ThemeCatalog.theme(id:)` makes).
pub fn chosen(headers: &HeaderMap) -> &'static Theme {
    cookie(headers).and_then(|id| find(&id)).unwrap_or(&ALL[0])
}

/// The `Set-Cookie` that records a choice. `HttpOnly` is deliberate: no script needs to read it, and
/// the page is drawn correctly by the server before a line of script runs.
pub fn cookie_header(id: &str) -> String {
    format!("{COOKIE}={id}; Path=/; HttpOnly; SameSite=Lax; Max-Age={MAX_AGE}")
}

fn cookie(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(key, _)| *key == COOKIE)
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn the_catalogue_is_the_apps_eight_in_the_apps_order() {
        let ids: Vec<&str> = ALL.iter().map(|theme| theme.id).collect();
        assert_eq!(
            ids,
            ["midnight", "graphite", "parchment", "gruvbox", "tokyo-night", "catppuccin", "dracula",
             "nord"]
        );
        assert_eq!(DEFAULT, ids[0], "the default is the first palette in the catalogue");
    }

    #[test]
    fn a_browser_with_no_cookie_wears_the_default() {
        let headers = HeaderMap::new();
        assert_eq!(chosen(&headers).id, DEFAULT);
    }

    #[test]
    fn a_cookie_names_a_palette_and_an_unknown_one_falls_back() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("dunebot.theme=parchment"),
        );
        assert_eq!(chosen(&headers).id, "parchment");
        assert!(chosen(&headers).is_light);

        let mut stale = HeaderMap::new();
        stale.insert(
            header::COOKIE,
            HeaderValue::from_static("dunebot.theme=solarized"),
        );
        assert_eq!(chosen(&stale).id, DEFAULT);
    }

    #[test]
    fn the_cookie_is_device_persistent_and_not_readable_by_script() {
        let header = cookie_header("nord");
        assert!(header.starts_with("dunebot.theme=nord;"));
        assert!(header.contains("Max-Age=31536000"), "{header}");
        assert!(header.contains("HttpOnly"), "{header}");
    }
}
