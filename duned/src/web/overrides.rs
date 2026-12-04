//! The web app's stylesheet and scripts, replaceable from the volume on a running host.
//!
//! `assets.rs` compiles `app.css`, `app.js` and `blocks.js` into the binary with `include_str!`,
//! which is right for a shipped image and wrong for a one-line fix: changing a colour used to cost
//! an image build and a container swap. So every one of those names is also looked for at
//! `<home>/web/<name>` — `/data/web/app.css`, `/data/web/blocks.js` on a deployed host.
//!
//! An override wins; a name with no file falls back to the compiled copy, so an install with no
//! `web/` directory behaves exactly as before. **Nothing here writes**: the directory is never
//! created, no override is ever copied back into the image, and a host without one pays a `stat`
//! per asset per request and nothing else.
//!
//! A served override carries `Cache-Control: no-cache` and an `ETag` built from its mtime and size,
//! so the next page load revalidates instead of trusting a year-old copy: replace the file, refresh
//! the page, no restart. `X-Dunebot-Asset: volume|compiled` says which copy answered. The file is
//! read into a buffer and only swapped when the length and mtime are the same before and after the
//! read, so a half-written file is never served — the previous whole copy (or the compiled one)
//! answers until the write settles.
//!
//! This is a fast lane for a fix, not a release: the change still belongs in the repo and the next
//! image. See `docs/WEB-APP.md` §"Fixing the stylesheet or a script without a rebuild".

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use axum::body::Bytes;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

use super::assets;

/// Which copy answered, in the response header. Lowercase because `HeaderName` requires it; HTTP
/// field names are case-insensitive, so a client asking for `X-Dunebot-Asset` reads this one.
pub const SOURCE_HEADER: &str = "x-dunebot-asset";
const VOLUME: &str = "volume";
const COMPILED: &str = "compiled";

/// What a `stat` said about a file: enough to tell one version of it from another without reading
/// the bytes on every request.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    mtime_ns: u128,
}

/// One override that was read whole, kept so a page load that changed nothing pays a `stat`.
#[derive(Clone)]
struct Cached {
    bytes: Bytes,
    etag: String,
    stamp: Stamp,
}

/// What the reload route answers.
pub struct Reloaded {
    /// The overrides in force after the re-stat, in the table's order.
    pub names: Vec<&'static str>,
    /// `"volume"` when at least one override is in force, else `"compiled"`.
    pub source: &'static str,
}

/// One asset, ready to answer a request.
pub struct Answer {
    body: Bytes,
    mime: &'static str,
    etag: String,
    volume: bool,
}

impl Answer {
    /// The response a browser gets, with its validator and its revalidation rule.
    ///
    /// `no-cache` does not mean "do not cache": it means "ask before using it", which is exactly
    /// the promise this whole module makes. A matching `If-None-Match` is a `304` with the same
    /// validators and no body.
    pub fn into_response(self, request: &HeaderMap) -> Response {
        let revalidated = request
            .get(header::IF_NONE_MATCH)
            .and_then(|value| value.to_str().ok())
            .map(|value| {
                value
                    .split(',')
                    .any(|tag| tag.trim().trim_start_matches("W/") == self.etag)
            })
            .unwrap_or(false);
        let mut response = if revalidated {
            StatusCode::NOT_MODIFIED.into_response()
        } else {
            (StatusCode::OK, self.body).into_response()
        };
        let headers = response.headers_mut();
        if !revalidated {
            // A `&'static str` from the table, so this cannot fail; a malformed one would be a
            // compile-time constant and a test's job, not a request's.
            if let Ok(value) = HeaderValue::from_str(self.mime) {
                headers.insert(header::CONTENT_TYPE, value);
            }
        }
        if let Ok(value) = HeaderValue::from_str(&self.etag) {
            headers.insert(header::ETAG, value);
        }
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        headers.insert(
            HeaderName::from_static(SOURCE_HEADER),
            HeaderValue::from_static(if self.volume { VOLUME } else { COMPILED }),
        );
        response
    }
}

/// The overrides this host is serving, and the last whole copy of each.
pub struct Overrides {
    /// `<home>/web`. Read only — this module never creates it.
    root: PathBuf,
    slots: RwLock<HashMap<&'static str, Cached>>,
}

impl Overrides {
    pub fn in_home(home: PathBuf) -> Self {
        Self {
            root: home.join("web"),
            slots: RwLock::new(HashMap::new()),
        }
    }

    /// The directory an operator puts files in. Never created here.
    #[cfg(test)]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Read every override once, at boot. Creates nothing and fails at nothing: a host with no
    /// `web/` directory simply serves the compiled copies.
    pub fn warm(&self) {
        let _ = self.reload();
    }

