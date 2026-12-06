//! The host's file store: a bot saves a file, the owner downloads it from a link.
//!
//! Why this module exists: the default soul used to tell every bot to write under
//! `/srv/dunebot-files/<profile>/` and verify HTTP 200. That directory does not exist in the
//! container and that server does not exist at all, so a bot either reported a link the owner could
//! not open or went quiet. The store below is the thing that sentence promised.
//!
//! ## Where the bytes live
//!
//! One store on the data volume (`<home>/files`, which is `/data/files` in the container), one
//! directory per bot, one file per save:
//!
//! ```text
//! /data/files/<bot>/<YYYY-MM-DD>-<slug>.<ext>
//! ```
//!
//! `<home>` is the service's state directory, so the bytes survive a restart and a container
//! recreation with the volume attached. A second save of the same name on the same day gets `-2`,
//! `-3` … rather than overwriting: a link already handed to the owner must keep pointing at the
//! bytes they were promised.
//!
//! ## Why the download link is signed, and carries no bearer
//!
//! The apps and a phone's Safari cannot attach an `Authorization` header to a plain link, and a
//! bearer in a query string would be the account credential, which is worse. So the host signs the
//! path instead: HMAC-SHA256 over `bot\nname\nexp`, with a per-host key in
//! `<home>/files/.host-key` (0600, generated on first use, never logged and never returned).
//! `/files/<bot>/<name>?sig=…&exp=…` is therefore a capability for one file until it expires, and
//! nothing else. The default lifetime is seven days.
//!
//! ## Where the link's origin comes from
//!
//! A link is only useful if the person who receives it can open it. So the origin is decided in this
//! order:
//!
//! 1. the request's own origin — `X-Forwarded-Host` then `Host`, and `X-Forwarded-Proto` when a
//!    trusted proxy set one. A request that arrives on a tailnet name or a LAN address keeps it;
//! 2. when that origin is loopback (`127.0.0.1`, `localhost`, `::1`, `0.0.0.0`, or this container's
//!    own name), the one public base configured for the host — `DUNED_PUBLIC_URL` first, then the
//!    **Public address** setting on the Settings page;
//! 3. when it is loopback and no public base is set, **no link is minted**. The answer carries
//!    `"url": null` and a `reason` sentence telling the owner to set the public address.
//!
//! Why refuse rather than guess? A bot calls the API over `127.0.0.1:8788` from inside the
//! container, so its request's origin is the one address guaranteed *not* to work on a phone. The
//! alternative — picking the first non-loopback interface — can just as easily pick a Docker bridge
//! address (`172.17.0.1`) that the owner's phone cannot reach, and a wrong link is as useless as a
//! loopback one while looking authoritative. Refusing says what to do once; guessing produces a
//! support ticket every time. The file itself is still saved, so nothing the bot produced is lost —
//! a later listing mints the link as soon as the setting exists.
//!
//! ## The cap
//!
//! 100 MB per file. The route is also mounted behind a body limit of the same size plus a little
//! room, so an oversized upload is refused before it is buffered; the handler checks the length as
//! well, because a test and a proxy can both hand it a body the framework limit never saw.
//!
//! ## What is *not* here
//!
//! No listing of .host-key, no directory walk, no TTL sweeper. A file is kept until it is deleted;
//! the owner asked for a store, and silently deleting a link they saved for later is not a feature.

use crate::routes::{AppState, require_device};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

/// The documented ceiling, said out loud in the refusal. 100 MB is enough for a phone video clip,
/// a PDF scan or a build artefact, and small enough that one runaway bot cannot fill the volume.
pub const MAX_FILE_BYTES: usize = 100 * 1024 * 1024;

/// Seven days. Long enough that the owner opens a link on the laptop after seeing it on the phone,
/// short enough that a link pasted into the wrong chat stops working.
pub const LINK_TTL_SECONDS: i64 = 7 * 24 * 60 * 60;

/// The file's own name may not exceed this; the stored slug is shorter still.
const MAX_RAW_NAME_CHARS: usize = 200;
const MAX_SLUG_CHARS: usize = 80;
const MAX_CONTENT_TYPE_CHARS: usize = 200;

/// `<home>/files` — beside `bridge.db`, which is what makes the store part of the data volume.
pub fn root(home: &FsPath) -> PathBuf {
    home.join("files")
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---- names ---------------------------------------------------------------------------------------

/// A bot id is one path component. The same rule the rest of the host uses: lowercase slug, no
/// separators, no traversal, no leading dot. A refusal is a `400`, never a cleaned-up guess: a
/// request that names `../x` is not asking for a file, and silently renaming it would hide that.
pub fn valid_bot(bot: &str) -> bool {
    !bot.is_empty()
        && bot.len() <= 64
        && !bot.starts_with('.')
        && !bot.contains("..")
        && bot
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
}

/// A client-supplied filename is refused, not repaired, when it contains a separator, `..`, a
/// control character, or starts with a dot. What remains is still slugified before it touches disk:
/// a name with spaces or accents becomes ASCII, because a URL and a `Content-Disposition` header
/// both have to carry it unchanged.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_RAW_NAME_CHARS
        && !name.starts_with('.')
        && !name.contains("..")
        && !name.contains('/')
        && !name.contains('\\')
        && !name.chars().any(|c| c.is_control())
        && FsPath::new(name).components().count() == 1
}

/// Split `report.final.pdf` into (`report.final`, `pdf`). A suffix is kept only when it is short,
/// alphanumeric and contains a letter — `v1.2` is a version, not a file type, and treating `2` as
/// an extension would store it as one.
fn split_extension(name: &str) -> (String, String) {
    match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && !ext.is_empty()
                && ext.len() <= 12
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && ext.chars().any(|c| c.is_ascii_alphabetic()) =>
        {
            (stem.to_string(), ext.to_ascii_lowercase())
        }
        _ => (name.to_string(), String::new()),
    }
}

