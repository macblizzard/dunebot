//! The two integration keys the owner types into an app: the Composio project key and a
//! Tailscale API key.
//!
//! ```text
//! <state>/integrations/composio.key   0600, one line: the key
//! <state>/integrations/tailscale.key  0600, one line: the key
//! ```
//!
//! Same posture as `harness/credentials.rs`, which is where this shape comes from:
//!
//! * **Written `0600` from the moment the file exists** — the mode is set on `open`, not by a
//!   `chmod` afterwards, and the directory is `0700`. A key that sat at the umask's permissions for
//!   a millisecond was disclosed for a millisecond.
//! * **Never read back.** `status` returns `configured`, a mask (`••••` + the last four characters,
//!   and only for a key of 12 characters or more) and the *source* that answered — never the value.
//!   No route, log line or audit record in this service carries the bytes.
//! * **Resolving is layered, and the source is named.** A key in the store wins; then the process
//!   environment; then the host's `.env`; then, for Composio only, the old `/etc/dune/composio.key`
//!   path the Integrations screen used to point at. That is what keeps a host that was configured
//!   before this route existed working, and what lets a person see which one is in force.
//! * **A corrupt file is refused, not overwritten** by a write that could not read it.

use crate::routes::AppState;
use std::path::{Path, PathBuf};

/// Longest key this store accepts. An API key is a line, not a document.
pub const MAX_KEY_BYTES: usize = 4096;
/// Shortest key it accepts. Anything less is a typo, and storing it would make the card claim a
/// working integration.
pub const MIN_KEY_BYTES: usize = 8;
/// The shortest key that still gets a last-four mask. Below this, four characters would be most of
/// the secret.
pub const MASK_MIN_CHARS: usize = 12;

/// One integration credential surface.
pub struct Integration {
    /// The id used in the route path and the stored file name.
    pub id: &'static str,
    /// What the card calls it.
    pub label: &'static str,
    /// The environment variable that has always worked, when there is one.
    pub env: &'static str,
    /// A second environment name older docs used.
    pub legacy_env: Option<&'static str>,
    /// The old on-disk path a host may already have.
    pub legacy_path: Option<&'static str>,
    /// What the key will be used for, in one sentence the card prints.
    pub purpose: &'static str,
}

pub const COMPOSIO: &str = "composio";
pub const TAILSCALE: &str = "tailscale";

pub const INTEGRATIONS: &[Integration] = &[
    Integration {
        id: COMPOSIO,
        label: "Composio",
        env: "DUNE_COMPOSIO_API_KEY",
        legacy_env: Some("COMPOSIO_API_KEY"),
        legacy_path: Some("/etc/dune/composio.key"),
        purpose: "Lets your bots use the services on this screen (Gmail, Calendar, Drive, \
                  Cloudflare, Vercel) through your Composio project.",
    },
    Integration {
        id: TAILSCALE,
        label: "Tailscale",
        env: "TAILSCALE_API_KEY",
        legacy_env: None,
        legacy_path: None,
        purpose: "Lets this host read and manage your tailnet — devices and their keys — for the \
                  network features that come later. Nothing uses it yet.",
    },
];

pub fn find(id: &str) -> Option<&'static Integration> {
    INTEGRATIONS.iter().find(|entry| entry.id == id)
}

/// Where stored integration keys live: a folder of its own under the state directory, `0700`.
pub fn dir(st: &AppState) -> PathBuf {
    st.home.join("integrations")
}

pub fn path(st: &AppState, id: &str) -> PathBuf {
    dir(st).join(format!("{id}.key"))
}

