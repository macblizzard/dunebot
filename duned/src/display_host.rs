//! The bot's computer **on the host itself** — the backend a Dunebot host with no engine uses.
//!
//! A Dunebot host can be harness-only: bots run as coding-agent CLIs under `duned`, and nothing is
//! listening on the engine socket. The display used to be the one feature that could not exist
//! there, because `display.rs` translated `display.*` to the engine and the engine owned the screen.
//! That is the wrong way round for this feature: the screen *is* the bot's own computer, and this
//! process is the thing that owns the machine — so on a host with no engine, `duned` starts the
//! display itself.
//!
//! What it runs, per bot, on demand:
//!
//! * `Xvfb :N -screen 0 <geometry>x24 -noreset` — the screen. `-noreset` is what makes a resume a
//!   resume: without it the server resets to an empty root window the moment the last client
//!   disconnects, so reopening the pane would find the desktop wiped.
//! * the desktop — window manager, panel, icons, wallpaper, launchers (`desktop.rs`), best effort:
//!   the screen works without them, and an image with none of them still gets a window manager.
//! * `x11vnc -display :N -rfbport <port> -listen 127.0.0.1 -nopw -forever -shared -norc` — RFB,
//!   bound to loopback so nothing on the LAN or the tailnet can reach a screen with no password.
//!   The viewer socket splices to it with a single-use ticket, exactly like the container backend.
//!
//! Frames and input do **not** go through a screenshot binary or an X client library: `rfb.rs` reads
//! one raw framebuffer for a thumbnail and writes one `PointerEvent`/`KeyEvent` for `input`, on the
//! same loopback connection the viewer uses. That keeps the image's requirements to two binaries and
//! makes the two paths (a human watching, a bot clicking) the same protocol.
//!
//! When the two binaries are not in the image, the answer is one sentence naming the cause and the
//! install — never a 502 about an engine that this host does not have.

use crate::rfb;
use axum::extract::ws::{CloseFrame, Message, WebSocket};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The binaries a screen needs here. Missing either one is the whole of "this host has no display".
pub const REQUIRED: [&str; 2] = ["Xvfb", "x11vnc"];

const RFB_PORT_BASE: u16 = 5910;
const RFB_PORT_SPAN: u16 = 60;
const DISPLAY_BASE: u16 = 90;
const DISPLAY_SPAN: u16 = 50;
const TICKET_TTL: Duration = Duration::from_secs(60);
/// How long a human take-over holds without a sign of life.
///
/// The Mac hands the lease back when its pane closes, and the web page hands it back on unload, but
/// a tab that is killed or a laptop that sleeps sends neither. A lease with no expiry then locks the
/// owner out of their own screen for ever. Fifteen minutes is far longer than any pause in a real
/// session and short enough to be an answer rather than a lock; a holder that is still there renews
/// by acquiring again (the web page does this while it holds).
const LEASE_TTL: Duration = Duration::from_secs(15 * 60);
const START_TIMEOUT: Duration = Duration::from_secs(25);

/// The path of one of `REQUIRED`, or `None`.
///
/// `DUNE_XVFB_BIN` / `DUNE_X11VNC_BIN` override the lookup with an explicit path: an operator whose
/// screen lives at `/opt/x/bin/Xvfb` should not have to rewrite `PATH`, and a test needs a way to
/// say "this host has none" without rewriting the environment it shares with every other test.
pub fn lookup(name: &str) -> Option<PathBuf> {
    let override_key = format!("DUNE_{}_BIN", name.to_ascii_uppercase());
    let explicit = std::env::var(&override_key).ok();
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".to_string());
    lookup_in(name, explicit.as_deref(), &path)
}

fn lookup_in(name: &str, explicit: Option<&str>, path: &str) -> Option<PathBuf> {
    if let Some(value) = explicit {
        let candidate = PathBuf::from(value.trim());
        // An override that points nowhere is the operator saying "do not look elsewhere": a typo in
        // `DUNE_XVFB_BIN` must not silently fall back to a `PATH` binary.
        return candidate.is_file().then_some(candidate);
    }
    path.split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(name))
        .find(|candidate| candidate.is_file())
}

/// Which of `REQUIRED` is not on this host, in the order `REQUIRED` lists them.
pub fn missing() -> Vec<String> {
    missing_from(|name| lookup(name).is_some())
}

fn missing_from(present: impl Fn(&str) -> bool) -> Vec<String> {
    REQUIRED.iter().filter(|name| !present(name)).map(|name| name.to_string()).collect()
}

/// The refusal, in one sentence, naming the cause and what to install.
///
/// This is the sentence the app shows. It must not mention an engine: on this host there is none,
/// and "engine unreachable … Connection refused" told the owner nothing they could act on.
pub fn refusal(absent: &[String]) -> String {
    let what = match absent {
        [] => "Xvfb and x11vnc".to_string(),
        [one] => one.clone(),
        many => format!("{} and {}", many[..many.len() - 1].join(", "), many[many.len() - 1]),
    };
    let verb = if absent.len() == 1 { "is" } else { "are" };
    format!(
        "this host has no display: {what} {verb} not installed — install the screen packages \
         (`apk add xvfb x11vnc openbox tint2 pcmanfm lxterminal xwallpaper` on Alpine, \
         `apt-get install xvfb x11vnc openbox tint2 pcmanfm lxterminal xwallpaper` on Debian) and \
         restart duned"
    )
}

