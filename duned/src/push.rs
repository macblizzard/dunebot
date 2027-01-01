//! Banners that arrive while the app is shut: a **Bark** relay, because APNs is not ours to use.
//!
//! A sideloaded app is signed by someone else's team, so this host holds no APNs key and cannot
//! notify a phone directly. The delivery goes through Bark — an App Store client plus a server the
//! owner runs — which already holds such a key. Registering a device stores the URL the Bark app
//! shows (`http://host:port/<KEY>`); POSTing a small JSON body to it makes a real banner appear.
//!
//! Shapes mirror production (`dune_bridge/push.py`) so both hosts behave the same:
//!
//!   POST /v1/push/register  {"url": "http://…/KEY"}    this device's relay, split server/key
//!   POST /v1/push/presence  {"bot": "<profile>"|null}  what this device is looking at
//!   POST /v1/push/test                                 one banner, now, with the true verdict
//!
//! ## Where delivery is hooked, and why not the relay
//!
//! Production reads each bot's conversation on a timer. This service does the same: a background
//! watcher ([`spawn_watcher`]) opens each profile's `state.db` read-only every [`WATCH_SECONDS`] —
//! the same query the bot list's previews use — and announces what is new.
//!
//! The WS relay (`relay.rs`) was the other candidate and it is the wrong hook. It only exists while
//! a device holds a socket, which is exactly when a banner is pointless; and an engine event names
//! a *session* (`session_id`), not the profile that owns it, so the relay could not say which bot
//! spoke without a guess. The watcher names the profile by construction, runs when no app is open,
//! and touches nothing but a read-only SQLite handle.
//!
//! ## The guard
//!
//! `push_watch.last_at` is the newest message already considered for a bot. It does three jobs: a
//! restart does not re-announce yesterday, an older message never fires after a newer one, and a
//! chatty bot is throttled to at most one banner per [`MIN_PUSH_SECONDS`] — the skipped message is
//! consumed (the mark moves) rather than queued, so a stale banner can never arrive late.

use crate::routes::{require_device, AppState};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// How often the host looks for new replies. Ten seconds is the point where a banner still feels
/// like a reaction; a tick with nothing new writes nothing.
pub const WATCH_SECONDS: f64 = 10.0;

/// At most one banner per bot per this many seconds of *message time*. A bot that writes five
/// things in a row is one thing happening, not five.
pub const MIN_PUSH_SECONDS: f64 = 30.0;

/// How long a device's "I am reading this bot" claim is believed. The app clears it when it goes to
/// the background, but a phone that sleeps mid-chat cannot send anything — and a stale claim would
/// silence that bot forever.
const PRESENCE_SECONDS: f64 = 120.0;

/// A banner body carries a generous readable preview; the phone performs final layout/truncation.
const MAX_BODY_CHARS: usize = 1200;
const MAX_TITLE_CHARS: usize = 120;
/// Ordinary reply notifications are not time-sensitive by default; Focus can hold them back.
const REPLY_LEVEL: &str = "active";
const NO_REPLY_FALLBACK: &str = "Task finished without a text reply.";

/// Bark accepts a whole notification as JSON; a URL bigger than this is a mistake, not a note.
const MAX_URL_CHARS: usize = 512;

type Fail = (StatusCode, Json<Value>);

fn bad(status: StatusCode, detail: impl Into<String>) -> Fail {
    (status, Json(json!({ "detail": detail.into() })))
}

// ---- the relay address ---------------------------------------------------------------

