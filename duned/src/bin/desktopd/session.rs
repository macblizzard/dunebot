//! The desktop session: Xvfb, a dbus session bus, the AT-SPI bus, a window manager, and Chromium.
//!
//! One [`Session`] per process, behind one mutex. It is a supervisor, not an init system: it spawns
//! each piece as a child, checks liveness before every start, and kills what it started when the
//! daemon stops. No child is a session leader — when `desktopd` exits, the container's PID 1 tears
//! the tree down, which is what makes `docker stop` enough.
//!
//! ## Why the pieces are what they are
//!
//! * **Xvfb**, not a real Xorg: there is no GPU, no input device and nobody to look at the screen.
//!   `-nolisten tcp -ac` keeps X off the network and stops it demanding MIT cookies from the
//!   Chromium that shares the container.
//! * **A dbus *session* bus**, because AT-SPI is a dbus service. Without `DBUS_SESSION_BUS_ADDRESS`
//!   every GTK app falls back to "no accessibility", and `agent-desktop` answers
//!   `accessibility: not_granted` forever.
//! * **`at-spi-bus-launcher`**, because the accessibility bus is a *second* bus that the launcher
//!   owns. It is asked for its address with `org.a11y.Bus.GetAddress`, and that address is exported
//!   to every child as `AT_SPI_BUS_ADDRESS`: relying on on-demand activation works only when the
//!   first GTK app starts after the bus is registered, and that ordering is exactly what a
//!   freshly started container gets wrong.
//! * **openbox**, because `agent-desktop list-apps` needs a window manager (`native_window_unproven`
//!   without one — measured). It also gives every window a title bar and a place in the tree.
//! * **`GTK_MODULES=gail:atk-bridge` and `--force-renderer-accessibility`**: GTK3 only loads the ATK
//!   bridge when asked, and Chromium only builds its accessibility tree when a client asks for it.
//!   Without both, `snapshot` returns a window with no nodes.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::process::{Child, Command};

/// Everything the session needs to know, all of it from the environment with a working default.
#[derive(Clone, Debug)]
pub struct Config {
    /// `:99` — the display number the X socket and every child's `DISPLAY` agree on.
    pub display: String,
    /// `1440x900x24`, the size the bot's windows are laid out for.
    pub geometry: String,
    /// Everything the session writes: the dbus socket, Chromium profiles, agent-desktop's state root.
    pub state_dir: PathBuf,
    /// The Chromium binary. Bookworm's own package, so the version is the distro's, pinned by image.
    pub chromium: String,
    /// Chromium's DevTools port, on loopback only. Not published: it is this container's own.
    pub cdp_port: u16,
    /// What the bot's browser opens at start.
    pub start_url: String,
    /// How long `/start` waits for `agent-desktop status` to say `granted`.
    pub launch_timeout: Duration,
}

impl Config {
    pub fn from_env() -> Self {
        let state_dir = std::env::var("DESKTOPD_STATE_DIR")
            .unwrap_or_else(|_| "/root/desktop".to_string())
            .into();
        Self {
            display: std::env::var("DESKTOPD_DISPLAY").unwrap_or_else(|_| ":99".to_string()),
            geometry: std::env::var("DESKTOPD_GEOMETRY")
                .unwrap_or_else(|_| "1440x900x24".to_string()),
            state_dir,
            chromium: std::env::var("DESKTOPD_CHROMIUM").unwrap_or_else(|_| "chromium".to_string()),
            cdp_port: std::env::var("DESKTOPD_CDP_PORT")
                .ok()
                .and_then(|port| port.parse().ok())
                .unwrap_or(9222),
            start_url: std::env::var("DESKTOPD_START_URL")
                .unwrap_or_else(|_| "about:blank".to_string()),
            launch_timeout: std::env::var("DESKTOPD_LAUNCH_TIMEOUT_SECS")
                .ok()
                .and_then(|seconds| seconds.parse().ok())
                .map(Duration::from_secs)
                .unwrap_or(Duration::from_secs(90)),
        }
    }

    /// The X socket this display listens on. Xvfb creates it; its presence is "X is up".
    pub fn x_socket(&self) -> PathBuf {
        let number = self.display.trim_start_matches(':');
        PathBuf::from(format!("/tmp/.X11-unix/X{number}"))
    }

