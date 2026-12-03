//! The harness version board and the one route that can move a harness forward.
//!
//! `GET /v1/harness` answers one row per driver in [`drivers::DRIVERS`]: what is installed, what
//! version it says it is, what version this image was built with, and whether the two agree. A row
//! is built from two authorities and says which is which — the **binary** answers
//! `<driver> --version` (the same args the table's `version_args` names for every entry), and the
//! **image** supplies its own pin through a `DUNEBOT_HARNESS_<ID>_VERSION` variable the Dockerfile
//! sets. Nothing here asks GitHub or npm, so an offline host still answers, and no token or
//! credential is read, echoed or embedded in the JSON.
//!
//! `POST /v1/harness/{driver}/update` installs the newest npm release into the **volume**
//! (`/data/harness`), never into the read-only image tree, and answers with a job rather than a
//! stream. The reason is the shape of the work: an `npm install` prints a line every few seconds and
//! can take minutes, an app that is backgrounded or a connection that drops would lose a streamed
//! answer for good, and a job id survives both — the app polls the same id after a relaunch and gets
//! the old → new version the installer actually observed. The install is optional by design: the
//! image runs without a package manager, so an absent `npm` is refused in one sentence instead of
//! being worked around with a download path the image does not have.
//!
//! ## Why the volume is the target
//!
//! `/data` is the one writable volume and the one thing that survives a container replacement.
//! `PATH` puts `/data/harness/bin` ahead of `/usr/local/bin` in `Dockerfile.full`, so a harness
//! installed here shadows the image's copy for every subsequent turn. The route refuses a prefix
//! inside `/usr`, `/bin`, `/sbin`, `/lib`, `/opt` or `/etc`: those are image paths, and writing them
//! would either fail on a read-only layer or vanish on the next `docker run`.
//!
//! After a successful install the driver's warm children are closed (`warm::Pool::close_driver`), so
//! the next turn spawns the binary the route just installed instead of reusing a parked one from the
//! previous version.

use crate::harness::drivers::{self, Driver};
use crate::harness::warm;
use crate::routes::{require_device, AppState};
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The volume the daemon owns. An install prefix under it survives the container; anything else is
/// either the image (read-only) or a directory the next container will not see.
pub const VOLUME_PREFIX: &str = "/data/harness";
/// Where an npm global install puts its shims under [`VOLUME_PREFIX`], and the directory the
/// image's `PATH` names first.
pub const VOLUME_BIN: &str = "/data/harness/bin";

/// The package manager an update needs. The image ships none on purpose (`Tests/test_rust_first.py`
/// and `Tests/test_container_assets.py` both pin that a container needs no installer to run), so the
/// route's job is to say so plainly rather than to pretend an update can happen.
pub const PACKAGE_MANAGER: &str = "npm";

/// How long `npm install` may take. A cold install of a deep tree on a small box is minutes, not
/// seconds; a hung one must still end with an error rather than a job that never settles.
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// One driver's npm packages. `opencode` and `omp` have no entry: the image bakes their musl
/// release binaries (opencode's npm package is glibc-linked, and omp's is deliberately unused — see
/// `Dockerfile.full`), so there is no npm package that would produce a binary this image can run.
#[derive(Clone, Copy, Debug)]
pub struct Package {
    pub driver: &'static str,
    pub npm: &'static [&'static str],
}

pub const PACKAGES: &[Package] = &[
    // DSH's ACP profile is a Node application; npm is how upstream ships it.
    Package { driver: "dsh", npm: &["@deepseek-ai/dsh"] },
    // Codex and its adapter are one pinned pair (the adapter's own dependency names the CLI).
    Package {
        driver: "codex",
        npm: &["@openai/codex", "@agentclientprotocol/codex-acp"],
    },
];

/// The packages for a driver, when npm is how that driver is installed here.
pub fn packages(driver: &str) -> Option<&'static [&'static str]> {
    PACKAGES
        .iter()
        .find(|package| package.driver == driver)
        .map(|package| package.npm)
}

/// The install prefix this host uses: the volume's harness directory, or a test's own directory.
///
/// `DUNEBOT_HARNESS_PREFIX` exists for tests (and an operator who mounts the volume elsewhere); the
/// default is the path the image's `PATH` and `VOLUME` describe.
pub fn install_prefix() -> PathBuf {
    std::env::var_os("DUNEBOT_HARNESS_PREFIX")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from(VOLUME_PREFIX))
}