/// `http://host:port/KEY` → (`http://host:port`, `KEY`). Anything else is refused.
///
/// Parsed rather than split on the last slash: `rpartition` accepts `http://host/` as server
/// `http:/` and key `host`, which makes a typo look like a working registration. The key is the
/// *first* path segment, because Bark's own "copy URL" button can hand back the prefilled example
/// (`/KEY/title/body`) and taking the last one there registered `body` as the key.
pub fn split_bark_url(raw: &str) -> Result<(String, String), String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > MAX_URL_CHARS {
        return Err("a Bark URL is required".to_string());
    }
    let url = reqwest::Url::parse(raw)
        .map_err(|_| "a Bark URL starts with http:// or https://".to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("a Bark URL starts with http:// or https://".to_string());
    }
    let Some(_host) = url.host_str() else {
        return Err("a Bark URL needs a server, e.g. http://host:8080/AbCdEf".to_string());
    };
    let segments: Vec<&str> = url.path_segments().into_iter().flatten().filter(|s| !s.is_empty()).collect();
    let Some(key) = segments.first() else {
        return Err("a Bark URL ends in the device key, e.g. http://host:8080/AbCdEf".to_string());
    };
    if key.is_empty()
        || key.len() > 128
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("a Bark URL ends in the device key, e.g. http://host:8080/AbCdEf".to_string());
    }
    // Retain only origin so extra path segments never reach Bark.
    Ok((url.origin().ascii_serialization(), (*key).to_string()))
}

/// The endpoint without its scheme, for a log line: the key is never part of this, and neither is
/// anything a reader could POST with.
fn endpoint_host(endpoint: &str) -> String {
    endpoint.split_once("://").map(|(_, rest)| rest).unwrap_or(endpoint).to_string()
}

// ---- the relay client ----------------------------------------------------------------

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, _, _] = ip.octets();
            !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified()
                || ip.is_broadcast() || ip.is_multicast() || a == 0 || a >= 240
                || (a == 100 && (64..=127).contains(&b))
                || (a == 192 && b == 0) || (a == 198 && (b == 18 || b == 19))
                || (a == 198 && b == 51) || (a == 203 && b == 0))
        }
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(mapped));
            }
            let segments = ip.segments();
            let global_unicast = segments[0] & 0xe000 == 0x2000;
            global_unicast && !ip.is_loopback() && !ip.is_unspecified()
                && !(segments[0] == 0x2001 && segments[1] == 0x0db8)
        }
    }
}

fn allow_private_bark() -> bool {
    std::env::var("DUNED_ALLOW_PRIVATE_BARK").is_ok_and(|v| v == "1")
}

async fn client(endpoint: &str) -> Result<reqwest::Client, String> {
    let parsed = reqwest::Url::parse(endpoint).map_err(|_| "invalid relay endpoint".to_string())?;
    let host = parsed.host_str().ok_or_else(|| "invalid relay endpoint".to_string())?;
    let port = parsed.port_or_known_default().ok_or_else(|| "invalid relay port".to_string())?;
    let mut addrs: Vec<SocketAddr> = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        tokio::time::timeout(Duration::from_secs(3), tokio::net::lookup_host((host, port)))
            .await
            .map_err(|_| "relay host lookup timed out".to_string())?
            .map_err(|_| "could not resolve relay host".to_string())?
            .collect()
    };
    addrs.sort_unstable();
    addrs.dedup();
    if addrs.is_empty() {
        return Err("could not resolve relay host".to_string());
    }
    if !allow_private_bark() && addrs.iter().any(|addr| !public_ip(addr.ip())) {
        return Err("relay host resolves to a private or reserved address; set DUNED_ALLOW_PRIVATE_BARK=1 only for a trusted self-hosted relay".to_string());
    }
    let mut builder = reqwest::Client::builder()
        // A registered endpoint is a URL a device typed; it does not get to forward this host.
        // Following a 30x would replay the POST — body included — into whatever it names.
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8));
    if host.parse::<IpAddr>().is_err() {
        builder = builder.resolve_to_addrs(host, &addrs);
    }
    builder.build().map_err(|_| "could not configure relay client".to_string())
}

