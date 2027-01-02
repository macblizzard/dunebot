//! The bot's **Chromium**, baked into the `full` image and driven over CDP by this daemon.
//!
//! This is not `browser.rs`. That module is the sign-in extension's socket on `DUNED_BROWSER_PORT`:
//! a browser the *owner* is using, filled by a card. This module is the browser on the bot's own
//! screen — the one a bot opens when a plain fetch is blocked, reads, clicks and types in — and it is
//! the host's, from process to pixels:
//!
//! ```text
//! GET  /v1/bots/{bot}/browser              status: running, targets, window, blocker
//! POST /v1/bots/{bot}/browser/navigate     {url}                      -> {url, title, readyState}
//! POST /v1/bots/{bot}/browser/screenshot                               -> {dataUrl, width, height}
//! POST /v1/bots/{bot}/browser/click        {x, y, button?}            -> {clicked, viewport}
//! POST /v1/bots/{bot}/browser/type         {text}                     -> {typed}
//! POST /v1/bots/{bot}/browser/keys         {combo}                    -> {combo, events}
//! POST /v1/bots/{bot}/browser/eval         {expression}               -> {value}
//! GET  /v1/bots/{bot}/browser/tabs                                    -> {tabs}
//! POST /v1/bots/{bot}/browser/fill         {selector|role, item, field} -> {filled, item, field}
//! ```
//!
//! Every route is device-authenticated exactly like the rest of `/v1` (`require_device`), and the
//! Chromium it drives listens on **loopback only** (`--remote-debugging-address=127.0.0.1`, and no
//! route ever returns that port to anyone but this host's own caller). Nothing publishes a port: the
//! browser is reachable through this daemon and through nothing else.
//!
//! ## The profile, and why it looks like a person's
//!
//! One profile per bot (`<state>/display/<profile>.browser`), so a login in one bot's browser is not
//! another bot's. The window is a real windowed Chromium on a real X screen — not `--headless` — with
//! `--disable-blink-features=AutomationControlled`, the host's locale and timezone, and a
//! `Page.addScriptToEvaluateOnNewDocument` shim that removes the simplest headless tells
//! (`navigator.webdriver`, an empty `plugins`, a missing `chrome.runtime`).
//!
//! **What that does and does not do** is in `docs/BOT-COMPUTER.md` and stated in the bundled skill: it
//! makes this browser look like the ordinary desktop browser it is, for sites that merely check
//! `navigator.webdriver`. It does **not** defeat a commercial anti-bot service (Cloudflare, DataDome,
//! PerimeterX) that fingerprints TLS, canvas, fonts or behaviour, and it is not meant to: a site's own
//! terms still apply to what a bot does here. Presenting a normal browser honestly is the point;
//! pretending to be undetectable would be a claim this code cannot keep.
//!
//! ## Secrets never pass through this module
//!
//! `POST …/browser/fill` takes a **vault reference**, not a value: `{selector|role, item, field}`.
//! This daemon resolves it in `secrets.rs` — the same store the Vault pane lists — focuses the field
//! over CDP, and types it with `Input.insertText`. The value is not in the request, not in the
//! response, not in the audit line, and never in a message to a model. The refusal names the item and
//! the field and nothing else.
//!
//! A screenshot *can* show what a site renders in clear text, and this module does not redact pixels —
//! silently blurring a form would be a lie about what the screen shows. So the rule is the other way
//! round: **screenshot before you fill, never after**, and do not read a field's value back. The
//! `eval` route enforces the second half narrowly: for five minutes after a fill it refuses an
//! expression that reads `.value`. That is a guard, not a sandbox, and the docs say so.

use crate::cdp;
use crate::desktop;
use crate::display_host::Backend;
use crate::routes::{require_device, AppState};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type Fail = (StatusCode, Json<Value>);

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({ "detail": msg.into() })))
}

/// The one binary this module needs. Missing it is the whole of "this host has no browser".
pub const BINARIES: [&str; 1] = ["chromium"];

/// Debugging ports are tried in this window. Loopback only, and never published: a port is not a
/// feature of this host's API, it is how this process talks to its own browser.
const CDP_PORT_BASE: u16 = 9222;
const CDP_PORT_SPAN: u16 = 60;
const START_TIMEOUT: Duration = Duration::from_secs(25);
/// How long a fill keeps `eval` from reading a field's value back (see the module note).
const FILL_GUARD: Duration = Duration::from_secs(300);

/// The shim installed in every new document of this browser.
///
/// It is deliberately small and readable: each line removes one *documented* headless tell, and none
/// of them pretends to be a fingerprint-spoofing framework. `%LANG%` is replaced with the host's
/// locale. Nothing here changes what the page can do; it changes what the page is told about the
/// browser it is running in, to the values a normal desktop Chromium would report.
const STEALTH_JS: &str = r#"(() => {
  try { Object.defineProperty(Navigator.prototype, 'webdriver', { get: () => false }); } catch (e) {}
  try { Object.defineProperty(Navigator.prototype, 'languages', { get: () => ['%LANG%', 'en'] }); } catch (e) {}
  try {
    Object.defineProperty(Navigator.prototype, 'plugins', {
      get: () => [{ name: 'PDF Viewer' }, { name: 'Chrome PDF Viewer' }, { name: 'Chromium PDF Viewer' }],
    });
  } catch (e) {}
  try {
    Object.defineProperty(Navigator.prototype, 'mimeTypes', {
      get: () => [{ type: 'application/pdf' }],
    });
  } catch (e) {}
  try {
    if (!window.chrome) { window.chrome = {}; }
    if (!window.chrome.runtime) { window.chrome.runtime = {}; }
  } catch (e) {}
  try {
    const query = navigator.permissions && navigator.permissions.query;
    if (query) {
      navigator.permissions.query = (parameters) =>
        parameters && parameters.name === 'notifications'
          ? Promise.resolve({ state: Notification.permission })
          : query.call(navigator.permissions, parameters);
    }
  } catch (e) {}
})();"#;