/// The directory an install puts its shims in. Always `<prefix>/bin`, because that is where npm's
/// global prefix puts them and where `PATH` looks.
pub fn install_bin(prefix: &Path) -> PathBuf {
    prefix.join("bin")
}

/// Where `npm` is, resolved through the caller's `PATH`. An absolute path is what the install uses:
/// the child's `PATH` is rewritten for the volume, and resolving the program against the parent's
/// `PATH` keeps the stub in a test and the real npm on a host from being confused with each other.
pub fn package_manager_path(path_env: Option<&OsStr>) -> Option<PathBuf> {
    let path_env = path_env?;
    std::env::split_paths(path_env)
        .map(|dir| dir.join(PACKAGE_MANAGER))
        .find(|candidate| {
            let Ok(meta) = std::fs::metadata(candidate) else { return false };
            if !meta.is_file() {
                return false;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                true
            }
        })
}

/// Whether `npm` can be started from this `PATH`. An empty answer is the common one inside the image
/// and is not an error: an update is an optional action.
pub fn package_manager_installed(path_env: Option<&OsStr>) -> bool {
    package_manager_path(path_env).is_some()
}

/// The version the image was built with, from `DUNEBOT_HARNESS_<ID>_VERSION`. `None` on a host that
/// was not built from `Dockerfile.full`, which is reported as "unknown", never as "up to date".
pub fn built_version(driver: &Driver) -> Option<String> {
    let name = format!("DUNEBOT_HARNESS_{}_VERSION", driver.id.to_ascii_uppercase());
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// How a running version stands against the image's pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// Both sides named a version and they are the same string.
    InStep,
    /// The running binary is older than the image's pin.
    BehindImage,
    /// The running binary is newer — an update already happened on the volume.
    AheadOfImage,
    /// Both named a version and they cannot be ordered (a pre-release suffix, a vendor prefix).
    Differs,
    /// The binary did not answer, so there is nothing to compare.
    Unknown,
}

impl Relation {
    pub fn label(self) -> &'static str {
        match self {
            Relation::InStep => "in-step",
            Relation::BehindImage => "behind-image",
            Relation::AheadOfImage => "ahead-of-image",
            Relation::Differs => "differs",
            Relation::Unknown => "unknown",
        }
    }

    /// Whether a newer version could be installed **against the image's pin**. An update that has
    /// already happened on the volume is not "available" again just because it is newer.
    pub fn update_available(self) -> bool {
        matches!(self, Relation::BehindImage | Relation::Differs)
    }
}

/// The first version-shaped run in a `--version` line: digits and dots, with an optional
/// `-rc.N` or `-beta` pre-release suffix.
///
/// `opencode v2.4.3` → `2.4.3`, `omp/19.4.0` → `19.4.0`, `codex-cli 0.172.0` → `0.172.0`. A CLI
/// prints its own name beside the number in whatever shape it likes — a `v`, a `/`, a `-cli` — and
/// a comparison that took the whole line as the version called a host that was in step *different*
/// (`omp/19.4.0` against `19.4.0`), which drew an Update marker for an update that did not exist.
/// Finding the number once, here, is what stops that; the raw line stays on the row for display.
pub fn version_number(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // A run starts at a digit that does not continue the number before it, so `v2.4.3` and
        // `omp/19.4.0` both start at their first digit while `2.4.3` is read whole.
        if bytes[i].is_ascii_digit()
            && (i == 0 || !(bytes[i - 1].is_ascii_digit() || bytes[i - 1] == b'.'))
        {
            let start = i;
            let mut end = i;
            let mut dots = 0;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
                if bytes[end] == b'.' {
                    dots += 1;
                }
                end += 1;
            }
            while end > start && bytes[end - 1] == b'.' {
                end -= 1;
            }
            if dots == 0 || end == start {
                i = end.max(i + 1);
                continue;
            }
            // A pre-release suffix belongs to the number: `0.2.2-rc.5` is one version, not a
            // release followed by noise.
            if end < bytes.len() && bytes[end] == b'-' {
                let mut suffix = end + 1;
                while suffix < bytes.len()
                    && (bytes[suffix].is_ascii_alphanumeric()
                        || bytes[suffix] == b'.'
                        || bytes[suffix] == b'-')
                {
                    suffix += 1;
                }
                if suffix > end + 1 {
                    end = suffix;
                }
            }
            return Some(text[start..end].to_string());
        }
        i += 1;
    }
    None
}