// ---- which backend this process serves the bot's computer with ---------------------------------

/// Where a host's bot computer comes from. Chosen once at boot and printed, never inferred per call:
/// a request that half-dialled an engine and half-started a screen would be two answers to one
/// question, and the app polls this route every three seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// `display.*` over the engine socket. The original path, and still the default on a host whose
    /// engine answered at boot.
    Engine,
    /// One container per bot through the `docker` CLI (`display_container.rs`). Kept for hosts whose
    /// own image has no X — a Mac.
    Container,
    /// Xvfb + x11vnc started by this process: this module.
    Host,
}

impl Backend {
    pub fn as_str(&self) -> &'static str {
        match self {
            Backend::Engine => "engine",
            Backend::Container => "container",
            Backend::Host => "host",
        }
    }
}

/// `DUNE_DISPLAY_BACKEND` (or, for a host with no engine, the default).
///
/// * `engine` / `container` / `host` — forced. An operator who says which one gets that one, even if
///   it cannot work: the refusal then says what is missing instead of quietly changing the answer.
/// * `auto` (the default): the engine when something is listening on its socket, otherwise this
///   host's own screen. A harness-only host has no engine to dial, and that — not a preference — is
///   the condition the feature was missing.
pub fn choose(engine_listening: bool) -> Backend {
    let forced = std::env::var("DUNE_DISPLAY_BACKEND").ok();
    choose_with(forced.as_deref(), engine_listening)
}

fn choose_with(forced: Option<&str>, engine_listening: bool) -> Backend {
    let forced = forced
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());
    match forced.as_deref() {
        Some("engine") => Backend::Engine,
        Some("container") | Some("docker") => Backend::Container,
        Some("host") | Some("local") | Some("inprocess") => Backend::Host,
        _ => {
            if engine_listening {
                Backend::Engine
            } else if cfg!(target_os = "linux") {
                Backend::Host
            } else if container_runtime() {
                Backend::Container
            } else {
                Backend::Host
            }
        }
    }
}

/// The decision the daemon makes at boot with nothing forced — the one expression every test
/// fixture must use, so a fixture cannot quietly test a backend the host would never pick.
pub(crate) fn default_backend(engine_ws: &str) -> Backend {
    choose(engine_listening(engine_ws))
}

/// The boot line: which backend, and why. One line, because an operator reading a journal needs to
/// know what is serving the screen without opening the app. It names the screen, not a socket
/// protocol: this host runs its own bots and has no engine to announce.
pub fn boot_line(backend: Backend, engine_ws: &str) -> String {
    match backend {
        Backend::Engine => format!("display: over the desktop socket ({engine_ws})"),
        Backend::Container => "display: container (one bot desktop container per screen, via docker)".to_string(),
        Backend::Host => {
            let absent = missing();
            if absent.is_empty() {
                "display: host (Xvfb + x11vnc run here)".to_string()
            } else {
                format!("display: host — {}", refusal(&absent))
            }
        }
    }
}

/// Whether anything at all is listening on the engine's socket.
///
/// Deliberately a TCP connect, not the WebSocket probe: a refused connection is the one unambiguous
/// "there is no engine here", which is exactly the state that used to answer the app with
/// `502 engine unreachable`.
pub fn engine_listening(engine_ws: &str) -> bool {
    let Some((host, port)) = socket_address(engine_ws) else { return false };
    let Ok(addresses) = (host.as_str(), port).to_socket_addrs() else { return false };
    addresses
        .into_iter()
        .any(|addr| TcpStream::connect_timeout(&addr, Duration::from_millis(1500)).is_ok())
}

