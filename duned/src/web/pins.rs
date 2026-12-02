//! Pinned bots, device-local exactly as the Mac keeps them.
//!
//! The Mac writes `dunebot.pinnedBots.<host>` to `UserDefaults` (`AppModel.pinnedBotsKey`) and orders
//! its roster with `BotOrdering.order` — pinned first, then last activity. A browser has no
//! `UserDefaults`, so its equivalent is a cookie of the same shape: a comma-separated list of bot ids,
//! read on every request and written by the roster's pin control. It follows **this browser**, not
//! this account, so a phone and a desktop can pin different bots, exactly as two devices can.
//!
//! The cookie is not a host record: `POST /app/pins` writes it and nothing else. The ordering itself
//! lives in one function, [`super::roster::order_rows`], so there is one answer to "pinned first" and
//! a guard can pin it.

use axum::http::{header, HeaderMap};

tokio::task_local! {
    /// The pins the request being answered carries, set once by the header layer from the cookie —
    /// the same pattern as `theme::CURRENT`, because a pin is a property of the request and every
    /// page render (including a refusal that re-renders one) reads it.
    pub static CURRENT: Pinned;
}

/// The cookie the reader's pins live in, beside the session and theme cookies.
pub const COOKIE: &str = "dunebot.pins";

/// One year: a preference, not a session, so signing out must not unpin anything.
const MAX_AGE: u64 = 365 * 24 * 3600;

/// The ids this browser pinned. A set would be enough, but order is kept so the cookie this process
/// writes back is stable and a diff of two reads is meaningful.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pinned {
    ids: Vec<String>,
}

impl Pinned {
    pub fn from_ids(ids: impl IntoIterator<Item = String>) -> Self {
        let mut kept: Vec<String> = Vec::new();
        for id in ids {
            let id = id.trim().to_string();
            if id.is_empty() || id.chars().any(|c| matches!(c, ',' | ';' | '/' | '\\' | '=')) {
                continue;
            }
            if !kept.iter().any(|known| *known == id) {
                kept.push(id);
            }
        }
        Self { ids: kept }
    }

    pub fn contains(&self, id: &str) -> bool {
        self.ids.iter().any(|known| known == id)
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    /// The same set with one id pinned or unpinned — the write the pin control makes.
    pub fn with(&self, id: &str, pinned: bool) -> Self {
        let mut ids: Vec<String> = self.ids.clone();
        ids.retain(|known| known != id);
        if pinned && !id.trim().is_empty() {
            ids.push(id.to_string());
        }
        Self { ids }
    }
}

/// The pins of the request being answered; outside a request that is none, which is what a browser
/// with no cookie has.
pub fn current() -> Pinned {
    CURRENT.try_with(|pins| pins.clone()).unwrap_or_default()
}

/// The pins a page should be drawn with: the cookie's list, in the order it was written.
pub fn chosen(headers: &HeaderMap) -> Pinned {
    Pinned::from_ids(cookie(headers).unwrap_or_default().split(',').map(String::from))
}

/// The `Set-Cookie` that records a pin change. `HttpOnly` is deliberate: no script needs to read it,
/// and the page is drawn with the pins by the server before a line of script runs.
pub fn cookie_header(pins: &Pinned) -> String {
    format!(
        "{COOKIE}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age={MAX_AGE}",
        pins.ids().join(",")
    )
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
    fn a_browser_with_no_cookie_has_pinned_nothing() {
        assert!(chosen(&HeaderMap::new()).is_empty());
        assert!(current().is_empty());
    }

    #[test]
    fn the_cookie_is_read_as_ids_and_cleaned() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("dunebot.pins=aria,cody,aria,,../etc"),
        );
        let pins = chosen(&headers);
        assert_eq!(pins.ids(), ["aria", "cody"], "duplicates and path-ish ids are dropped");
        assert!(pins.contains("aria"));
        assert!(!pins.contains("sol"));
    }

    #[test]
    fn a_pin_is_added_and_removed_without_touching_the_others() {
        let pins = Pinned::from_ids(["aria".to_string(), "cody".to_string()]);
        let more = pins.with("sol", true);
        assert_eq!(more.ids(), ["aria", "cody", "sol"]);
        let fewer = more.with("cody", false);
        assert_eq!(fewer.ids(), ["aria", "sol"]);
        assert_eq!(fewer.with("aria", true).ids(), ["sol", "aria"], "pinning again moves it to the end");
    }

    #[test]
    fn the_cookie_is_device_persistent_and_not_readable_by_script() {
        let header = cookie_header(&Pinned::from_ids(["aria".to_string()]));
        assert!(header.starts_with("dunebot.pins=aria;"), "{header}");
        assert!(header.contains("Max-Age=31536000"), "{header}");
        assert!(header.contains("HttpOnly"), "{header}");
    }
}