    /// Re-stat every overridable name and swap what changed. This is what the reload route answers:
    /// an explicit confirmation instead of a deploy script guessing.
    pub fn reload(&self) -> Reloaded {
        let mut names = Vec::new();
        for (name, _, _) in assets::OVERRIDABLE {
            if stamp_of(&self.root.join(name)).is_none() {
                // Gone, or never there: drop a copy that was being served, so the compiled bytes
                // take over on the very next request.
                self.slots.write().unwrap().remove(name);
                continue;
            }
            match self.read(name) {
                Some(fresh) => {
                    self.slots.write().unwrap().insert(name, fresh);
                    names.push(name);
                }
                // It is there but did not settle while it was read (a writer had it open). The
                // last whole copy keeps answering, so the host never serves half a file.
                None if self.slots.read().unwrap().contains_key(name) => names.push(name),
                None => {}
            }
        }
        Reloaded {
            source: if names.is_empty() { COMPILED } else { VOLUME },
            names,
        }
    }

    /// One asset as it should be served right now, or `None` when the name is not overridable —
    /// the brand marks stay compiled.
    pub fn answer(&self, name: &str) -> Option<Answer> {
        let (name, compiled, mime) = assets::overridable(name)?;
        if let Some(stamp) = stamp_of(&self.root.join(name)) {
            let cached = self.slots.read().unwrap().get(name).cloned();
            if let Some(hit) = cached.clone().filter(|entry| entry.stamp == stamp) {
                return Some(Answer {
                    body: hit.bytes,
                    mime,
                    etag: hit.etag,
                    volume: true,
                });
            }
            if let Some(fresh) = self.read(name) {
                let answer = Answer {
                    body: fresh.bytes.clone(),
                    mime,
                    etag: fresh.etag.clone(),
                    volume: true,
                };
                self.slots.write().unwrap().insert(name, fresh);
                return Some(answer);
            }
            // The file exists but never settled: the last whole copy answers. A half-written file
            // never does, and with no whole copy the compiled bytes below do.
            if let Some(hit) = cached {
                return Some(Answer {
                    body: hit.bytes,
                    mime,
                    etag: hit.etag,
                    volume: true,
                });
            }
        } else {
            // Taken away: forget it so a later file of the same name is read fresh.
            self.slots.write().unwrap().remove(name);
        }
        Some(Answer {
            body: Bytes::from_static(compiled.as_bytes()),
            mime,
            etag: compiled_etag(name),
            volume: false,
        })
    }

    /// Read one override into a buffer, with the stamp that described it after the read.
    fn read(&self, name: &'static str) -> Option<Cached> {
        let (bytes, stamp) = read_whole(&self.root.join(name))?;
        Some(Cached {
            etag: format!("\"{:x}-{:x}\"", stamp.mtime_ns, stamp.len),
            bytes: Bytes::from(bytes),
            stamp,
        })
    }
}

/// The compiled copy's validator: a build's bytes never change under it, and a new version must
/// invalidate a browser's copy, so the crate version is part of it.
fn compiled_etag(name: &str) -> String {
    format!("\"{}-{name}-compiled\"", env!("CARGO_PKG_VERSION"))
}