/// The part of a name that may go in a path and a URL: lowercase ASCII letters, digits, `-` and `_`.
/// Anything else is a dash, runs collapse, and the ends are trimmed.
fn slugify(stem: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in stem.chars() {
        let keep = c.to_ascii_lowercase();
        if keep.is_ascii_alphanumeric() || keep == '_' {
            out.push(keep);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    let trimmed: String = trimmed.chars().take(MAX_SLUG_CHARS).collect();
    if trimmed.is_empty() {
        "file".to_string()
    } else {
        trimmed
    }
}

/// The base a save wants: `2026-12-03-report.final.pdf`.
fn base_name(original: &str, date: &str) -> String {
    let (stem, ext) = split_extension(original);
    let stem = slugify(&stem);
    if ext.is_empty() {
        format!("{date}-{stem}")
    } else {
        format!("{date}-{stem}.{ext}")
    }
}

/// `2026-12-03-printer-fix.pdf`, then `…-2.pdf`, `…-3.pdf` … The suffix goes before the extension
/// so the file still opens with the right application.
fn with_suffix(base: &str, n: u32) -> String {
    if n <= 1 {
        return base.to_string();
    }
    let (stem, ext) = split_extension(base);
    if ext.is_empty() {
        format!("{stem}-{n}")
    } else {
        format!("{stem}-{n}.{ext}")
    }
}

/// The path a saved file has on disk. `pub(crate)` for the web page, which lists the same rows and
/// must hide one whose bytes are gone exactly as the API does.
pub(crate) fn stored_path(home: &FsPath, bot: &str, name: &str) -> PathBuf {
    root(home).join(bot).join(name)
}

// ---- the signing key and the link ----------------------------------------------------------------

/// The per-host signing key, created on first use with `0600`.
///
/// The key is bytes, not a token with a prefix: nothing ever parses it and nothing outside this
/// module should see it. `create_new` means two concurrent first saves cannot end up with two keys
/// where the loser's link is refused; the loser reads the winner's file instead.
pub fn host_key(home: &FsPath) -> Result<Vec<u8>, String> {
    let dir = root(home);
    let path = dir.join(".host-key");
    if let Ok(bytes) = std::fs::read(&path) {
        if bytes.len() >= 32 {
            return Ok(bytes);
        }
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let fresh = crate::auth::random_token(32).into_bytes();
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut file) => {
            use std::io::Write as _;
            set_private(&path);
            file.write_all(&fresh)
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            Ok(fresh)
        }
        // Another request won the race. Its key is the key; ours was never written.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))
        }
        Err(e) => Err(format!("cannot create {}: {e}", path.display())),
    }
}

fn set_private(path: &FsPath) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// HMAC-SHA256, written here rather than pulling a crate into the image for sixteen lines of
/// well-specified padding. `sha2` is already the tree's hash.
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36u8; BLOCK];
    let mut outer_pad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        inner_pad[i] ^= block[i];
        outer_pad[i] ^= block[i];
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner);
    let out = outer.finalize();
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(&out);
    bytes
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What the signature covers. Newlines are safe separators because neither a bot id nor a stored
/// name can contain one, so `a` + `b\nc` and `a\nb` + `c` cannot collide.
fn signing_message(bot: &str, name: &str, exp: i64) -> Vec<u8> {
    format!("{bot}\n{name}\n{exp}").into_bytes()
}

/// `sig=<64 hex>&exp=<unix>` for one file until `exp`.
pub fn signature(key: &[u8], bot: &str, name: &str, exp: i64) -> String {
    hex(&hmac_sha256(key, &signing_message(bot, name, exp)))
}

/// The signed path, without an origin: `/files/<bot>/<name>?sig=…&exp=…`.
pub fn signed_path(bot: &str, name: &str, key: &[u8], exp: i64) -> String {
    format!(
        "/files/{}/{}?sig={}&exp={}",
        urlencoding::encode(bot),
        urlencoding::encode(name),
        signature(key, bot, name, exp),
        exp
    )
}

/// Constant-time comparison for the signature. The value is public in the URL, but comparing it in
/// variable time still hands an attacker a byte-by-byte oracle to forge one.
fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// The sentence an answer carries when no link could be minted. Written once so the API, the web
/// page, the file-share skill and the apps cannot drift into four ways of saying the same thing.
pub(crate) const NO_PUBLIC_URL_REASON: &str = "This host has no public address set, so there is no \
link the owner can open from another device. Ask the owner to set the Public address on the \
Settings page (or set DUNED_PUBLIC_URL), then list the files again.";

/// The `documents` key the **Public address** setting lives under. A separate document rather than
/// a field on the setup record: setup is written once, and this is a setting the owner may correct
/// at any time — including on a host that was set up by `duned user add` and has no record at all.
pub(crate) const PUBLIC_URL_KEY: &str = "files.public_url";

/// Where a link may point, or why it may not point anywhere the owner can open.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Origin {
    /// `Some(base)` when a link can be minted on this base. The base has no trailing slash.
    pub base: Option<String>,
    /// The sentence explaining a missing base; `None` when `base` is present.
    pub reason: Option<String>,
}

impl Origin {
    fn reachable(base: String) -> Self {
        Self { base: Some(base), reason: None }
    }

    fn unknown() -> Self {
        Self { base: None, reason: Some(NO_PUBLIC_URL_REASON.to_string()) }
    }
}

/// The host name from a `Host`/`X-Forwarded-Host` value, with any port removed. A bracketed IPv6
/// literal keeps its brackets off, a bare IPv6 keeps its colons, and an ordinary `name:port` loses
/// the port. This is the part loopback detection and the public-address check both look at.
fn host_without_port(value: &str) -> &str {
    let host = value.trim();
    if let Some(inner) = host.strip_prefix('[') {
        return inner.split(']').next().unwrap_or("");
    }
    if host.matches(':').count() == 1 {
        return host.split(':').next().unwrap_or(host);
    }
    host
}

