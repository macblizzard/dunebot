//! The bot's **desktop** — the session on the bot's own screen, not just a window manager.
//!
//! `display_host.rs` used to start `fluxbox` and stop there: the screen came up as a grey rectangle
//! with a `Workspace 1` pill, which is what the owner saw and reported. A window manager is not a
//! desktop. This module is the difference, and it is deliberately assembled from small, native pieces:
//!
//! | what | binary | package |
//! | --- | --- | --- |
//! | window manager, right-click root menu | `openbox` | `openbox` |
//! | panel: launchers, window list, clock | `tint2` | `tint2` |
//! | desktop icons | `pcmanfm` | `pcmanfm` |
//! | terminal | `lxterminal` | `lxterminal` |
//! | wallpaper | `xwallpaper` | `xwallpaper` |
//! | window list / geometry / activation | `xprop`, `xwininfo`, `xdotool` | same |
//!
//! Everything it needs to *read* is embedded: [`WALLPAPER_PNG`], [`START_PAGE_HTML`] and the three
//! panel icons are `include_bytes!`ed, written to the bot's display directory at start, and used from
//! there. A runtime that fetched a wallpaper would be a runtime that shows a grey rectangle on a host
//! with no network — which is most of them, and exactly the failure this replaces.
//!
//! ## What is generated, and where
//!
//! `<state>/display/desktop/<profile>/` holds one bot's session:
//!
//! ```text
//! openbox/rc.xml, openbox/menu.xml     the WM's config and its root menu
//! tint2/tint2rc                        the panel
//! pcmanfm/dunebot/pcmanfm.conf         wallpaper + icon policy
//! user-dirs.dirs                       where pcmanfm finds the icon files
//! Desktop/{terminal,files,browser}.desktop
//! applications/{terminal,files,browser}.desktop   the panel's launchers
//! wallpaper.png, start.html, icons/*.png
//! ```
//!
//! Children run with `XDG_CONFIG_HOME` pointing at that directory, so `openbox`, `tint2` and
//! `pcmanfm` each read *this bot's* files and cannot pick up the owner's personal desktop settings on
//! a host that has them. `HOME` is left alone: a bot's `~` is its harness home, and changing it here
//! would change where its own tools look.
//!
//! ## What it is not
//!
//! Not a session manager: there is no `dbus-daemon`, no `xdg-desktop-portal` and no lock screen. The
//! screen is a place for a browser and a terminal window, not a place to keep secrets — which is also
//! why the browser fills passwords from the host's own store instead of typing them here.

use std::path::{Path, PathBuf};
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The wallpaper, embedded. 1440×900, sand on dusk, 71 KB — small enough that embedding beats a
/// package, and "no external fetch at runtime" is then a property of the binary.
pub const WALLPAPER_PNG: &[u8] = include_bytes!("../assets/desktop/wallpaper.png");

/// The browser's start page: the same dusk, one self-contained file.
pub const START_PAGE_HTML: &str = include_str!("../assets/desktop/start.html");
const ICON_TERMINAL: &[u8] = include_bytes!("../assets/desktop/icons/terminal.png");
const ICON_FILES: &[u8] = include_bytes!("../assets/desktop/icons/files.png");
const ICON_BROWSER: &[u8] = include_bytes!("../assets/desktop/icons/browser.png");

/// One thing the desktop is made of: the binary it runs and the package that ships it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Component {
    /// The executable, looked up on `PATH` (or `DUNE_<BINARY>_BIN`).
    pub binary: &'static str,
    /// The Alpine package that provides it — the list `apk add` prints in a refusal must match this.
    pub package: &'static str,
    /// The distro name, for the one-sentence refusal on a Debian host.
    pub debian: &'static str,
    /// What it is, for the docs and the status answer.
    pub role: &'static str,
}

/// Everything the session runs, in the order it is started. **This is the package list**: the test in
/// this module reads `deploy/docker/Dockerfile.full` and requires every `package` here to be in its
/// `apk add` line, so the table and the image cannot drift apart.
pub const COMPONENTS: &[Component] = &[
    Component { binary: "openbox", package: "openbox", debian: "openbox", role: "window manager and root menu" },
    Component { binary: "tint2", package: "tint2", debian: "tint2", role: "panel: launchers, window list, clock" },
    Component { binary: "pcmanfm", package: "pcmanfm", debian: "pcmanfm", role: "desktop icons and wallpaper" },
    Component { binary: "lxterminal", package: "lxterminal", debian: "lxterminal", role: "terminal" },
    Component { binary: "xwallpaper", package: "xwallpaper", debian: "xwallpaper", role: "wallpaper" },
    Component { binary: "xprop", package: "xprop", debian: "x11-utils", role: "the window list and its titles" },
    Component { binary: "xwininfo", package: "xwininfo", debian: "x11-utils", role: "each window's geometry" },
    Component { binary: "xdotool", package: "xdotool", debian: "xdotool", role: "activate a window by id" },
];