/// The numeric core of a version, used only to order two strings. `0.2.2-rc.5` and `0.2.2` have the
/// same core; a string with no leading number at all has no core.
fn version_core(number: &str) -> Option<Vec<u64>> {
    // A pre-release or build suffix (`0.2.2-rc.5`) is not part of the ordering: its core is the
    // release it leads to, so a pre-release of the pinned version is not "ahead" of the pin.
    let release = number.split(['-', '+']).next().unwrap_or(number);
    let mut parts = Vec::new();
    for segment in release.split('.') {
        let digits: String = segment.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            break;
        }
        parts.push(digits.parse::<u64>().ok()?);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

/// Order two versions by the numbers each side actually names. Both sides go through
/// [`version_number`] first, so a tool-name prefix is not read as a difference; equal cores with
/// different suffixes are in step for the purpose of "is the image's version newer", because a
/// pre-release suffix is not a reason to call an install out of date.
pub fn relation(installed: Option<&str>, built: Option<&str>) -> Relation {
    let (Some(installed), Some(built)) = (installed, built) else {
        return Relation::Unknown;
    };
    if installed.trim() == built.trim() {
        return Relation::InStep;
    }
    let (Some(left), Some(right)) = (version_number(installed), version_number(built)) else {
        return Relation::Differs;
    };
    if left == right {
        return Relation::InStep;
    }
    let (Some(left_core), Some(right_core)) = (version_core(&left), version_core(&right)) else {
        return Relation::Differs;
    };
    if left_core == right_core {
        Relation::InStep
    } else if left_core < right_core {
        Relation::BehindImage
    } else {
        Relation::AheadOfImage
    }
}

/// One row of `GET /v1/harness`. Deliberately has no field a key could travel in: an installed
/// version is a number, and a path is a path.
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub id: &'static str,
    pub display_name: &'static str,
    /// Whether the driver is installed **in the table's sense**: the binary exists and answered its
    /// version. A `PATH` hit that cannot say what it is fails a turn later with a worse error, so the
    /// board does not call it installed.
    pub installed: bool,
    /// What the binary printed for `--version`, verbatim — the line a person recognises.
    pub version: Option<String>,
    /// The number inside `version`, normalised (`opencode v2.4.3` → `2.4.3`). A client prints a
    /// `v` before this, never before the raw line, so a row cannot read `vopencode v2.4.3`.
    pub version_number: Option<String>,
    /// How the version was asked for. Every entry in the table answers `--version`; the field stays
    /// so a client never has to assume it.
    pub version_source: &'static str,
    /// The pin the image was built with, from `DUNEBOT_HARNESS_<ID>_VERSION`.
    pub built_version: Option<String>,
    pub relation: &'static str,
    /// `null` when the image supplied no pin — "unknown", not "up to date".
    pub update_available: Option<bool>,
    /// Whether this host can install a newer version of the driver at all (it is an npm package).
    pub updatable: bool,
    /// One sentence for a row that has **no Update button** but is behind the image: the host's own
    /// words saying where the driver comes from and why only a newer image moves it. `None` on a
    /// row that is in step, unknown, or has a button — a reason beside a control that exists is
    /// noise, and a reason beside a version that agrees is false.
    pub note: Option<String>,
    pub install_path: Option<String>,
    pub package: Option<Vec<&'static str>>,
}

/// Build the board. `path_env` is the caller's `PATH`, so a test can point at a scratch directory.
pub fn rows(path_env: Option<&OsStr>) -> Vec<Row> {
    drivers::DRIVERS
        .iter()
        .map(|driver| {
            let installed_path = drivers::locate(driver, path_env);
            let version = drivers::installed_version(driver, path_env);
            let built = built_version(driver);
            let relation = relation(version.as_deref(), built.as_deref());
            let packages = packages(driver.id);
            let updatable = packages.is_some();
            let version_number = version.as_deref().and_then(version_number);
            // The note is drawn only where a marker would be and no button can be: the driver is
            // behind the image, and the image bakes it. An npm driver that is behind gets a button
            // instead, and a row that is in step gets neither.
            let note = if !updatable && relation.update_available() {
                Some(not_updatable(driver))
            } else {
                None
            };
            Row {
                id: driver.id,
                display_name: driver.display_name,
                installed: version.is_some(),
                version,
                version_number,
                version_source: "--version",
                update_available: built.as_deref().map(|_| relation.update_available()),
                built_version: built,
                relation: relation.label(),
                updatable,
                note,
                install_path: installed_path.map(|path| path.to_string_lossy().to_string()),
                package: packages.map(|names| names.to_vec()),
            }
        })
        .collect()
}