/// `ws://127.0.0.1:9121/api/ws` -> `("127.0.0.1", 9121)`.
fn socket_address(engine_ws: &str) -> Option<(String, u16)> {
    let rest = engine_ws.split("://").nth(1).unwrap_or(engine_ws);
    let authority = rest.split('/').next()?;
    let authority = authority.rsplit('@').next()?;
    if let Some(tail) = authority.strip_prefix('[') {
        // IPv6 literal: [::1]:9121
        let (host, rest) = tail.split_once(']')?;
        let port = rest.strip_prefix(':')?.parse().ok()?;
        return Some((host.to_string(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => Some((host.to_string(), port.parse().ok()?)),
        None => Some((authority.to_string(), 80)),
    }
}

fn container_runtime() -> bool {
    crate::display_container::runtime_present()
}

// ---- the running screens ----------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Screen {
    display: String,
    rfb_port: u16,
    geometry: String,
    xvfb_pid: u32,
    vnc_pid: u32,
    manager_pid: Option<u32>,
    /// The desktop session's processes (window manager, panel, icons): `desktop.rs`.
    desktop_pids: Vec<u32>,
    started: u64,
}

fn screens() -> &'static Mutex<HashMap<String, Screen>> {
    static SCREENS: OnceLock<Mutex<HashMap<String, Screen>>> = OnceLock::new();
    SCREENS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn state_dir(home: &Path) -> PathBuf {
    home.join("display")
}

fn state_file(home: &Path, profile: &str) -> PathBuf {
    state_dir(home).join(format!("{profile}.json"))
}

fn persist(home: &Path, profile: &str, screen: &Screen) {
    let _ = std::fs::create_dir_all(state_dir(home));
    let document = json!({
        "profile": profile,
        "display": screen.display,
        "rfb_port": screen.rfb_port,
        "geometry": screen.geometry,
        "xvfb_pid": screen.xvfb_pid,
        "vnc_pid": screen.vnc_pid,
        "manager_pid": screen.manager_pid,
        "desktop_pids": screen.desktop_pids,
        "started": screen.started,
    });
    let path = state_file(home, profile);
    let temporary = path.with_extension("json.tmp");
    if std::fs::write(&temporary, document.to_string()).is_ok() {
        let _ = std::fs::rename(&temporary, &path);
    }
}

/// The record on disk, for a daemon that restarted under a screen that is still running.
fn read_state(home: &Path, profile: &str) -> Option<Screen> {
    let text = std::fs::read_to_string(state_file(home, profile)).ok()?;
    let document: Value = serde_json::from_str(&text).ok()?;
    Some(Screen {
        display: document.get("display")?.as_str()?.to_string(),
        rfb_port: document.get("rfb_port")?.as_u64()? as u16,
        geometry: document.get("geometry").and_then(|g| g.as_str()).unwrap_or("1440x900").to_string(),
        xvfb_pid: document.get("xvfb_pid")?.as_u64()? as u32,
        vnc_pid: document.get("vnc_pid")?.as_u64()? as u32,
        manager_pid: document.get("manager_pid").and_then(|p| p.as_u64()).map(|p| p as u32),
        desktop_pids: document
            .get("desktop_pids")
            .and_then(|p| p.as_array())
            .map(|list| list.iter().filter_map(Value::as_u64).map(|p| p as u32).collect())
            .unwrap_or_default(),
        started: document.get("started").and_then(|s| s.as_u64()).unwrap_or(0),
    })
}

fn alive(pid: u32) -> bool {
    // Signal 0 asks "may you signal it", which is exactly "does it still exist".
    pid > 1 && unsafe { libc::kill(pid as i32, 0) } == 0
}

/// The RFB banner, so "running" means "a viewer would get pixels", not "a port accepted the socket".
fn greeting(port: u16) -> bool {
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(900)));
    let mut banner = [0u8; 12];
    match stream.read(&mut banner) {
        Ok(n) if n >= 4 => &banner[..4] == b"RFB ",
        _ => false,
    }
}

/// The screen for this bot: from the live registry, or adopted from disk after a restart.
fn current(home: &Path, profile: &str) -> Option<Screen> {
    let known = screens().lock().unwrap().get(profile).cloned();
    if let Some(screen) = known {
        if alive(screen.xvfb_pid) && alive(screen.vnc_pid) && greeting(screen.rfb_port) {
            return Some(screen);
        }
        // One of the two died: forget it here so a `start` may rebuild it.
        screens().lock().unwrap().remove(profile);
    }
    let persisted = read_state(home, profile)?;
    if alive(persisted.xvfb_pid) && alive(persisted.vnc_pid) && greeting(persisted.rfb_port) {
        screens().lock().unwrap().insert(profile.to_string(), persisted.clone());
        return Some(persisted);
    }
    None
}

/// `GET /v1/display/status` on this backend.
pub fn status(home: &Path, profile: &str) -> Value {
    let absent = missing();
    let screen = current(home, profile);
    // `installed`/`blocker` answer "could this host start a screen", so a screen that is already up
    // is neither: it is running, whatever the image would say about starting another.
    let installed = absent.is_empty() || screen.is_some();
    let blocker = if installed { None } else { Some(refusal(&absent)) };
    json!({
        "profile": profile,
        "running": screen.is_some(),
        "installed": installed,
        "display": screen.as_ref().map(|s| s.display.clone()),
        "geometry": screen.as_ref().map(|s| s.geometry.clone()).unwrap_or_else(geometry_setting),
        "blocker": blocker,
        // No lease server here: the take-over switch is this host's own bookkeeping (see `lease()`),
        // never an engine's decision, and `null` means nobody has said who is driving yet.
        "lease": lease_state(profile),
        // Said out loud so a client can tell "the host runs this" from "translated to an engine".
        "backend": "host",
        "input": true,
    })
}

fn geometry_setting() -> String {
    std::env::var("DUNE_BOTDESKTOP_GEOMETRY")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "1440x900".to_string())
}

fn log_file(home: &Path, profile: &str, which: &str) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(state_dir(home))?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(state_dir(home).join(format!("{profile}.{which}.log")))
}

fn spawn(mut command: Command, home: &Path, profile: &str, which: &str) -> Result<Child, String> {
    let log = log_file(home, profile, which)
        .map_err(|e| format!("cannot open the {which} log under {}: {e}", state_dir(home).display()))?;
    let errors = log.try_clone().map_err(|e| format!("cannot open the {which} log: {e}"))?;
    command.stdin(Stdio::null()).stdout(Stdio::from(log)).stderr(Stdio::from(errors));
    command.spawn().map_err(|e| format!("cannot start {which}: {e}"))
}