/// Is this host an address that only works on this machine?
///
/// Beyond the obvious loopbacks, `0.0.0.0` is here because a link to it opens nowhere, and the
/// container's own name is here because that is how a bot inside the box reaches the API. The name
/// is read from `HOSTNAME` and `/etc/hostname`; Docker sets the former to the container's id/name.
fn is_loopback_host(value: &str) -> bool {
    let name = host_without_port(value).trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() {
        return true;
    }
    if matches!(name.as_str(), "localhost" | "::1" | "0.0.0.0" | "host.docker.internal") {
        return true;
    }
    if let Ok(ip) = name.parse::<std::net::IpAddr>() {
        return ip.is_loopback();
    }
    let own_names = [
        std::env::var("HOSTNAME").ok(),
        std::env::var("DUNED_HOSTNAME").ok(),
        std::fs::read_to_string("/etc/hostname").ok(),
    ];
    own_names.iter().flatten().any(|own| {
        let own = own.trim().trim_end_matches('.').to_ascii_lowercase();
        !own.is_empty() && (name == own || name == format!("{own}.localhost"))
    })
}

/// Validate the **Public address** setting: an `http(s)` base with a host and an optional port, no
/// path, query or fragment, and not a loopback address.
///
/// The loopback refusal is the point of the setting: a public base of `http://127.0.0.1:8788` would
/// make every link look configured while opening only on the host itself, which is the lie this
/// setting exists to remove. A trailing `/` is accepted and stripped; anything deeper is a path.
pub(crate) fn validate_public_url(raw: &str) -> Result<String, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Err(
            "The public address must be an http:// or https:// base, for example \
             https://studio.example.ts.net. Leave the field empty to clear it."
                .to_string(),
        );
    }
    let (scheme, rest) = value.split_once("://").ok_or_else(|| {
        "The public address must start with http:// or https:// — a bare name is not an address."
            .to_string()
    })?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("The public address must start with http:// or https://.".to_string());
    }
    let rest = rest.trim_end_matches('/');
    if rest.is_empty()
        || rest.contains('/')
        || rest.contains('?')
        || rest.contains('#')
        || rest.contains('@')
        || rest.chars().any(char::is_whitespace)
    {
        return Err(
            "That is a page, not a base: give only the scheme and host (and port if you use one), \
             with no path, query or fragment."
                .to_string(),
        );
    }
    let host = host_without_port(rest);
    if host.is_empty() {
        return Err("The public address has no host in it.".to_string());
    }
    // A port, when present, must really be one — `host:abc` is a typo, not a base.
    if rest.matches(':').count() == 1 {
        let port = rest.split_once(':').map(|(_, p)| p).unwrap_or("");
        if port.is_empty() || port.parse::<u16>().is_err() {
            return Err("The port in the public address is not a number between 1 and 65535.".to_string());
        }
    }
    if is_loopback_host(rest) {
        return Err(
            "That is this machine's own loopback address; a link built on it would open only on \
             this host. Use the tailnet name or LAN address your phone can reach."
                .to_string(),
        );
    }
    Ok(format!("{scheme}://{rest}"))
}

/// `DUNED_PUBLIC_URL`, validated. An invalid environment value is ignored rather than fatal: the
/// daemon must still boot, and a setting that was typed correctly on the Settings page should not be
/// lost because a deployment variable has a stray path in it.
pub(crate) fn env_public_url() -> Option<String> {
    std::env::var("DUNED_PUBLIC_URL")
        .ok()
        .and_then(|raw| validate_public_url(&raw).ok())
}

/// The value stored on the Settings page, without the environment override.
pub(crate) fn stored_public_url(store: &crate::store::Store) -> Option<String> {
    store
        .doc_or(PUBLIC_URL_KEY, Value::Null)
        .as_str()
        .and_then(|raw| validate_public_url(raw).ok())
}

/// The base a loopback request should use. The environment wins so a deployment can pin the public
/// address without a database write; otherwise the owner's setting is used.
pub(crate) fn public_base(store: &crate::store::Store) -> Option<String> {
    env_public_url().or_else(|| stored_public_url(store))
}

/// Store the **Public address** setting. `None` or an empty string clears it.
///
/// Returns the stored value on success, `Ok(None)` after a clear, and the refusal sentence on a bad
/// value. The caller shows that sentence; this function never writes a value it would refuse.
pub(crate) fn set_public_url(
    store: &crate::store::Store,
    raw: Option<&str>,
) -> Result<Option<String>, String> {
    match raw.map(str::trim).filter(|value| !value.is_empty()) {
        None => {
            store.set_doc(PUBLIC_URL_KEY, &Value::Null);
            Ok(None)
        }
        Some(value) => {
            let cleaned = validate_public_url(value)?;
            store.set_doc(PUBLIC_URL_KEY, &json!(cleaned));
            Ok(Some(cleaned))
        }
    }
}

fn header_first(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(crate) fn forwarded_proto(headers: &HeaderMap) -> Option<&'static str> {
    match header_first(headers, "x-forwarded-proto")
        .map(|value| value.to_ascii_lowercase())
        .as_deref()
    {
        Some("https") => Some("https"),
        Some("http") => Some("http"),
        _ => None,
    }
}

/// Resolve an origin from the request alone, with `configured` standing in for a loopback origin.
/// Pure so the decision can be tested without mutating the process environment or the store.
pub(crate) fn resolve_origin(headers: &HeaderMap, configured: Option<&str>) -> Origin {
    // `X-Forwarded-Host` first: a reverse proxy is the thing that knows the name the owner typed,
    // while `Host` is what the proxy sent upstream (`127.0.0.1:8788` for `tailscale serve`).
    let host = header_first(headers, "x-forwarded-host")
        .or_else(|| header_first(headers, "host"));
    let Some(host) = host else {
        // No host at all is not an origin: never fall back to loopback, which is the bug.
        return Origin::unknown();
    };
    if is_loopback_host(&host) {
        return match configured {
            Some(base) => Origin::reachable(base.to_string()),
            None => Origin::unknown(),
        };
    }
    let scheme = forwarded_proto(headers).unwrap_or("http");
    Origin::reachable(format!("{scheme}://{host}"))
}