/// `icon` must be a URL the *phone* can fetch; empty means "no image", not a broken one.
#[allow(clippy::too_many_arguments)]
async fn send(
    endpoint: &str,
    key: &str,
    title: &str,
    body: &str,
    group: &str,
    url: &str,
    icon: &str,
    level: &str,
) -> Result<(), String> {
    let mut payload = json!({
        "title": clip(title, MAX_TITLE_CHARS),
        "body": clip(body, MAX_BODY_CHARS),
        // Ordinary completion notifications stay normal urgency; Focus/mute settings remain
        // authoritative instead of every reply bypassing them as time-sensitive.
        "level": level,
    });
    if !group.is_empty() {
        payload["group"] = json!(group);
    }
    if !url.is_empty() {
        payload["url"] = json!(url);
    }
    if !icon.is_empty() {
        payload["icon"] = json!(icon);
    }

    let target = format!("{}/{}", endpoint.trim_end_matches('/'), key);
    let client = client(endpoint).await?;
    let response = client
        .post(target)
        .header("content-type", "application/json")
        .body(payload.to_string())
        .send()
        .await
        // Never carry the request URL into a message: it ends in the key. Classify instead.
        .map_err(|e| {
            if e.is_timeout() {
                "the relay timed out".to_string()
            } else if e.is_connect() {
                "could not reach the relay".to_string()
            } else {
                "the relay request failed".to_string()
            }
        })?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(format!("the relay refused the banner (HTTP {})", response.status().as_u16()))
    }
}

// ---- routes --------------------------------------------------------------------------

/// `POST /v1/push/register` — `{"url": "http://host:port/KEY"}`.
///
/// The app sends the whole URL the Bark client shows and a person can paste; the split happens
/// here. Replacing an existing target for the same device is an update, not a second row.
pub async fn register(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Fail> {
    let device = require_device(&st, &headers)?;
    let raw = body.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let (endpoint, key) = split_bark_url(raw).map_err(|d| bad(StatusCode::UNPROCESSABLE_ENTITY, d))?;
    client(&endpoint).await.map_err(|detail| bad(StatusCode::UNPROCESSABLE_ENTITY, detail))?;
    st.store.set_push_target(&device, "bark", &endpoint, &key);
    eprintln!(
        "push/register: device {} provider=bark endpoint={} key_len={}",
        short(&device),
        endpoint_host(&endpoint),
        key.len()
    );
    Ok(Json(json!({
        "ok": true,
        "device": device,
        "provider": "bark",
        "endpoint": endpoint,
    })))
}

/// `POST /v1/push/presence` — `{"bot": "<profile>"|null}`. Stamped, not just stored.
pub async fn presence(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Fail> {
    let device = require_device(&st, &headers)?;
    let bot = body
        .get("bot")
        .and_then(|v| v.as_str())
        .filter(|name| crate::parity_gaps::valid_profile(name))
        .map(|name| name.to_string());
    st.store.set_push_presence(&device, bot.as_deref());
    Ok(Json(json!({ "ok": true, "device": device, "bot": bot })))
}

/// `POST /v1/push/test` — one banner to the calling device's relay, and what really happened.
///
/// No target is a 404 (the app has nothing to test); a relay that refuses is a 200 with
/// `delivered:false` and a reason, because "the relay said no" is an answer the app can show.
pub async fn test(State(st): State<Arc<AppState>>, headers: HeaderMap) -> Result<Json<Value>, Fail> {
    let device = require_device(&st, &headers)?;
    let target = st
        .store
        .push_target(&device)
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, "no relay registered for this device"))?;

    match send(
        &target.endpoint,
        &target.key,
        "Dune",
        "Notifications are working.",
        "dune",
        "dunebot://bot",
        "",
        "active",
    )
    .await
    {
        Ok(()) => {
            eprintln!("push/test: device {} delivered to host {}", short(&device), endpoint_host(&target.endpoint));
            Ok(Json(json!({ "ok": true, "delivered": true })))
        }
        Err(reason) => {
            eprintln!("push/test: device {} NOT delivered: {reason}", short(&device));
            Ok(Json(json!({ "ok": true, "delivered": false, "reason": reason })))
        }
    }
}

// ---- delivery on activity --------------------------------------------------------------

/// In-memory per-device retry state for failed Bark deliveries. The watch watermark is not
/// advanced until every considered device accepted (or bounded retries/expiry give up), so one
/// phone's failure cannot consume another phone's pending result.
#[derive(Clone)]
struct PendingNotice {
    at: f64,
    title: String,
    body: String,
    group: String,
    url: String,
    icon: String,
    pending_devices: Vec<String>,
    attempts: u32,
    next_at: f64,
    created_at: f64,
}

const MAX_RETRY_ATTEMPTS: u32 = 6;
const RETRY_EXPIRY_SECONDS: f64 = 15.0 * 60.0;