/// Binaries this module can run but that the session survives without. `MANAGERS` in `display_host`
/// uses the first as a fallback on an image built before this module existed.
pub const FALLBACK_MANAGERS: [&str; 2] = ["openbox", "fluxbox"];

fn lookup(name: &str) -> Option<PathBuf> {
    crate::display_host::lookup(name)
}

/// Which components are not installed, in table order.
pub fn missing() -> Vec<String> {
    COMPONENTS
        .iter()
        .filter(|component| lookup(component.binary).is_none())
        .map(|component| component.binary.to_string())
        .collect()
}

/// The refusal: one sentence, naming what is absent and the command that installs it.
///
/// The package list is derived from [`COMPONENTS`], not typed twice: a component added to the table
/// and forgotten in this sentence would be a sentence that cannot fix the machine it describes.
pub fn refusal(absent: &[String]) -> String {
    let what = match absent {
        [] => "the desktop packages".to_string(),
        [one] => one.clone(),
        many => format!("{} and {}", many[..many.len() - 1].join(", "), many[many.len() - 1]),
    };
    let verb = if absent.len() == 1 { "is" } else { "are" };
    let apk: Vec<&str> = COMPONENTS.iter().map(|component| component.package).collect();
    let apt: Vec<&str> = COMPONENTS.iter().map(|component| component.debian).collect();
    format!(
        "this host has no desktop: {what} {verb} not installed — install the desktop packages \
         (`apk add {}` on Alpine, `apt-get install {}` on Debian) and restart duned",
        dedup(apk).join(" "),
        dedup(apt).join(" ")
    )
}