/// Whether this display number is free — and, when it is not free because nothing is behind it,
/// clear the leftovers.
///
/// File existence alone is wrong in the direction that bites: a container restarted under a killed
/// Xvfb leaves `/tmp/.X11-unix/X90` and `/tmp/.X90-lock` behind, and a check for the file then skips
/// :90 forever — every restart moving the screen one number along. A *live* server accepts a
/// connection on its socket; a file left by a dead one refuses, and that refusal is the permission to
/// reclaim the number. `base` is `/tmp` in production and a scratch directory in tests, so the rule
/// can be exercised without touching a real display.
fn display_free(base: &Path, number: u16) -> bool {
    let socket = base.join(".X11-unix").join(format!("X{number}"));
    let lock = base.join(format!(".X{number}-lock"));
    if socket.exists() {
        if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
            return false; // a server is there: this number is taken
        }
        // Stale: a socket file nobody listens on, and the lock a dead server left beside it.
        let _ = std::fs::remove_file(&socket);
        let _ = std::fs::remove_file(&lock);
        return true;
    }
    if lock.exists() {
        let _ = std::fs::remove_file(&lock);
    }
    true
}

fn free_rfb_port() -> Option<u16> {
    (0..RFB_PORT_SPAN).find_map(|offset| {
        let port = RFB_PORT_BASE + offset;
        std::net::TcpListener::bind(("127.0.0.1", port)).ok().map(|_| port)
    })
}