fn pending_notices() -> &'static Mutex<HashMap<String, PendingNotice>> {
    static PENDING: OnceLock<Mutex<HashMap<String, PendingNotice>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Bounded exponential backoff with a small deterministic jitter component.
fn retry_delay(attempts: u32) -> f64 {
    let exponent = attempts.saturating_sub(1).min(4);
    let base = 10.0 * (1u64 << exponent) as f64; // 10, 20, 40, 80, 160s
    let jitter = (attempts as f64 * 1.7) % 5.0;
    base.min(300.0) + jitter
}

/// One banner for one bot's newest message, if the guards allow it.
///
/// Watermark semantics: the watch mark moves only after every considered device accepted the
/// banner (or the notification is legitimately suppressed because a device is actively reading
/// that bot). A transient relay failure keeps the mark and schedules per-device bounded retries.
/// A message inside the throttle window is not consumed: the watcher re-reads the newest reply,
/// so the final result eventually wins instead of being dropped by a blanket throttle.
pub async fn announce(st: &AppState, profile: &str, text: &str, at: f64) {
    let now = crate::pairing::now();

    // Handle an existing per-device retry first. A newer reply supersedes the old pending alert
    // so the owner sees the final result rather than a stale intermediate one.
    let pending = pending_notices()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(profile)
        .cloned();
    if let Some(mut pending) = pending {
        if at > pending.at + 0.001 {
            pending_notices()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(profile);
        } else {
            if now < pending.next_at {
                return;
            }
            if now - pending.created_at > RETRY_EXPIRY_SECONDS || pending.attempts >= MAX_RETRY_ATTEMPTS {
                pending_notices()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(profile);
                st.store.set_push_watch(profile, pending.at);
                eprintln!("push: {profile} retry expired after {} attempts; mark advanced", pending.attempts);
                return;
            }
            let targets = st.store.push_targets();
            let mut still_pending = Vec::new();
            for device_id in &pending.pending_devices {
                let Some(target) = targets.iter().find(|t| &t.device_id == device_id) else {
                    continue;
                };
                if target.preset_bot.as_deref() == Some(profile)
                    && now - target.updated_at < PRESENCE_SECONDS
                {
                    continue; // device is actively reading this exact bot
                }
                match send(&target.endpoint, &target.key, &pending.title, &pending.body,
                           &pending.group, &pending.url, &pending.icon, REPLY_LEVEL).await
                {
                    Ok(()) => {}
                    Err(reason) => {
                        eprintln!("push: {profile} retry {} for device {} refused: {reason}",
                                  target.provider, short(&target.device_id));
                        still_pending.push(target.device_id.clone());
                    }
                }
            }
            if still_pending.is_empty() {
                pending_notices()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(profile);
                st.store.set_push_watch(profile, pending.at);
                eprintln!("push: {profile} retry delivered to all pending devices");
            } else {
                pending.pending_devices = still_pending;
                pending.attempts += 1;
                pending.next_at = now + retry_delay(pending.attempts);
                pending_notices()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(profile.to_string(), pending);
            }
            return;
        }
    }

    if let Some(previous) = st.store.push_watch(profile) {
        if at <= previous {
            return;
        }
        if at - previous < MIN_PUSH_SECONDS {
            // Do not advance the mark: this message is within the throttle window, and the
            // watcher will re-read the newest reply when the window opens so the final result
            // is not permanently consumed.
            eprintln!("push: {profile} throttled ({}s since the last banner); keeping mark for retry",
                      (at - previous) as i64);
            return;
        }
    }

    // No blanket human-prompt suppression: whether the owner is reading is represented by the
    // live per-device presence claim below (fresh only while that app is on screen in that chat).
    let targets = st.store.push_targets();
    if targets.is_empty() {
        st.store.set_push_watch(profile, at);
        return;
    }

    let readable = plain(text);
    let body = if readable.is_empty() { NO_REPLY_FALLBACK.to_string() } else { readable };
    let icon = icon_url(st, profile);
    let title = capitalize(profile);
    let url = format!("dunebot://bot/{profile}");

    let mut delivered = 0usize;
    let mut considered = 0usize;
    let mut failed_devices: Vec<String> = Vec::new();
    for target in &targets {
        // The bot this device is reading is not news to it — while that claim is fresh.
        if target.preset_bot.as_deref() == Some(profile)
            && crate::pairing::now() - target.updated_at < PRESENCE_SECONDS
        {
            continue;
        }
        considered += 1;
        match send(&target.endpoint, &target.key, &title, &body, profile, &url, &icon, REPLY_LEVEL).await {
            Ok(()) => delivered += 1,
            Err(reason) => {
                eprintln!("push: {profile} relay {} for device {} refused: {reason}",
                          target.provider, short(&target.device_id));
                failed_devices.push(target.device_id.clone());
            }
        }
    }
    if failed_devices.is_empty() {
        st.store.set_push_watch(profile, at);
        eprintln!("push: {profile} delivered={delivered}/{considered}");
    } else {
        let pending = PendingNotice {
            at,
            title,
            body,
            group: profile.to_string(),
            url,
            icon,
            pending_devices: failed_devices,
            attempts: 1,
            next_at: now + retry_delay(1),
            created_at: now,
        };
        pending_notices()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(profile.to_string(), pending);
        eprintln!("push: {profile} delivered={delivered}/{considered}; watermark held for retry");
    }
}