fn dedup(list: Vec<&'static str>) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for item in list {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// `<state>/display/desktop/<profile>` — this bot's session files.
pub fn dir(home: &Path, profile: &str) -> PathBuf {
    home.join("display").join("desktop").join(profile)
}

/// The paths one prepared session needs, handed back so a caller (and a test) can name them.
#[derive(Clone, Debug)]
pub struct Prepared {
    pub dir: PathBuf,
    pub wallpaper: PathBuf,
    pub start_page: PathBuf,
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn write_mode(path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    write(path, bytes)?;
    // A .desktop file a file manager will run has to be executable; the bit is the whole of "trusted"
    // for pcmanfm, which has no other consent prompt in this session.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Write everything the session reads. Idempotent: every file is rewritten from the embedded copy, so
/// an upgraded binary's new wallpaper or menu reaches the next start without a migration step.
pub fn prepare(home: &Path, profile: &str) -> Result<Prepared, String> {
    let dir = dir(home, profile);
    let wallpaper = dir.join("wallpaper.png");
    let start_page = dir.join("start.html");
    write(&wallpaper, WALLPAPER_PNG)?;
    write(&start_page, START_PAGE_HTML.as_bytes())?;
    for (name, bytes) in [
        ("terminal", ICON_TERMINAL),
        ("files", ICON_FILES),
        ("browser", ICON_BROWSER),
    ] {
        write(&dir.join("icons").join(format!("{name}.png")), bytes)?;
    }

    // Executables, resolved now so the menu, the panel and the icons all name the same absolute path.
    //
    // A binary that is not installed is written by its bare name rather than refused here: these files
    // are read by openbox, tint2 and pcmanfm when they start, and the thing that decides whether a
    // desktop can start at all is `start` (a window manager) — a `.desktop` entry pointing at a
    // `lxterminal` that is not installed fails when it is clicked, in the log, with the command in it.
    let resolved = |name: &str| lookup(name).unwrap_or_else(|| PathBuf::from(name));
    let terminal = resolved("lxterminal");
    let files = resolved("pcmanfm");
    let browser = resolved("chromium");

    // The three launchers exist twice on purpose: `applications/` is tint2's, `Desktop/` is
    // pcmanfm's. One file could not be in two places, and both readers expect their own directory.
    let entries: [(&str, &str, &str, &Path, &str); 3] = [
        ("terminal", "Terminal", "Shell on this desktop", terminal.as_path(), "icons/terminal.png"),
        ("files", "Files", "Browse the bot's home", files.as_path(), "icons/files.png"),
        ("browser", "Browser", "The bot's Chromium", browser.as_path(), "icons/browser.png"),
    ];
    for (name, label, comment, exec, icon) in entries {
        let body = format!(
            "[Desktop Entry]\nType=Application\nVersion=1.0\nName={label}\nComment={comment}\n\
             Exec={}\nIcon={}\nTerminal=false\nCategories=System;Utility;\n",
            exec.display(),
            dir.join(icon).display()
        );
        let file = format!("{name}.desktop");
        write_mode(&dir.join("applications").join(&file), body.as_bytes(), 0o755)?;
        write_mode(&dir.join("Desktop").join(&file), body.as_bytes(), 0o755)?;
    }

    // Where pcmanfm looks for the icons it draws on the root window. The `$HOME` here is the child's,
    // and this file deliberately points somewhere absolute instead: a shared /data would otherwise
    // give every bot the same icons.
    let desktop_dir = dir.join("Desktop");
    write(
        &dir.join("user-dirs.dirs"),
        format!("XDG_DESKTOP_DIR=\"{}\"\n", desktop_dir.display()).as_bytes(),
    )?;

    write(&dir.join("openbox").join("menu.xml"), menu_xml(&dir).as_bytes())?;
    write(&dir.join("openbox").join("rc.xml"), rc_xml().as_bytes())?;
    write(&dir.join("tint2").join("tint2rc"), tint2rc(&dir).as_bytes())?;
    write(
        &dir.join("pcmanfm").join("dunebot").join("pcmanfm.conf"),
        pcmanfm_conf().as_bytes(),
    )?;
    Ok(Prepared { dir, wallpaper, start_page })
}

fn menu_xml(dir: &Path) -> String {
    let terminal = lookup("lxterminal").map(|p| p.display().to_string()).unwrap_or_else(|| "lxterminal".into());
    let files = lookup("pcmanfm").map(|p| p.display().to_string()).unwrap_or_else(|| "pcmanfm".into());
    let browser = lookup("chromium").map(|p| p.display().to_string()).unwrap_or_else(|| "chromium".into());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<openbox_menu xmlns="http://openbox.org/3.4/menu">
  <menu id="root-menu" label="Dunebot">
    <item label="Terminal">
      <action name="Execute"><command>{terminal}</command></action>
    </item>
    <item label="Files">
      <action name="Execute"><command>{files} {desktop}</command></action>
    </item>
    <item label="Browser">
      <action name="Execute"><command>{browser}</command></action>
    </item>
    <separator/>
    <item label="Restart panel">
      <action name="Execute"><command>killall -HUP tint2</command></action>
    </item>
    <item label="Reconfigure openbox"><action name="Reconfigure"/></item>
  </menu>
</openbox_menu>
"#,
        terminal = xml(&terminal),
        files = xml(&files),
        browser = xml(&browser),
        desktop = xml(&dir.join("Desktop").display().to_string()),
    )
}

fn rc_xml() -> String {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<openbox_config xmlns="http://openbox.org/3.4/rc">
  <theme>
    <name>Clearlooks</name>
    <titleLayout>NLIMC</titleLayout>
    <font place="ActiveWindow"><name>sans</name><size>9</size><weight>bold</weight></font>
    <font place="InactiveWindow"><name>sans</name><size>9</size></font>
    <font place="MenuHeader"><name>sans</name><size>9</size></font>
    <font place="MenuItem"><name>sans</name><size>9</size></font>
  </theme>
  <desktops>
    <number>1</number>
    <names><name>desktop</name></names>
    <popupTime>0</popupTime>
  </desktops>
  <resize><drawContents>yes</drawContents></resize>
  <focus><focusNew>yes</focusNew><followMouse>no</followMouse></focus>
  <applications/>
</openbox_config>
"#
    .to_string()
}

/// tint2's config, in the flat key=value blocks it expects (each blank-line-separated block is one
/// section, and the keys in it decide its type).
fn tint2rc(dir: &Path) -> String {
    let apps: Vec<String> = ["terminal", "files", "browser"]
        .iter()
        .map(|name| format!("launcher_item_app = {}", dir.join("applications").join(format!("{name}.desktop")).display()))
        .collect();
    format!(
        r#"# Generated by duned at every screen start — edits here are overwritten.

# Backgrounds: 1 = panel, 2 = active task, 3 = hover.
rounded = 5
border_width = 0
background_color = #17151c 90
border_color = #17151c 0

rounded = 5
border_width = 0
background_color = #000000 0
border_color = #000000 0

rounded = 4
border_width = 0
background_color = #c9754d 80
border_color = #000000 0

# Panel
panel_monitor = all
panel_position = bottom center horizontal
panel_size = 100% 30
panel_margin = 0 0
panel_padding = 6 4 6
panel_background_id = 1
wm_menu = 0
panel_dock = 0
panel_items = LTC

# Taskbar
taskbar_mode = single_desktop
taskbar_padding = 6 2 2
taskbar_background_id = 0
taskbar_name = 1
taskbar_name_padding = 3 3
taskbar_name_font = sans 9
taskbar_name_font_color = #cfc7bd 90
taskbar_name_active_font_color = #ffffff 100
taskbar_font = sans 9
taskbar_font_color = #ded7cd 100
taskbar_active_background_id = 2
taskbar_distribute_size = 1

# Launchers
launcher_padding = 2 0 4
launcher_background_id = 0
launcher_icon_size = 20
{apps}

# Clock
time1_format = %H:%M
time1_font = sans bold 10
clock_font_color = #f2ece3 100
clock_padding = 6 0

# Mouse
mouse_middle = none
mouse_right = close
"#,
        apps = apps.join("\n")
    )
}

/// pcmanfm's desktop configuration.
///
/// **It paints no wallpaper on purpose.** Its root window came out black on this image (its
/// gdk-pixbuf carries no PNG loader, and even a BMP it could not show), which covered the picture
/// `xwallpaper` had already drawn. With `wallpaper_mode=none` pcmanfm still owns the desktop icons
/// and the window menu, and the wallpaper stays what `xwallpaper` put there.
fn pcmanfm_conf() -> String {
    "[config]\nbm_open_method=0\n\n[desktop]\nwallpaper=\nwallpaper_mode=none\nshow_documents=0\n\
     show_trash=0\nshow_mounts=0\n"
        .to_string()
}

/// One prepared session's live processes.
#[derive(Clone, Debug, Default)]
pub struct Session {
    /// openbox, tint2 and pcmanfm — what `stop` signals.
    pub pids: Vec<u32>,
    /// Where its files are.
    pub dir: PathBuf,
}

fn spawn(path: &Path, args: &[String], display: u16, dir: &Path, which: &str, log: &Path) -> Result<u32, String> {
    let mut command = Command::new(path);
    command
        .args(args)
        .env("DISPLAY", format!(":{display}"))
        // Per-bot config: openbox, tint2 and pcmanfm read from here and nowhere else.
        .env("XDG_CONFIG_HOME", dir)
        .env("XDG_RUNTIME_DIR", dir.join("run"))
        .stdin(Stdio::null());
    std::fs::create_dir_all(dir.join("run")).ok();
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log.join(format!("desktop.{which}.log")))
        .map_err(|e| format!("cannot open the {which} log under {}: {e}", log.display()))?;
    let errors = file.try_clone().map_err(|e| format!("cannot open the {which} log: {e}"))?;
    command.stdout(Stdio::from(file)).stderr(Stdio::from(errors));
    command
        .spawn()
        .map(crate::reaper::detach)
        .map_err(|e| format!("cannot start {which} ({}): {e}", path.display()))
}

/// Wait for the X socket itself: Xvfb accepts connections a moment after it is forked, and a WM
/// started a millisecond early exits with "cannot open display" and leaves a grey root behind.
fn wait_for_display(display: u16, timeout: Duration) {
    let socket = PathBuf::from(format!("/tmp/.X11-unix/X{display}"));
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline && !socket.exists() {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Start the whole session on one bot's display. `Err` only when no window manager can be started:
/// the panel, the icons and the wallpaper are best effort, because a screen with a WM and no panel is
/// still a screen a bot can use, and a start that refused on the panel would be worse than the grey
/// rectangle it replaces.
pub fn start(display: u16, home: &Path, profile: &str) -> Result<Session, String> {
    let prepared = prepare(home, profile)?;
    let dir = prepared.dir.clone();
    let log = home.join("display");
    std::fs::create_dir_all(&log).ok();
    wait_for_display(display, Duration::from_secs(10));

    // The wallpaper first: it is a one-shot command, and the panel and icons then appear over it
    // instead of over a grey root.
    if let Some(wallpaper) = lookup("xwallpaper") {
        let _ = spawn(
            &wallpaper,
            &["--zoom".to_string(), prepared.wallpaper.display().to_string()],
            display,
            &dir,
            "wallpaper",
            &log,
        );
        std::thread::sleep(Duration::from_millis(150));
    }

    let manager = FALLBACK_MANAGERS
        .iter()
        .find_map(|name| lookup(name))
        .ok_or_else(|| refusal(&["openbox".to_string()]))?;
    let mut pids = Vec::new();
    let openbox = spawn(&manager, &[], display, &dir, "openbox", &log)?;
    pids.push(openbox);
    std::thread::sleep(Duration::from_millis(300));

    if let Some(panel) = lookup("tint2") {
        let config = dir.join("tint2").join("tint2rc");
        if let Ok(child) = spawn(
            &panel,
            &["-c".to_string(), config.display().to_string()],
            display,
            &dir,
            "panel",
            &log,
        ) {
            pids.push(child);
        }
    }

    if let Some(icons) = lookup("pcmanfm") {
        if let Ok(child) = spawn(
            &icons,
            // No path: `--desktop` is the desktop manager, and an argument would open a file
            // manager window on top of it. Its icon directory comes from `user-dirs.dirs`.
            &["--desktop".to_string(), "--profile=dunebot".to_string()],
            display,
            &dir,
            "icons",
            &log,
        ) {
            pids.push(child);
        }
    }

    // And the wallpaper once more, after the icons are up. pcmanfm clears the root when it takes
    // over the desktop, so a picture set before it started is gone; measured: corner (0,0,0) with
    // this call missing, (33,22,48) with it.
    if let Some(wallpaper) = lookup("xwallpaper") {
        std::thread::sleep(Duration::from_millis(700));
        let _ = spawn(
            &wallpaper,
            &["--zoom".to_string(), prepared.wallpaper.display().to_string()],
            display,
            &dir,
            "wallpaper-login",
            &log,
        );
    }

    Ok(Session { pids, dir })
}

/// Kill a session's processes. The X server's own teardown takes the rest with it.
pub fn stop(session: &Session) {
    for pid in &session.pids {
        crate::display_host::terminate(*pid);
    }
}

/// The one-line description of the desktop, for `GET /v1/bots/{bot}/browser` and the docs.
pub fn summarise() -> String {
    COMPONENTS
        .iter()
        .map(|component| format!("{} ({})", component.binary, component.role))
        .collect::<Vec<_>>()
        .join(", ")
}

// ---- windows, launching ------------------------------------------------------------------------

/// One window on the bot's screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub id: String,
    pub desktop: i64,
    pub pid: i64,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub title: String,
}

/// The window ids in `xprop -root _NET_CLIENT_LIST` order.
///
/// `_NET_CLIENT_LIST(WINDOW): window id # 0x03a00003, 0x03a00007` — the EWMH list openbox maintains,
/// which is the only list that contains every managed window (a plain `xwininfo -root -tree` also
/// lists menus, frames and the panel's own windows).
pub fn parse_client_list(text: &str) -> Vec<String> {
    let Some(list) = text.split_once('#').map(|(_, tail)| tail) else { return Vec::new() };
    list.split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| id.to_string())
        .collect()
}

/// Title, desktop and pid out of one `xprop -id … _NET_WM_NAME WM_NAME _NET_WM_DESKTOP _NET_WM_PID`.
///
/// `_NET_WM_NAME(UTF8_STRING) = "Chromium"` is UTF-8 and preferred; `WM_NAME(STRING) = "Chromium"` is
/// the ICCCM fallback. Unset properties print `… = not found.`, which is why each field is optional.
pub fn parse_xprop(text: &str) -> (String, i64, i64) {
    let mut title = String::new();
    let mut desktop = 0;
    let mut pid = 0;
    for line in text.lines() {
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            let value = value.trim();
            if key.starts_with("_NET_WM_NAME") || (title.is_empty() && key.starts_with("WM_NAME")) {
                if let Some(text) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                    if !text.is_empty() {
                        title = text.to_string();
                    }
                }
            } else if key.starts_with("_NET_WM_DESKTOP") {
                desktop = value.trim_end_matches('.').parse().unwrap_or(0);
            } else if key.starts_with("_NET_WM_PID") {
                pid = value.trim_end_matches('.').parse().unwrap_or(0);
            }
        }
    }
    (title, desktop, pid)
}