    pub fn home(&self) -> PathBuf {
        self.state_dir.join("home")
    }

    pub fn runtime_dir(&self) -> PathBuf {
        self.state_dir.join("run")
    }

    pub fn bus_path(&self) -> PathBuf {
        self.runtime_dir().join("bus")
    }

    /// A Chromium profile directory for one bot profile name.
    ///
    /// The name comes from a request, so it is filtered here as well as at the handler: only
    /// `[A-Za-z0-9._-]` survives, `.`/`..` are refused outright, and the result is one path
    /// component. Nothing is silently rewritten — a name that does not survive the filter is an
    /// error, because a profile that quietly points somewhere else is worse than a refusal.
    pub fn profile_dir(&self, profile: &str) -> Result<PathBuf, String> {
        let plain = !profile.is_empty()
            && profile != "."
            && profile != ".."
            && !profile.starts_with('.')
            && profile
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if !plain {
            return Err(format!(
                "profile {profile:?} is not a plain name: use letters, digits, '-', '_' or '.'"
            ));
        }
        Ok(self.state_dir.join("profiles").join(profile))
    }
}

/// Is a process with this `comm` running? Read from `/proc`, because `pgrep` is a package and this
/// answer is needed on a box that may not have it.
pub fn proc_running(comm: &str) -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().filter(|pid| pid.chars().all(|c| c.is_ascii_digit())) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/comm")) else {
            continue;
        };
        if text.trim() == comm {
            return true;
        }
    }
    false
}

/// One child this process started, with the name and pid used in `/start`'s `steps`.
struct Spawned {
    what: &'static str,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    waiter: tokio::task::JoinHandle<()>,
    pid: u32,
}

impl Spawned {
    fn new(what: &'static str, mut child: Child) -> Self {
        let pid = child.id().unwrap_or(0);
        // The session may sit idle indefinitely. Wait independently of its mutex.
        // Dropping a replaced slot closes the channel and stops its old process.
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let waiter = tokio::spawn(async move {
            tokio::select! {
                _ = child.wait() => {}
                _ = stopped => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                }
            }
        });
        Self { what, stop: Some(stop), waiter, pid }
    }

    fn alive(&mut self) -> bool {
        !self.waiter.is_finished()
    }

    /// `"xvfb:1234"` — the line `/start` returns, so an operator can `docker exec … ps` one pid.
    fn step(&self) -> String {
        format!("{}:{}", self.what, self.pid)
    }

    async fn kill(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
            let _ = (&mut self.waiter).await;
        }
    }
}

/// The running desktop. Fields are `Option` because each piece starts on its own, and a failure part
/// way through leaves the rest inspectable rather than throwing away what did come up.
#[derive(Default)]
pub struct Session {
    /// The profile whose Chromium is running: a second `/start` with the same name is a no-op and a
    /// different one replaces the browser instead of adding a second.
    profile: Option<String>,
    xvfb: Option<Spawned>,
    dbus: Option<Spawned>,
    atspi: Option<Spawned>,
    wm: Option<Spawned>,
    chromium: Option<Spawned>,
    bus_address: Option<String>,
    atspi_address: Option<String>,
    /// When `agent-desktop` last said `granted`. `ready_for` trusts it for [`READY_WINDOW`], so a
    /// read does not pay for a subprocess on every request; after that it re-asks.
    granted_at: Option<Instant>,
}

/// How long a `granted` answer is trusted without asking again.
pub const READY_WINDOW: Duration = Duration::from_secs(20);

impl Session {
    /// `Ok(steps)` when the desktop is up and `agent-desktop` says accessibility is granted.
    ///
    /// Idempotent by construction: every step checks its own liveness first, so calling `/start`
    /// twice does not spawn a second Xvfb onto a display number that is already taken (Xvfb would
    /// refuse, and the session would then be missing its bus).
    pub async fn ensure(
        &mut self,
        cfg: &Config,
        profile: &str,
        agent: &Path,
    ) -> Result<Vec<String>, String> {
        let profile_dir = cfg.profile_dir(profile)?;
        for dir in [&profile_dir, &cfg.home(), &cfg.runtime_dir()] {
            std::fs::create_dir_all(dir)
                .map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
        }
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(cfg.runtime_dir(), std::fs::Permissions::from_mode(0o700));
        }

