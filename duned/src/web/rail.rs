//! The rail's fold, device-local like a palette.
//!
//! The Mac collapses its sidebar to a strip of faces. A browser has no window chrome to store that
//! in, so the choice is a cookie — the same device-local mechanism the theme uses: this browser
//! folds its rail, the one next to it does not, and signing out changes neither. `POST /app/rail`
//! writes the cookie and nothing else; `nav()` draws the folded markup when the cookie says so.

use axum::http::{header, HeaderMap};

tokio::task_local! {
    /// Whether the request being answered draws the rail folded. Set once by the header layer.
    pub static CURRENT: bool;
}

/// The cookie the fold lives in.
pub const COOKIE: &str = "dunebot.rail";

/// The value that means "drawn as a strip of faces".
pub const COLLAPSED: &str = "collapsed";

/// One year, like the palette: a preference survives signing out.
const MAX_AGE: u64 = 365 * 24 * 3600;

/// Whether the request being answered draws the rail folded. Outside a request — a unit test — the
/// rail is open, which is what a browser with no cookie sees.
pub fn current() -> bool {
    CURRENT.try_with(|folded| *folded).unwrap_or(false)
}

/// Whether the cookie asks for the folded rail.
pub fn chosen(headers: &HeaderMap) -> bool {
    cookie(headers).as_deref() == Some(COLLAPSED)
}

/// The `Set-Cookie` that records the fold. `HttpOnly` for the same reason as the theme's.
pub fn cookie_header(folded: bool) -> String {
    let value = if folded { COLLAPSED } else { "open" };
    format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={MAX_AGE}")
}

fn cookie(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(key, _)| *key == COOKIE)
        .map(|(_, value)| value.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn a_browser_with_no_cookie_has_an_open_rail() {
        assert!(!chosen(&HeaderMap::new()));
        assert!(!current());
    }

    #[test]
    fn the_cookie_folds_and_unfolds() {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_static("dunebot.rail=collapsed"));
        assert!(chosen(&headers));
        headers.insert(header::COOKIE, HeaderValue::from_static("dunebot.rail=open"));
        assert!(!chosen(&headers));
    }

    #[test]
    fn the_cookie_is_device_persistent_and_not_readable_by_script() {
        let header = cookie_header(true);
        assert!(header.starts_with("dunebot.rail=collapsed;"), "{header}");
        assert!(header.contains("Max-Age=31536000"), "{header}");
        assert!(header.contains("HttpOnly"), "{header}");
    }
}