fn lookup(name: &str) -> Option<PathBuf> {
    crate::display_host::lookup(name)
}

/// Which of [`BINARIES`] is absent.
pub fn missing() -> Vec<String> {
    BINARIES.iter().filter(|name| lookup(name).is_none()).map(|name| name.to_string()).collect()
}

/// The refusal, in one sentence: what is missing, and the command that installs it.
pub fn refusal(absent: &[String]) -> String {
    let what = if absent.is_empty() { "chromium".to_string() } else { absent.join(" and ") };
    format!(
        "this host has no browser: {what} is not installed — install it (`apk add chromium` on Alpine, \
         `apt-get install chromium` on Debian) and restart duned"
    )
}

// ---- the running browser -----------------------------------------------------------------------

/// One live Chromium: the process, the port it debugged on, and the screen it draws on.
#[derive(Clone, Debug)]
pub struct Running {
    pub pid: u32,
    pub cdp_port: u16,
    pub profile: String,
    pub profile_dir: PathBuf,
    pub display: u16,
    pub window: (u16, u16),
    pub started: u64,
    /// Whether the identity shim and the emulation overrides were installed. Best effort: a browser
    /// that is running but unprepared is still drivable, and saying so is more useful than hiding it.
    pub prepared: bool,
    /// The sign-in extension this process was launched with, and where it was staged. `None` means
    /// the launch carried no `--load-extension`: a browser already running from before the image
    /// shipped one, or a host with no extension installed.
    pub extension_version: Option<String>,
    pub extension_dir: Option<String>,
}

fn browsers() -> &'static Mutex<HashMap<String, Running>> {
    static BROWSERS: OnceLock<Mutex<HashMap<String, Running>>> = OnceLock::new();
    BROWSERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn state_dir(home: &FsPath) -> PathBuf {
    home.join("display").join("browser")
}

fn state_file(home: &FsPath, profile: &str) -> PathBuf {
    state_dir(home).join(format!("{profile}.json"))
}

fn persist(home: &FsPath, running: &Running) {
    let _ = std::fs::create_dir_all(state_dir(home));
    let document = json!({
        "profile": running.profile,
        "pid": running.pid,
        "cdp_port": running.cdp_port,
        "display": running.display,
        "window": [running.window.0, running.window.1],
        "profile_dir": running.profile_dir.display().to_string(),
        "started": running.started,
        "prepared": running.prepared,
        "extension_version": running.extension_version,
        "extension_dir": running.extension_dir,
    });
    let path = state_file(home, &running.profile);
    let temporary = path.with_extension("json.tmp");
    if std::fs::write(&temporary, document.to_string()).is_ok() {
        let _ = std::fs::rename(&temporary, &path);
    }
}