/// `GET /v1/harness` — the board. Device-authenticated like every other `/v1` route.
pub async fn list_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    let path_env = std::env::var_os("PATH");
    let drivers = rows(path_env.as_deref());
    Ok(Json(json!({
        "drivers": drivers,
        "packageManager": {
            "program": PACKAGE_MANAGER,
            "installed": package_manager_installed(path_env.as_deref()),
        },
        "installPrefix": install_prefix().to_string_lossy(),
        "installBin": install_bin(&install_prefix()).to_string_lossy(),
    })))
}

// ---------------------------------------------------------------------------------------------
// The update job
// ---------------------------------------------------------------------------------------------

/// The states a job moves through. `running` is the only non-terminal one.
pub const RUNNING: &str = "running";
pub const DONE: &str = "done";
pub const FAILED: &str = "failed";

#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub id: String,
    pub driver: String,
    pub state: &'static str,
    /// The version the driver answered before the install started.
    pub from: Option<String>,
    /// The version the newly installed binary answers. Absent until `done`.
    pub to: Option<String>,
    pub started_at: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Warm children closed so the next turn starts the new binary.
    pub warm_closed: usize,
    pub install_prefix: String,
}

static JOBS: OnceLock<Mutex<HashMap<String, Job>>> = OnceLock::new();

fn jobs() -> &'static Mutex<HashMap<String, Job>> {
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}

fn fail(status: StatusCode, code: &str, message: impl Into<String>) -> (StatusCode, Json<Value>) {
    (
        status,
        Json(json!({ "detail": message.into(), "code": code })),
    )
}

/// The image tag the deployment says it was started from, when it says one.
///
/// Docker cannot tell a container its own tag, so this is a variable the run command or compose
/// file sets (`-e DUNEBOT_IMAGE_TAG=dunebot:full-0.11.3`). Absent is not an error: the note then
/// says "this image" without naming a tag rather than inventing one.
pub fn image_tag() -> Option<String> {
    std::env::var("DUNEBOT_IMAGE_TAG")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// One sentence for a driver with no npm package, naming the tag when the host knows it.
///
/// `opencode` and `omp` are release binaries baked into the image, not npm installs, so the old
/// sentence — "not installed from npm on this host" — described a package that never existed and
/// left the owner guessing what would move them. The sentence says where the driver actually comes
/// from and what a harness update can and cannot do. An npm driver keeps the npm words, though a
/// row for one is never drawn with this note: it has a button instead.
pub fn not_updatable_with_tag(driver: &Driver, tag: Option<&str>) -> String {
    if packages(driver.id).is_some() {
        return format!(
            "{} is not installed from npm on this host, so an update has no package to install; a \
             newer image is how it moves forward",
            driver.display_name
        );
    }
    let image = tag.map(|tag| format!(" (`{tag}`)")).unwrap_or_default();
    format!(
        "{} comes with this image{image} rather than from npm; a harness update only installs npm \
         packages, so a newer image is how it moves forward",
        driver.display_name
    )
}

/// [`not_updatable_with_tag`] with the tag this host can see.
pub fn not_updatable(driver: &Driver) -> String {
    not_updatable_with_tag(driver, image_tag().as_deref())
}

/// One sentence for a host with no package manager.
pub fn no_package_manager(prefix: &Path) -> String {
    format!(
        "this host has no `npm`, so {} cannot be installed automatically; rebuild with a newer image \
         (the image deliberately ships no package manager)",
        prefix.display()
    )
}

/// Refuse a prefix that is not the volume. The check is about writeability as much as policy: an
/// install into the image tree is lost on the next container, and on a read-only layer it fails
/// halfway through.
pub fn check_prefix(prefix: &Path) -> Result<(), String> {
    if !prefix.is_absolute() {
        return Err("the harness install prefix must be an absolute path on the data volume".to_string());
    }
    for forbidden in ["/usr", "/bin", "/sbin", "/lib", "/opt", "/etc", "/proc", "/sys"] {
        if prefix == Path::new(forbidden) || prefix.starts_with(forbidden) {
            return Err(format!(
                "{} is an image path, not the data volume; an update must land in {} so it survives \
                 the next container",
                prefix.display(),
                VOLUME_PREFIX
            ));
        }
    }
    Ok(())
}

/// Run a command with a deadline, capturing stdout and stderr. `output()` has no timeout, and an
/// `npm` that hangs must end the job with an error rather than leave it `running` for ever.
fn run_with_deadline(
    mut command: Command,
    timeout: Duration,
) -> Result<(bool, String, String), String> {
    use std::io::Read;
    use std::sync::mpsc::channel;
    let mut child = command
        .spawn()
        .map_err(|error| format!("{PACKAGE_MANAGER} could not be started: {error}"))?;
    let (out_tx, out_rx) = channel();
    let (err_tx, err_rx) = channel();
    if let Some(mut pipe) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = pipe.read_to_string(&mut text);
            let _ = out_tx.send(text);
        });
    }
    if let Some(mut pipe) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = pipe.read_to_string(&mut text);
            let _ = err_tx.send(text);
        });
    }
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(error) => return Err(format!("{PACKAGE_MANAGER} could not be waited on: {error}")),
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let stdout = out_rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
    let stderr = err_rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
    match status {
        Some(status) => Ok((status.success(), stdout, stderr)),
        None => Err(format!(
            "{PACKAGE_MANAGER} did not finish within {} seconds and was stopped",
            timeout.as_secs()
        )),
    }
}