/// Geometry out of `xwininfo -id …`: `(x, y, width, height)` in screen pixels.
pub fn parse_xwininfo(text: &str) -> Option<(i64, i64, i64, i64)> {
    let mut x = None;
    let mut y = None;
    let mut w = None;
    let mut h = None;
    for line in text.lines() {
        let line = line.trim();
        let number = |line: &str| line.rsplit(':').next().and_then(|v| v.trim().parse::<i64>().ok());
        if line.starts_with("Absolute upper-left X:") {
            x = number(line);
        } else if line.starts_with("Absolute upper-left Y:") {
            y = number(line);
        } else if line.starts_with("Width:") {
            w = number(line);
        } else if line.starts_with("Height:") {
            h = number(line);
        }
    }
    Some((x?, y?, w?, h?))
}

fn run(capture: bool, program: &Path, args: &[String], display: u16) -> Result<String, String> {
    let mut command = Command::new(program);
    command.args(args).env("DISPLAY", format!(":{display}")).stdin(Stdio::null());
    if capture {
        let output = command
            .output()
            .map_err(|e| format!("cannot run {}: {e}", program.display()))?;
        if !output.status.success() {
            return Err(format!(
                "{} exited {}: {}",
                program.display(),
                output.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        return Ok(String::from_utf8_lossy(&output.stdout).to_string());
    }
    command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(crate::reaper::detach)
        .map(|_| String::new())
        .map_err(|e| format!("cannot run {}: {e}", program.display()))
}

/// `GET /v1/bots/{bot}/desktop/windows` — every managed window on this bot's screen.
///
/// `xprop` for the list and each window's identity, `xwininfo` for its geometry: two X utilities the
/// image already had to have, instead of a window-manager-specific helper. (`wmctrl` would do both in
/// one call and is **not** in Alpine 3.22 — the image would not build with it, which is how this was
/// found.)
pub fn windows(display: u16) -> Result<Vec<Window>, String> {
    let xprop = lookup("xprop").ok_or_else(|| refusal(&["xprop".to_string()]))?;
    let xwininfo = lookup("xwininfo").ok_or_else(|| refusal(&["xwininfo".to_string()]))?;
    let root = run(
        true,
        &xprop,
        &["-root".into(), "_NET_CLIENT_LIST".into()],
        display,
    )?;
    let mut windows = Vec::new();
    for id in parse_client_list(&root) {
        let identity = run(
            true,
            &xprop,
            &[
                "-id".into(),
                id.clone(),
                "_NET_WM_NAME".into(),
                "WM_NAME".into(),
                "_NET_WM_DESKTOP".into(),
                "_NET_WM_PID".into(),
            ],
            display,
        )
        .unwrap_or_default();
        let (title, desktop, pid) = parse_xprop(&identity);
        let geometry = run(true, &xwininfo, &["-id".into(), id.clone()], display)
            .ok()
            .and_then(|text| parse_xwininfo(&text));
        let Some((x, y, w, h)) = geometry else { continue };
        windows.push(Window { id, desktop, pid, x, y, w, h, title });
    }
    Ok(windows)
}

/// Raise one window and give it the keyboard, by the id `windows` returned.
pub fn focus(display: u16, id: &str) -> Result<Value, String> {
    if !valid_window_id(id) {
        return Err(format!("`{id}` is not a window id: it looks like `0x03a00007`"));
    }
    let xdotool = lookup("xdotool").ok_or_else(|| refusal(&["xdotool".to_string()]))?;
    let window = windows(display)?
        .into_iter()
        .find(|w| w.id.eq_ignore_ascii_case(id))
        .ok_or_else(|| format!("no window with id {id} on this bot's screen"))?;
    run(true, &xdotool, &["windowactivate".into(), "--sync".into(), id.to_string()], display)?;
    Ok(json!({
        "focused": window.id,
        "title": window.title,
        "pid": window.pid,
    }))
}

fn valid_window_id(id: &str) -> bool {
    match id.strip_prefix("0x").or_else(|| id.strip_prefix("0X")) {
        Some(rest) => !rest.is_empty() && rest.chars().all(|c| c.is_ascii_hexdigit()),
        None => false,
    }
}

/// The applications `POST …/desktop/launch` may open, by name.
///
/// A fixed table, not a command line: the route accepts an *app*, never a shell string, so nothing a
/// bot sends can become a program this host did not choose. `args` are appended as argv (never
/// re-split), and `command` is only meaningful for `terminal`, where it runs inside the terminal —
/// the same capability the bot already has through its harness's shell tool.
pub const APPS: [(&str, &str); 3] = [
    ("terminal", "lxterminal"),
    ("files", "pcmanfm"),
    ("browser", "chromium"),
];

/// `POST /v1/bots/{bot}/desktop/launch`.
pub fn launch(
    display: u16,
    home: &Path,
    profile: &str,
    app: &str,
    args: &[String],
    command: Option<&str>,
) -> Result<Value, String> {
    let app = match app.trim().to_ascii_lowercase().as_str() {
        "terminal" | "lxterminal" | "shell" => "terminal",
        "files" | "pcmanfm" | "file-manager" => "files",
        "browser" | "chromium" | "chrome" => "browser",
        other => {
            return Err(format!(
                "`{other}` is not an app this desktop launches: use {}",
                APPS.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")
            ))
        }
    };

    // The browser is the one app with its own lifecycle (a profile, a debugging port, a start page),
    // so it is started through the module that owns all three rather than as a bare argv.
    if app == "browser" {
        let running = crate::bot_browser::start(home, profile)?;
        return Ok(json!({
            "launched": "browser",
            "pid": running.pid,
            "window": running.window,
        }));
    }

    let mut argv: Vec<String> = args.to_vec();
    if let Some(command) = command {
        if app != "terminal" {
            return Err(format!("`command` only applies to the terminal, not `{app}`"));
        }
        if command.trim().is_empty() {
            return Err("`command` was empty: send the line you want the terminal to run".to_string());
        }
        if argv.is_empty() {
            // A title, because `GET …/desktop/windows` is how a bot finds the window it just opened,
            // and lxterminal's default title is the command line it was handed.
            argv.push("--title=Dunebot terminal".to_string());
            argv.push("--command".to_string());
            // bash is in the full image; an image without it gets `sh`, which is the same one line.
            let shell = if lookup("bash").is_some() { "bash" } else { "sh" };
            argv.push(format!("{shell} -lc {}", shell_quote(command)));
        }
    }
    if app == "files" && argv.is_empty() {
        argv.push(home.display().to_string());
    }
    let wanted = if app == "terminal" { "lxterminal" } else { "pcmanfm" };
    let binary = lookup(wanted).ok_or_else(|| refusal(&[wanted.to_string()]))?;
    let child = spawn(&binary, &argv, display, &dir(home, profile), "app", &home.join("display"))?;
    Ok(json!({
        "launched": app,
        "binary": binary.display().to_string(),
        "pid": child,
        "args": argv,
    }))
}

/// One argument, quoted so a shell that lxterminal itself spawns cannot re-split it.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table is the package list: whatever the image installs must cover every component, and the
    /// refusal must name the same packages. A component added here but not to the image fails this.
    #[test]
    fn every_component_is_in_the_full_images_package_list() {
        let dockerfile = include_str!("../../deploy/docker/Dockerfile.full");
        // The install is one `RUN apk add` whose arguments continue over several lines with `\`.
        let mut install = String::new();
        let mut collecting = false;
        for line in dockerfile.lines() {
            if !collecting && line.trim_start().starts_with("RUN apk add") {
                collecting = true;
            }
            if collecting {
                install.push_str(line.trim_end_matches('\\').trim());
                install.push(' ');
                if !line.trim_end().ends_with('\\') {
                    if install.contains("openbox") {
                        break;
                    }
                    // The build stage's `apk add musl-dev` is the first one in the file; the runtime
                    // install is the one that carries the desktop, and it is further down.
                    collecting = false;
                    install.clear();
                }
            }
        }
        assert!(install.contains("openbox"), "the full image has no desktop install: {install}");
        for component in COMPONENTS {
            assert!(
                install.split_whitespace().any(|word| word == component.package),
                "`{}` is in the desktop but not in the image's apk add line: {install}",
                component.package
            );
        }
    }

    #[test]
    fn the_refusal_names_every_package_and_the_commands() {
        let sentence = refusal(&["openbox".to_string(), "tint2".to_string()]);
        assert!(sentence.starts_with("this host has no desktop: openbox and tint2 are not installed"));
        for component in COMPONENTS {
            assert!(sentence.contains(component.package), "{} missing from {sentence}", component.package);
        }
        assert!(sentence.contains("apk add") && sentence.contains("apt-get install"));
        assert_eq!(sentence.matches(". ").count(), 0, "one sentence: {sentence}");
    }

    /// The wallpaper is bytes in the binary, not a URL: this is the "no external fetch" rule as a
    /// test, and it also pins that it is a PNG big enough to be a wallpaper.
    #[test]
    fn the_wallpaper_is_a_shipped_png() {
        assert!(WALLPAPER_PNG.len() > 10_000, "{} bytes is not a wallpaper", WALLPAPER_PNG.len());
        assert_eq!(&WALLPAPER_PNG[..8], b"\x89PNG\r\n\x1a\n");
        let (width, height) = crate::cdp::png_size(WALLPAPER_PNG).expect("a PNG header");
        assert!(width >= 1024 && height >= 700, "{width}x{height} is not a desktop wallpaper");
        let source = include_str!("desktop.rs");
        let body = source.split("mod tests").next().unwrap_or(source);
        // The three XML namespace URIs (`http://openbox.org/…`) are identifiers, not fetches; what
        // would be a fetch is a downloader in the process's own commands.
        for needle in ["curl ", "wget ", "reqwest", "TcpStream::connect(\"http"] {
            assert!(!body.contains(needle), "the desktop must not fetch anything: {needle}");
        }
        assert!(body.contains("include_bytes!(\"../assets/desktop/wallpaper.png\")"));
    }

    #[test]
    fn the_session_files_are_written_and_point_at_the_shipped_assets() {
        let home = std::env::temp_dir().join(format!("dunebot-desktop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let prepared = prepare(&home, "atlas").expect("prepare");
        assert!(prepared.wallpaper.is_file());
        assert!(prepared.start_page.is_file());
        let menu = std::fs::read_to_string(prepared.dir.join("openbox/menu.xml")).expect("menu");
        assert!(menu.contains("Terminal") && menu.contains("Files") && menu.contains("Browser"));
        let panel = std::fs::read_to_string(prepared.dir.join("tint2/tint2rc")).expect("panel");
        assert!(panel.contains("panel_items = LTC"), "launcher, taskbar and clock: {panel}");
        assert!(panel.contains("time1_format"), "the panel has no clock");
        assert_eq!(panel.matches("launcher_item_app").count(), 3, "three launchers: {panel}");
        let conf = std::fs::read_to_string(prepared.dir.join("pcmanfm/dunebot/pcmanfm.conf")).expect("conf");
        // pcmanfm must not paint a background at all: on this image its root window comes out
        // black (no PNG loader in its gdk-pixbuf) and covers what `xwallpaper` drew.
        assert!(conf.contains("wallpaper_mode=none"), "pcmanfm still paints a background: {conf}");
        assert!(conf.contains("wallpaper=\n"), "pcmanfm is still pointed at an image: {conf}");
        assert!(prepared.dir.join("Desktop/terminal.desktop").is_file(), "no desktop icons");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_client_list_is_read_from_xprop() {
        let text = "_NET_CLIENT_LIST(WINDOW): window id # 0x03a00003, 0x03a00007\n";
        assert_eq!(parse_client_list(text), vec!["0x03a00003", "0x03a00007"]);
        assert!(parse_client_list("_NET_CLIENT_LIST:  not found.\n").is_empty());
        assert_eq!(
            parse_client_list("_NET_CLIENT_LIST(WINDOW): window id # 0x1\n"),
            vec!["0x1"],
            "one window, no trailing comma"
        );
    }

    #[test]
    fn a_windows_title_desktop_and_pid_come_out_of_xprop() {
        let text = "_NET_WM_NAME(UTF8_STRING) = \"This is the title\"\n\
                    WM_NAME(STRING) = \"This is the title\"\n\
                    _NET_WM_DESKTOP(CARDINAL) = 0\n\
                    _NET_WM_PID(CARDINAL) = 4242\n";
        let (title, desktop, pid) = parse_xprop(text);
        assert_eq!(title, "This is the title");
        assert_eq!(desktop, 0);
        assert_eq!(pid, 4242);
        // A window with no `_NET_WM_NAME` falls back to `WM_NAME`; one with neither has no title.
        let (fallback, _, _) = parse_xprop("WM_NAME(STRING) = \"tint2\"\n_NET_WM_PID(CARDINAL) = 7\n");
        assert_eq!(fallback, "tint2");
        let (none, _, _) = parse_xprop("_NET_WM_NAME:  not found.\nWM_NAME:  not found.\n");
        assert_eq!(none, "");
    }

    #[test]
    fn geometry_comes_out_of_xwininfo_in_screen_pixels() {
        let text = "xwininfo: Window id: 0x3a00003 \"Chromium\"\n\n  \
                    Absolute upper-left X:  60\n  Absolute upper-left Y:  40\n  \
                    Width: 1160\n  Height: 720\n  Depth: 24\n";
        assert_eq!(parse_xwininfo(text), Some((60, 40, 1160, 720)));
        assert_eq!(parse_xwininfo("xwininfo: Window id: 0x1"), None);
    }

    #[test]
    fn a_window_id_is_hex_or_it_is_refused() {
        assert!(valid_window_id("0x03a00007"));
        assert!(!valid_window_id("3a00007"));
        assert!(!valid_window_id("0x"));
        assert!(!valid_window_id("0x; rm -rf /"));
    }

    #[test]
    fn an_unknown_app_is_refused_by_name_and_lists_the_real_ones() {
        let error = launch(1, Path::new("/tmp"), "atlas", "libreoffice", &[], None)
            .expect_err("not an app this desktop launches");
        assert!(error.contains("libreoffice"), "{error}");
        assert!(error.contains("terminal") && error.contains("files") && error.contains("browser"), "{error}");
    }

    #[test]
    fn a_command_on_a_non_terminal_app_is_refused() {
        let error = launch(1, Path::new("/tmp"), "atlas", "files", &[], Some("ls"))
            .expect_err("files takes no command");
        assert!(error.contains("only applies to the terminal"), "{error}");
    }
}