        let mut steps = Vec::new();

        // 1. X -------------------------------------------------------------------------------------
        if !self.xvfb.as_mut().is_some_and(Spawned::alive) || !cfg.x_socket().exists() {
            let mut command = Command::new("Xvfb");
            command
                .arg(&cfg.display)
                .arg("-screen")
                .arg("0")
                .arg(&cfg.geometry)
                .arg("-nolisten")
                .arg("tcp")
                .arg("-ac")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let child = command
                .spawn()
                .map_err(|err| format!("cannot start Xvfb (is xvfb installed?): {err}"))?;
            let spawned = Spawned::new("xvfb", child);
            steps.push(spawned.step());
            self.xvfb = Some(spawned);
            wait_for(Duration::from_secs(10), || cfg.x_socket().exists())
                .await
                .map_err(|_| format!("Xvfb did not create {}", cfg.x_socket().display()))?;
        }

        // 2. The session bus -----------------------------------------------------------------------
        if !self.dbus.as_mut().is_some_and(Spawned::alive) || self.bus_address.is_none() {
            let mut command = Command::new("dbus-daemon");
            command
                .arg("--session")
                .arg("--nofork")
                .arg("--print-address=1")
                .arg(format!("--address=unix:path={}", cfg.bus_path().display()))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let mut child = command
                .spawn()
                .map_err(|err| format!("cannot start dbus-daemon (is dbus-x11 installed?): {err}"))?;
            let address = read_first_line(&mut child, Duration::from_secs(5))
                .await
                .ok_or_else(|| "dbus-daemon printed no address".to_string())?;
            self.bus_address = Some(address.trim().to_string());
            let spawned = Spawned::new("dbus", child);
            steps.push(spawned.step());
            self.dbus = Some(spawned);
        }

        // 3. The accessibility bus -----------------------------------------------------------------
        if !self.atspi.as_mut().is_some_and(Spawned::alive) || self.atspi_address.is_none() {
            let launcher = atspi_launcher().ok_or_else(|| {
                "cannot start at-spi-bus-launcher (is at-spi2-core installed?): it is in none of \
                 /usr/libexec, /usr/lib/at-spi2-core, /usr/lib, or PATH"
                    .to_string()
            })?;
            let mut command = Command::new(&launcher);
            command
                .arg("--launch-immediately")
                .env("DBUS_SESSION_BUS_ADDRESS", self.bus(cfg))
                .env("HOME", cfg.home())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let child = command
                .spawn()
                .map_err(|err| format!("cannot start {}: {err}", launcher.display()))?;
            let spawned = Spawned::new("atspi", child);
            steps.push(spawned.step());
            self.atspi = Some(spawned);
            // The launcher registers `org.a11y.Bus`; asking for the address is what proves the bus
            // is real, and the answer is what every child is given.
            self.atspi_address = Some(self.query_a11y_address(cfg).await?);
            // …and then the switch that actually turns accessibility *on*. Measured: with the bus
            // up and the address exported, `agent-desktop status` already says `granted`, but
            // Chromium does not register with the AT-SPI registry until `org.a11y.Status.IsEnabled`
            // is true on the session bus — `list-apps` returned `{"apps":[]}` with a full window on
            // screen until this line existed, and the tree had a `webarea` with no children.
            self.enable_accessibility(cfg).await?;
            steps.push("a11y:enabled".into());
        }

        // 4. The window manager --------------------------------------------------------------------
        if !self.wm.as_mut().is_some_and(Spawned::alive) || !proc_running("openbox") {
            let mut command = Command::new("openbox");
            command
                .env("DISPLAY", &cfg.display)
                .env("HOME", cfg.home())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let child = command
                .spawn()
                .map_err(|err| format!("cannot start openbox (is openbox installed?): {err}"))?;
            let spawned = Spawned::new("openbox", child);
            steps.push(spawned.step());
            self.wm = Some(spawned);
            wait_for(Duration::from_secs(10), || proc_running("openbox"))
                .await
                .map_err(|_| "openbox did not stay up".to_string())?;
        }