/// The bot's own face, when the host has a public name and the app uploaded one. Empty means no
/// image: a registered relay fetches the picture itself, so a host with no public base has nothing
/// it could hand over.
fn icon_url(st: &AppState, profile: &str) -> String {
    let base = match std::env::var("DUNE_PUSH_ICON_BASE") {
        Ok(value) if !value.trim().is_empty() => value.trim().trim_end_matches('/').to_string(),
        _ => {
            let host = st.public_host.trim().trim_end_matches('/');
            if host.is_empty() || host == "localhost" {
                return String::new();
            }
            format!("https://{host}/v1/push/icon")
        }
    };
    let path = crate::parity_gaps::icon_dir(st).join(format!("{profile}.png"));
    if path.is_file() {
        format!("{base}/{profile}.png")
    } else {
        String::new()
    }
}

// ---- the watcher ------------------------------------------------------------------------

/// Start the reply watcher. One pass records what already exists, so an install with a year of
/// history does not fire a hundred banners on the first tick.
pub fn spawn_watcher(st: Arc<AppState>) {
    tokio::spawn(async move {
        let mut primed = false;
        let mut ticker = tokio::time::interval(Duration::from_secs_f64(WATCH_SECONDS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            // `None` means no relay is registered: stay unprimed, so the first pass that has a
            // target records watermarks instead of announcing a year of history.
            if sweep(&st, primed).await.is_some() {
                primed = true;
            }
        }
    });
}

/// One pass. `None` means "no relay registered yet, stay unprimed" — the first pass with targets
/// records the watermarks instead of announcing them.
async fn sweep(st: &AppState, primed: bool) -> Option<()> {
    if st.store.push_targets().is_empty() {
        return None;
    }
    for profile in profile_dirs(st) {
        let db = st
            .data_home
            .join("profiles")
            .join(&profile)
            .join("state.db");
        if !db.is_file() {
            continue;
        }
        let Some((text, at)) = newest_reply(&db, st.store.get_bot_session(&profile)) else {
            continue;
        };
        if !primed {
            st.store.set_push_watch(&profile, at);
            continue;
        }
        announce(st, &profile, &text, at).await;
    }
    Some(())
}

fn profile_dirs(st: &AppState) -> Vec<String> {
    let root = st.data_home.join("profiles");
    let mut names: Vec<String> = std::fs::read_dir(&root)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|name| crate::parity_gaps::valid_profile(name))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// The newest assistant message of the conversation the app opens: the shared pointer when there
/// is one, else the newest reply in the profile. Read-only, bounded, best-effort — a locked or
/// missing database loses this bot's banner and nothing else.
fn newest_reply(db: &std::path::Path, pointer: Option<String>) -> Option<(String, f64)> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(400));
    let query = |session: Option<&str>| -> Option<(String, f64)> {
        let sql = if session.is_some() {
            "SELECT content, timestamp FROM messages WHERE session_id = ?1 AND role = 'assistant' \
             AND content IS NOT NULL AND length(trim(content)) > 0 \
             AND upper(trim(content)) NOT IN ('[SILENT]', 'NO_REPLY') \
             ORDER BY timestamp DESC, id DESC LIMIT 1"
        } else {
            "SELECT content, timestamp FROM messages WHERE role = 'assistant' \
             AND content IS NOT NULL AND length(trim(content)) > 0 \
             AND upper(trim(content)) NOT IN ('[SILENT]', 'NO_REPLY') \
             ORDER BY timestamp DESC, id DESC LIMIT 1"
        };
        let mut stmt = conn.prepare(sql).ok()?;
        let mut rows = match session {
            Some(id) => stmt.query([id]).ok()?,
            None => stmt.query([]).ok()?,
        };
        let row = rows.next().ok().flatten()?;
        let content: String = row.get(0).ok()?;
        let at: f64 = row.get(1).ok()?;
        Some((content, at))
    };
    if pointer.is_some() {
        if let Some(found) = query(pointer.as_deref()) {
            return Some(found);
        }
    }
    query(None)
}