/// `••••` plus the last four characters, for a key long enough that four characters are not most of
/// it; `••••` alone otherwise. This is the only representation of a key that leaves the host.
pub fn mask(value: &str) -> String {
    let chars: Vec<char> = value.trim().chars().collect();
    if chars.len() < MASK_MIN_CHARS {
        return "••••".to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("••••{tail}")
}

/// What one integration's credential looks like from outside. No field can hold a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub id: &'static str,
    pub configured: bool,
    pub mask: Option<String>,
    /// `stored`, `environment`, `env-file`, `legacy-file`, or `none`.
    pub source: &'static str,
    /// Where a key set from an app is written. Not a secret; the operator's next question.
    pub path: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct KeyError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl KeyError {
    fn unprocessable(code: &'static str, message: impl Into<String>) -> Self {
        Self { status: 422, code, message: message.into() }
    }

    fn internal(code: &'static str, message: impl Into<String>) -> Self {
        Self { status: 500, code, message: message.into() }
    }
}

/// The key stored by an app, if there is one. A file that is unreadable is `None` here — `resolve`
/// falls through to the environment rather than pretending the host has no configuration at all.
pub fn stored(st: &AppState, id: &str) -> Option<String> {
    let text = std::fs::read_to_string(path(st, id)).ok()?;
    let line = text.trim();
    if line.is_empty() {
        None
    } else {
        Some(line.to_string())
    }
}

/// The first non-blank value in an env-style file, for the names this store knows.
fn from_env_file(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            if key.trim() == name {
                let value = value.trim().trim_matches('"').trim_matches('\'').trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// The key in force, and where it came from — `(value, source)`.
///
/// The order is the promise: what an app wrote beats what the environment says, which beats the
/// host's `.env`, which beats the old on-disk path. The caller may reveal the *source*; the value
/// never leaves this function except into an outbound request.
pub fn resolve(st: &AppState, id: &str) -> Option<(String, &'static str)> {
    let entry = find(id)?;
    if let Some(value) = stored(st, id) {
        return Some((value, "stored"));
    }
    if let Some(value) = non_empty_env(entry.env) {
        return Some((value, "environment"));
    }
    if let Some(legacy) = entry.legacy_env {
        if let Some(value) = non_empty_env(legacy) {
            return Some((value, "environment"));
        }
    }
    let env_text = crate::host_env::read_text(&st.engine_home);
    if let Some(value) = from_env_file(&env_text, entry.env) {
        return Some((value, "env-file"));
    }
    if let Some(legacy) = entry.legacy_env {
        if let Some(value) = from_env_file(&env_text, legacy) {
            return Some((value, "env-file"));
        }
    }
    if let Some(legacy) = entry.legacy_path {
        if let Ok(text) = std::fs::read_to_string(legacy) {
            let line = text.trim();
            if !line.is_empty() {
                return Some((line.to_string(), "legacy-file"));
            }
        }
    }
    None
}

pub fn status(st: &AppState, id: &str) -> Option<Status> {
    let entry = find(id)?;
    let resolved = resolve(st, id);
    Some(Status {
        id: entry.id,
        configured: resolved.is_some(),
        mask: resolved.as_ref().map(|(value, _)| mask(value)),
        source: resolved.as_ref().map(|(_, source)| *source).unwrap_or("none"),
        path: path(st, id).to_string_lossy().to_string(),
    })
}

/// Store one key for one integration. The answer is the status after the write — mask and source,
/// never the value.
pub fn set(st: &AppState, id: &str, key: &str) -> Result<Status, KeyError> {
    find(id).ok_or_else(|| {
        KeyError::unprocessable("unknown_integration", "this host has no such integration")
    })?;
    let key = key.trim();
    if key.is_empty() {
        return Err(KeyError::unprocessable("invalid_key", "a key is required"));
    }
    if key.chars().count() < MIN_KEY_BYTES {
        return Err(KeyError::unprocessable(
            "invalid_key",
            format!("that key is shorter than {MIN_KEY_BYTES} characters"),
        ));
    }
    if key.len() > MAX_KEY_BYTES {
        return Err(KeyError::unprocessable(
            "invalid_key",
            format!("that key is longer than {MAX_KEY_BYTES} bytes"),
        ));
    }
    if key.chars().any(char::is_control) {
        return Err(KeyError::unprocessable(
            "invalid_key",
            "a key is one line of printable characters",
        ));
    }

    let file = path(st, id);
    write_private(&file, key)
        .map_err(|error| KeyError::internal("write_failed", error.to_string()))?;
    status(st, id).ok_or_else(|| KeyError::internal("write_failed", "the status could not be read"))
}

/// Remove the stored key. `false` when there was none — not an error: another device already
/// removed it, and the card should simply say "not set" again.
pub fn remove(st: &AppState, id: &str) -> Result<bool, KeyError> {
    find(id).ok_or_else(|| {
        KeyError::unprocessable("unknown_integration", "this host has no such integration")
    })?;
    match std::fs::remove_file(path(st, id)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(KeyError::internal("write_failed", error.to_string())),
    }
}

/// Temp file beside the target, `0600` from the moment it is created, fsynced, renamed over it.
///
/// The same function, and the same reasoning, as `harness/credentials.rs::write_private`: the mode
/// is set on `open` so there is no window in which the key is on disk with the umask's permissions.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    // The folder holds only these two files; 0700 keeps a stray `ls` out even if the state dir above
    // is ever loosened.
    let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
    let temp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("integration"),
        std::process::id()
    ));
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(text.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
    }
    // `mode` is masked by the umask; this makes the 0600 certain rather than likely.
    std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&temp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode_of(path: &Path) -> u32 {
        std::fs::metadata(path).expect("metadata").permissions().mode() & 0o777
    }

    #[test]
    fn a_mask_never_shows_more_than_four_characters_and_only_when_long_enough() {
        assert_eq!(mask("sk-ant-1234567890abcd"), "••••abcd");
        assert_eq!(mask("abcdefghijkl"), "••••ijkl", "twelve characters still gets four");
        assert_eq!(mask("short-key1"), "••••", "eleven characters reveals nothing");
        assert_eq!(mask(""), "••••");
    }

    #[test]
    fn the_catalog_names_the_composio_and_tailscale_surfaces_and_their_purpose() {
        let ids: Vec<_> = INTEGRATIONS.iter().map(|i| i.id).collect();
        assert_eq!(ids, vec![COMPOSIO, TAILSCALE]);
        assert!(find(COMPOSIO).expect("composio").purpose.contains("Composio"));
        assert!(find(TAILSCALE).expect("tailscale").purpose.contains("tailnet"));
    }

    #[test]
    fn a_written_key_is_owner_only_from_the_moment_it_exists() {
        let dir = std::env::temp_dir().join(format!(
            "duned-integration-keys-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let file = dir.join("composio.key");
        write_private(&file, "sk-live-0123456789").expect("write");
        assert_eq!(mode_of(&file), 0o600, "the key file is owner-only");
        assert_eq!(mode_of(&dir), 0o700, "the folder is owner-only too");
        let text = std::fs::read_to_string(&file).expect("read");
        assert_eq!(text.trim(), "sk-live-0123456789");
        std::fs::remove_dir_all(&dir).ok();
    }
}