/// The origin for one request on this host: a real request origin, or the configured public base
/// when the request arrived over loopback, or a reason there is no link.
pub(crate) fn origin_for(store: &crate::store::Store, headers: &HeaderMap) -> Origin {
    let configured = public_base(store);
    resolve_origin(headers, configured.as_deref())
}

/// The signed link, or `Ok(None)` when the origin produced no base (the caller carries the reason).
fn link_for(
    st: &AppState,
    origin: &Origin,
    bot: &str,
    name: &str,
    exp: i64,
) -> Result<Option<String>, String> {
    let Some(base) = origin.base.as_deref() else {
        return Ok(None);
    };
    let key = host_key(&st.home)?;
    Ok(Some(format!("{base}{}", signed_path(bot, name, &key, exp))))
}

// ---- saving --------------------------------------------------------------------------------------

/// One save: choose a name that does not exist, write the bytes, record the row.
///
/// The write goes to a temporary file in the same directory and is renamed into place, so a reader
/// (or a crash) never sees half a file. The row is written only after the bytes are on disk; a
/// failure to record is a failure to save.
fn save_bytes(
    st: &AppState,
    bot: &str,
    original: &str,
    content_type: &str,
    bytes: &[u8],
) -> Result<crate::store::HostFile, (StatusCode, Json<Value>)> {
    if !valid_bot(bot) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "a bot name is one lowercase segment with no separators"})),
        ));
    }
    if !valid_name(original) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "that is not a file name this host can store: no separators, no '..', no leading dot, no control characters"})),
        ));
    }
    if bytes.is_empty() {
        return Err((StatusCode::BAD_REQUEST, Json(json!({"detail": "empty body"}))));
    }
    if bytes.len() > MAX_FILE_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({
                "detail": format!(
                    "the host stores files up to 100 MB; this one is {:.1} MB",
                    bytes.len() as f64 / (1024.0 * 1024.0)
                )
            })),
        ));
    }

    let created = now_secs();
    let date = crate::backup::iso_at(created.max(0) as u64)
        .chars()
        .take(10)
        .collect::<String>();
    let base = base_name(original, &date);
    let dir = root(&st.home).join(bot);
    std::fs::create_dir_all(&dir).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": format!("cannot create the file store: {e}")})),
        )
    })?;

    let mut chosen = None;
    for n in 1..=10_000u32 {
        let candidate = with_suffix(&base, n);
        let path = dir.join(&candidate);
        // A row without bytes (deleted out of band) is still a used name: the listing would show
        // a row the download cannot satisfy, so treat the row as taken and move on.
        if path.exists() || st.store.host_file(bot, &candidate).is_some() {
            continue;
        }
        chosen = Some(candidate);
        break;
    }
    let Some(name) = chosen else {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({"detail": "no free name for this file today"})),
        ));
    };

    let path = dir.join(&name);
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    if let Err(e) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": format!("cannot write the file: {e}")})),
        ));
    }
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": format!("cannot place the file: {e}")})),
        ));
    }

    let content_type = content_type.trim();
    let content_type = if content_type.is_empty() || content_type.chars().count() > MAX_CONTENT_TYPE_CHARS {
        "application/octet-stream"
    } else {
        content_type
    };
    let record = crate::store::HostFile {
        bot: bot.to_string(),
        name: name.clone(),
        size: bytes.len() as i64,
        sha256: crate::auth::sha256_hex(bytes),
        content_type: content_type.to_string(),
        created_at: created as f64,
    };
    st.store.put_host_file(&record);
    Ok(record)
}

// ---- handlers ------------------------------------------------------------------------------------

/// `POST /v1/files/{bot}/{name}` — raw bytes, the file's own content type, the usual bearer.
pub async fn save(
    State(st): State<Arc<AppState>>,
    Path((bot, name)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream");
    let record = save_bytes(&st, &bot, &name, content_type, &body)?;
    let exp = now_secs() + LINK_TTL_SECONDS;
    let origin = origin_for(&st.store, &headers);
    let url = link_for(&st, &origin, &bot, &record.name, exp).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": e})),
        )
    })?;
    let expires_at = if url.is_some() {
        json!(exp)
    } else {
        Value::Null
    };
    // `url: null` and a `reason` are a deliberate answer, not a failure: the bytes are saved and a
    // listing will mint the link once the public address is set. Inventing a loopback link here is
    // exactly the bug this shape removes.
    Ok(Json(json!({
        "name": record.name,
        "size": record.size,
        "sha256": record.sha256,
        "url": url,
        "reason": origin.reason,
        "expires_at": expires_at,
    })))
}

#[derive(Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub bot: Option<String>,
}

/// `GET /v1/files?bot=<bot>` — newest first, each row already carrying a signed link.
///
/// The link is built per request, so the same listing opened on the phone and on the Mac yields
/// links each device can reach. A request that arrived over loopback uses the host's configured
/// public base; with none, every row carries `"url": null` and the one `reason` sentence instead of
/// a link only the host itself could open. Without `bot`, every bot's files are listed (the web page
/// wants one page); with it, exactly that bot's.
pub async fn list(
    State(st): State<Arc<AppState>>,
    Query(query): Query<ListQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if let Some(bot) = &query.bot {
        if !valid_bot(bot) {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({"detail": "a bot name is one lowercase segment with no separators"})),
            ));
        }
    }
    let origin = origin_for(&st.store, &headers);
    let exp = now_secs() + LINK_TTL_SECONDS;
    let rows = st.store.host_files(query.bot.as_deref());
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        // A row whose bytes went missing is not a file. It would list and then 404, and the owner
        // would report a broken link; hide it and let the delete route clean it up.
        if !stored_path(&st.home, &row.bot, &row.name).is_file() {
            continue;
        }
        // A row with no link is still a row: the pane says so rather than hiding a file because
        // one part of the answer failed. Saving, by contrast, fails without a link — the caller
        // asked for one.
        let url = link_for(&st, &origin, &row.bot, &row.name, exp).ok().flatten();
        let expires_at = if url.is_some() {
            json!(exp)
        } else {
            Value::Null
        };
        out.push(json!({
            "bot": row.bot,
            "name": row.name,
            "size": row.size,
            "sha256": row.sha256,
            "content_type": row.content_type,
            "created_at": row.created_at,
            "url": url,
            "reason": origin.reason.clone(),
            "expires_at": expires_at,
        }));
    }
    Ok(Json(json!({"files": out, "count": out.len()})))
}