/// Read a file and hand back the stamp taken *after* the read.
///
/// If the length or the mtime moved between the two stats, the bytes in hand may be half of a
/// file somebody is still writing, so try again. `None` means it never settled — the caller then
/// keeps what it already had rather than serving a torn file.
fn read_whole(path: &Path) -> Option<(Vec<u8>, Stamp)> {
    for _ in 0..4 {
        let before = stamp_of(path)?;
        let bytes = std::fs::read(path).ok()?;
        let after = stamp_of(path)?;
        if before == after && bytes.len() as u64 == after.len {
            return Some((bytes, after));
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    None
}

/// `None` for anything that is not a readable regular file — a directory named `app.css` is not an
/// override, and neither is a dangling symlink.
fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| since.as_nanos())
        .unwrap_or(0);
    Some(Stamp {
        len: meta.len(),
        mtime_ns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "dune-overrides-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn put(home: &Path, name: &str, body: &str) -> PathBuf {
        let dir = home.join("web");
        std::fs::create_dir_all(&dir).expect("web dir");
        let path = dir.join(name);
        std::fs::write(&path, body).expect("write override");
        path
    }

    fn body_of(answer: &Answer) -> &[u8] {
        &answer.body
    }

    /// Volume wins, and says so — both on the answer and in the header a browser reads.
    #[test]
    fn an_override_wins_over_the_compiled_copy_and_reports_volume() {
        let home = scratch("wins");
        put(&home, "app.css", "/* an operator's one-line fix */\n");
        let overrides = Overrides::in_home(home.clone());
        overrides.warm();

        let answer = overrides.answer("app.css").expect("overridable");
        assert!(answer.volume, "the volume copy must win");
        assert_eq!(body_of(&answer), b"/* an operator's one-line fix */\n");
        assert_eq!(answer.mime, "text/css; charset=utf-8");
        assert!(!answer.etag.is_empty() && answer.etag.starts_with('"'));
        assert_eq!(
            answer.into_response(&HeaderMap::new()).headers()["x-dunebot-asset"],
            "volume"
        );
        std::fs::remove_dir_all(&home).ok();
    }

    /// A host with no `web/` directory serves exactly today's bytes, reports `compiled`, and gains
    /// no directory on the way through.
    #[test]
    fn a_missing_override_falls_back_to_the_compiled_copy() {
        let home = scratch("falls-back");
        let overrides = Overrides::in_home(home.clone());
        overrides.warm();

        let answer = overrides.answer("app.js").expect("overridable");
        assert!(!answer.volume);
        assert_eq!(body_of(&answer), assets::JS.as_bytes());
        let response = answer.into_response(&HeaderMap::new());
        assert_eq!(response.headers()["x-dunebot-asset"], "compiled");
        assert_eq!(response.headers()["cache-control"], "no-cache");
        assert_eq!(response.headers()["content-type"], "text/javascript; charset=utf-8");

        // Nothing was created by a boot, a lookup, or a reload.
        assert!(!home.join("web").exists(), "no /web is created on a host without one");
        std::fs::remove_dir_all(&home).ok();
    }

    /// A replacement is served whole whether it is shorter or longer than what it replaced — the
    /// bug a cached length or a partial read would cause.
    #[test]
    fn a_shorter_and_a_longer_replacement_are_served_whole() {
        let home = scratch("whole");
        let path = put(&home, "app.css", "first");
        let overrides = Overrides::in_home(home.clone());
        overrides.warm();
        assert_eq!(body_of(&overrides.answer("app.css").unwrap()), b"first");

        // Shorter, and whole.
        std::fs::write(&path, "x").expect("short");
        assert_eq!(body_of(&overrides.answer("app.css").unwrap()), b"x");

        // Longer than both, and whole — every byte, not the head of a cached buffer.
        let long = "/*".to_string() + &"a".repeat(200_000) + "*/\n";
        std::fs::write(&path, &long).expect("long");
        let answer = overrides.answer("app.css").unwrap();
        assert_eq!(answer.body.len(), long.len());
        assert_eq!(body_of(&answer), long.as_bytes());
        assert_eq!(answer.into_response(&HeaderMap::new()).headers()["x-dunebot-asset"], "volume");
        std::fs::remove_dir_all(&home).ok();
    }

    /// An empty `web/` is not an override: the compiled copy answers, an empty directory stays
    /// empty, and the reload route says nothing was found.
    #[test]
    fn an_empty_web_directory_changes_nothing() {
        let home = scratch("empty");
        std::fs::create_dir_all(home.join("web")).expect("empty web");
        let overrides = Overrides::in_home(home.clone());
        overrides.warm();

        let answer = overrides.answer("blocks.js").unwrap();
        assert!(!answer.volume);
        assert_eq!(body_of(&answer), assets::BLOCKS_JS.as_bytes());
        assert_eq!(std::fs::read_dir(home.join("web")).unwrap().count(), 0);
        let reloaded = overrides.reload();
        assert!(reloaded.names.is_empty());
        assert_eq!(reloaded.source, "compiled");
        std::fs::remove_dir_all(&home).ok();
    }

    /// The reload route's answer: the names in force, the source, and a removal seen at once.
    #[test]
    fn reload_lists_what_it_found_and_forgets_what_left() {
        let home = scratch("reload");
        put(&home, "blocks.js", "// replacement\n");
        let overrides = Overrides::in_home(home.clone());
        overrides.warm();

        let reloaded = overrides.reload();
        assert_eq!(reloaded.names, vec!["blocks.js"]);
        assert_eq!(reloaded.source, "volume");

        std::fs::remove_file(home.join("web").join("blocks.js")).expect("remove");
        let reloaded = overrides.reload();
        assert!(reloaded.names.is_empty());
        assert_eq!(reloaded.source, "compiled");
        assert!(!overrides.answer("blocks.js").unwrap().volume);
        std::fs::remove_dir_all(&home).ok();
    }

    /// `If-None-Match` is the whole point of `no-cache`: the browser asks, the host answers `304`
    /// and no bytes travel.
    #[test]
    fn a_revalidating_browser_gets_a_304_with_the_same_validators() {
        let home = scratch("revalidate");
        put(&home, "app.css", "body{}\n");
        let overrides = Overrides::in_home(home.clone());
        overrides.warm();

        let etag = overrides.answer("app.css").unwrap().etag;
        let mut request = HeaderMap::new();
        request.insert(header::IF_NONE_MATCH, HeaderValue::from_str(&etag).unwrap());
        let response = overrides.answer("app.css").unwrap().into_response(&request);
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(response.headers()["etag"], etag.as_str());
        assert_eq!(response.headers()["x-dunebot-asset"], "volume");
        std::fs::remove_dir_all(&home).ok();
    }

    /// Only the CSS and the two scripts are overridable; the brand marks stay compiled.
    #[test]
    fn the_brand_marks_are_not_overridable() {
        let home = scratch("marks");
        put(&home, "mark.svg", "<svg/>");
        let overrides = Overrides::in_home(home.clone());
        overrides.warm();
        assert!(overrides.answer("mark.svg").is_none());
        assert!(overrides.answer("nope.txt").is_none());
        assert_eq!(
            overrides.reload().names,
            Vec::<&'static str>::new(),
            "a mark on the volume is not a web asset the reload route claims"
        );
        std::fs::remove_dir_all(&home).ok();
    }
}