// ---- text ------------------------------------------------------------------------------

/// Bounded text with one trailing ellipsis when cut; character-based so Unicode/emoji survive.
fn clip(text: &str, limit: usize) -> String {
    let bound = limit.max(1);
    if text.chars().count() <= bound {
        return text.to_string();
    }
    let mut out: String = text.chars().take(bound - 1).collect();
    out.push('…');
    out
}

/// Readable Markdown -> plain text for a notification body. Keeps words, list items, link labels,
/// code content, emoji and paragraph breaks; strips syntax markers/fences/URLs.
fn plain(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    let mut in_fence = false;
    for raw_line in normalized.split('\n') {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence && is_table_divider(trimmed) {
            continue;
        }
        let mut line = trimmed.to_string();
        if !in_fence {
            line = strip_block_markers(&line);
        }
        let inline = inline_plain(&line);
        let collapsed = inline.split_whitespace().collect::<Vec<_>>().join(" ");
        lines.push(collapsed);
    }
    let mut out: Vec<String> = Vec::new();
    let mut blank = false;
    for line in lines {
        if line.is_empty() {
            if !out.is_empty() && !blank {
                out.push(String::new());
            }
            blank = true;
        } else {
            out.push(line);
            blank = false;
        }
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    clip(&out.join("\n"), MAX_BODY_CHARS)
}

fn is_table_divider(line: &str) -> bool {
    line.contains('|')
        && line.contains('-')
        && line.chars().all(|c| matches!(c, '-' | ':' | '|' | ' '))
}

fn strip_block_markers(line: &str) -> String {
    let mut out = line.trim_start();
    out = out.trim_start_matches('#').trim_start();
    while let Some(rest) = out.strip_prefix('>') {
        out = rest.trim_start();
    }
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = out.strip_prefix(marker) {
            return format!("• {}", rest.trim_start());
        }
    }
    let digits: String = out.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        let rest = &out[digits.len()..];
        for sep in [". ", ") "] {
            if let Some(after) = rest.strip_prefix(sep) {
                return format!("• {}", after.trim_start());
            }
        }
    }
    out.replace('|', " ")
}