/// `POST /v1/display/start`. Idempotent: a screen already up is answered, not rebuilt.
pub fn start(home: &Path, profile: &str) -> Result<Value, String> {
    let absent = missing();
    if !absent.is_empty() {
        return Err(refusal(&absent));
    }
    if current(home, profile).is_some() {
        return Ok(status(home, profile));
    }
    // A screen recorded on disk whose processes are gone: its lock files would block the same
    // display number, and leaving them says nothing useful.
    if let Some(stale) = read_state(home, profile) {
        let _ = std::fs::remove_file(state_file(home, profile));
        let _ = std::fs::remove_file(format!("/tmp/.X{}-lock", stale.display.trim_start_matches(':')));
    }
    let geometry = geometry_setting();
    let xvfb = lookup("Xvfb").expect("missing() was empty");
    let vnc = lookup("x11vnc").expect("missing() was empty");

    let mut started: Option<(u16, Child)> = None;
    for offset in 0..DISPLAY_SPAN {
        let number = DISPLAY_BASE + offset;
        if !display_free(Path::new("/tmp"), number) {
            continue;
        }
        let mut command = Command::new(&xvfb);
        command
            .arg(format!(":{number}"))
            .arg("-screen")
            .arg("0")
            .arg(format!("{geometry}x24"))
            .arg("-nolisten")
            .arg("tcp")
            // Resume needs the desktop to survive the last client leaving: this is the flag that
            // makes "reopen the pane" find the same screen instead of an empty root window.
            .arg("-noreset");
        let mut child = spawn(command, home, profile, "xvfb")?;
        // Xvfb either owns the display within a moment or exits with "already active"; nothing else
        // is worth waiting for.
        std::thread::sleep(Duration::from_millis(400));
        if let Ok(None) = child.try_wait() {
            started = Some((number, child));
            break;
        }
    }
    let Some((number, xvfb_child)) = started else {
        return Err(format!(
            "no free X display between :{DISPLAY_BASE} and :{} — stop a leftover screen, or run the \
             bot desktop in a container (DUNE_DISPLAY_BACKEND=container)",
            DISPLAY_BASE + DISPLAY_SPAN - 1
        ));
    };
    let xvfb_pid = xvfb_child.id();
    // Dropping the handle is the right move: `Child` has no `Drop` that kills, the screen must
    // outlive this request, and the pid is what later calls signal.
    drop(xvfb_child);

    // The desktop proper — window manager, panel, icons, wallpaper, launchers (`desktop.rs`). This
    // replaced a bare `fluxbox`, which is a window manager and not a desktop: the owner's frame was a
    // grey rectangle with a `Workspace 1` pill. A host whose image predates the desktop packages still
    // gets a window manager (the fallback inside), so an old image degrades to what it had.
    let session = crate::desktop::start(number, home, profile).ok();
    let desktop_pids = session.as_ref().map(|s| s.pids.clone()).unwrap_or_default();
    let manager = desktop_pids.first().copied();

    let Some(port) = free_rfb_port() else {
        signal(xvfb_pid, libc::SIGTERM);
        return Err("no free RFB port in 5910-5969 for the bot screen".to_string());
    };
    let mut command = Command::new(&vnc);
    command
        .arg("-display")
        .arg(format!(":{number}"))
        .arg("-rfbport")
        .arg(port.to_string())
        // Loopback only. There is no password here, so the bind is the whole of the access control:
        // the viewer reaches it through this service and its single-use ticket, never directly.
        .arg("-listen")
        .arg("127.0.0.1")
        .arg("-nopw")
        .arg("-forever")
        .arg("-shared")
        .arg("-norc")
        .arg("-quiet")
        .arg("-noxdamage");
    let vnc_child = match spawn(command, home, profile, "vnc") {
        Ok(child) => child,
        Err(error) => {
            signal(xvfb_pid, libc::SIGTERM);
            return Err(error);
        }
    };
    let vnc_pid = vnc_child.id();
    drop(vnc_child);

    let deadline = Instant::now() + START_TIMEOUT;
    while Instant::now() < deadline {
        if greeting(port) {
            let screen = Screen {
                display: format!(":{number}"),
                rfb_port: port,
                geometry: geometry.clone(),
                xvfb_pid,
                vnc_pid,
                manager_pid: manager,
                desktop_pids: desktop_pids.clone(),
                started: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
            };
            persist(home, profile, &screen);
            screens().lock().unwrap().insert(profile.to_string(), screen);
            // The browser the bot drives, on this screen. Best effort: a screen without a browser is
            // still a screen, and `GET /v1/bots/{bot}/browser` says exactly what is missing.
            if let Err(why) = crate::bot_browser::start(home, profile) {
                eprintln!("display: {profile}: browser not started: {why}");
            }
            return Ok(status(home, profile));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    terminate(vnc_pid);
    terminate(xvfb_pid);
    let _ = std::fs::remove_file(state_file(home, profile));
    Err(format!(
        "the screen started on :{number} but its RFB server never answered on 127.0.0.1:{port} — see {}",
        state_dir(home).join(format!("{profile}.vnc.log")).display()
    ))
}

fn signal(pid: u32, number: i32) {
    if pid > 1 {
        unsafe { libc::kill(pid as i32, number) };
    }
}

pub fn terminate(pid: u32) {
    if !alive(pid) {
        return;
    }
    signal(pid, libc::SIGTERM);
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if !alive(pid) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    signal(pid, libc::SIGKILL);
}

/// `POST /v1/display/stop`: the screen and everything on it.
pub fn stop(home: &Path, profile: &str) -> Value {
    let screen = current(home, profile).or_else(|| read_state(home, profile));
    if let Some(screen) = screen {
        terminate(screen.vnc_pid);
        crate::bot_browser::stop(profile);
        // Every process of the desktop, not only the manager: the panel and the icon manager outlive
        // their parent, and one left behind is a window on a dead screen.
        for pid in &screen.desktop_pids {
            terminate(*pid);
        }
        if let Some(manager) = screen.manager_pid {
            terminate(manager);
        }
        terminate(screen.xvfb_pid);
        let _ = std::fs::remove_file(format!("/tmp/.X{}-lock", screen.display.trim_start_matches(':')));
    }
    screens().lock().unwrap().remove(profile);
    let _ = std::fs::remove_file(state_file(home, profile));
    status(home, profile)
}

/// One frame of the screen as a PNG data URL — the pane's picture, and the `thumbnail` route.
pub fn thumbnail(home: &Path, profile: &str) -> Option<String> {
    let screen = current(home, profile)?;
    let mut viewer = rfb::Viewer::connect(screen.rfb_port).ok()?;
    let frame = viewer.capture().ok()?;
    Some(frame.data_url())
}

/// The live screen's X display number and geometry — what the browser's window is sized from.
pub fn screen_geometry(home: &Path, profile: &str) -> Option<(u16, String)> {
    let screen = current(home, profile)?;
    let number = screen.display.trim_start_matches(':').parse().ok()?;
    Some((number, screen.geometry))
}

/// The size of the screen, for the `input` answer and for a test that wants to know a frame is real.
pub fn screen_size(home: &Path, profile: &str) -> Option<(u16, u16)> {
    let screen = current(home, profile)?;
    rfb::Viewer::connect(screen.rfb_port).ok().map(|viewer| viewer.size())
}

// ---- who is driving ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Lease {
    holder: &'static str,
    epoch: u64,
    since: u64,
    viewer_hash: String,
    /// When a *human* lease stops counting. A bot-held row is not a lock, so it never lapses: the
    /// field is only consulted for `holder == "human"`.
    expires: Instant,
}

fn leases() -> &'static Mutex<HashMap<String, Lease>> {
    static LEASES: OnceLock<Mutex<HashMap<String, Lease>>> = OnceLock::new();
    LEASES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// What a viewer id looks like in the lease: a hash, never the id, so the record says *who* without
/// keeping a credential. The web page hashes its cookie the same way to ask "is this me?".
pub(crate) fn viewer_hash(viewer_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(viewer_id.as_bytes());
    digest.finalize().iter().take(8).map(|byte| format!("{byte:02x}")).collect()
}

fn lease_view(lease: Option<&Lease>) -> Value {
    match lease {
        None => Value::Null,
        Some(lease) => json!({
            "holder": lease.holder,
            "epoch": lease.epoch,
            "since": lease.since,
            "viewerHash": lease.viewer_hash,
        }),
    }
}

/// `POST /v1/display/lease` on this backend.
///
/// There is no second party to arbitrate here: the bot and the owner look at the same Xvfb, and
/// nothing in this host's input path is gated on who holds control. So the answer is the truthful
/// one — the holder is recorded, and the pane's switch says whose turn it is — but no call is ever
/// refused for "not the holder", because refusing would be the pretense, not the safety.
///
/// A human lease carries an expiry (see `LEASE_TTL`) so an abandoned tab cannot hold the screen for
/// ever; acquiring again while already holding renews it, which is how a page that is still open
/// keeps it.
pub fn lease(profile: &str, acquire: bool, viewer_id: &str) -> Value {
    let holder = if acquire { "human" } else { "bot" };
    let hash = viewer_hash(viewer_id);
    let mut map = leases().lock().unwrap();
    let previous = map.get(profile).cloned();
    // A renewal by the same viewer is the same hold: keeping its epoch and start time means a
    // page's heartbeat does not look like a new takeover to anything reading the record.
    let continuing = acquire
        && previous
            .as_ref()
            .is_some_and(|l| l.holder == "human" && l.viewer_hash == hash && Instant::now() < l.expires);
    let entry = Lease {
        holder,
        epoch: match (&continuing, &previous) {
            (true, Some(l)) => l.epoch,
            _ => previous.as_ref().map(|l| l.epoch + 1).unwrap_or(1),
        },
        since: match (&continuing, &previous) {
            (true, Some(l)) => l.since,
            _ => now_secs(),
        },
        // A hash, never the id: the store keeps who is driving, not a credential. The engine's own
        // snapshot uses `viewer_hash` for the same reason, and the pane only compares them.
        viewer_hash: hash,
        expires: if acquire { Instant::now() + LEASE_TTL } else { Instant::now() },
    };
    map.insert(profile.to_string(), entry.clone());
    json!({ "lease": lease_view(Some(&entry)) })
}

/// The holder, after expiry has been applied.
///
/// An expired human lease becomes a bot lease rather than vanishing: the apps clear their "you are
/// in control" chip on `holder == "bot"` (a null lease would leave it lit), and "the bot has it" is
/// the truth a lapse means.
fn lease_state(profile: &str) -> Value {
    let mut map = leases().lock().unwrap();
    let lapsed = match map.get(profile) {
        Some(entry) if entry.holder == "human" && Instant::now() >= entry.expires => {
            Some(Lease {
                holder: "bot",
                epoch: entry.epoch + 1,
                since: now_secs(),
                viewer_hash: entry.viewer_hash.clone(),
                expires: Instant::now(),
            })
        }
        _ => None,
    };
    if let Some(entry) = lapsed {
        map.insert(profile.to_string(), entry);
    }
    lease_view(map.get(profile))
}

#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    /// Move, and optionally click (press then release).
    Pointer { x: u16, y: u16, button: u8, click: bool },
    /// One keysym, pressed and released unless `hold` says otherwise.
    Key { keysym: u32, hold: bool },
}