        // 5. Chromium ------------------------------------------------------------------------------
        let browser_live = self.chromium.as_mut().is_some_and(Spawned::alive);
        if self.profile.as_deref() != Some(profile) || !browser_live {
            if let Some(mut old) = self.chromium.take() {
                old.kill().await;
            }
            let env = self.env(cfg);
            let window_size = window_size(&cfg.geometry);
            let mut command = Command::new(&cfg.chromium);
            command
                .arg(format!("--remote-debugging-port={}", cfg.cdp_port))
                .arg("--remote-debugging-address=127.0.0.1")
                .arg(format!("--user-data-dir={}", profile_dir.display()))
                .arg(format!("--window-size={window_size}"))
                .arg("--no-sandbox")
                .arg("--disable-dev-shm-usage")
                .arg("--disable-gpu")
                .arg("--no-first-run")
                .arg("--no-default-browser-check")
                .arg("--force-renderer-accessibility")
                .arg(&cfg.start_url)
                .env_clear()
                .envs(env.iter().map(|(k, v)| (k.clone(), v.clone())))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let child = command.spawn().map_err(|err| {
                format!("cannot start {} (is chromium installed?): {err}", cfg.chromium)
            })?;
            let spawned = Spawned::new("chromium", child);
            steps.push(spawned.step());
            self.chromium = Some(spawned);
            self.profile = Some(profile.to_string());
        }