fn inline_plain(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '[' {
            if let Some((label, end)) = bracket_label(&chars, i + 1) {
                if !label.trim().is_empty() {
                    out.push_str("Attachment: ");
                    out.push_str(label.trim());
                }
                i = end;
                continue;
            }
        }
        if chars[i] == '[' {
            if let Some((label, end)) = bracket_label(&chars, i) {
                out.push_str(&label);
                i = end;
                continue;
            }
        }
        if chars[i] == '`' {
            i += 1;
            continue;
        }
        if i + 1 < chars.len() && ((chars[i] == '*' && chars[i + 1] == '*')
            || (chars[i] == '_' && chars[i + 1] == '_')
            || (chars[i] == '~' && chars[i + 1] == '~')) {
            i += 2;
            continue;
        }
        if chars[i] == '<' {
            if let Some(close) = chars[i..].iter().position(|c| *c == '>') {
                i += close + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

fn bracket_label(chars: &[char], start: usize) -> Option<(String, usize)> {
    if chars.get(start) != Some(&'[') {
        return None;
    }
    let close = chars[start + 1..].iter().position(|c| *c == ']')? + start + 1;
    let label: String = chars[start + 1..close].iter().collect();
    if chars.get(close + 1) == Some(&'(') {
        let url_end = chars[close + 2..].iter().position(|c| *c == ')')? + close + 2;
        let url: String = chars[close + 2..url_end].iter().collect();
        if url.trim().starts_with("http") || url.trim().starts_with('/') || url.contains('.') {
            return Some((label, url_end + 1));
        }
    }
    Some((label, close + 1))
}

fn capitalize(profile: &str) -> String {
    let mut chars = profile.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// A device id in a log line: enough to correlate, not the whole identifier.
fn short(value: &str) -> String {
    if value.len() > 8 {
        format!("{}…", &value[..8])
    } else {
        value.to_string()
    }
}

// ---- tests ----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bark_urls_split_into_server_and_key() {
        assert_eq!(
            split_bark_url("http://10.1.2.3:8081/AbCdEf123").unwrap(),
            ("http://10.1.2.3:8081".to_string(), "AbCdEf123".to_string())
        );
        assert_eq!(
            split_bark_url("https://bark.example.com/K-1_x").unwrap(),
            ("https://bark.example.com".to_string(), "K-1_x".to_string())
        );
        // The prefilled example Bark's copy button can return: the key is the FIRST segment.
        assert_eq!(
            split_bark_url("http://h:8080/KEY/title/body").unwrap().1,
            "KEY".to_string()
        );
    }

    #[test]
    fn bark_destinations_reject_non_public_addresses_by_default() {
        for address in ["127.0.0.1", "10.0.0.1", "169.254.1.1", "100.64.0.1", "192.0.2.1", "198.19.0.1", "::1", "fc00::1", "fe80::1", "::ffff:10.0.0.1"] {
            let ip = address.parse::<IpAddr>().unwrap();
            assert!(!public_ip(ip), "{address} must not be public");
        }
        for address in ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"] {
            let ip = address.parse::<IpAddr>().unwrap();
            assert!(public_ip(ip), "{address} should be public");
        }
    }

    #[test]
    fn a_typo_is_refused_rather_than_half_registered() {
        assert!(split_bark_url("").is_err());
        assert!(split_bark_url("http://host/").is_err());
        assert!(split_bark_url("http://host").is_err());
        assert!(split_bark_url("ftp://host/KEY").is_err());
        assert!(split_bark_url("host:8080/KEY").is_err());
        assert!(split_bark_url(&format!("http://h/{}", "k".repeat(200))).is_err());
    }

    #[test]
    fn a_reply_preview_is_readable_markdown_stripped_text() {
        assert_eq!(plain("## **Done**\nrest"), "Done\nrest");
        assert_eq!(plain("\n\n  `code` and text  \nmore"), "code and text\nmore");
        assert_eq!(plain("   "), "");
        let linked = plain("See [the report](https://example.com/r) and **all** checks ✅");
        assert_eq!(linked, "See the report and all checks ✅");
        assert!(!linked.contains("https://"));
        let list = plain("- one item\n- two items\n\n```swift\nprint(\"hi 🌍\")\n```");
        assert!(list.contains("• one item"));
        assert!(list.contains("print(\"hi 🌍\")"));
        assert!(!list.contains("```"));
        assert_eq!(plain(&"x".repeat(2000)).chars().count(), MAX_BODY_CHARS);
        assert!(plain(&"x".repeat(2000)).ends_with('…'));
    }

    #[test]
    fn retry_backoff_is_bounded_and_grows() {
        let first = retry_delay(1);
        let later = retry_delay(5);
        assert!((10.0..15.0).contains(&first), "first delay {first}");
        assert!(later >= first);
        assert!(later <= 305.0, "backoff must stay bounded: {later}");
        assert_eq!(MAX_RETRY_ATTEMPTS, 6);
    }
}