/// `DELETE /v1/files/{bot}/{name}` — the row and the bytes, so the old link 404s from now on.
pub async fn delete(
    State(st): State<Arc<AppState>>,
    Path((bot, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    if !valid_bot(&bot) || !valid_name(&name) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "that is not a file this host stores"})),
        ));
    }
    let removed = st.store.delete_host_file(&bot, &name);
    let path = stored_path(&st.home, &bot, &name);
    let had_bytes = path.is_file();
    if had_bytes {
        let _ = std::fs::remove_file(&path);
    }
    if !removed && !had_bytes {
        return Err((StatusCode::NOT_FOUND, Json(json!({"detail": "no such file"}))));
    }
    Ok(Json(json!({"deleted": true, "bot": bot, "name": name})))
}

#[derive(Deserialize)]
pub struct SignedQuery {
    #[serde(default)]
    pub sig: String,
    #[serde(default)]
    pub exp: i64,
}

/// `GET /files/{bot}/{name}?sig=…&exp=…` — no bearer, because the link *is* the credential.
///
/// Refusals are sentences with the status that tells the truth:
/// * `400` — the path is not a bot/name pair this host would ever store;
/// * `403` — the signature does not match, or the link has expired;
/// * `404` — a valid link for a file that is no longer there;
/// * `416` — a `Range` this file cannot satisfy.
///
/// `Range` is supported so a 90 MB video can resume on a phone that lost the network, and `ETag`
/// (the SHA-256) lets a client skip a download it already has.
pub async fn download(
    State(st): State<Arc<AppState>>,
    Path((bot, name)): Path<(String, String)>,
    Query(query): Query<SignedQuery>,
    headers: HeaderMap,
) -> Result<Response, (StatusCode, Json<Value>)> {
    if !valid_bot(&bot) || !valid_name(&name) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "that is not a file this host stores"})),
        ));
    }
    let key = host_key(&st.home)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"detail": e}))))?;
    let now = now_secs();
    let expected = signature(&key, &bot, &name, query.exp);
    let fresh = query.exp >= now;
    if query.sig.is_empty() || !fresh || !same(expected.as_bytes(), query.sig.as_bytes()) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"detail": "this link is not valid or has expired; ask the bot for a fresh one"})),
        ));
    }

    let record = st.store.host_file(&bot, &name).ok_or_else(|| {
        (StatusCode::NOT_FOUND, Json(json!({"detail": "no such file"})))
    })?;
    let bytes = std::fs::read(stored_path(&st.home, &bot, &name)).map_err(|_| {
        (StatusCode::NOT_FOUND, Json(json!({"detail": "no such file"})))
    })?;

    let total = bytes.len();
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|value| parse_range(value, total));
    let (status, body, content_range, length) = match range {
        Some(Ok((start, end))) => (
            StatusCode::PARTIAL_CONTENT,
            bytes[start..=end].to_vec(),
            Some(format!("bytes {start}-{end}/{total}")),
            end - start + 1,
        ),
        Some(Err(())) => {
            let mut resp = Response::new(axum::body::Body::empty());
            *resp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            resp.headers_mut().insert(
                header::CONTENT_RANGE,
                format!("bytes */{total}").parse().unwrap(),
            );
            return Ok(resp);
        }
        None => (StatusCode::OK, bytes, None, total),
    };

    let mut resp = Response::new(axum::body::Body::from(body));
    *resp.status_mut() = status;
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        record.content_type.parse().unwrap_or_else(|_| {
            "application/octet-stream".parse().unwrap()
        }),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"{}\"", record.name)
            .parse()
            .unwrap_or_else(|_| "attachment".parse().unwrap()),
    );
    h.insert(header::ETAG, format!("\"{}\"", record.sha256).parse().unwrap());
    h.insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
    if let Some(value) = content_range {
        h.insert(header::CONTENT_RANGE, value.parse().unwrap());
    }
    h.insert(header::CONTENT_LENGTH, length.to_string().parse().unwrap());
    Ok(resp)
}