/// Run `npm install` for one driver into `prefix`, then ask the new binary what it is.
///
/// Kept synchronous and free of axum so the test can run it against a stub `npm` and a temp prefix;
/// the route calls it inside `spawn_blocking`. `progress` receives one line per stage, which the job
/// state keeps as its message.
pub fn install(
    driver: &Driver,
    prefix: &Path,
    path_env: Option<&OsStr>,
    mut progress: impl FnMut(&str),
) -> Result<String, String> {
    let package = packages(driver.id).ok_or_else(|| not_updatable(driver))?;
    check_prefix(prefix)?;
    if !package_manager_installed(path_env) {
        return Err(no_package_manager(prefix));
    }
    let bin = install_bin(prefix);
    std::fs::create_dir_all(&bin).map_err(|error| format!("{}: {error}", bin.display()))?;
    let npm = package_manager_path(path_env).ok_or_else(|| no_package_manager(prefix))?;

    // The child gets the volume's bin first: that is the order the image's `PATH` uses, and an npm
    // that shells out to node must find the same one the next turn will.
    let mut child_path = bin.to_string_lossy().to_string();
    if let Some(inherited) = path_env {
        child_path.push(':');
        child_path.push_str(&inherited.to_string_lossy());
    }

    let names: Vec<String> = package.iter().map(|name| format!("{name}@latest")).collect();
    progress(&format!("installing {} into {}", names.join(", "), bin.display()));

    let mut command = Command::new(&npm);
    command
        .args(["install", "-g", "--prefix"])
        .arg(prefix)
        .args(["--no-audit", "--no-fund"])
        .args(&names)
        .env("PATH", &child_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (ok, _stdout, stderr) = run_with_deadline(command, INSTALL_TIMEOUT)?;
    if !ok {
        let line = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("no reason was printed");
        return Err(format!(
            "{PACKAGE_MANAGER} refused the install: {}",
            line.trim()
        ));
    }

    // The binary is the authority on whether the install worked, not npm's exit code.
    let binary = bin.join(driver.program);
    let version = drivers::version_text(&binary, driver.version_args, drivers::VERSION_TIMEOUT)
        .ok_or_else(|| {
            format!(
                "{} installed but {} did not answer --version",
                names.join(", "),
                binary.display()
            )
        })?;
    progress(&format!("installed {version}"));
    Ok(version)
}

/// Start an install for one driver and answer the job it created.
///
/// The gate is the caller's: `start_route` has already run `require_device`, and the web app's
/// `/app/harness/.../update` has already run its own session and CSRF checks. Keeping the work here
/// means the browser and the apps start an install through the same checks, the same one-install-per-
/// driver lock and the same sentences — a second copy in `web/` would be a second chance to drift.
/// No credential is read: a driver id and the process `PATH` are the whole input.
pub fn start(driver_id: &str) -> Result<Job, (StatusCode, &'static str, String)> {
    let refusal = |status: StatusCode, code: &'static str, message: String| (status, code, message);
    let driver = drivers::find(driver_id.trim()).ok_or_else(|| {
        refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_driver",
            format!(
                "that is not a harness this host knows (known: {}).",
                drivers::ids().join(", ")
            ),
        )
    })?;
    if packages(driver.id).is_none() {
        return Err(refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_updatable",
            not_updatable(driver),
        ));
    }
    let prefix = install_prefix();
    check_prefix(&prefix).map_err(|message| {
        refusal(StatusCode::CONFLICT, "bad_install_prefix", message)
    })?;
    let path_env = std::env::var_os("PATH");
    if !package_manager_installed(path_env.as_deref()) {
        return Err(refusal(
            StatusCode::CONFLICT,
            "no_package_manager",
            no_package_manager(&prefix),
        ));
    }

    let from = drivers::installed_version(driver, path_env.as_deref());
    // One install per driver at a time: two `npm install`s into one prefix interleave their writes
    // and the loser can leave a half-replaced tree behind.
    if let Ok(entries) = jobs().lock() {
        if let Some(running) = entries
            .values()
            .find(|job| job.driver == driver.id && job.state == RUNNING)
        {
            return Err(refusal(
                StatusCode::CONFLICT,
                "update_running",
                format!(
                    "an update for {} is already running as job {}; wait for it to finish",
                    driver.display_name, running.id
                ),
            ));
        }
    }
    let started_at = now();
    let id = format!(
        "{}-{}-{}",
        driver.id,
        (started_at * 1000.0) as u64,
        std::process::id()
    );
    let job = Job {
        id: id.clone(),
        driver: driver.id.to_string(),
        state: RUNNING,
        from: from.clone(),
        to: None,
        started_at,
        finished_at: None,
        message: Some("starting".to_string()),
        warm_closed: 0,
        install_prefix: prefix.to_string_lossy().to_string(),
    };
    if let Ok(mut entries) = jobs().lock() {
        entries.insert(id.clone(), job.clone());
    }

    // The install runs on a blocking thread and the two follow-up actions are awaited on the runtime:
    // the warm pool is async, and closing a child is a real `await`. A job id is the answer instead of
    // a stream because an install can take minutes and a dropped connection must not lose it.
    let driver_id = driver.id;
    let task_job_id = id.clone();
    tokio::spawn(async move {
        let prefix = prefix.clone();
        let path_env = path_env.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            let driver = drivers::find(driver_id).expect("driver from the table");
            install(driver, &prefix, path_env.as_deref(), |_line| {})
        })
        .await;

        let (state, to, message, closed) = match outcome {
            Ok(Ok(version)) => {
                // Only a successful install closes the parked children: until the new binary is on
                // disk and answering, the old one is the only one that can run a turn.
                let closed = warm::Pool::shared().close_driver(driver_id).await;
                (DONE, Some(version), None, closed)
            }
            Ok(Err(message)) => (FAILED, None, Some(message), 0),
            Err(error) => (FAILED, None, Some(format!("the install task failed: {error}")), 0),
        };
        if let Ok(mut entries) = jobs().lock() {
            if let Some(job) = entries.get_mut(&task_job_id) {
                job.state = state;
                job.to = to;
                job.message = message;
                job.warm_closed = closed;
                job.finished_at = Some(now());
            }
        }
    });

    Ok(job)
}

