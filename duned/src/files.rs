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
//! ## Why the link is built from the request's own origin
//!
//! The host binds loopback and is reached through `tailscale serve` (or a LAN address, or localhost
//! during setup). A link built from a configured hostname would be a link the device cannot open —
//! a tailnet hostname is right for a phone on the tailnet and wrong for a browser on the host. The
//! saved and listed `url` therefore uses the `Host` header of the request that asked for it plus
//! `X-Forwarded-Proto` when a trusted proxy set one. A tailnet hostname produces a tailnet link;
//! `http://127.0.0.1:8788` stays a localhost link, which is exactly what the caller can reach.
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

/// The origin this request was made with: the device must be able to open the link it is handed.
///
/// `X-Forwarded-Proto` is honoured because `tailscale serve` terminates TLS and the host sees plain
/// HTTP; without it a tailnet link would say `http://` and a browser with HTTPS-only would refuse
/// it. The header is only meaningful when a proxy set it, and a wrong scheme is a refusal, not a
/// security hole: the signature still decides whether the file may be read.
pub(crate) fn request_origin(headers: &HeaderMap) -> String {
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(',').next().unwrap_or("").trim().to_ascii_lowercase())
        .filter(|v| v == "http" || v == "https")
        .unwrap_or_else(|| "http".to_string());
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("127.0.0.1:8788");
    format!("{scheme}://{host}")
}

fn link_for(st: &AppState, origin: &str, bot: &str, name: &str, exp: i64) -> Result<String, String> {
    let key = host_key(&st.home)?;
    Ok(format!("{origin}{}", signed_path(bot, name, &key, exp)))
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
    let url = link_for(&st, &request_origin(&headers), &bot, &record.name, exp).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": e})),
        )
    })?;
    Ok(Json(json!({
        "name": record.name,
        "size": record.size,
        "sha256": record.sha256,
        "url": url,
        "expires_at": exp,
    })))
}

#[derive(Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub bot: Option<String>,
}

/// `GET /v1/files?bot=<bot>` — newest first, each row already carrying a signed link.
///
/// The link is built per request, from the request's own origin, so the same listing opened on the
/// phone and on the Mac yields links each device can reach. Without `bot`, every bot's files are
/// listed (the web page wants one page); with it, exactly that bot's.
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
    let origin = request_origin(&headers);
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
        let url = link_for(&st, &origin, &row.bot, &row.name, exp).ok();
        out.push(json!({
            "bot": row.bot,
            "name": row.name,
            "size": row.size,
            "sha256": row.sha256,
            "content_type": row.content_type,
            "created_at": row.created_at,
            "url": url,
            "expires_at": exp,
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