impl InputEvent {
    /// The request body the route takes, decoded. Refusals are sentences a person can act on.
    pub fn parse(body: &Value) -> Result<Self, String> {
        let kind = body.get("kind").and_then(|k| k.as_str()).unwrap_or("pointer");
        match kind {
            "pointer" => {
                let coord = |name: &str| -> Result<u16, String> {
                    let value = body
                        .get(name)
                        .and_then(|v| v.as_i64())
                        .ok_or_else(|| format!("a pointer event needs an integer {name}"))?;
                    u16::try_from(value).map_err(|_| format!("{name} must be between 0 and 65535"))
                };
                let x = coord("x")?;
                let y = coord("y")?;
                let button = body.get("button").and_then(|b| b.as_u64()).unwrap_or(1);
                if !(1..=5).contains(&button) {
                    return Err("button must be 1 (left), 2 (middle) or 3 (right)".to_string());
                }
                let click = body.get("click").and_then(|c| c.as_bool()).unwrap_or(true);
                Ok(InputEvent::Pointer { x, y, button: button as u8, click })
            }
            "key" => {
                let keysym = match body.get("keysym").and_then(|k| k.as_u64()) {
                    Some(value) => u32::try_from(value).map_err(|_| "keysym is out of range".to_string())?,
                    None => {
                        let text = body
                            .get("text")
                            .and_then(|t| t.as_str())
                            .ok_or_else(|| "a key event needs `text` (one character) or `keysym`".to_string())?;
                        rfb::keysym_for(text).ok_or_else(|| {
                            "text must be one Latin-1 character; send a `keysym` for anything else".to_string()
                        })?
                    }
                };
                if keysym == 0 {
                    return Err("keysym 0 is not a key".to_string());
                }
                let hold = body.get("hold").and_then(|h| h.as_bool()).unwrap_or(false);
                Ok(InputEvent::Key { keysym, hold })
            }
            other => Err(format!("kind must be `pointer` or `key`, not `{other}`")),
        }
    }
}

/// Send one event to this bot's screen. `Ok` means the RFB server took it.
pub fn inject(home: &Path, profile: &str, event: &InputEvent) -> Result<Value, String> {
    // No `missing()` guard: the two binaries are what *starts* a screen. A screen that is up answers
    // RFB whether or not this image could build another one, and refusing input to it would be a
    // lie about the machine's state.
    let screen = current(home, profile).ok_or_else(|| {
        format!("{profile}'s screen is not running; POST /v1/display/start first")
    })?;
    let mut answer = inject_on(screen.rfb_port, event)?;
    answer["display"] = json!(screen.display);
    Ok(answer)
}