fn read_state(home: &FsPath, profile: &str) -> Option<Running> {
    let text = std::fs::read_to_string(state_file(home, profile)).ok()?;
    let document: Value = serde_json::from_str(&text).ok()?;
    let window = document.get("window")?.as_array()?;
    Some(Running {
        pid: document.get("pid")?.as_u64()? as u32,
        cdp_port: document.get("cdp_port")?.as_u64()? as u16,
        profile: profile.to_string(),
        profile_dir: PathBuf::from(document.get("profile_dir")?.as_str()?),
        display: document.get("display")?.as_u64()? as u16,
        window: (window.first()?.as_u64()? as u16, window.get(1)?.as_u64()? as u16),
        started: document.get("started").and_then(Value::as_u64).unwrap_or(0),
        prepared: document.get("prepared").and_then(Value::as_bool).unwrap_or(false),
        extension_version: document
            .get("extension_version")
            .and_then(Value::as_str)
            .map(str::to_string),
        extension_dir: document
            .get("extension_dir")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

fn alive(pid: u32) -> bool {
    pid > 1 && unsafe { libc::kill(pid as i32, 0) } == 0
}

/// The browser for this bot: live, adopted from disk after a restart, or `None`.
fn current(home: &FsPath, profile: &str) -> Option<Running> {
    let known = browsers().lock().unwrap().get(profile).cloned();
    if let Some(running) = known {
        if alive(running.pid) && cdp::alive(running.cdp_port) {
            return Some(running);
        }
        browsers().lock().unwrap().remove(profile);
    }
    let persisted = read_state(home, profile)?;
    if alive(persisted.pid) && cdp::alive(persisted.cdp_port) {
        browsers().lock().unwrap().insert(profile.to_string(), persisted.clone());
        return Some(persisted);
    }
    None
}

fn free_port() -> Option<u16> {
    (0..CDP_PORT_SPAN).find_map(|offset| {
        let port = CDP_PORT_BASE + offset;
        std::net::TcpListener::bind(("127.0.0.1", port)).ok().map(|_| port)
    })
}

/// `1440x900` -> a browser window inset from the screen edges, so the panel stays visible and the
/// frame the owner sees is a desktop with a browser on it rather than a browser with no desktop.
fn window_for(geometry: &str) -> (u16, u16) {
    if let Ok(raw) = std::env::var("DUNE_BROWSER_WINDOW") {
        let raw = raw.trim().to_string();
        if let Some((w, h)) = raw.split_once('x').or_else(|| raw.split_once('X')) {
            if let (Ok(w), Ok(h)) = (w.trim().parse::<u16>(), h.trim().parse::<u16>()) {
                if w >= 320 && h >= 240 {
                    return (w, h);
                }
            }
        }
    }
    let (width, height) = geometry
        .split_once('x')
        .or_else(|| geometry.split_once('X'))
        .and_then(|(w, h)| Some((w.trim().parse::<u16>().ok()?, h.trim().parse::<u16>().ok()?)))
        .unwrap_or((1440, 900));
    (width.saturating_sub(280).max(800), height.saturating_sub(180).max(600))
}

/// `de_DE.UTF-8` -> `de-DE`; the locale a desktop browser would present.
pub fn locale() -> String {
    let raw = std::env::var("DUNE_BROWSER_LOCALE")
        .ok()
        .or_else(|| std::env::var("LC_ALL").ok())
        .or_else(|| std::env::var("LANG").ok())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "en-US.UTF-8".to_string());
    let base = raw.split('.').next().unwrap_or("en-US").trim().to_string();
    if base.is_empty() || base == "C" || base == "POSIX" {
        return "en-US".to_string();
    }
    base.replace('_', "-")
}

/// The host's own timezone, so a page sees the wall clock the machine keeps. Never a made-up one:
/// a browser claiming `America/New_York` on a Berlin host is one more lie a site can catch.
pub fn timezone() -> String {
    if let Ok(explicit) = std::env::var("DUNE_BROWSER_TIMEZONE") {
        let explicit = explicit.trim().to_string();
        if !explicit.is_empty() {
            return explicit;
        }
    }
    for candidate in ["/etc/timezone", "/var/db/timezone/zoneinfo/+VERSION"] {
        if let Ok(text) = std::fs::read_to_string(candidate) {
            let first = text.lines().next().unwrap_or_default().trim().to_string();
            if !first.is_empty() && !first.contains("TZif") {
                return first;
            }
        }
    }
    if let Ok(link) = std::fs::read_link("/etc/localtime") {
        if let Some(parts) = link.to_str().and_then(|path| path.split("zoneinfo/").nth(1)) {
            return parts.to_string();
        }
    }
    "UTC".to_string()
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn log_file(home: &FsPath, profile: &str) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(home.join("display"))?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(home.join("display").join(format!("{profile}.browser.log")))
}

/// Start this bot's Chromium on its own screen, or answer the one that is already running.
///
/// Idempotent, like `display_host::start`: the pane, the skill and a bot's own script all call this,
/// and the second caller must not open a second browser.
pub fn start(home: &FsPath, profile: &str) -> Result<Running, String> {
    if let Some(running) = current(home, profile) {
        return Ok(running);
    }
    let absent = missing();
    if !absent.is_empty() {
        return Err(refusal(&absent));
    }
    let Some((display, geometry)) = crate::display_host::screen_geometry(home, profile) else {
        return Err(format!(
            "{profile}'s screen is not running; POST /v1/display/start first"
        ));
    };
    let binary = lookup("chromium").expect("missing() was empty");
    let Some(port) = free_port() else {
        return Err(format!(
            "no free browser debugging port in {CDP_PORT_BASE}-{}: stop a leftover browser",
            CDP_PORT_BASE + CDP_PORT_SPAN - 1
        ));
    };
    let became = desktop::prepare(home, profile)?;
    let profile_dir = state_dir(home).join(format!("{profile}.profile"));
    std::fs::create_dir_all(&profile_dir)
        .map_err(|e| format!("cannot create the browser profile {}: {e}", profile_dir.display()))?;
    let window = window_for(&geometry);
    let locale = locale();

    let log = log_file(home, profile).map_err(|e| format!("cannot open the browser log: {e}"))?;
    let errors = log.try_clone().map_err(|e| format!("cannot open the browser log: {e}"))?;
    // The sign-in extension: copied under the state dir with this host's port in its dial line, and
    // loaded by this launch. A host with none installed starts a browser without it — the status
    // route says `installed: false` rather than a browser quietly lacking half its job.
    let extension = match crate::browser_extension::stage(home, crate::browser::port()) {
        Ok(staged) => staged,
        Err(why) => {
            eprintln!("browser: {profile}: sign-in extension not staged: {why}");
            None
        }
    };
    if let Some(staged) = &extension {
        if !staged.port_written {
            eprintln!(
                "browser: {profile}: the sign-in extension's dial line was not found, so it will \
                 call whatever port its source names"
            );
        }
    }
    let mut command = std::process::Command::new(&binary);
    command
        .arg(format!("--user-data-dir={}", profile_dir.display()))
        .arg(format!("--remote-debugging-port={port}"))
        // Belt and braces: the debugging server is loopback by default, and the explicit address is
        // what makes that a property of this file rather than of a Chromium release note.
        .arg("--remote-debugging-address=127.0.0.1")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-dev-shm-usage")
        .arg("--disable-blink-features=AutomationControlled")
        .arg("--password-store=basic")
        .arg("--disable-session-crashed-bubble")
        .arg("--disable-features=Translate,MediaRouter,OptimizationHints")
        // The container is the sandbox here: the image's user is unprivileged (65532) and has no
        // user namespace of its own, so Chromium's own sandbox cannot start inside it.
        .arg("--no-sandbox")
        .arg("--disable-gpu")
        .arg(format!("--lang={locale}"))
        .arg(format!("--window-size={},{}", window.0, window.1))
        .arg("--window-position=60,40");
    // The sign-in extension, loaded by construction: without these two flags an installed extension
    // is inert, which is exactly how a login card ended up with no browser to fill.
    if let Some(staged) = &extension {
        command.args(crate::browser_extension::launch_flags(staged));
    }
    command
        .arg(format!("file://{}", became.start_page.display()))
        .env("DISPLAY", format!(":{display}"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log))
        .stderr(std::process::Stdio::from(errors));
    let child = command
        .spawn()
        .map_err(|e| format!("cannot start chromium ({}): {e}", binary.display()))?;
    let pid = crate::reaper::detach(child);

    let deadline = Instant::now() + START_TIMEOUT;
    while Instant::now() < deadline {
        if cdp::alive(port) {
            let mut running = Running {
                pid,
                cdp_port: port,
                profile: profile.to_string(),
                profile_dir,
                display,
                window,
                started: now(),
                prepared: false,
                extension_version: extension.as_ref().map(|staged| staged.version.clone()),
                extension_dir: extension
                    .as_ref()
                    .map(|staged| staged.dir.display().to_string()),
            };
            // Best effort: a browser that refused the shim is still a browser, and the status route
            // says `prepared: false` rather than pretending.
            match prepare(&mut running, &locale) {
                Ok(()) => running.prepared = true,
                Err(why) => eprintln!("browser: {profile}: identity shim not installed: {why}"),
            }
            persist(home, &running);
            browsers().lock().unwrap().insert(profile.to_string(), running.clone());
            return Ok(running);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let _ = std::process::Command::new("kill").arg(pid.to_string()).output();
    Err(format!(
        "chromium started on :{display} but its debugging port never answered on 127.0.0.1:{port} — \
         see {}",
        home.join("display").join(format!("{profile}.browser.log")).display()
    ))
}

/// Install the identity shim and the emulation overrides, then open the start page through them.
fn prepare(running: &mut Running, locale: &str) -> Result<(), String> {
    let target = cdp::page(running.cdp_port)?;
    let mut page = cdp::Page::open_path(running.cdp_port, &target.ws_path)?;
    page.call("Page.enable", json!({}))?;
    page.call(
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": STEALTH_JS.replace("%LANG%", locale) }),
    )?;
    page.call(
        "Emulation.setTimezoneOverride",
        json!({ "timezoneId": timezone() }),
    )?;
    page.call("Emulation.setLocaleOverride", json!({ "locale": locale }))?;
    // The UA comes from the browser itself (`Browser.getVersion`), so it is the version actually
    // running — an override that only strips "Headless" would be needed on a headless build, and this
    // is not one.
    if let Ok(version) = cdp::version(running.cdp_port) {
        if let Some(ua) = version.get("User-Agent").and_then(Value::as_str) {
            if ua.contains("Headless") {
                let clean = ua.replace("Headless", "");
                let _ = page.call(
                    "Emulation.setUserAgentOverride",
                    json!({ "userAgent": clean, "acceptLanguage": locale, "platform": "Linux x86_64" }),
                );
            }
        }
    }
    Ok(())
}

/// `POST /v1/display/stop` also ends the browser (the X server dies under it either way, this just
/// leaves nothing behind).
pub fn stop(profile: &str) {
    if let Some(running) = browsers().lock().unwrap().remove(profile) {
        crate::display_host::terminate(running.pid);
    }
}

// ---- one operation at a time, over a fresh page socket -----------------------------------------

fn page_for(profile: &str, home: &FsPath) -> Result<(Running, cdp::Page), String> {
    let running = current(home, profile).ok_or_else(|| {
        format!("{profile}'s browser is not running; POST /v1/bots/{profile}/browser/navigate starts it")
    })?;
    let target = cdp::page(running.cdp_port)?;
    let page = cdp::Page::open_path(running.cdp_port, &target.ws_path)?;
    Ok((running, page))
}

/// `POST …/browser/navigate`: go to `url`, wait for the load, and answer with what the page became.
pub fn navigate(home: &FsPath, profile: &str, url: &str) -> Result<Value, String> {
    let url = allowed_url(home, profile, url)?;
    let (running, mut page) = page_for(profile, home)?;
    let result = page.call("Page.navigate", json!({ "url": url }))?;
    if let Some(error) = result.get("errorText").and_then(Value::as_str) {
        return Err(format!("the page refused to load: {error}"));
    }
    let ready = wait_for_load(&mut page, Duration::from_secs(15))?;
    let title = page.eval("document.title").unwrap_or_else(|_| json!(""));
    let href = page.eval("location.href").unwrap_or_else(|_| json!(url));
    Ok(json!({
        "url": href,
        "title": title,
        "readyState": ready,
        "targetId": result.get("frameId").cloned().unwrap_or(Value::Null),
        "window": { "width": running.window.0, "height": running.window.1 },
    }))
}

/// Only real navigations: a `javascript:` URL would be an `eval` with no guard around it, and a
/// `file:` outside this bot's own desktop directory would read the host's disk.
fn allowed_url(home: &FsPath, profile: &str, raw: &str) -> Result<String, String> {
    let url = raw.trim();
    if url.is_empty() {
        return Err("`url` was empty".to_string());
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower == "about:blank" {
        return Ok(url.to_string());
    }
    if url.get(..7).map(|prefix| prefix.eq_ignore_ascii_case("file://")).unwrap_or(false) {
        let rest = &url[7..];
        let allowed = desktop::dir(home, profile)
            .canonicalize()
            .unwrap_or_else(|_| desktop::dir(home, profile));
        let requested = PathBuf::from(rest);
        let resolved = requested.canonicalize().unwrap_or(requested.clone());
        if resolved.starts_with(&allowed) {
            return Ok(url.to_string());
        }
        return Err(format!(
            "`file:` URLs may only read this bot's own desktop directory ({}), not {}",
            allowed.display(),
            requested.display()
        ));
    }
    Err(format!(
        "`{url}` is not a page address: use http, https, about:blank, or a file inside the bot's \
         desktop directory"
    ))
}

fn wait_for_load(page: &mut cdp::Page, limit: Duration) -> Result<String, String> {
    let deadline = Instant::now() + limit;
    loop {
        let state = page
            .eval("document.readyState")
            .unwrap_or_else(|_| json!("loading"));
        let state = state.as_str().unwrap_or("loading").to_string();
        if state == "complete" {
            return Ok(state);
        }
        if Instant::now() >= deadline {
            // A page that never finishes (a stream, an analytics beacon) is not a failure: say which
            // state it reached and let the caller look at a screenshot.
            return Ok(state);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// `GET …/browser/tabs`.
pub fn tabs(port: u16) -> Result<Value, String> {
    let list = cdp::targets(port)?;
    Ok(json!({
        "tabs": list
            .iter()
            .map(|target| json!({
                "id": target.id,
                "type": target.kind,
                "title": target.title,
                "url": target.url,
            }))
            .collect::<Vec<_>>()
    }))
}

/// `POST …/browser/screenshot`: the viewport as a PNG data URL, with the size the image itself says.
pub fn screenshot(home: &FsPath, profile: &str) -> Result<Value, String> {
    let (_running, mut page) = page_for(profile, home)?;
    let (png, width, height) = page.screenshot()?;
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &png);
    Ok(json!({
        "dataUrl": format!("data:image/png;base64,{encoded}"),
        "width": width,
        "height": height,
        "bytes": png.len(),
    }))
}

/// `POST …/browser/click`: one press and release at a viewport point.
pub fn click(home: &FsPath, profile: &str, x: i64, y: i64, button: &str) -> Result<Value, String> {
    let name = match button.trim().to_ascii_lowercase().as_str() {
        "" | "left" | "1" => "left",
        "middle" | "2" => "middle",
        "right" | "3" => "right",
        other => return Err(format!("`{other}` is not a button: use left, middle or right")),
    };
    if x < 0 || y < 0 {
        return Err(format!("({x}, {y}) is outside the page: coordinates start at 0, 0"));
    }
    let (_running, mut page) = page_for(profile, home)?;
    let metrics = page.call("Page.getLayoutMetrics", json!({}))?;
    let view = metrics
        .get("cssLayoutViewport")
        .or_else(|| metrics.get("layoutViewport"))
        .cloned()
        .unwrap_or(Value::Null);
    let width = view.get("clientWidth").and_then(Value::as_i64).unwrap_or(0);
    let height = view.get("clientHeight").and_then(Value::as_i64).unwrap_or(0);
    if width > 0 && height > 0 && (x >= width || y >= height) {
        return Err(format!("({x}, {y}) is outside the {width}×{height} page"));
    }
    let buttons = match name {
        "left" => 1,
        "right" => 2,
        _ => 4,
    };
    page.call(
        "Input.dispatchMouseEvent",
        json!({ "type": "mouseMoved", "x": x, "y": y, "button": "none", "buttons": 0 }),
    )?;
    page.call(
        "Input.dispatchMouseEvent",
        json!({ "type": "mousePressed", "x": x, "y": y, "button": name, "buttons": buttons, "clickCount": 1 }),
    )?;
    page.call(
        "Input.dispatchMouseEvent",
        json!({ "type": "mouseReleased", "x": x, "y": y, "button": name, "buttons": 0, "clickCount": 1 }),
    )?;
    Ok(json!({
        "clicked": { "x": x, "y": y, "button": name },
        "viewport": { "width": width, "height": height },
    }))
}

/// `POST …/browser/type`: text into whatever has focus, as one input event.
///
/// `Input.insertText` is what a paste is, minus the clipboard: it fires `input`, it reaches
/// `contenteditable`, and it carries no key events — so a page's shortcut handler does not see a
/// keystroke the caller did not send. `keys` is the route for keystrokes.
pub fn type_text(home: &FsPath, profile: &str, text: &str) -> Result<Value, String> {
    if text.is_empty() {
        return Err("`text` was empty: send the characters to type".to_string());
    }
    let (_running, mut page) = page_for(profile, home)?;
    page.call("Input.insertText", json!({ "text": text }))?;
    let focused = page
        .eval("(() => { const el = document.activeElement; return el ? { tag: el.tagName, name: el.getAttribute('name') || '' } : null; })()")
        .unwrap_or(Value::Null);
    Ok(json!({ "typed": text.chars().count(), "focused": focused }))
}

/// `POST …/browser/keys`: one keystroke combo, e.g. `ctrl+l`, `Enter`, `shift+Tab`.
pub fn keys(home: &FsPath, profile: &str, combo: &str) -> Result<Value, String> {
    let events = cdp::key_events(combo)?;
    let (_running, mut page) = page_for(profile, home)?;
    for event in &events {
        page.call("Input.dispatchKeyEvent", event.clone())?;
    }
    Ok(json!({ "combo": combo, "events": events.len() }))
}

// ---- eval, and the one thing it will not read back --------------------------------------------

/// When this bot last had a value filled by the host. Used by the `eval` guard below.
fn last_fills() -> &'static Mutex<HashMap<String, Instant>> {
    static FILLS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    FILLS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn recently_filled(profile: &str) -> bool {
    let mut fills = last_fills().lock().unwrap();
    match fills.get(profile) {
        Some(at) => {
            if at.elapsed() < FILL_GUARD {
                true
            } else {
                fills.remove(profile);
                false
            }
        }
        None => false,
    }
}

/// Does this expression read a form field's value? The guard is deliberately about the *shape* of the
/// expression, because the thing it protects cannot be named: the host does not know which selector a
/// page's password box ended up behind.
fn reads_a_field_value(expression: &str) -> bool {
    let squeezed: String = expression.chars().filter(|c| !c.is_whitespace()).collect();
    squeezed.contains(".value")
        || squeezed.contains("[\"value\"]")
        || squeezed.contains("['value']")
        || squeezed.contains("getAttribute(\"value\")")
        || squeezed.contains("getAttribute('value')")
        || squeezed.contains(".defaultValue")
}

/// `POST …/browser/eval`: a JSON value from the page.
pub fn eval(home: &FsPath, profile: &str, expression: &str) -> Result<Value, String> {
    if expression.trim().is_empty() {
        return Err("`expression` was empty".to_string());
    }
    if recently_filled(profile) && reads_a_field_value(expression) {
        return Err(
            "this page had a value filled by the host in the last five minutes, so expressions that \
             read a field's value are refused: the secret must not reach the bot. Read the page's \
             text instead (document.body.innerText), or ask the owner for a new fill"
                .to_string(),
        );
    }
    let (_running, mut page) = page_for(profile, home)?;
    page.eval(expression)
}

// ---- fill from the vault ------------------------------------------------------------------------

/// The JS that finds and focuses the field, without touching a value.
///
/// A `selector` is passed through `serde_json` so it is a JSON string literal inside the expression:
/// a selector can contain quotes and brackets, and string-building it by hand is how a selector
/// becomes an injection. When no selector is given, a **role** is resolved by the same rules a browser
/// autofill uses (`type=password`, `autocomplete=username`, `type=email`, `one-time-code`).
fn focus_js(selector: Option<&str>, role: Option<&str>) -> Result<String, String> {
    let query = match (selector, role) {
        (Some(selector), _) => {
            if selector.trim().is_empty() {
                return Err("`selector` was empty".to_string());
            }
            format!("document.querySelector({})", serde_json::to_string(selector).unwrap())
        }
        (None, Some(role)) => match role.trim().to_ascii_lowercase().as_str() {
            "username" | "email" | "user" => "document.querySelector(\
                 'input[autocomplete=\"username\"], input[type=\"email\"], input[name*=\"user\" i], \
                 input[id*=\"user\" i], input[name*=\"email\" i], input[id*=\"email\" i]')"
                .to_string(),
            "password" | "pass" => {
                "document.querySelector('input[type=\"password\"]')".to_string()
            }
            "otp" | "code" | "one-time-code" | "onetimecode" => "document.querySelector(\
                 'input[autocomplete=\"one-time-code\"], input[inputmode=\"numeric\"], \
                 input[name*=\"code\" i], input[name*=\"otp\" i]')"
                .to_string(),
            other => {
                return Err(format!(
                    "`{other}` is not a field role: use username, password, otp — or send a selector"
                ))
            }
        },
        (None, None) => {
            return Err("a fill needs `selector` or `role` to know which field to type into".to_string())
        }
    };
    Ok(format!(
        "(() => {{ const el = {query}; if (!el) return null; \
         if (el.focus) el.focus(); \
         try {{ if (el.select) el.select(); }} catch (e) {{}} \
         return {{ tag: el.tagName, name: el.getAttribute('name') || '', \
         type: el.getAttribute('type') || '', id: el.id || '' }}; }})()"
    ))
}

/// The secret named by `(item, field)`, or a refusal that names both and never a value.
///
/// `item` is a vault item (a site, usually) and `field` the field inside it, joined by the same
/// `secrets::name_for` every credential card uses — so `{item: "doctolib.de", field: "password"}`
/// resolves `doctolib.de/password`, the name the Vault pane shows. An `item` that already contains a
/// `/` is taken as the full name.
pub fn resolve_secret(st: &AppState, item: &str, field: &str) -> Result<String, String> {
    let item = item.trim();
    let field = field.trim();
    if item.is_empty() {
        return Err("`item` was empty: it is the vault item to read the value from".to_string());
    }
    let name = if item.contains('/') {
        item.to_string()
    } else {
        crate::secrets::name_for(item, field)
    };
    if !crate::secrets::valid_name(&name) {
        return Err(format!("`{item}` / `{field}` is not a vault name this host can hold"));
    }
    crate::secrets::get(st, &name).ok_or_else(|| {
        format!(
            "no stored secret named {name} — the item `{item}` has no field `{field}`; ask the owner \
             for a card that stores it (the bot never receives, types or prints the value)"
        )
    })
}

/// Focus the field, type the value, and answer a shape that could not carry it.
pub fn fill(
    home: &FsPath,
    profile: &str,
    selector: Option<&str>,
    role: Option<&str>,
    value: &str,
) -> Result<Value, String> {
    let js = focus_js(selector, role)?;
    let (_running, mut page) = page_for(profile, home)?;
    let target = page.eval(&js)?;
    if target.is_null() {
        let what = selector
            .map(|selector| format!("selector `{selector}`"))
            .or_else(|| role.map(|role| format!("role `{role}`")))
            .unwrap_or_else(|| "the field".to_string());
        return Err(format!("nothing matched {what} on this page — nothing was typed"));
    }
    page.call("Input.insertText", json!({ "text": value }))?;
    last_fills().lock().unwrap().insert(profile.to_string(), Instant::now());
    Ok(json!({
        "filled": true,
        // The field's identity, never its content. There is no member of this object a value fits in.
        "target": {
            "tag": target.get("tag").cloned().unwrap_or(Value::Null),
            "name": target.get("name").cloned().unwrap_or(Value::Null),
            "type": target.get("type").cloned().unwrap_or(Value::Null),
        },
        "valueReturned": false,
    }))
}

// ---- the routes -------------------------------------------------------------------------------

async fn blocking<T, F>(work: F) -> Result<T, Fail>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, format!("the browser task ended early: {e}")))
}

fn valid_profile(profile: &str) -> bool {
    !profile.is_empty()
        && profile.len() <= 64
        && profile.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Every browser route answers the same three refusals first, so no handler can forget one.
///
/// Returns the authenticated principal: `fill` audits it, and the audit line is the only place a
/// caller's identity is recorded.
fn gate(st: &AppState, headers: &HeaderMap, profile: &str) -> Result<String, Fail> {
    let device = require_device(st, headers)?;
    if !valid_profile(profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid profile"));
    }
    if st.display_backend != Backend::Host {
        return Err(bad(
            StatusCode::CONFLICT,
            "the bot browser runs on this host's own screen; this host serves the display from \
             another backend (engine or container), which has no browser for it",
        ));
    }
    Ok(device)
}

/// `GET /v1/bots/{profile}/browser`.
pub async fn status(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
) -> Result<Json<Value>, Fail> {
    gate(&st, &headers, &profile)?;
    let home = st.home.clone();
    let result = blocking(move || {
        let absent = missing();
        let running = current(&home, &profile);
        let installed = absent.is_empty() || running.is_some();
        let targets = running
            .as_ref()
            .and_then(|r| cdp::targets(r.cdp_port).ok())
            .map(|list| {
                list.iter()
                    .map(|target| {
                        json!({
                            "id": target.id,
                            "type": target.kind,
                            "title": target.title,
                            "url": target.url,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        json!({
            "bot": profile,
            "running": running.is_some(),
            "installed": installed,
            "blocker": if installed { Value::Null } else { json!(refusal(&absent)) },
            "port": running.as_ref().map(|r| r.cdp_port),
            "display": running.as_ref().map(|r| format!(":{}", r.display))
                .or_else(|| crate::display_host::screen_geometry(&home, &profile).map(|(d, _)| format!(":{d}"))),
            "window": running.as_ref().map(|r| json!({ "width": r.window.0, "height": r.window.1 })),
            "profileDir": running.as_ref().map(|r| r.profile_dir.display().to_string()),
            "prepared": running.as_ref().map(|r| r.prepared).unwrap_or(false),
            // A browser can be loaded with the extension while a *newer* image exists, and the two
            // facts differ after an update — so both are reported: what this process has, and what
            // the next start would have.
            "extension": {
                "running": {
                    "version": running.as_ref().and_then(|r| r.extension_version.clone()),
                    "dir": running.as_ref().and_then(|r| r.extension_dir.clone()),
                },
                "installed": crate::browser_extension::describe(&home, crate::browser::port()),
            },
            "targets": targets,
            "startPage": desktop::dir(&home, &profile).join("start.html").display().to_string(),
        })
    })
    .await?;
    Ok(Json(result))
}

/// `GET /v1/bots/{profile}/browser/tabs`.
pub async fn tab_list(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
) -> Result<Json<Value>, Fail> {
    gate(&st, &headers, &profile)?;
    let home = st.home.clone();
    let answer = blocking(move || {
        let running = current(&home, &profile).ok_or_else(|| {
            format!("{profile}'s browser is not running; POST /v1/bots/{profile}/browser/navigate starts it")
        })?;
        let mut value = tabs(running.cdp_port)?;
        value["bot"] = json!(profile);
        Ok::<Value, String>(value)
    })
    .await?;
    answer.map(Json).map_err(|e| bad(StatusCode::CONFLICT, e))
}

#[derive(Deserialize)]
pub struct NavigateBody {
    pub url: String,
    /// Start the browser if it is not up. Default true: a bot's first call should be `navigate`, and
    /// asking it to call a second route first is a step that only exists because of this host.
    #[serde(default = "yes")]
    pub start: bool,
}

fn yes() -> bool {
    true
}

/// `POST /v1/bots/{profile}/browser/navigate`.
pub async fn navigate_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Json(body): Json<NavigateBody>,
) -> Result<Json<Value>, Fail> {
    gate(&st, &headers, &profile)?;
    let home = st.home.clone();
    let url = body.url.clone();
    let start_first = body.start;
    let answer = blocking(move || {
        if start_first && current(&home, &profile).is_none() {
            start(&home, &profile)?;
        }
        let mut value = navigate(&home, &profile, &url)?;
        value["bot"] = json!(profile);
        Ok::<Value, String>(value)
    })
    .await?;
    answer.map(Json).map_err(|e| bad(StatusCode::CONFLICT, e))
}

#[derive(Deserialize)]
pub struct ClickBody {
    pub x: i64,
    pub y: i64,
    #[serde(default)]
    pub button: String,
}

/// `POST /v1/bots/{profile}/browser/click`.
pub async fn click_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Json(body): Json<ClickBody>,
) -> Result<Json<Value>, Fail> {
    gate(&st, &headers, &profile)?;
    let home = st.home.clone();
    let (x, y, button) = (body.x, body.y, body.button.clone());
    let answer = blocking(move || {
        let mut value = click(&home, &profile, x, y, &button)?;
        value["bot"] = json!(profile);
        Ok::<Value, String>(value)
    })
    .await?;
    answer.map(Json).map_err(|e| bad(StatusCode::UNPROCESSABLE_ENTITY, e))
}

#[derive(Deserialize)]
pub struct TypeBody {
    pub text: String,
}

/// `POST /v1/bots/{profile}/browser/type`.
pub async fn type_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Json(body): Json<TypeBody>,
) -> Result<Json<Value>, Fail> {
    gate(&st, &headers, &profile)?;
    let home = st.home.clone();
    let text = body.text.clone();
    let answer = blocking(move || {
        let mut value = type_text(&home, &profile, &text)?;
        value["bot"] = json!(profile);
        Ok::<Value, String>(value)
    })
    .await?;
    answer.map(Json).map_err(|e| bad(StatusCode::UNPROCESSABLE_ENTITY, e))
}

#[derive(Deserialize)]
pub struct KeysBody {
    pub combo: String,
}

/// `POST /v1/bots/{profile}/browser/keys`.
pub async fn keys_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Json(body): Json<KeysBody>,
) -> Result<Json<Value>, Fail> {
    gate(&st, &headers, &profile)?;
    let home = st.home.clone();
    let combo = body.combo.clone();
    let answer = blocking(move || {
        let mut value = keys(&home, &profile, &combo)?;
        value["bot"] = json!(profile);
        Ok::<Value, String>(value)
    })
    .await?;
    answer.map(Json).map_err(|e| bad(StatusCode::UNPROCESSABLE_ENTITY, e))
}

#[derive(Deserialize)]
pub struct EvalBody {
    pub expression: String,
}

/// `POST /v1/bots/{profile}/browser/eval`.
pub async fn eval_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Json(body): Json<EvalBody>,
) -> Result<Json<Value>, Fail> {
    gate(&st, &headers, &profile)?;
    let home = st.home.clone();
    let expression = body.expression.clone();
    let answer = blocking(move || {
        let value = eval(&home, &profile, &expression)?;
        Ok::<Value, String>(json!({ "bot": profile, "value": value }))
    })
    .await?;
    answer.map(Json).map_err(|e| bad(StatusCode::UNPROCESSABLE_ENTITY, e))
}

/// `POST /v1/bots/{profile}/browser/screenshot` (`GET` too: a screenshot has no body, and a bot
/// reading its own screen is the one thing it does most).
pub async fn screenshot_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
) -> Result<Json<Value>, Fail> {
    gate(&st, &headers, &profile)?;
    let home = st.home.clone();
    let answer = blocking(move || {
        let mut value = screenshot(&home, &profile)?;
        value["bot"] = json!(profile);
        Ok::<Value, String>(value)
    })
    .await?;
    answer.map(Json).map_err(|e| bad(StatusCode::CONFLICT, e))
}

#[derive(Deserialize)]
pub struct FillBody {
    #[serde(default)]
    pub selector: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    /// The vault item (a site, usually) — a *name*, never a value.
    pub item: String,
    /// The field inside that item: `password`, `username`, `otp`…
    #[serde(default)]
    pub field: String,
}

/// `POST /v1/bots/{profile}/browser/fill` — the host types the secret; the bot never sees it.
pub async fn fill_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Json(body): Json<FillBody>,
) -> Result<Json<Value>, Fail> {
    let device = gate(&st, &headers, &profile)?;
    // Resolve before touching the browser: a missing item is the common failure, and it must not
    // leave the page focused on a field this host then fails to type into.
    let secret = resolve_secret(&st, &body.item, &body.field)
        .map_err(|e| bad(StatusCode::NOT_FOUND, e))?;
    let home = st.home.clone();
    let selector = body.selector.clone();
    let role = body.role.clone();
    let item = body.item.clone();
    let field = body.field.clone();
    let within = profile.clone();
    let answer = blocking(move || {
        let mut value = fill(&home, &within, selector.as_deref(), role.as_deref(), &secret)?;
        value["bot"] = json!(within);
        value["item"] = json!(item);
        value["field"] = json!(field);
        Ok::<Value, String>(value)
    })
    .await?;
    match answer {
        Ok(value) => {
            // Scalar-only, by construction: the item and the field are names the owner typed into a
            // card. There is no expression here a value could be interpolated into.
            st.audit.emit(
                "browser.filled",
                crate::audit::Event {
                    device: Some(&device),
                    method: Some("browser"),
                    path: Some("/v1/bots/{bot}/browser/fill"),
                    outcome: Some("filled"),
                    profile: Some(&profile),
                    reason: Some(body.item.as_str()),
                    ..crate::audit::Event::default()
                },
            );
            Ok(Json(value))
        }
        Err(e) => Err(bad(StatusCode::UNPROCESSABLE_ENTITY, e)),
    }
}

// ---- desktop: launch and windows ----------------------------------------------------------------

/// `GET /v1/bots/{profile}/desktop/windows`.
pub async fn windows_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
) -> Result<Json<Value>, Fail> {
    gate(&st, &headers, &profile)?;
    let home = st.home.clone();
    let answer = blocking(move || {
        let (display, _) = crate::display_host::screen_geometry(&home, &profile)
            .ok_or_else(|| format!("{profile}'s screen is not running; POST /v1/display/start first"))?;
        let windows = desktop::windows(display)?;
        Ok::<Value, String>(json!({
            "bot": profile,
            "count": windows.len(),
            "windows": windows.iter().map(|w| json!({
                "id": w.id,
                "desktop": w.desktop,
                "pid": w.pid,
                "x": w.x, "y": w.y, "width": w.w, "height": w.h,
                "title": w.title,
            })).collect::<Vec<_>>(),
        }))
    })
    .await?;
    answer.map(Json).map_err(|e| bad(StatusCode::CONFLICT, e))
}

#[derive(Deserialize)]
pub struct LaunchBody {
    pub app: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub command: Option<String>,
}

/// `POST /v1/bots/{profile}/desktop/launch`.
pub async fn launch_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Json(body): Json<LaunchBody>,
) -> Result<Json<Value>, Fail> {
    gate(&st, &headers, &profile)?;
    let home = st.home.clone();
    let (app, args, command) = (body.app.clone(), body.args.clone(), body.command.clone());
    let answer = blocking(move || {
        let (display, _) = crate::display_host::screen_geometry(&home, &profile)
            .ok_or_else(|| format!("{profile}'s screen is not running; POST /v1/display/start first"))?;
        let mut value = desktop::launch(display, &home, &profile, &app, &args, command.as_deref())?;
        value["bot"] = json!(profile);
        Ok::<Value, String>(value)
    })
    .await?;
    answer.map(Json).map_err(|e| bad(StatusCode::UNPROCESSABLE_ENTITY, e))
}

#[derive(Deserialize)]
pub struct FocusBody {
    pub id: String,
}

/// `POST /v1/bots/{profile}/desktop/focus` — raise one window by the id `windows` returned.
pub async fn focus_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Json(body): Json<FocusBody>,
) -> Result<Json<Value>, Fail> {
    gate(&st, &headers, &profile)?;
    let home = st.home.clone();
    let id = body.id.clone();
    let answer = blocking(move || {
        let (display, _) = crate::display_host::screen_geometry(&home, &profile)
            .ok_or_else(|| format!("{profile}'s screen is not running; POST /v1/display/start first"))?;
        let mut value = desktop::focus(display, &id)?;
        value["bot"] = json!(profile);
        Ok::<Value, String>(value)
    })
    .await?;
    answer.map(Json).map_err(|e| bad(StatusCode::UNPROCESSABLE_ENTITY, e))
}

#[cfg(test)]
mod tests;