        // 6. Wait for the accessibility bridge to answer --------------------------------------------
        let deadline = Instant::now() + cfg.launch_timeout;
        loop {
            if self.accessibility_granted(cfg, agent).await {
                break;
            }
            if Instant::now() >= deadline {
                let state = self
                    .accessibility_state(cfg, agent)
                    .await
                    .unwrap_or_else(|| "unknown".into());
                return Err(format!(
                    "agent-desktop still reports accessibility {state:?} after {}s: the AT-SPI \
                     bridge did not attach (check `at-spi-bus-launcher` and GTK_MODULES=gail:atk-bridge)",
                    cfg.launch_timeout.as_secs()
                ));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }

        // 7. One throwaway snapshot, retried -------------------------------------------------------
        // Chromium builds its web-content tree on the first accessibility request, not at load, and
        // it registers with the AT-SPI registry a beat after the bus says `granted` — a snapshot in
        // that gap answers `APP_NOT_FOUND ("No running application matches 'chromium'")`. Retrying
        // here means the caller's first snapshot is the page, not a race. Best effort: a warm-up
        // that never succeeds is the next step's error to report, not this one's.
        let mut warmed = false;
        let warm_deadline = Instant::now() + cfg.launch_timeout;
        while Instant::now() < warm_deadline {
            let warm = crate::exec::run(
                &agent.to_path_buf(),
                &self.env(cfg),
                &["snapshot".to_string(), "--interactive-only".to_string()],
                Duration::from_secs(10),
            )
            .await;
            if warm.as_ref().is_ok_and(|run| run.ok) {
                warmed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if warmed {
            steps.push("warm".into());
        }

        self.granted_at = Some(Instant::now());
        Ok(steps)
    }

    /// Is the desktop up **for this profile**, by cheap evidence only?
    ///
    /// A `docker start` that has not finished is `false`; a session that came up for another bot is
    /// also `false` (its Chromium would have to be replaced, which `ensure` does). The accessibility
    /// answer is the remembered one: asking the CLI on every read would spend a process per request
    /// to learn something that changes only when the bus dies.
    pub fn ready_for(&self, cfg: &Config, profile: &str) -> bool {
        self.profile.as_deref() == Some(profile)
            && cfg.x_socket().exists()
            && self.wm.as_ref().is_some()
            && proc_running("openbox")
            && self.chromium.as_ref().is_some()
            && self
                .granted_at
                .is_some_and(|at| at.elapsed() < READY_WINDOW)
    }

    pub fn bus(&self, cfg: &Config) -> String {
        self.bus_address
            .clone()
            .unwrap_or_else(|| format!("unix:path={}", cfg.bus_path().display()))
    }

    /// The environment every `agent-desktop` call runs with, and that Chromium is started with.
    ///
    /// `env_clear()` is the rule at each call site: the daemon's own environment (`DESKTOPD_TOKEN`
    /// above all) must not reach a child, so a child gets exactly this list and nothing else.
    pub fn env(&self, cfg: &Config) -> Vec<(String, String)> {
        let mut env = vec![
            ("PATH".to_string(), "/usr/local/bin:/usr/bin:/bin".to_string()),
            ("HOME".to_string(), cfg.home().display().to_string()),
            ("DISPLAY".to_string(), cfg.display.clone()),
            (
                "XDG_CONFIG_HOME".to_string(),
                cfg.home().join(".config").display().to_string(),
            ),
            (
                "XDG_CACHE_HOME".to_string(),
                cfg.home().join(".cache").display().to_string(),
            ),
            (
                "XDG_DATA_HOME".to_string(),
                cfg.home().join(".local/share").display().to_string(),
            ),
            (
                "XDG_RUNTIME_DIR".to_string(),
                cfg.runtime_dir().display().to_string(),
            ),
            ("DBUS_SESSION_BUS_ADDRESS".to_string(), self.bus(cfg)),
            // GTK3 loads the ATK bridge only when a module asks for it. This is the single line that
            // turns a Chromium window into a tree `snapshot` can walk.
            ("GTK_MODULES".to_string(), "gail:atk-bridge".to_string()),
            ("LANG".to_string(), "C.UTF-8".to_string()),
        ];
        if let Some(address) = &self.atspi_address {
            env.push(("AT_SPI_BUS_ADDRESS".to_string(), address.clone()));
        }
        env
    }

    /// Turn accessibility **on** for the whole session: `org.a11y.Status.IsEnabled` (and
    /// `ScreenReaderEnabled`) on the accessibility bus.
    ///
    /// This is the difference between "the bus exists" and "apps register with it". `agent-desktop
    /// status` reports `granted` either way — it only checks that the bus answers — but Chromium's
    /// Linux bridge reads this property at startup and, when it is false, never registers with
    /// `org.a11y.atspi.Registry`. Measured in this image: full window on screen, `list-apps`
    /// `{"apps":[]}`, before; the app and its 78-node tree after.
    async fn enable_accessibility(&self, cfg: &Config) -> Result<(), String> {
        let mut failures = Vec::new();
        for property in ["IsEnabled", "ScreenReaderEnabled"] {
            let property_arg = format!("string:{property}");
            let mut command = Command::new("dbus-send");
            command
                .arg("--session")
                .arg("--print-reply")
                .arg("--dest=org.a11y.Bus")
                .arg("/org/a11y/bus")
                .arg("org.freedesktop.DBus.Properties.Set")
                .arg("string:org.a11y.Status")
                .arg(property_arg)
                .arg("variant:boolean:true")
                .env("DBUS_SESSION_BUS_ADDRESS", self.bus(cfg))
                .env("HOME", cfg.home())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            match tokio::time::timeout(Duration::from_secs(5), command.output()).await {
                Ok(Ok(output)) if output.status.success() => {}
                Ok(Ok(output)) => failures.push(format!(
                    "{property}: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )),
                Ok(Err(err)) => return Err(format!("cannot run dbus-send: {err}")),
                Err(_) => failures.push(format!("{property}: dbus-send timed out")),
            }
        }
        if failures.is_empty() {
            return Ok(());
        }
        Err(format!(
            "could not enable accessibility on org.a11y.Status: {}",
            failures.join("; ")
        ))
    }

    /// Ask the session bus for the accessibility bus's address, through `dbus-send`.
    ///
    /// `dbus-send` ships with dbus itself, which keeps a C dbus binding out of this crate's
    /// dependency graph for one query.
    async fn query_a11y_address(&self, cfg: &Config) -> Result<String, String> {
        let mut last = String::from("no answer");
        for _ in 0..20 {
            let mut command = Command::new("dbus-send");
            command
                .args([
                    "--session",
                    "--print-reply=literal",
                    "--dest=org.a11y.Bus",
                    "/org/a11y/bus",
                    "org.a11y.Bus.GetAddress",
                ])
                .env("DBUS_SESSION_BUS_ADDRESS", self.bus(cfg))
                .env("HOME", cfg.home())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            match tokio::time::timeout(Duration::from_secs(5), command.output()).await {
                Ok(Ok(output)) if output.status.success() => {
                    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                    let address = text.split_whitespace().last().unwrap_or_default().to_string();
                    if address.starts_with("unix:") {
                        return Ok(address);
                    }
                    last = format!("org.a11y.Bus answered {text:?}");
                }
                Ok(Ok(output)) => {
                    last = String::from_utf8_lossy(&output.stderr).trim().to_string();
                }
                Ok(Err(err)) => return Err(format!("cannot run dbus-send: {err}")),
                Err(_) => last = "dbus-send timed out".to_string(),
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        Err(format!(
            "the AT-SPI bus did not answer org.a11y.Bus.GetAddress: {last}"
        ))
    }

    /// `agent-desktop status` as JSON, or `None` when the binary is missing or the call failed.
    pub async fn status(&self, cfg: &Config, agent: &Path) -> Option<Value> {
        let run = crate::exec::run(
            &agent.to_path_buf(),
            &self.env(cfg),
            &["status".to_string()],
            Duration::from_secs(15),
        )
        .await
        .ok()?;
        if !run.ok {
            return None;
        }
        serde_json::from_str(&run.stdout).ok()
    }

    /// The accessibility state the CLI reports: `granted`, `not_granted`, `unknown` — or nothing.
    pub async fn accessibility_state(&self, cfg: &Config, agent: &Path) -> Option<String> {
        let status = self.status(cfg, agent).await?;
        Some(
            status["data"]["permissions"]["accessibility"]["state"]
                .as_str()
                .unwrap_or("unknown")
                .to_string(),
        )
    }

    pub async fn accessibility_granted(&self, cfg: &Config, agent: &Path) -> bool {
        self.accessibility_state(cfg, agent).await.as_deref() == Some("granted")
    }

    /// X up, WM up, a11y granted. All three, because a snapshot needs all three: without the WM the
    /// CLI answers `native_window_unproven`, and without X there is no tree at all.
    pub async fn health(&self, cfg: &Config, agent: &Path) -> Health {
        let xvfb = self.xvfb.as_ref().is_some() && cfg.x_socket().exists();
        let wm = self.wm.as_ref().is_some() && proc_running("openbox");
        let accessibility = self.accessibility_state(cfg, agent).await;
        Health {
            ok: xvfb && wm && accessibility.as_deref() == Some("granted"),
            display: cfg.display.clone(),
            wm,
            accessibility,
            xvfb,
        }
    }

    /// Everything this daemon started, stopped in the order that lets the bus die last.
    pub async fn shutdown(&mut self) {
        for slot in [
            &mut self.chromium,
            &mut self.wm,
            &mut self.atspi,
            &mut self.dbus,
            &mut self.xvfb,
        ] {
            if let Some(child) = slot.as_mut() {
                child.kill().await;
            }
            slot.take();
        }
        self.profile = None;
        self.bus_address = None;
        self.atspi_address = None;
        self.granted_at = None;
    }
}

/// What `/health` reports. `ok` is the conjunction; the parts are there so an operator can see
/// *which* part is missing without reading logs.
pub struct Health {
    pub ok: bool,
    pub display: String,
    pub wm: bool,
    pub accessibility: Option<String>,
    pub xvfb: bool,
}

/// `1440x900x24` → `1440,900` for Chromium's `--window-size`.
fn window_size(geometry: &str) -> String {
    let mut parts = geometry.split('x');
    let width = parts.next().unwrap_or("1440");
    let height = parts.next().unwrap_or("900");
    format!("{width},{height}")
}

/// The launcher's path is a Debian packaging detail that has moved between releases, so both known
/// candidates and `PATH` are tried rather than one hard-coded path.
fn atspi_launcher() -> Option<PathBuf> {
    for candidate in [
        "/usr/libexec/at-spi-bus-launcher",
        "/usr/lib/at-spi2-core/at-spi-bus-launcher",
        "/usr/lib/at-spi-bus-launcher",
    ] {
        let path = PathBuf::from(candidate);
        if path.exists() {
            return Some(path);
        }
    }
    for dir in std::env::var("PATH").unwrap_or_default().split(':') {
        let candidate = Path::new(dir).join("at-spi-bus-launcher");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

/// Poll `check` until it is true or the deadline passes.
async fn wait_for(timeout: Duration, mut check: impl FnMut() -> bool) -> Result<(), ()> {
    let deadline = Instant::now() + timeout;
    loop {
        if check() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// First line of a child's stdout, with a deadline. Used for `dbus-daemon --print-address=1`.
async fn read_first_line(child: &mut Child, timeout: Duration) -> Option<String> {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let stdout = child.stdout.take()?;
    let mut lines = BufReader::new(stdout).lines();
    match tokio::time::timeout(timeout, lines.next_line()).await {
        Ok(Ok(Some(line))) => Some(line),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            display: ":99".into(),
            geometry: "1440x900x24".into(),
            state_dir: std::env::temp_dir().join("desktopd-test"),
            chromium: "chromium".into(),
            cdp_port: 9222,
            start_url: "about:blank".into(),
            launch_timeout: Duration::from_secs(1),
        }
    }

    /// The display number is the contract between Xvfb, `DISPLAY` and the socket: a mismatch is a
    /// session that starts and cannot be seen.
    #[test]
    fn the_display_number_drives_the_x_socket() {
        assert_eq!(config().x_socket(), PathBuf::from("/tmp/.X11-unix/X99"));
        let mut other = config();
        other.display = ":7".into();
        assert_eq!(other.x_socket(), PathBuf::from("/tmp/.X11-unix/X7"));
    }

    #[test]
    fn the_geometry_splits_into_a_window_size() {
        assert_eq!(window_size("1440x900x24"), "1440,900");
        assert_eq!(window_size("800x600x24"), "800,600");
    }

    /// A profile name arrives in a request body and becomes a directory component. This is the one
    /// place a traversal would be created, and it is refused rather than sanitised into a different
    /// path.
    #[test]
    fn a_profile_name_cannot_escape_the_state_directory() {
        let cfg = config();
        assert!(cfg.profile_dir("default").is_ok());
        assert!(cfg.profile_dir("work-2_a.b").is_ok());
        for bad in [
            "../etc",
            "/etc/passwd",
            "a/b",
            "..",
            ".",
            "",
            "with space",
            ".hidden",
        ] {
            assert!(
                cfg.profile_dir(bad).is_err(),
                "{bad:?} must be refused as a profile name"
            );
        }
    }

    /// The child environment is an allow-list: `env_clear()` at every call site means this list is
    /// everything a child sees, so a token in this daemon's own environment cannot leak into the
    /// browser or the CLI.
    #[test]
    fn the_child_environment_carries_no_secrets() {
        let cfg = config();
        let session = Session::default();
        let env = session.env(&cfg);
        assert!(
            env.iter()
                .any(|(key, value)| key == "GTK_MODULES" && value == "gail:atk-bridge"),
            "the ATK bridge module must be in the child environment"
        );
        assert!(env.iter().any(|(key, value)| key == "DISPLAY" && value == ":99"));
        for (key, _) in &env {
            assert!(
                !key.contains("TOKEN"),
                "the child environment must not carry {key}"
            );
        }
    }

    /// A fresh session is not healthy: X is not up, no WM is running, and the CLI has not been asked.
    #[test]
    fn a_session_that_never_started_has_nothing_to_report() {
        let session = Session::default();
        assert!(session.xvfb.is_none());
        assert!(session.wm.is_none());
        assert!(session.bus_address.is_none());
    }
}

#[cfg(all(test, target_os = "linux"))]
#[tokio::test]
async fn reaps_idle_and_stopped_session_children() {
    for _ in 0..3 {
        let mut idle = Spawned::new("idle", Command::new("true").spawn().unwrap());
        let mut running = Spawned::new("running", Command::new("sleep").arg("60").spawn().unwrap());
        // No health check, alive() or second start to collect the exit.
        tokio::time::timeout(Duration::from_secs(5), async {
            while std::path::Path::new(&format!("/proc/{}", idle.pid)).exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.expect("idle child was not reaped");
        assert!(!idle.alive());
        assert!(running.alive());
        running.kill().await;
        assert!(!std::path::Path::new(&format!("/proc/{}", running.pid)).exists());
    }
}