/// `POST /v1/harness/{driver}/update` — start an install and answer its job.
pub async fn start_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(driver_id): AxumPath<String>,
) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    let job = start(&driver_id).map_err(|(status, code, message)| fail(status, code, message))?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "job": job }))))
}

/// Read one job for one driver. Shared with the browser, whose gate is its own session; the driver
/// and job must agree, so a job id from another driver is not found rather than borrowed.
pub fn read_job(driver_id: &str, job_id: &str) -> Result<Job, (StatusCode, &'static str, String)> {
    let driver = drivers::find(driver_id.trim()).ok_or_else(|| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_driver",
            format!(
                "that is not a harness this host knows (known: {}).",
                drivers::ids().join(", ")
            ),
        )
    })?;
    match job_of(job_id) {
        Some(job) if job.driver == driver.id => Ok(job),
        _ => Err((
            StatusCode::NOT_FOUND,
            "unknown_job",
            format!("there is no update job `{job_id}` for {}", driver.display_name),
        )),
    }
}

/// `GET /v1/harness/{driver}/update/{job}` — poll one job.
pub async fn job_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath((driver_id, job_id)): AxumPath<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_device(&st, &headers)?;
    let job = read_job(&driver_id, &job_id).map_err(|(status, code, message)| fail(status, code, message))?;
    Ok(Json(json!({ "job": job })))
}