/// The same event, sent to a screen named by its RFB port — the container backend's screens are
/// reached the same way, so the two backends share one implementation of "click here".
pub fn inject_on(port: u16, event: &InputEvent) -> Result<Value, String> {
    let mut viewer = rfb::Viewer::connect(port)?;
    let (width, height) = viewer.size();
    match event {
        InputEvent::Pointer { x, y, button, click } => {
            if *x >= width || *y >= height {
                return Err(format!("({x}, {y}) is outside the {width}×{height} screen"));
            }
            let mask = 1u8 << button.saturating_sub(1).min(7);
            if *click {
                // Press then release: one event with the bit set is a held button, not a click.
                viewer.pointer(*x, *y, 0)?;
                viewer.pointer(*x, *y, mask)?;
                viewer.pointer(*x, *y, 0)?;
            } else {
                viewer.pointer(*x, *y, 0)?;
            }
        }
        InputEvent::Key { keysym, hold } => {
            viewer.key(*keysym, true)?;
            if !*hold {
                viewer.key(*keysym, false)?;
            }
        }
    }
    Ok(json!({
        "accepted": true,
        "screen": { "width": width, "height": height },
    }))
}

// ---- viewer tickets: single use, bound to a profile and its screen -----------------------------

struct Ticket {
    port: u16,
    expires: Instant,
}

fn tickets() -> &'static Mutex<Vec<(String, Ticket)>> {
    static TICKETS: OnceLock<Mutex<Vec<(String, Ticket)>>> = OnceLock::new();
    TICKETS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn mint_ticket(home: &Path, profile: &str) -> Option<(String, String, u16)> {
    let screen = current(home, profile)?;
    let ticket = crate::auth::random_token(18);
    let mut list = tickets().lock().unwrap();
    list.retain(|(_, entry)| entry.expires > Instant::now());
    list.push((ticket.clone(), Ticket {
        port: screen.rfb_port,
        expires: Instant::now() + TICKET_TTL,
    }));
    Some((ticket, profile.to_string(), screen.rfb_port))
}

fn redeem(ticket: &str) -> Option<u16> {
    let mut list = tickets().lock().unwrap();
    list.retain(|(_, entry)| entry.expires > Instant::now());
    let index = list.iter().position(|(value, _)| value == ticket)?;
    let (_, entry) = list.remove(index);
    Some(entry.port)
}