/// One `bytes=` range. `None` means "no range, send the whole file"; `Some(Err(()))` means a range
/// that exists syntactically but cannot be satisfied (`416`). Multi-range is refused rather than
/// half-implemented: a client that asks for several slices gets one file, which is still correct.
fn parse_range(value: &str, total: usize) -> Option<Result<(usize, usize), ()>> {
    let spec = value.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start, end) = spec.split_once('-')?;
    if total == 0 {
        return Some(Err(()));
    }
    let (start, end) = if start.trim().is_empty() {
        // `bytes=-500`: the last 500 bytes.
        let wanted: usize = end.trim().parse().ok()?;
        if wanted == 0 {
            return Some(Err(()));
        }
        (total.saturating_sub(wanted), total - 1)
    } else {
        let start: usize = start.trim().parse().ok()?;
        let end = if end.trim().is_empty() {
            total - 1
        } else {
            end.trim().parse::<usize>().ok()?.min(total - 1)
        };
        (start, end)
    };
    if start >= total || start > end {
        return Some(Err(()));
    }
    Some(Ok((start, end)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::HostFile;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-files-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn state(dir: &FsPath) -> Arc<AppState> {
        Arc::new(crate::test_support::state(dir))
    }

    fn auth() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer test-local-token".parse().unwrap(),
        );
        headers.insert(axum::http::header::HOST, "dune.example.ts.net".parse().unwrap());
        headers.insert("x-forwarded-proto", "https".parse().unwrap());
        headers.insert(
            axum::http::header::CONTENT_TYPE,
            "text/plain".parse().unwrap(),
        );
        headers
    }

    async fn body_text(resp: Response) -> (StatusCode, HeaderMap, Vec<u8>) {
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec();
        (status, headers, bytes)
    }

    /// `(name, sig, exp)` out of a `/files/<bot>/<name>?sig=…&exp=…` link.
    fn link_parts(url: &str) -> (String, String, i64) {
        let (path, query) = url.split_once('?').expect("a query");
        let name = path
            .rsplit('/')
            .next()
            .expect("a name")
            .to_string();
        let mut sig = String::new();
        let mut exp = 0i64;
        for part in query.split('&') {
            let (key, value) = part.split_once('=').expect("k=v");
            match key {
                "sig" => sig = value.to_string(),
                "exp" => exp = value.parse().expect("unix seconds"),
                _ => {}
            }
        }
        (name, sig, exp)
    }

    fn saved(st: &Arc<AppState>, bot: &str, name: &str, bytes: &[u8]) -> (String, i64) {
        let record = save_bytes(st, bot, name, "text/plain", bytes).expect("save");
        let exp = now_secs() + LINK_TTL_SECONDS;
        let key = host_key(&st.home).unwrap();
        (signed_path(bot, &record.name, &key, exp), exp)
    }

    #[tokio::test]
    async fn a_saved_file_comes_back_through_its_signed_link_with_the_right_headers() {
        let dir = scratch("roundtrip");
        let st = state(&dir);
        let payload = b"a printer that only works on Tuesdays\n";
        let answer = save(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), "Printer Notes.txt".to_string())),
            auth(),
            Bytes::from_static(payload),
        )
        .await
        .expect("save")
        .0;
        let name = answer["name"].as_str().unwrap().to_string();
        assert!(name.starts_with(&format!("{}-printer-notes.txt", &crate::backup::iso_at(now_secs() as u64)[..10])));
        let url = answer["url"].as_str().unwrap();
        assert!(url.starts_with("https://dune.example.ts.net/files/mo/"), "{url}");
        assert_eq!(answer["size"].as_i64(), Some(payload.len() as i64));

        let (name, sig, exp) = link_parts(url);
        assert_eq!(name, answer["name"].as_str().unwrap());
        let resp = download(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), name.clone())),
            Query(SignedQuery { sig, exp }),
            HeaderMap::new(),
        )
        .await
        .expect("download");
        let (status, headers, bytes) = body_text(resp).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(bytes, payload);
        assert_eq!(headers[header::CONTENT_TYPE], "text/plain");
        assert_eq!(
            headers[header::CONTENT_DISPOSITION],
            format!("attachment; filename=\"{name}\"")
        );
        assert_eq!(headers[header::CONTENT_LENGTH], payload.len().to_string());
        assert!(headers[header::ETAG].to_str().unwrap().starts_with('"'));
        assert_eq!(headers[header::ACCEPT_RANGES], "bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_wrong_signature_and_an_expired_link_are_refused_with_a_sentence() {
        let dir = scratch("signature");
        let st = state(&dir);
        let (path, _exp) = saved(&st, "mo", "note.txt", b"hello");
        let (name, sig, exp) = link_parts(&path);
        let key = host_key(&st.home).unwrap();

        let wrong = download(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), name.clone())),
            Query(SignedQuery { sig: "0".repeat(64), exp }),
            HeaderMap::new(),
        )
        .await
        .unwrap_err();
        assert_eq!(wrong.0, StatusCode::FORBIDDEN);
        assert!(wrong.1 .0["detail"].as_str().unwrap().contains("expired"));

        // A signature that is correct for a past expiry is still refused: the clock is part of the
        // message, not a decoration.
        let past = now_secs() - 1;
        let expired = download(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), name.clone())),
            Query(SignedQuery { sig: signature(&key, "mo", &name, past), exp: past }),
            HeaderMap::new(),
        )
        .await
        .unwrap_err();
        assert_eq!(expired.0, StatusCode::FORBIDDEN);

        // And the signature itself is what was checked: the same path with one byte changed fails.
        let mut tampered = sig.into_bytes();
        tampered[0] = if tampered[0] == b'0' { b'1' } else { b'0' };
        let tampered = String::from_utf8(tampered).unwrap();
        let refused = download(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), name)),
            Query(SignedQuery { sig: tampered, exp }),
            HeaderMap::new(),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn traversal_and_separators_are_refused_before_anything_is_joined_to_a_path() {
        let dir = scratch("traversal");
        let st = state(&dir);
        for bad in ["../etc/passwd", "a/b.txt", "a\\b.txt", ".hidden", "a\0b"] {
            assert!(!valid_name(bad), "{bad:?} must be invalid");
            let refused = save(
                State(Arc::clone(&st)),
                Path(("mo".to_string(), bad.to_string())),
                auth(),
                Bytes::from_static(b"x"),
            )
            .await
            .unwrap_err();
            assert_eq!(refused.0, StatusCode::BAD_REQUEST, "{bad:?}");
        }
        let refused = save(
            State(Arc::clone(&st)),
            Path(("..".to_string(), "x.txt".to_string())),
            auth(),
            Bytes::from_static(b"x"),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::BAD_REQUEST);
        assert!(!root(&dir).join("..").join("x.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_cap_is_refused_and_the_sentence_names_it() {
        let dir = scratch("cap");
        let st = state(&dir);
        let too_big = vec![0u8; MAX_FILE_BYTES + 1];
        let refused = save(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), "big.bin".to_string())),
            auth(),
            Bytes::from(too_big),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::PAYLOAD_TOO_LARGE);
        let detail = refused.1 .0["detail"].as_str().unwrap().to_string();
        assert!(detail.contains("100 MB"), "{detail}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn saving_the_same_name_twice_gets_a_suffix_and_keeps_both_files() {
        let dir = scratch("suffix");
        let st = state(&dir);
        let first = save_bytes(&st, "mo", "report.pdf", "application/pdf", b"one").unwrap();
        let second = save_bytes(&st, "mo", "report.pdf", "application/pdf", b"two").unwrap();
        assert_ne!(first.name, second.name);
        assert!(second.name.contains("-2.pdf"), "{}", second.name);
        assert_eq!(std::fs::read(stored_path(&dir, "mo", &first.name)).unwrap(), b"one");
        assert_eq!(std::fs::read(stored_path(&dir, "mo", &second.name)).unwrap(), b"two");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_range_returns_206_with_exactly_the_requested_slice() {
        let dir = scratch("range");
        let st = state(&dir);
        let record = save_bytes(&st, "mo", "clip.bin", "application/octet-stream", b"0123456789").unwrap();
        let url = {
            let key = host_key(&st.home).unwrap();
            signed_path("mo", &record.name, &key, now_secs() + 60)
        };
        let (name, sig, exp) = link_parts(&url);
        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, "bytes=2-4".parse().unwrap());
        let resp = download(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), name.clone())),
            Query(SignedQuery { sig: sig.clone(), exp }),
            headers,
        )
        .await
        .unwrap();
        let (status, headers, bytes) = body_text(resp).await;
        assert_eq!(status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(bytes, b"234");
        assert_eq!(headers[header::CONTENT_RANGE], "bytes 2-4/10");
        assert_eq!(headers[header::CONTENT_LENGTH], "3");

        let mut unsatisfiable = HeaderMap::new();
        unsatisfiable.insert(header::RANGE, "bytes=99-100".parse().unwrap());
        let resp = download(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), name)),
            Query(SignedQuery { sig, exp }),
            unsatisfiable,
        )
        .await
        .unwrap();
        assert_eq!(resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_file_survives_a_fresh_process_on_the_same_data_directory() {
        let dir = scratch("restart");
        let first_state = state(&dir);
        let record = save_bytes(&first_state, "mo", "kept.txt", "text/plain", b"still here").unwrap();
        drop(first_state);

        // A new Store, a new AppState, the same home: this is what a restart hands the host. The
        // key is read from disk too, so a link minted before the restart still works after it.
        let restarted = state(&dir);
        assert_eq!(
            restarted.store.host_file("mo", &record.name).map(|f| f.size),
            Some(record.size)
        );
        assert_eq!(
            std::fs::read(stored_path(&dir, "mo", &record.name)).unwrap(),
            b"still here"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_listing_is_per_bot_newest_first() {
        let dir = scratch("listing");
        let st = state(&dir);
        let older = save_bytes(&st, "mo", "older.txt", "text/plain", b"1").unwrap();
        save_bytes(&st, "mo", "newer.txt", "text/plain", b"2").unwrap();
        save_bytes(&st, "ana", "hers.txt", "text/plain", b"3").unwrap();
        // Ages are separate rows; force the order rather than sleeping for a second.
        st.store.put_host_file(&HostFile { created_at: older.created_at - 10.0, ..older });

        let answer = list(
            State(Arc::clone(&st)),
            Query(ListQuery { bot: Some("mo".to_string()) }),
            auth(),
        )
        .await
        .unwrap()
        .0;
        let files = answer["files"].as_array().unwrap();
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|row| row["bot"] == "mo"));
        assert!(files[0]["name"].as_str().unwrap().contains("newer"));
        assert!(files[0]["url"].as_str().unwrap().starts_with("https://dune.example.ts.net/files/mo/"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_loopback_request_with_a_configured_base_mints_the_configured_origin() {
        let dir = scratch("public-base");
        let st = state(&dir);
        crate::files::set_public_url(
            &st.store,
            Some("https://dune.example.ts.net"),
        )
        .expect("a valid base");

        let mut headers = auth();
        headers.insert(header::HOST, "127.0.0.1:8788".parse().unwrap());
        headers.remove("x-forwarded-proto");
        let answer = save(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), "phone.png".to_string())),
            headers,
            Bytes::from_static(b"png"),
        )
        .await
        .expect("save")
        .0;

        let url = answer["url"].as_str().expect("a link on the configured base");
        assert!(url.starts_with("https://dune.example.ts.net/files/mo/"), "{url}");
        assert!(!url.contains("127.0.0.1"), "{url}");
        assert!(answer["reason"].is_null(), "a link needs no excuse: {answer}");

        // The signature is still over bot/name/exp, so the minted link opens the bytes.
        let (name, sig, exp) = link_parts(url);
        let resp = download(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), name)),
            Query(SignedQuery { sig, exp }),
            HeaderMap::new(),
        )
        .await
        .expect("download");
        assert_eq!(resp.status(), StatusCode::OK);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_loopback_request_with_no_base_refuses_the_link_and_says_why() {
        let dir = scratch("no-base");
        let st = state(&dir);
        let mut headers = auth();
        headers.insert(header::HOST, "127.0.0.1:8788".parse().unwrap());
        headers.remove("x-forwarded-proto");

        let answer = save(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), "orphan.pdf".to_string())),
            headers,
            Bytes::from_static(b"pdf"),
        )
        .await
        .expect("the bytes are saved even without a link")
        .0;

        assert!(answer["url"].is_null(), "no link was invented: {answer}");
        assert!(answer["expires_at"].is_null(), "no link, no expiry: {answer}");
        let reason = answer["reason"].as_str().expect("the answer explains itself");
        assert!(reason.contains("Public address"), "{reason}");
        assert!(reason.contains("Settings page"), "{reason}");
        assert!(!answer.to_string().contains("127.0.0.1"), "{answer}");

        // The file is kept, so a later listing can mint the link once the setting exists.
        crate::files::set_public_url(&st.store, Some("https://dune.example.ts.net")).unwrap();
        let listing = list(
            State(Arc::clone(&st)),
            Query(ListQuery { bot: Some("mo".to_string()) }),
            {
                let mut headers = auth();
                headers.insert(header::HOST, "localhost:8788".parse().unwrap());
                headers.remove("x-forwarded-proto");
                headers
            },
        )
        .await
        .unwrap()
        .0;
        let row = &listing["files"][0];
        assert!(row["url"].as_str().unwrap().starts_with("https://dune.example.ts.net/files/mo/"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_real_host_and_a_forwarded_host_are_kept() {
        let dir = scratch("real-host");
        let st = state(&dir);
        // `auth()` already carries `Host: dune.example.ts.net` and `X-Forwarded-Proto: https`.
        let answer = save(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), "real.txt".to_string())),
            auth(),
            Bytes::from_static(b"real"),
        )
        .await
        .unwrap()
        .0;
        assert!(answer["url"]
            .as_str()
            .unwrap()
            .starts_with("https://dune.example.ts.net/files/mo/"));

        // A proxy's name wins over the loopback `Host` it sent upstream.
        let mut forwarded = auth();
        forwarded.insert(header::HOST, "127.0.0.1:8788".parse().unwrap());
        forwarded.insert("x-forwarded-host", "studio.example.ts.net".parse().unwrap());
        forwarded.insert("x-forwarded-proto", "https".parse().unwrap());
        let origin = origin_for(&st.store, &forwarded);
        assert_eq!(origin.base.as_deref(), Some("https://studio.example.ts.net"));
        assert!(origin.reason.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_public_address_setting_round_trips_and_refuses_a_bad_value() {
        let dir = scratch("public-setting");
        let st = state(&dir);
        for bad in [
            "dune.example.ts.net",
            "ftp://dune.example.ts.net",
            "https://dune.example.ts.net/files",
            "https://dune.example.ts.net/?q=1",
            "http://127.0.0.1:8788",
            "http://localhost:8788",
            "https://dune.example.ts.net:not-a-port",
        ] {
            assert!(
                crate::files::set_public_url(&st.store, Some(bad)).is_err(),
                "{bad:?} must be refused"
            );
        }
        assert!(crate::files::stored_public_url(&st.store).is_none());
        // An empty field is how the settings form says "forget it": the wizard posts whatever the
        // input held, so `""` clears the setting instead of being a refused address.
        assert_eq!(crate::files::set_public_url(&st.store, Some("")).unwrap(), None);
        assert_eq!(crate::files::set_public_url(&st.store, Some("  ")).unwrap(), None);
        assert!(crate::files::stored_public_url(&st.store).is_none());
        assert_eq!(
            crate::files::set_public_url(&st.store, Some("https://dune.example.ts.net/"))
                .unwrap()
                .as_deref(),
            Some("https://dune.example.ts.net")
        );
        assert_eq!(
            crate::files::stored_public_url(&st.store).as_deref(),
            Some("https://dune.example.ts.net")
        );
        assert_eq!(crate::files::set_public_url(&st.store, None).unwrap(), None);
        assert!(crate::files::stored_public_url(&st.store).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_loopback_host_is_recognised_in_every_spelling() {
        for host in [
            "127.0.0.1:8788",
            "127.1.2.3",
            "localhost",
            "localhost:8788",
            "LOCALHOST:8788",
            "[::1]:8788",
            "::1",
            "0.0.0.0:8788",
        ] {
            assert!(
                is_loopback_host(host),
                "{host:?} only opens on this machine"
            );
        }
        for host in ["dune.example.ts.net", "10.0.0.5:8788", "[fd00::1]:8788"] {
            assert!(!is_loopback_host(host), "{host:?} is a real origin");
        }
    }

    #[tokio::test]
    async fn delete_removes_the_file_and_the_old_link_then_404s() {
        let dir = scratch("delete");
        let st = state(&dir);
        let record = save_bytes(&st, "mo", "gone.txt", "text/plain", b"bye").unwrap();
        let key = host_key(&st.home).unwrap();
        let exp = now_secs() + 60;
        let sig = signature(&key, "mo", &record.name, exp);
        let path = stored_path(&dir, "mo", &record.name);
        assert!(path.is_file());

        let _ = delete(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), record.name.clone())),
            auth(),
        )
        .await
        .unwrap();
        assert!(!path.exists());
        let refused = download(
            State(Arc::clone(&st)),
            Path(("mo".to_string(), record.name)),
            Query(SignedQuery { sig, exp }),
            HeaderMap::new(),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::NOT_FOUND);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_signing_key_is_0600_and_never_appears_in_an_answer_or_a_log() {
        let dir = scratch("key");
        let st = state(&dir);
        let key = host_key(&st.home).unwrap();
        let key_path = root(&dir).join(".host-key");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&key_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "the signing key must not be group- or world-readable");
        }

        let record = save_bytes(&st, "mo", "secret.txt", "text/plain", b"x").unwrap();
        let exp = now_secs() + 60;
        let sig = signature(&key, "mo", &record.name, exp);
        let answer = list(State(Arc::clone(&st)), Query(ListQuery { bot: None }), auth())
            .await
            .unwrap()
            .0;
        let text = answer.to_string();
        assert!(!text.contains(&hex(&key)), "the key leaked into a listing");
        assert!(!text.contains(&hex(&key)[..16]), "part of the key leaked into a listing");

        let root_dir = root(&dir);
        for entry in std::fs::read_dir(&root_dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                for file in std::fs::read_dir(&path).unwrap().flatten() {
                    let content = std::fs::read_to_string(file.path()).unwrap_or_default();
                    assert!(!content.contains(&hex(&key)));
                    assert!(!content.contains(&hex(&key)[..16]));
                }
            }
        }
        // The signature is a capability for one file, not the key; it must still not be the key.
        assert_ne!(sig, hex(&key));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_name_is_slugified_but_never_silently_redirected_out_of_the_store() {
        assert_eq!(base_name("Printer Notes.TXT", "2026-12-03"), "2026-12-03-printer-notes.txt");
        assert_eq!(base_name("v1.2", "2026-12-03"), "2026-12-03-v1-2");
        assert_eq!(base_name("über.pdf", "2026-12-03"), "2026-12-03-ber.pdf");
        assert!(valid_name("Printer Notes.txt"));
        assert!(!valid_name("../Printer Notes.txt"));
    }

    #[test]
    fn hmac_matches_the_published_test_vector() {
        // RFC 4231 case 2: key "Jefe", data "what do ya want for nothing?".
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