fn job_of(id: &str) -> Option<Job> {
    jobs().lock().ok()?.get(id).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::drivers::find;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dune-harness-update-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_board_answers_one_row_per_driver_and_names_its_version_source() {
        let row_ids: Vec<&str> = rows(None).into_iter().map(|row| row.id).collect();
        assert_eq!(row_ids, vec!["opencode", "omp", "codex", "dsh"]);
        for row in rows(None) {
            assert!(!row.display_name.is_empty());
            assert_eq!(row.version_source, "--version");
            assert_eq!(row.updatable, packages(row.id).is_some());
        }
        // No secrets: the serialised rows carry no field named like a credential, and nothing from
        // `credential_vars` leaks in.
        let text = serde_json::to_string(&rows(None)).unwrap();
        for forbidden in ["key", "token", "secret", "DEEPSEEK_API_KEY"] {
            assert!(!text.contains(forbidden), "the board named {forbidden}: {text}");
        }
    }

    #[test]
    fn a_version_line_is_compared_by_its_number_not_by_the_tools_name() {
        // Each of these is what the CLI really printed on the owner's host.
        assert_eq!(version_number("opencode v2.4.3").as_deref(), Some("2.4.3"));
        assert_eq!(version_number("omp/19.4.0").as_deref(), Some("19.4.0"));
        assert_eq!(version_number("codex-cli 0.172.0").as_deref(), Some("0.172.0"));
        assert_eq!(version_number("0.2.2-rc.5").as_deref(), Some("0.2.2-rc.5"));
        assert_eq!(version_number("nightly"), None);
        // The raw line stays intact for display; only the comparison takes the number.
        assert_eq!(version_number("opencode v2.4.3"), Some("2.4.3".to_string()));
    }

    #[test]
    fn a_version_exactly_behind_the_image_pin_is_the_only_update_available() {
        assert_eq!(relation(Some("2.4.3"), Some("2.4.3")), Relation::InStep);
        assert_eq!(relation(Some("2.4.2"), Some("2.4.3")), Relation::BehindImage);
        assert_eq!(relation(Some("2.5.0"), Some("2.4.3")), Relation::AheadOfImage);
        // The lines the host actually prints, against the image's plain pins: in step, not
        // "differs". This is the case that drew an Update marker for omp on a host that was current.
        assert_eq!(relation(Some("omp/19.4.0"), Some("19.4.0")), Relation::InStep);
        assert_eq!(relation(Some("opencode v2.4.3"), Some("2.4.3")), Relation::InStep);
        assert_eq!(relation(Some("codex-cli 0.172.0"), Some("0.172.0")), Relation::InStep);
        // A genuinely newer pin still reports an update.
        assert_eq!(relation(Some("omp/19.4.0"), Some("19.5.0")), Relation::BehindImage);
        assert_eq!(relation(Some("opencode v2.4.3"), Some("2.4.4")), Relation::BehindImage);
        // A pre-release of the pinned core is not "behind".
        assert_eq!(relation(Some("0.2.2-rc.5"), Some("0.2.2")), Relation::InStep);
        assert_eq!(relation(Some("nightly"), Some("1.0.0")), Relation::Differs);
        assert_eq!(relation(None, Some("1.0.0")), Relation::Unknown);

        assert!(Relation::BehindImage.update_available());
        assert!(Relation::Differs.update_available());
        assert!(!Relation::InStep.update_available());
        assert!(!Relation::AheadOfImage.update_available());
        assert!(!Relation::Unknown.update_available());
    }

    #[test]
    fn an_image_baked_driver_says_so_and_names_the_image_when_it_knows_it() {
        let opencode = find("opencode").unwrap();
        let named = not_updatable_with_tag(opencode, Some("dunebot:full-0.11.3"));
        assert!(named.contains("comes with this image (`dunebot:full-0.11.3`)"), "{named}");
        assert!(named.contains("only installs npm packages"), "{named}");
        assert!(!named.contains("not installed from npm"), "{named}");
        assert_eq!(named.lines().count(), 1, "one sentence: {named}");

        let unnamed = not_updatable_with_tag(opencode, None);
        assert!(unnamed.contains("comes with this image rather than from npm"), "{unnamed}");
        assert!(!unnamed.contains("(`"), "no invented tag: {unnamed}");

        // An npm driver keeps the npm words — though a board row for one draws a button instead.
        let codex = find("codex").unwrap();
        assert!(
            not_updatable_with_tag(codex, None).contains("not installed from npm on this host"),
            "the npm driver's words changed"
        );
    }

    #[test]
    fn the_default_install_target_is_the_volume_bin_directory() {
        // Whatever the environment, the prefix is rooted on the data volume by default; the constant
        // is what `PATH` in Dockerfile.full puts first.
        assert_eq!(VOLUME_PREFIX, "/data/harness");
        assert_eq!(VOLUME_BIN, "/data/harness/bin");
        assert_eq!(install_bin(Path::new(VOLUME_PREFIX)), PathBuf::from(VOLUME_BIN));
        // `check_prefix` is the guard that keeps an install off the image layers.
        assert!(check_prefix(Path::new(VOLUME_PREFIX)).is_ok());
        assert!(check_prefix(Path::new("/usr/local/harness")).is_err());
        assert!(check_prefix(Path::new("/opt/harness")).is_err());
        assert!(check_prefix(Path::new("relative/harness")).is_err());
    }

    #[test]
    fn an_absent_package_manager_refuses_in_one_sentence_that_names_npm() {
        let driver = find("dsh").unwrap();
        // An empty `PATH` is the image's own answer: no npm, no installer.
        let empty = std::ffi::OsString::from("");
        assert!(!package_manager_installed(Some(&empty)));
        assert!(!package_manager_installed(None));
        let error = install(driver, Path::new(VOLUME_PREFIX), Some(&empty), |_| {})
            .expect_err("no npm is not an install");
        assert!(error.contains("no `npm`"), "{error}");
        assert!(error.to_lowercase().contains("newer image"), "{error}");
        assert_eq!(error.lines().count(), 1, "a refusal is one sentence: {error}");
    }

    #[test]
    fn an_install_lands_in_the_volume_bin_and_closes_nothing_by_itself() {
        // A stub npm that writes a `dsh` shim into `<prefix>/bin` and answers `--version`.
        let dir = scratch("install");
        let prefix = dir.join("data/harness");
        let bin = install_bin(&prefix);
        std::fs::create_dir_all(&bin).unwrap();
        let npm = dir.join("bin");
        std::fs::create_dir_all(&npm).unwrap();
        let stub = npm.join("npm");
        std::fs::write(
            &stub,
            format!(
                "#!/bin/sh\n\
                 while [ $# -gt 0 ]; do\n\
                   if [ \"$1\" = \"--prefix\" ]; then shift; p=\"$1\"; fi\n\
                   shift\n\
                 done\n\
                 mkdir -p \"$p/bin\"\n\
                 printf '#!/bin/sh\\necho 0.2.3\\n' > \"$p/bin/dsh\"\n\
                 chmod 755 \"$p/bin/dsh\"\n\
                 echo 'added 1 package'\n"
            ),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path_env = std::ffi::OsString::from(format!(
            "{}:/bin:/usr/bin",
            npm.to_string_lossy()
        ));

        let version = install(find("dsh").unwrap(), &prefix, Some(&path_env), |_| {})
            .expect("the stub should install");
        assert_eq!(version, "0.2.3");
        assert!(bin.join("dsh").is_file(), "the binary landed beside the prefix's bin");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_driver_with_no_npm_package_says_so_instead_of_guessing() {
        let driver = find("opencode").unwrap();
        assert!(packages("opencode").is_none());
        let error = install(driver, Path::new(VOLUME_PREFIX), None, |_| {}).unwrap_err();
        assert!(error.contains("OpenCode"), "{error}");
        assert!(error.contains("newer image"), "{error}");
    }
}