/// The viewer socket: splice the app's WebSocket to this screen's RFB, carrying bytes unchanged, so
/// the app's viewer does not know — and does not care — which backend served it.
pub async fn splice_viewer(mut client: WebSocket, ticket: String) {
    let Some(port) = redeem(&ticket) else {
        let _ = client
            .send(Message::Close(Some(CloseFrame {
                code: 4401,
                reason: "ticket invalid or already used".to_string().into(),
            })))
            .await;
        return;
    };
    let Ok(mut stream) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await else {
        let _ = client
            .send(Message::Close(Some(CloseFrame {
                code: 1011,
                reason: "the bot screen is not answering".to_string().into(),
            })))
            .await;
        return;
    };
    let (mut tcp_read, mut tcp_write) = stream.split();
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        tokio::select! {
            from_client = client.recv() => {
                let Some(Ok(message)) = from_client else { break };
                let bytes: Vec<u8> = match message {
                    Message::Binary(b) => b.to_vec(),
                    Message::Text(t) => t.to_string().into_bytes(),
                    Message::Close(_) => break,
                    _ => continue,
                };
                if tokio::io::AsyncWriteExt::write_all(&mut tcp_write, &bytes).await.is_err() {
                    break;
                }
            }
            from_screen = tokio::io::AsyncReadExt::read(&mut tcp_read, &mut buffer) => {
                match from_screen {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if client.send(Message::Binary(buffer[..n].to_vec().into())).await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{
        choose_with, missing_from, refusal, socket_address, Backend, InputEvent,
    };

    /// Serialises the tests that write `DUNE_XVFB_BIN` / `DUNE_X11VNC_BIN`: the process environment
    /// is shared by every test thread, so a test that says "this image has no display" must not run
    /// beside one that reads it.
    pub(crate) fn env_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
        LOCK.get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[test]
    fn engine_socket_addresses_are_parsed_not_guessed() {
        assert_eq!(socket_address("ws://127.0.0.1:9121/api/ws"), Some(("127.0.0.1".into(), 9121)));
        assert_eq!(socket_address("wss://dune.ts.net:8443/api/ws"), Some(("dune.ts.net".into(), 8443)));
        assert_eq!(socket_address("ws://[::1]:9121/api/ws"), Some(("::1".into(), 9121)));
        assert_eq!(socket_address("ws://127.0.0.1:9121"), Some(("127.0.0.1".into(), 9121)));
    }

    /// A human take-over lapses to the bot after `LEASE_TTL`, so a tab that was killed without a
    /// hand-back cannot hold the whole host's screen for ever.
    #[test]
    fn a_human_lease_expires_and_becomes_the_bots() {
        use super::{lease, lease_state, leases};
        let profile = format!("lease-expiry-{}", std::process::id());
        let acquired = lease(&profile, true, "viewer-1");
        assert_eq!(acquired["lease"]["holder"], "human");
        {
            let mut map = leases().lock().unwrap();
            map.get_mut(&profile).expect("the acquired lease").expires = std::time::Instant::now();
        }
        let lapsed = lease_state(&profile);
        assert_eq!(lapsed["holder"], "bot", "an expired human hold is the bot's again: {lapsed}");
        assert_eq!(lapsed["epoch"], 2, "the lapse is a new epoch, so a stale chip can clear: {lapsed}");
        leases().lock().unwrap().remove(&profile);
    }

    /// The state the owner's host was in: nothing on the engine socket. `auto` must pick the host
    /// backend, not the engine — that choice is the whole bug.
    #[test]
    fn auto_with_no_engine_serves_the_screen_here() {
        assert_eq!(choose_with(None, false), Backend::Host);
        assert_eq!(choose_with(Some("auto"), false), Backend::Host);
        assert_eq!(choose_with(None, true), Backend::Engine);
    }

    #[test]
    fn an_operator_can_force_any_backend() {
        assert_eq!(choose_with(Some("engine"), false), Backend::Engine, "a forced engine is not second-guessed");
        assert_eq!(choose_with(Some(" HOST "), true), Backend::Host);
        assert_eq!(choose_with(Some("container"), false), Backend::Container);
    }

    /// A closed port is the signal. Bound but idle counts as listening; refused does not.
    #[test]
    fn a_refused_port_is_no_engine() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(super::engine_listening(&format!("ws://127.0.0.1:{port}/api/ws")));
        drop(listener);
        assert!(!super::engine_listening(&format!("ws://127.0.0.1:{port}/api/ws")));
    }

    #[test]
    fn the_refusal_is_one_sentence_that_names_the_cause_and_the_fix() {
        let sentence = refusal(&missing_from(|_| false));
        assert!(sentence.contains("Xvfb") && sentence.contains("x11vnc"), "{sentence}");
        assert!(sentence.contains("apk add"), "it must say how to install it: {sentence}");
        assert!(!sentence.contains("engine unreachable"), "the old dead end: {sentence}");
        assert!(!sentence.contains("502"), "{sentence}");
        // One sentence: no full stop in the middle.
        assert_eq!(sentence.matches(". ").count(), 0, "{sentence}");
        assert!(sentence.trim_end().ends_with('d'), "{sentence}");

        // A host that lacks one binary names that one, and says "is" about it.
        let partial = refusal(&missing_from(|name| name != "x11vnc"));
        assert!(partial.contains("x11vnc is not installed"), "{partial}");
        assert!(!partial.contains("Xvfb"), "{partial}");
    }

    #[test]
    fn a_complete_host_asks_for_no_installation() {
        assert!(missing_from(|_| true).is_empty());
        assert_eq!(missing_from(|name| name == "Xvfb"), vec!["x11vnc".to_string()]);
    }

    /// A display number left behind by a killed server is reclaimed; a live one is not stolen.
    ///
    /// The failure this closes is the one a container restart produces every time: `/tmp` survives
    /// the process, so `X90` and `.X90-lock` stayed on disk and every later start moved one number
    /// along, leaking 90 displays over a long life.
    #[test]
    fn a_display_number_is_free_only_when_nothing_answers_on_it() {
        let base = crate::test_support::scratch("display-free");
        std::fs::create_dir_all(base.join(".X11-unix")).unwrap();

        // Nothing at all: free.
        assert!(super::display_free(&base, 90));

        // A stale socket file and the lock a dead server left: free, and both are cleared.
        let socket = base.join(".X11-unix").join("X90");
        std::fs::write(&socket, b"").unwrap();
        std::fs::write(base.join(".X90-lock"), b"1234\n").unwrap();
        assert!(super::display_free(&base, 90));
        assert!(!socket.exists(), "the stale socket is removed so Xvfb can bind it");
        assert!(!base.join(".X90-lock").exists(), "and so is the lock");

        // A live server: taken, and nothing is removed.
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        assert!(!super::display_free(&base, 90));
        assert!(socket.exists(), "a live screen keeps its socket");
        drop(listener);

        // A lock with no socket at all (a crash between the two) is stale too.
        let _ = std::fs::remove_file(&socket);
        std::fs::write(base.join(".X91-lock"), b"1234\n").unwrap();
        assert!(super::display_free(&base, 91));
        assert!(!base.join(".X91-lock").exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn pointer_events_are_decoded_and_validated() {
        let event = InputEvent::parse(&serde_json::json!({"kind": "pointer", "x": 10, "y": 20}))
            .expect("a pointer event with x and y");
        assert_eq!(event, InputEvent::Pointer { x: 10, y: 20, button: 1, click: true });
        assert!(InputEvent::parse(&serde_json::json!({"kind": "pointer", "x": 10})).is_err());
        assert!(InputEvent::parse(&serde_json::json!({"kind": "pointer", "x": -1, "y": 2})).is_err());
        assert!(
            InputEvent::parse(&serde_json::json!({"kind": "pointer", "x": 1, "y": 2, "button": 9}))
                .is_err()
        );
    }

    #[test]
    fn key_events_take_text_or_a_keysym() {
        assert_eq!(
            InputEvent::parse(&serde_json::json!({"kind": "key", "text": "a"})).unwrap(),
            InputEvent::Key { keysym: 0x61, hold: false }
        );
        assert_eq!(
            InputEvent::parse(&serde_json::json!({"kind": "key", "keysym": 65293})).unwrap(),
            InputEvent::Key { keysym: 65293, hold: false }
        );
        assert!(InputEvent::parse(&serde_json::json!({"kind": "key", "text": "ab"})).is_err());
        assert!(InputEvent::parse(&serde_json::json!({"kind": "scroll"})).is_err());
    }
}
