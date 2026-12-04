//! The harness version board and the two routes that move a harness forward.
//!
//! `GET /v1/harness` answers one row per driver in [`drivers::DRIVERS`]: what is installed, what
//! version it says it is, what version this image was built with, and whether the two agree. A row
//! is built from two authorities and says which is which — the **binary** answers
//! `<driver> --version` (the args the table's `version_args` names for every entry), and the
//! **image** supplies its own pin through a `DUNEBOT_HARNESS_<ID>_VERSION` variable the Dockerfile
//! sets. The **vendor** supplies a third fact, its newest published version, on a short cache: a
//! security fix upstream has to be visible from the board without waiting for a new image, which was
//! the whole reason the update path exists. The board still answers when the vendor cannot be
//! reached; the upstream half is then `null` and the image's pin is the only comparison.
//!
//! `POST /v1/harness/{driver}/update` installs the newest release into the **volume**
//! (`/data/harness`), never into the read-only image tree, and answers with a job rather than a
//! stream. The reason is the shape of the work: an `npm install` or a 270 MB download prints a line
//! every few seconds and can take minutes, an app that is backgrounded or a connection that drops
//! would lose a streamed answer for good, and a job id survives both — the app polls the same id
//! after a relaunch and gets the old → new version the installer actually observed.
//!
//! ## Two sources, chosen by the table
//!
//! Which path a driver takes is [`drivers::Driver::update_source`], never a driver id in a route:
//!
//! * [`drivers::UpdateSource::Npm`] — `codex` and `dsh`. `npm install -g --prefix /data/harness`
//!   into the volume. The full image carries the npm that came with its Node tree (linked onto
//!   `PATH` in `Dockerfile.full`), so this is the ordinary path there; a host that genuinely has no
//!   npm is refused in one sentence instead of being worked around.
//! * [`drivers::UpdateSource::Release`] — `opencode` and `omp`. The image bakes their musl release
//!   binaries, and the runtime has **no compiler** (and no `bun`/`go`/Rust toolchain), so building
//!   from source in the container is not an option. An update therefore downloads the vendor's
//!   *published* artifact for this architecture, verifies it against the digest the vendor
//!   publishes, and only then writes it to the volume. This is the point of the path: a security
//!   fix in one harness must not need a new image. Do not replace it with a build step — the musl
//!   runtime cannot host one.
//!
//! ## Why the volume is the target
//!
//! `/data` is the one writable volume and the one thing that survives a container replacement — and
//! a restart. `PATH` puts `/data/harness/bin` ahead of `/usr/local/bin` in `Dockerfile.full`, so a
//! harness installed here shadows the image's copy for every subsequent turn *and* for the first
//! turn after `docker restart`. Nothing an update writes lives in the container's writable layer or
//! in `/tmp`: both are gone with the container. The route refuses a prefix inside `/usr`, `/bin`,
//! `/sbin`, `/lib`, `/opt` or `/etc`: those are image paths, and writing them would either fail on a
//! read-only layer or vanish on the next `docker run`.
//!
//! The write itself is atomic: bytes go to a temporary file in the same directory, are flushed to
//! disk, given mode `0755`, and renamed over the target. The previous binary is kept as
//! `<name>.previous`, so a bad update is rolled back by hand without the network. A download that
//! fails verification is never written at all — refusal is the default.
//!
//! After a successful install the driver's warm children are closed (`warm::Pool::close_driver`), so
//! the next turn spawns the binary the route just installed instead of reusing a parked one from the
//! previous version.

use crate::harness::drivers::{self, Artifact, Checksum, Driver, ReleaseSpec, UpdateSource};
use crate::harness::warm;
use crate::routes::{require_device, AppState};
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The volume the daemon owns. An install prefix under it survives the container; anything else is
/// either the image (read-only) or a directory the next container will not see.
pub const VOLUME_PREFIX: &str = "/data/harness";
/// Where an install puts its binaries under [`VOLUME_PREFIX`], and the directory the image's `PATH`
/// names first.
pub const VOLUME_BIN: &str = "/data/harness/bin";

/// The package manager an npm update needs. The full image ships it with the Node tree it already
/// carries (see `Dockerfile.full`), because a harness package has to be updatable without a new
/// image. A host that really has none — the slim image, or a container built by hand — gets a
/// sentence rather than an obstacle.
pub const PACKAGE_MANAGER: &str = "npm";

/// How long `npm install` may take. A cold install of a deep tree on a small box is minutes, not
/// seconds; a hung one must still end with an error rather than a job that never settles.
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// How long one vendor lookup may take. The board is answered from a cache, but the first read that
/// has to fill it waits for this at most: a registry that is slow is not a reason to hold Settings
/// closed, and the next read picks up whichever drivers this round did not reach.
pub const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(4);

/// How long an upstream answer is trusted. A vendor release moves at release cadence, not per read;
/// four lookups per board read would be wasteful and would make the network a dependency of a page
/// that has to answer offline. Half an hour is short enough that a fix published this morning is
/// offered the same morning, and long enough that a dozen refreshes cost one request per driver.
pub const UPSTREAM_TTL: Duration = Duration::from_secs(30 * 60);

/// The public npm registry. A test points [`Endpoints::registry`] at a loopback server instead.
pub const NPM_REGISTRY: &str = "https://registry.npmjs.org";

/// The largest artifact this route will download. `omp`'s self-contained binary is ~273 MB and
/// opencode's tarball ~80 MB; a response far past that is not the asset the release named, and
/// reading it into memory to find out is how a small host is killed by a wrong URL.
pub const MAX_ARTIFACT_BYTES: usize = 600 * 1024 * 1024;

/// The npm packages for a driver, when npm is how this host installs it.
pub fn npm_packages(driver: &Driver) -> Option<&'static [&'static str]> {
    match driver.update_source {
        UpdateSource::Npm(names) => Some(names),
        UpdateSource::Release(_) => None,
    }
}

/// The release feed for a driver, when its update is a vendor binary.
pub fn release_spec(driver: &Driver) -> Option<&ReleaseSpec> {
    match &driver.update_source {
        UpdateSource::Release(spec) => Some(spec),
        UpdateSource::Npm(_) => None,
    }
}

/// The vendor's asset name for `arch`, or `None` when it publishes nothing this host can run.
///
/// Taking the architecture as an argument is what lets a test prove the refusal without pretending
/// to be another machine. A missing entry is never answered with another architecture's binary: it
/// would download, verify, install, and then fail to execute.
pub fn asset_for(spec: &ReleaseSpec, arch: &str) -> Option<&'static str> {
    spec.assets
        .iter()
        .find(|(name, _)| *name == arch)
        .map(|(_, asset)| *asset)
}

/// Whether this host can install a newer version of the driver: always for npm (the package
/// manager's absence is the route's sentence, not the board's judgement), and only where the vendor
/// publishes a binary for this architecture for a release driver.
pub fn can_update(driver: &Driver, arch: &str) -> bool {
    match driver.update_source {
        UpdateSource::Npm(_) => true,
        UpdateSource::Release(spec) => asset_for(&spec, arch).is_some(),
    }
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

/// The directory an install puts its binaries in. Always `<prefix>/bin`, because that is where npm's
/// global prefix puts its shims and where `PATH` looks.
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

/// Whether `npm` can be started from this `PATH`. `None` is not an error: an update is an optional
/// action, and a host without a package manager is a sentence rather than a broken board.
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
    /// The running binary is older than the newest version the vendor publishes. This is the case
    /// the board existed to miss: the image's pin can be current while upstream has already moved.
    BehindUpstream,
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
            Relation::BehindUpstream => "behind-upstream",
            Relation::AheadOfImage => "ahead-of-image",
            Relation::Differs => "differs",
            Relation::Unknown => "unknown",
        }
    }

    /// Whether a newer version could be installed. This is about being **behind** either authority,
    /// never about being ahead of one: an update that already happened on the volume, or a binary
    /// newer than the vendor's newest, is not "available" again.
    pub fn update_available(self) -> bool {
        matches!(
            self,
            Relation::BehindImage | Relation::BehindUpstream | Relation::Differs
        )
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

/// How the installed version stands against **both** authorities: the newest version the vendor
/// publishes, and the pin the image was built with.
///
/// Upstream is the newer fact, so it wins when it says there is something to install. When it
/// agrees with the binary the row is in step even if the image's pin is older — that is what an
/// update on the volume means, and calling it ahead would draw a marker for nothing. An upstream
/// answer of `None` (the vendor could not be asked, or the answer did not parse) falls back to
/// [`relation`] against the image alone, which is the whole truth on a host with no network.
pub fn board_relation(
    installed: Option<&str>,
    built: Option<&str>,
    upstream: Option<&str>,
) -> Relation {
    let image = relation(installed, built);
    let Some(upstream) = upstream else {
        return image;
    };
    let vendor = relation(installed, Some(upstream));
    if vendor == Relation::BehindImage {
        return Relation::BehindUpstream;
    }
    if image.update_available() {
        return image;
    }
    match vendor {
        Relation::InStep | Relation::AheadOfImage => Relation::InStep,
        _ => image,
    }
}

/// Whether an update is worth offering, from both comparisons.
///
/// True when the binary is older than either authority. When neither authority named a version and
/// the driver has an update path, the press is still worth offering: it installs the newest, which
/// is the only way to learn the answer on a host built without pins. A failed upstream lookup never
/// invents a version — it removes that half of the comparison and leaves the image's answer.
///
/// A driver whose binary did not answer is `None`, not `false`: `false` is drawn as "Up to date" by
/// the page and both apps, and calling a harness that is not installed current is a claim no one
/// made. `None` is the unknown the renderer already has a sentence for.
pub fn update_available(
    installed: Option<&str>,
    built: Option<&str>,
    upstream: Option<&str>,
    updatable: bool,
) -> Option<bool> {
    if installed.is_none() {
        return None;
    }
    let behind_upstream = upstream
        .map(|upstream| relation(installed, Some(upstream)) == Relation::BehindImage)
        .unwrap_or(false);
    if relation(installed, built).update_available() || behind_upstream {
        return Some(true);
    }
    if built.is_none() && upstream.is_none() {
        return Some(updatable);
    }
    Some(false)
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
    /// The newest version the vendor publishes, when the host has learned it: the release the
    /// installed binary would move to, or the npm package's `dist-tags.latest`. `null` is **not
    /// known** — a failed or not-yet-made lookup — never "the same as installed". A row with a null
    /// here still compares against the image's pin.
    pub upstream_version: Option<String>,
    pub relation: &'static str,
    /// The host's answer to "is a newer version available". A driver whose binary did not answer is
    /// `null` — unknown, never "up to date". When neither the image nor the vendor supplied a
    /// version, an updatable driver is still offered one: the press installs the newest, which is
    /// the only way to learn the answer.
    pub update_available: Option<bool>,
    /// Whether this host can install a newer version of the driver at all: an npm install, or a
    /// vendor release binary for this architecture.
    pub updatable: bool,
    /// One sentence for a row that has **no Update button** but is behind the image: the host's own
    /// words saying why it cannot update this driver here. `None` on a row that is in step, unknown,
    /// or has a button — a reason beside a control that exists is noise, and a reason beside a
    /// version that agrees is false.
    pub note: Option<String>,
    pub install_path: Option<String>,
    /// The npm package names an npm update would install; `null` for a vendor release binary.
    pub package: Option<Vec<&'static str>>,
}

/// Build the board from the process environment and the shared upstream cache.
///
/// `path_env` is the caller's `PATH`, so a test can point at a scratch directory. Upstream answers
/// are read from [`upstream_cache`] and never fetched here: this function is synchronous because the
/// page renders it inside a handler that may not have awaited a refresh, and a board must not block
/// on a vendor's server. [`refresh_upstream`] is the one place that fills the cache.
pub fn rows(path_env: Option<&OsStr>) -> Vec<Row> {
    rows_with(path_env, built_version, upstream_cache())
}

/// [`rows`] with the image pin and the upstream cache supplied.
///
/// The seam exists so a test can prove the comparisons without setting four environment variables
/// (which are process-wide and racy between tests) or reaching GitHub. Production passes
/// [`built_version`] and [`upstream_cache`]; no other caller has a reason to pass anything else.
pub fn rows_with(
    path_env: Option<&OsStr>,
    built_of: impl Fn(&Driver) -> Option<String>,
    upstream: &UpstreamCache,
) -> Vec<Row> {
    drivers::DRIVERS
        .iter()
        .map(|driver| {
            let installed_path = drivers::locate(driver, path_env);
            let version = drivers::installed_version(driver, path_env);
            let built = built_of(driver);
            let upstream_version = upstream.known(driver.id);
            let updatable = can_update(driver, std::env::consts::ARCH);
            let relation = board_relation(
                version.as_deref(),
                built.as_deref(),
                upstream_version.as_deref(),
            );
            let update_available = update_available(
                version.as_deref(),
                built.as_deref(),
                upstream_version.as_deref(),
                updatable,
            );
            let packages = npm_packages(driver);
            let version_number = version.as_deref().and_then(version_number);
            // The note is drawn only where a marker would be and no button can be: the driver is
            // behind either authority, and this host has no way to install it (a vendor with no
            // binary for this architecture). A driver with a source gets a button instead, and a
            // row that is in step gets neither.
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
                update_available,
                built_version: built,
                upstream_version,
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
    // The board's upstream half is refreshed here, not inside `rows`: this is the only place with a
    // runtime to await on, and the cache keeps the wait to the first read in a TTL.
    refresh_upstream().await;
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

/// Keep the job's message on the stage the installer is in. A job that says `starting` for two
/// minutes is indistinguishable from one that died; the installer's own line is the progress.
fn set_message(id: &str, line: &str) {
    if let Ok(mut entries) = jobs().lock() {
        if let Some(job) = entries.get_mut(id) {
            if job.state == RUNNING {
                job.message = Some(line.to_string());
            }
        }
    }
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
/// file sets (`-e DUNEBOT_IMAGE_TAG=dunebot:full-0.11.6`). Absent is not an error: the note then
/// says "this image" without naming a tag rather than inventing one.
pub fn image_tag() -> Option<String> {
    std::env::var("DUNEBOT_IMAGE_TAG")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// One sentence for a driver this host genuinely cannot update.
///
/// A release driver is refused here only for an architecture its vendor publishes nothing for; the
/// sentence names the architecture, because "not available" without a reason is a support ticket.
/// The npm arm remains for a table entry that has no updatable source yet still wants the old words;
/// no shipped row draws it.
pub fn not_updatable_for(driver: &Driver, tag: Option<&str>, arch: &str) -> String {
    let image = tag.map(|tag| format!(" (`{tag}`)")).unwrap_or_default();
    match driver.update_source {
        UpdateSource::Release(_) => format!(
            "{} publishes no release binary for this host's {arch} architecture, so a harness \
             update cannot install one; a newer image{image} is how it moves forward",
            driver.display_name
        ),
        UpdateSource::Npm(_) => format!(
            "{} is not installed from npm on this host, so an update has no package to install; a \
             newer image is how it moves forward",
            driver.display_name
        ),
    }
}

/// [`not_updatable_for`] with this host's architecture.
pub fn not_updatable_with_tag(driver: &Driver, tag: Option<&str>) -> String {
    not_updatable_for(driver, tag, std::env::consts::ARCH)
}

/// [`not_updatable_with_tag`] with the tag this host can see.
pub fn not_updatable(driver: &Driver) -> String {
    not_updatable_with_tag(driver, image_tag().as_deref())
}

/// One sentence for a host with no package manager. The full image carries npm, so this is for a
/// host that genuinely lacks it — the slim image, or a container built by hand.
pub fn no_package_manager(prefix: &Path) -> String {
    format!(
        "this host has no `npm`, so harness packages cannot be installed into {} automatically; \
         a newer image carries npm, or the package has to be installed by hand",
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
pub fn install_npm(
    driver: &Driver,
    prefix: &Path,
    path_env: Option<&OsStr>,
    mut progress: impl FnMut(&str),
) -> Result<String, String> {
    let package = npm_packages(driver).ok_or_else(|| {
        format!(
            "an update for {} is not an npm package on this host; it comes from a vendor release",
            driver.display_name
        )
    })?;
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

// ---------------------------------------------------------------------------------------------
// The vendor release path
// ---------------------------------------------------------------------------------------------

/// The two roots a release update talks to. Production is GitHub; a test points both at a loopback
/// server, so the code under test is the code that ships — there is no seam that could drift from
/// the real call.
#[derive(Clone, Debug)]
pub struct Endpoints {
    /// `https://api.github.com`, which answers `/repos/{owner}/{repo}/releases`.
    pub api: String,
    /// `https://github.com`, where `/{owner}/{repo}/releases/download/{tag}/{asset}` lives.
    pub download: String,
    /// `https://registry.npmjs.org`, which answers `/{package}` with `dist-tags.latest`. A driver
    /// installed from npm has no GitHub release to read, so this is its half of the upstream fact.
    pub registry: String,
}

impl Endpoints {
    pub fn vendor() -> Endpoints {
        Endpoints {
            api: "https://api.github.com".to_string(),
            download: "https://github.com".to_string(),
            registry: NPM_REGISTRY.to_string(),
        }
    }
}

/// One asset in a release, with the vendor's digest when it publishes one.
#[derive(Clone, Debug, PartialEq)]
pub struct ReleaseAsset {
    pub name: String,
    /// GitHub's per-asset digest, `sha256:<hex>`. `None` when the release published none — which is
    /// a reason to refuse, never a reason to skip the check.
    pub digest: Option<String>,
}

/// The newest release of one vendor repository.
#[derive(Clone, Debug, PartialEq)]
pub struct VendorRelease {
    pub version: String,
    pub tag: String,
    pub assets: Vec<ReleaseAsset>,
}

/// The newest `v<number>` release in a GitHub releases listing.
///
/// Drafts and prereleases are skipped: an update that runs unattended must not walk a host onto an
/// rc. The newest is chosen by [`crate::update::compare_versions`] rather than by the array's order
/// or GitHub's `latest` marker — the feed is ordered by creation date, and one project's "latest"
/// can be an older line than the one this host runs (a maintenance branch). A tag that is not
/// `v<number>` (a side project's `process-daemon-v0.6.0`) is not a harness release and is skipped.
pub fn parse_vendor_releases(text: &str) -> Result<VendorRelease, String> {
    let doc: Value = serde_json::from_str(text)
        .map_err(|_| "the release feed did not answer with JSON".to_string())?;
    let list = doc
        .as_array()
        .ok_or_else(|| "the release feed did not answer with a list".to_string())?;
    let mut best: Option<(String, String, Vec<ReleaseAsset>)> = None;
    for item in list {
        if item.get("draft").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        if item.get("prerelease").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let Some(tag) = item.get("tag_name").and_then(Value::as_str) else { continue };
        let Some(version) = tag.strip_prefix('v') else { continue };
        // A pre-release tag without the flag is still a pre-release.
        if version.contains('-') || version_core(version).is_none() {
            continue;
        }
        let assets: Vec<ReleaseAsset> = item
            .get("assets")
            .and_then(Value::as_array)
            .map(|assets| {
                assets
                    .iter()
                    .filter_map(|asset| {
                        let name = asset.get("name").and_then(Value::as_str)?.to_string();
                        let digest = asset
                            .get("digest")
                            .and_then(Value::as_str)
                            .and_then(sha256_from_digest);
                        Some(ReleaseAsset { name, digest })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let newer = match &best {
            None => true,
            Some((current, _, _)) => {
                crate::update::compare_versions(version, current) == std::cmp::Ordering::Greater
            }
        };
        if newer {
            best = Some((version.to_string(), tag.to_string(), assets));
        }
    }
    let (version, tag, assets) =
        best.ok_or_else(|| "the release feed has no v<number> release".to_string())?;
    Ok(VendorRelease { version, tag, assets })
}

/// `sha256:<hex>` → the hex, or `None` when the field is absent, another algorithm, or not a digest.
fn sha256_from_digest(text: &str) -> Option<String> {
    let hex = text.strip_prefix("sha256:")?.to_ascii_lowercase();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

/// A client for the release feed and the artifact. The artifact is up to ~273 MB on a slow link, so
/// the deadline is generous; a dead host still ends the job with a sentence instead of hanging.
fn http_client() -> reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(300))
                .redirect(reqwest::redirect::Policy::limited(5))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

fn user_agent() -> String {
    format!("duned/{}", env!("CARGO_PKG_VERSION"))
}

/// Ask the vendor for its releases. Any failure is a sentence — the caller reports it as the job's
/// reason rather than inventing a version to install.
pub async fn fetch_release(
    client: &reqwest::Client,
    endpoints: &Endpoints,
    spec: &ReleaseSpec,
) -> Result<VendorRelease, String> {
    let url = format!(
        "{}/repos/{}/{}/releases?per_page=30",
        endpoints.api.trim_end_matches('/'),
        spec.owner,
        spec.repo
    );
    let response = client
        .get(&url)
        .header(reqwest::header::USER_AGENT, user_agent())
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|error| format!("{}/{}'s release feed is unreachable ({error})", spec.owner, spec.repo))?;
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            401 | 403 | 404 => format!(
                "there is no public release feed for {}/{} (HTTP {})",
                spec.owner,
                spec.repo,
                status.as_u16()
            ),
            code => format!("{}/{}'s release feed answered {code}", spec.owner, spec.repo),
        });
    }
    let text = response
        .text()
        .await
        .map_err(|error| format!("{}/{}'s release feed stopped answering ({error})", spec.owner, spec.repo))?;
    parse_vendor_releases(&text)
}

/// `dist-tags.latest` from an npm registry document.
///
/// The registry answers a full packument; only the tag matters here. A document without it is a
/// failure, not an empty version: inventing `0.0.0` would draw an Update marker for every driver,
/// and the board's null is the honest answer.
pub fn parse_npm_latest(text: &str) -> Result<String, String> {
    let doc: Value = serde_json::from_str(text)
        .map_err(|_| "the npm registry did not answer with JSON".to_string())?;
    doc.get("dist-tags")
        .and_then(|tags| tags.get("latest"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|version| !version.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "the npm registry has no dist-tags.latest for this package".to_string())
}

/// Ask the vendor for its newest published version of one driver.
///
/// The answer is the version string only: the board compares versions, it does not install. A
/// release driver takes the newest non-prerelease `v<number>` from its GitHub feed (the same parser
/// an install uses, so the two cannot disagree about what "newest" means). An npm driver takes the
/// registry's `dist-tags.latest` for the **first** package in its entry — that is the package the
/// driver's program comes from; any further packages travel with it and are not a second version.
pub async fn fetch_upstream_version(
    client: &reqwest::Client,
    endpoints: &Endpoints,
    driver: &Driver,
) -> Result<String, String> {
    match &driver.update_source {
        UpdateSource::Release(spec) => fetch_release(client, endpoints, spec)
            .await
            .map(|release| release.version),
        UpdateSource::Npm(packages) => {
            let package = packages
                .first()
                .ok_or_else(|| format!("{} names no npm package to ask", driver.display_name))?;
            let url = format!("{}/{}", endpoints.registry.trim_end_matches('/'), package);
            let response = client
                .get(&url)
                .header(reqwest::header::USER_AGENT, user_agent())
                .header(reqwest::header::ACCEPT, "application/json")
                .send()
                .await
                .map_err(|error| format!("the npm registry for {package} is unreachable ({error})"))?;
            let status = response.status();
            if !status.is_success() {
                return Err(format!(
                    "the npm registry for {package} answered {}",
                    status.as_u16()
                ));
            }
            let text = response
                .text()
                .await
                .map_err(|error| format!("the npm registry for {package} stopped answering ({error})"))?;
            parse_npm_latest(&text)
        }
    }
}

/// A client for vendor lookups, with the short deadline the board needs.
///
/// Deliberately not [`http_client`]: that one allows five minutes for a 273 MB artifact. A version
/// lookup that has not answered in seconds is not worth holding a page for, and the cache keeps the
/// failure for the TTL so the next read does not try again.
fn upstream_client() -> reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(UPSTREAM_TIMEOUT)
                .redirect(reqwest::redirect::Policy::limited(5))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

/// One remembered vendor answer. A failure is an entry too: `version: None` with a timestamp says
/// "we asked recently and got nothing", which is what keeps a dead link to one log line per TTL
/// rather than one per board read.
#[derive(Clone, Debug)]
struct UpstreamEntry {
    version: Option<String>,
    checked: Instant,
}

/// The vendor's newest version per driver, remembered for a short while.
///
/// The board is read on every Settings open and every page load; asking GitHub and npm each time
/// would be four network calls per look and would let a slow vendor decide how fast the page opens.
/// One lookup per driver per TTL is enough for a fact that moves at release cadence. The mutex is
/// held only to read or replace an entry, never across an await — a lookup cannot stall another
/// reader.
pub struct UpstreamCache {
    ttl: Duration,
    entries: Mutex<HashMap<&'static str, UpstreamEntry>>,
}

impl UpstreamCache {
    pub fn new(ttl: Duration) -> Self {
        UpstreamCache {
            ttl,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// The vendor's answer for `id` when it is still fresh, otherwise `None`.
    pub fn known(&self, id: &str) -> Option<String> {
        let entries = self.entries.lock().ok()?;
        let entry = entries.get(id)?;
        if entry.checked.elapsed() > self.ttl {
            return None;
        }
        entry.version.clone()
    }

    /// Whether this driver has no fresh answer — never asked, or asked longer ago than the TTL.
    pub fn is_stale(&self, id: &str) -> bool {
        match self.entries.lock() {
            Ok(entries) => entries
                .get(id)
                .map(|entry| entry.checked.elapsed() > self.ttl)
                .unwrap_or(true),
            Err(_) => true,
        }
    }

    /// Ask the vendor about every driver in the table whose answer is stale. Returns how many
    /// drivers were asked, which is what a test counts to prove the cache is used.
    pub async fn refresh(&self, endpoints: &Endpoints) -> usize {
        self.refresh_drivers(drivers::DRIVERS, endpoints).await
    }

    /// [`refresh`](Self::refresh) over a chosen slice, for a test that wants one driver's stub calls
    /// without starting a server for the other three.
    pub async fn refresh_drivers(&self, list: &[Driver], endpoints: &Endpoints) -> usize {
        let client = upstream_client();
        let mut asked = 0;
        for driver in list {
            if !self.is_stale(driver.id) {
                continue;
            }
            asked += 1;
            let version = match tokio::time::timeout(
                UPSTREAM_TIMEOUT,
                fetch_upstream_version(&client, endpoints, driver),
            )
            .await
            {
                Ok(Ok(version)) => Some(version),
                Ok(Err(reason)) => {
                    eprintln!(
                        "duned harness: no upstream version for {} ({reason}); using the image pin until the next check",
                        driver.id
                    );
                    None
                }
                Err(_) => {
                    eprintln!(
                        "duned harness: {}'s upstream version lookup did not answer within {} s; using the image pin until the next check",
                        driver.id,
                        UPSTREAM_TIMEOUT.as_secs()
                    );
                    None
                }
            };
            if let Ok(mut entries) = self.entries.lock() {
                entries.insert(
                    driver.id,
                    UpstreamEntry {
                        version,
                        checked: Instant::now(),
                    },
                );
            }
        }
        asked
    }
}

/// The process-wide cache the board reads.
pub fn upstream_cache() -> &'static UpstreamCache {
    static CACHE: OnceLock<UpstreamCache> = OnceLock::new();
    CACHE.get_or_init(|| UpstreamCache::new(UPSTREAM_TTL))
}

/// Fill the shared cache when it has gone stale, bounded so the first read of a page waits only a
/// few seconds.
///
/// Handlers call this before building a board. It is intentionally best-effort: a timeout leaves the
/// entries it did not reach stale, and the next read tries again; nothing about the board's answer
/// depends on this call succeeding. The deadline is one lookup allowance plus a second, so a host
/// with four dead vendors still answers.
pub async fn refresh_upstream() {
    // The crate's tests drive `UpstreamCache::refresh_drivers` against a loopback stub; a test run
    // must never reach a real vendor. Production is compiled without this cfg and does the lookup.
    if cfg!(test) {
        return;
    }
    let cache = upstream_cache();
    if !drivers::DRIVERS.iter().any(|driver| cache.is_stale(driver.id)) {
        return;
    }
    let budget = UPSTREAM_TIMEOUT + Duration::from_secs(1);
    let _ = tokio::time::timeout(budget, cache.refresh(&Endpoints::vendor())).await;
}

async fn fetch_bytes(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let response = client
        .get(url)
        .header(reqwest::header::USER_AGENT, user_agent())
        .send()
        .await
        .map_err(|error| format!("{url}: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("{url} answered {}", status.as_u16()));
    }
    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(|error| format!("{url}: {error}"))
}

/// `/{owner}/{repo}/releases/download/{tag}/{asset}` — the vendor's own asset URL.
fn download_url(endpoints: &Endpoints, spec: &ReleaseSpec, tag: &str, asset: &str) -> String {
    format!(
        "{}/{}/{}/releases/download/{}/{}",
        endpoints.download.trim_end_matches('/'),
        spec.owner,
        spec.repo,
        tag,
        asset
    )
}

/// The digest the installer must match, from whichever place the vendor publishes it.
///
/// Every arm ends in a refusal that **names the asset**: "no checksum" without the asset is a
/// sentence someone cannot act on, and a missing sums file is not permission to install. A network
/// failure here refuses too — a flaky link is never a reason to skip verification.
async fn published_digest(
    client: &reqwest::Client,
    endpoints: &Endpoints,
    spec: &ReleaseSpec,
    release: &VendorRelease,
    asset: &str,
) -> Result<String, String> {
    match spec.checksum {
        Checksum::AssetDigest => release
            .assets
            .iter()
            .find(|candidate| candidate.name == asset)
            .and_then(|candidate| candidate.digest.clone())
            .ok_or_else(|| {
                format!(
                    "the {} release publishes no checksum for {asset}, so it cannot be verified; \
                     nothing was installed",
                    release.tag
                )
            }),
        Checksum::Sums(file) => {
            let url = download_url(endpoints, spec, &release.tag, file);
            let bytes = fetch_bytes(client, &url).await.map_err(|reason| {
                format!(
                    "the {file} published with {} could not be read ({reason}), so {asset} cannot \
                     be verified; nothing was installed",
                    release.tag
                )
            })?;
            let text = String::from_utf8_lossy(&bytes);
            crate::update::checksum_for(&text, asset).ok_or_else(|| {
                format!(
                    "the {file} published with {} has no entry for {asset}, so it cannot be \
                     verified; nothing was installed",
                    release.tag
                )
            })
        }
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .map_err(|error| format!("cannot set the mode on {}: {error}", path.display()))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<(), String> {
    Ok(())
}

/// Write `bytes` to `dir/name` in one step, keeping the file that was there as `<name>.previous`.
///
/// The staging file is in the **same directory** so the final `rename` is atomic — a different
/// filesystem (or `/tmp`) is a copy, and a copy is a half-written binary when the host stops. The
/// bytes are flushed before the rename, so what is on the volume after a crash is either the old
/// executable or the new one, never a prefix of the new one. The mode is set before the rename for
/// the same reason: a file that appears without its execute bit is a harness that cannot start.
///
/// The previous binary is a copy, not a rename: the running one keeps executing from its inode, and
/// an operator can put the copy back by hand without the network.
pub fn install_binary(bytes: &[u8], dir: &Path, name: &str) -> Result<PathBuf, String> {
    use std::io::Write;
    std::fs::create_dir_all(dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let target = dir.join(name);
    let staged = dir.join(format!(".{name}.incoming-{}", std::process::id()));
    // A leftover from an interrupted attempt may be the very bytes that failed verification.
    let _ = std::fs::remove_file(&staged);
    {
        let mut file = std::fs::File::create(&staged)
            .map_err(|error| format!("cannot write {}: {error}", staged.display()))?;
        file.write_all(bytes)
            .map_err(|error| format!("cannot write {}: {error}", staged.display()))?;
        file.sync_all()
            .map_err(|error| format!("cannot flush {}: {error}", staged.display()))?;
    }
    set_mode(&staged, 0o755)?;
    if target.is_file() {
        let previous = dir.join(format!("{name}.previous"));
        let backup = dir.join(format!(".{name}.previous.incoming"));
        std::fs::copy(&target, &backup).map_err(|error| {
            format!("cannot keep the previous binary at {}: {error}", previous.display())
        })?;
        set_mode(&backup, 0o755)?;
        std::fs::rename(&backup, &previous).map_err(|error| {
            let _ = std::fs::remove_file(&backup);
            format!("cannot keep the previous binary at {}: {error}", previous.display())
        })?;
    }
    std::fs::rename(&staged, &target).map_err(|error| {
        let _ = std::fs::remove_file(&staged);
        format!("cannot move the new binary into {}: {error}", target.display())
    })?;
    // Make the rename itself durable, not just the bytes inside the file.
    if let Ok(handle) = std::fs::File::open(dir) {
        let _ = handle.sync_all();
    }
    Ok(target)
}

/// The executable inside a gzipped tarball, by member name.
///
/// Hand-rolled because the tree has no `tar` crate and this needs one of the two shapes a vendor
/// actually publishes (`opencode` ships a `.tar.gz`; `omp` ships a bare binary). Only regular files
/// are read; a long-name/PAX header is skipped by its size like any other entry, and a name that
/// appears more than once resolves to the last copy, which is what `tar x` does too.
pub fn extract_tar_member(gz: &[u8], member: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut decoder = flate2::read::GzDecoder::new(gz);
    let mut tar = Vec::new();
    decoder
        .read_to_end(&mut tar)
        .map_err(|error| format!("it is not a gzip archive ({error})"))?;
    let mut offset = 0usize;
    let mut found: Option<(usize, usize)> = None;
    while offset + 512 <= tar.len() {
        let header = &tar[offset..offset + 512];
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let name = tar_name(header);
        let size = tar_octal(&header[124..136])?;
        let data = offset + 512;
        let end = data
            .checked_add(size)
            .ok_or_else(|| "the archive declares an impossible size".to_string())?;
        if end > tar.len() {
            return Err("the archive ends inside an entry".to_string());
        }
        let normalised = name.trim_start_matches("./");
        if normalised == member || normalised.ends_with(&format!("/{member}")) {
            found = Some((data, size));
        }
        offset = data + ((size + 511) / 512) * 512;
    }
    match found {
        Some((start, size)) if size > 0 => Ok(tar[start..start + size].to_vec()),
        Some(_) => Err(format!("the archive's {member} entry is empty")),
        None => Err(format!("the archive has no {member} entry")),
    }
}

fn tar_name(header: &[u8]) -> String {
    let end = header[..100].iter().position(|byte| *byte == 0).unwrap_or(100);
    String::from_utf8_lossy(&header[..end]).to_string()
}

fn tar_octal(field: &[u8]) -> Result<usize, String> {
    let text = String::from_utf8_lossy(field);
    let text = text.trim_matches(|c: char| c == '\0' || c == ' ');
    if text.is_empty() {
        return Ok(0);
    }
    usize::from_str_radix(text, 8).map_err(|_| "the archive has a size that is not octal".to_string())
}

/// Download, verify, unpack and install a driver's newest vendor release.
///
/// The order is the guarantee: the platform is checked before the network (a host with no asset
/// should not download 80 MB to find out), the digest before the bytes are written anywhere, and
/// the write is atomic with the old binary kept. `arch` is a parameter so a test can prove the
/// refusal; production passes [`std::env::consts::ARCH`].
pub async fn install_release(
    driver: &Driver,
    prefix: &Path,
    path_env: Option<&OsStr>,
    arch: &str,
    endpoints: &Endpoints,
    mut progress: impl FnMut(&str),
) -> Result<String, String> {
    let spec = release_spec(driver).ok_or_else(|| {
        format!(
            "{} is not installed from a vendor release on this host; use the npm path",
            driver.display_name
        )
    })?;
    check_prefix(prefix)?;
    let Some(asset) = asset_for(spec, arch) else {
        return Err(format!(
            "{} publishes no release binary for this host's {arch} architecture; nothing was installed",
            driver.display_name
        ));
    };
    let bin = install_bin(prefix);
    let installed = drivers::installed_version(driver, path_env);
    let client = http_client();

    progress(&format!("asking {}/{} for its newest release", spec.owner, spec.repo));
    let release = fetch_release(&client, endpoints, spec).await?;

    // Never walk a host backwards. A vendor's newest line can be older than what this host runs (a
    // maintenance branch, a re-cut tag), and installing it would be a downgrade dressed as an update.
    if let Some(current) = installed.as_deref().and_then(version_number) {
        if let Some(latest) = version_number(&release.version) {
            if crate::update::compare_versions(&latest, &current) == std::cmp::Ordering::Less {
                return Err(format!(
                    "the newest {}/{} release is {latest}, older than the {current} installed here; \
                     nothing was changed",
                    spec.owner, spec.repo
                ));
            }
        }
    }

    progress(&format!("checking the checksum for {asset}"));
    let expected = published_digest(&client, endpoints, spec, &release, asset).await?;

    let url = download_url(endpoints, spec, &release.tag, asset);
    progress(&format!("downloading {asset}"));
    let bytes = fetch_bytes(&client, &url)
        .await
        .map_err(|reason| format!("{asset} could not be downloaded ({reason}); nothing was installed"))?;
    if bytes.len() > MAX_ARTIFACT_BYTES {
        return Err(format!(
            "{} bytes is not the {asset} this release describes; nothing was installed",
            bytes.len()
        ));
    }
    let actual = crate::update::sha256_hex(&bytes);
    if actual != expected {
        return Err(format!(
            "the downloaded {asset} does not match the checksum {} publishes (expected {expected}, \
             got {actual}); nothing was installed",
            release.tag
        ));
    }
    progress(&format!("{asset} matched its published checksum"));

    let binary = match spec.artifact {
        Artifact::Binary => bytes,
        Artifact::TarGz { member } => extract_tar_member(&bytes, member)
            .map_err(|reason| format!("{asset} could not be unpacked ({reason}); nothing was installed"))?,
    };
    if binary.is_empty() {
        return Err(format!("{asset} held no executable; nothing was installed"));
    }

    let target = install_binary(&binary, &bin, driver.program)?;
    let version = drivers::version_text(&target, driver.version_args, drivers::VERSION_TIMEOUT)
        .ok_or_else(|| {
            format!(
                "{} was installed at {} but did not answer --version",
                release.tag,
                target.display()
            )
        })?;
    progress(&format!("installed {version} into {}", bin.display()));
    Ok(version)
}

// ---------------------------------------------------------------------------------------------
// Starting a job
// ---------------------------------------------------------------------------------------------

/// Start an install for one driver and answer the job it created.
///
/// The gate is the caller's: `start_route` has already run `require_device`, and the web app's
/// `/app/harness/.../update` has already run its own session and CSRF checks. Keeping the work here
/// means the browser and the apps start an install through the same checks, the same one-install-per-
/// driver lock and the same sentences — a second copy in `web/` would be a second chance to drift.
/// No credential is read: a driver id and the process `PATH` are the whole input.
pub fn start(driver_id: &str) -> Result<Job, (StatusCode, &'static str, String)> {
    start_at(
        driver_id,
        install_prefix(),
        std::env::var_os("PATH"),
        Endpoints::vendor(),
    )
}

/// [`start`] with the prefix, `PATH` and endpoints supplied. Production passes the volume, the
/// process environment and GitHub; a test passes a scratch prefix and a loopback release server, so
/// the job's from → to is exercised through the same code the app polls.
pub fn start_at(
    driver_id: &str,
    prefix: PathBuf,
    path_env: Option<OsString>,
    endpoints: Endpoints,
) -> Result<Job, (StatusCode, &'static str, String)> {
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
    if !can_update(driver, std::env::consts::ARCH) {
        return Err(refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_updatable",
            not_updatable(driver),
        ));
    }
    check_prefix(&prefix)
        .map_err(|message| refusal(StatusCode::CONFLICT, "bad_install_prefix", message))?;
    // Only an npm install needs a package manager; a release update needs the network and nothing
    // else. Asking for npm on a host that updates from vendor binaries would refuse a valid press.
    if npm_packages(driver).is_some() && !package_manager_installed(path_env.as_deref()) {
        return Err(refusal(
            StatusCode::CONFLICT,
            "no_package_manager",
            no_package_manager(&prefix),
        ));
    }

    let from = drivers::installed_version(driver, path_env.as_deref());
    // One install per driver at a time: two installs into one prefix interleave their writes and the
    // loser can leave a half-replaced tree behind.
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

    // The work runs on the runtime with its own failure sentence: the npm install on a blocking
    // thread (it shells out and waits), the release install as the async download it is. A job id is
    // the answer instead of a stream because either can take minutes and a dropped connection must
    // not lose it.
    let driver_id = driver.id;
    let source = driver.update_source;
    let task_job_id = id.clone();
    tokio::spawn(async move {
        let driver = drivers::find(driver_id).expect("driver from the table");
        let outcome = match source {
            UpdateSource::Npm(_) => {
                let prefix = prefix.clone();
                let path_env = path_env.clone();
                let message_id = task_job_id.clone();
                tokio::task::spawn_blocking(move || {
                    install_npm(driver, &prefix, path_env.as_deref(), |line| {
                        set_message(&message_id, line)
                    })
                })
                .await
                .unwrap_or_else(|error| Err(format!("the install task failed: {error}")))
            }
            UpdateSource::Release(_) => {
                let message_id = task_job_id.clone();
                install_release(
                    driver,
                    &prefix,
                    path_env.as_deref(),
                    std::env::consts::ARCH,
                    &endpoints,
                    |line| set_message(&message_id, line),
                )
                .await
            }
        };

        let (state, to, message, closed) = match outcome {
            Ok(version) => {
                // Only a successful install closes the parked children: until the new binary is on
                // disk and answering, the old one is the only one that can run a turn.
                let closed = warm::Pool::shared().close_driver(driver_id).await;
                (DONE, Some(version), None, closed)
            }
            Err(message) => (FAILED, None, Some(message), 0),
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
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
    use std::sync::Mutex as StdMutex;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dune-harness-update-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Runtime::new().expect("a test runtime")
    }

    // ---- a release server, on this machine ---------------------------------------------

    /// Serve `path → (status, body)` on a loopback port. The installer reaches it with `reqwest`,
    /// exactly as production reaches GitHub, so the test exercises the real request path.
    struct FakeRelease {
        base: String,
        hits: Arc<StdMutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
    }

    impl FakeRelease {
        fn start(routes: Vec<(&str, u16, Vec<u8>)>) -> FakeRelease {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
            let port = listener.local_addr().expect("local addr").port();
            listener.set_nonblocking(true).expect("nonblocking");
            let hits = Arc::new(StdMutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let routes: Vec<(String, u16, Vec<u8>)> = routes
                .into_iter()
                .map(|(path, status, body)| (path.to_string(), status, body))
                .collect();
            let seen = Arc::clone(&hits);
            let halt = Arc::clone(&stop);
            std::thread::spawn(move || {
                while !halt.load(AtomicOrdering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let mut buffer = [0u8; 4096];
                            let read = stream.read(&mut buffer).unwrap_or(0);
                            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
                            let target = request
                                .lines()
                                .next()
                                .and_then(|line| line.split_whitespace().nth(1))
                                .unwrap_or("/")
                                .to_string();
                            // A query string is not part of the resource a stub keys on.
                            let path = target.split('?').next().unwrap_or(&target).to_string();
                            seen.lock().unwrap().push(path.clone());
                            let found = routes.iter().find(|(route, _, _)| *route == path);
                            let (status, body) = match found {
                                Some((_, status, body)) => (*status, body.clone()),
                                None => (404, b"not found".to_vec()),
                            };
                            let head = format!(
                                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(head.as_bytes());
                            let _ = stream.write_all(&body);
                            let _ = stream.flush();
                        }
                        Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            FakeRelease { base: format!("http://127.0.0.1:{port}"), hits, stop }
        }

        fn endpoints(&self) -> Endpoints {
            Endpoints {
                api: format!("{}/api", self.base),
                download: format!("{}/dl", self.base),
                registry: format!("{}/npm", self.base),
            }
        }

        fn requests(&self) -> Vec<String> {
            self.hits.lock().unwrap().clone()
        }
    }

    impl Drop for FakeRelease {
        fn drop(&mut self) {
            self.stop.store(true, AtomicOrdering::SeqCst);
        }
    }

    // ---- fixtures ---------------------------------------------------------------------

    /// A stand-in executable that answers `--version` the way a harness does.
    fn script(version_line: &str) -> Vec<u8> {
        format!("#!/bin/sh\necho '{version_line}'\n").into_bytes()
    }

    fn seed_binary(prefix: &Path, name: &str, bytes: &[u8]) {
        let bin = install_bin(prefix);
        std::fs::create_dir_all(&bin).unwrap();
        let path = bin.join(name);
        std::fs::write(&path, bytes).unwrap();
        set_mode(&path, 0o755).unwrap();
    }

    /// A minimal ustar archive holding one regular file, gzipped — what opencode publishes.
    fn tar_gz(member: &str, bytes: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 512];
        header[..member.len()].copy_from_slice(member.as_bytes());
        header[100..108].copy_from_slice(b"0000755\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        let size = format!("{:011o}\0", bytes.len());
        header[124..136].copy_from_slice(size.as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[156] = b'0';
        for byte in &mut header[148..156] {
            *byte = b' ';
        }
        let sum: u32 = header.iter().map(|byte| *byte as u32).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let mut tar = Vec::new();
        tar.extend_from_slice(&header);
        tar.extend_from_slice(bytes);
        tar.extend(std::iter::repeat(0u8).take((512 - bytes.len() % 512) % 512));
        tar.extend(std::iter::repeat(0u8).take(1024));
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&tar).unwrap();
        encoder.finish().unwrap()
    }

    /// The release-list JSON GitHub answers, with one release and one asset.
    fn feed(tag: &str, asset: &str, digest: Option<&str>) -> Vec<u8> {
        let digest = match digest {
            Some(digest) => format!("\"sha256:{digest}\""),
            None => "null".to_string(),
        };
        format!(
            "[{{\"tag_name\":\"{tag}\",\"draft\":false,\"prerelease\":false,\"assets\":\
             [{{\"name\":\"{asset}\",\"digest\":{digest}}}]}}]"
        )
        .into_bytes()
    }

    fn path_with(bin: &Path) -> OsString {
        OsString::from(format!("{}:/bin:/usr/bin", bin.to_string_lossy()))
    }

    /// The asset the shipped table names for this host's architecture.
    fn host_opencode_asset() -> &'static str {
        asset_for(release_spec(find("opencode").unwrap()).unwrap(), std::env::consts::ARCH)
            .expect("the table names an asset for this host")
    }

    // ---- the board --------------------------------------------------------------------

    #[test]
    fn the_board_answers_one_row_per_driver_and_names_its_version_source() {
        let row_ids: Vec<&str> = rows(None).into_iter().map(|row| row.id).collect();
        assert_eq!(row_ids, vec!["opencode", "omp", "codex", "dsh"]);
        for row in rows(None) {
            assert!(!row.display_name.is_empty());
            assert_eq!(row.version_source, "--version");
            // `updatable` is the table's answer, not a list in the route: every shipped driver has a
            // source, and both shipped architectures have an asset.
            let driver = find(row.id).expect("a row names a table entry");
            assert_eq!(row.updatable, can_update(driver, std::env::consts::ARCH));
            assert_eq!(row.package.is_some(), npm_packages(driver).is_some());
        }
        // No secrets: the serialised rows carry no field named like a credential, and nothing from
        // `credential_vars` leaks in.
        let text = serde_json::to_string(&rows(None)).unwrap();
        for forbidden in ["key", "token", "secret", "DEEPSEEK_API_KEY"] {
            assert!(!text.contains(forbidden), "the board named {forbidden}: {text}");
        }
    }

    #[test]
    fn every_shipped_driver_can_be_updated_on_both_architectures_the_image_builds() {
        for arch in ["x86_64", "aarch64"] {
            for driver in drivers::DRIVERS {
                assert!(can_update(driver, arch), "{} cannot update on {arch}", driver.id);
            }
        }
        // The two baked ones are vendor releases with the asset names the Dockerfile pins, and the
        // npm pair carries its packages — the split is in the table, not in a route.
        let opencode = find("opencode").unwrap();
        assert_eq!(
            asset_for(release_spec(opencode).unwrap(), "x86_64"),
            Some("opencode-linux-x64-musl.tar.gz")
        );
        let omp = find("omp").unwrap();
        assert_eq!(
            asset_for(release_spec(omp).unwrap(), "aarch64"),
            Some("omp-linux-musl-arm64")
        );
        assert_eq!(
            npm_packages(find("codex").unwrap()).unwrap(),
            &["@openai/codex", "@agentclientprotocol/codex-acp"]
        );
        assert_eq!(npm_packages(find("dsh").unwrap()).unwrap(), &["@deepseek-ai/dsh"]);
        // A platform no vendor publishes for is the one that is not updatable, and the sentence
        // names it.
        assert!(!can_update(opencode, "riscv64"));
        assert!(not_updatable_for(opencode, None, "riscv64").contains("riscv64"));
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
        assert!(Relation::BehindUpstream.update_available());
        assert!(Relation::Differs.update_available());
        assert!(!Relation::InStep.update_available());
        assert!(!Relation::AheadOfImage.update_available());
        assert!(!Relation::Unknown.update_available());
    }

    // ---- the vendor's newest version ---------------------------------------------------

    #[test]
    fn an_upstream_newer_than_the_binary_is_an_update_even_when_the_image_pin_is_current() {
        let dir = scratch("upstream-newer");
        let prefix = dir.join("data/harness");
        seed_binary(&prefix, "opencode", &script("opencode v2.4.3"));
        let server = FakeRelease::start(vec![(
            "/api/repos/anomalyco/opencode/releases",
            200,
            feed("v2.4.4", "opencode-linux-x64-musl.tar.gz", None),
        )]);
        let cache = UpstreamCache::new(UPSTREAM_TTL);
        let opencode = find("opencode").unwrap();
        let asked = runtime()
            .block_on(cache.refresh_drivers(std::slice::from_ref(opencode), &server.endpoints()));
        assert_eq!(asked, 1, "one driver, one lookup");
        assert_eq!(cache.known("opencode").as_deref(), Some("2.4.4"));

        let path_env = path_with(&install_bin(&prefix));
        let board = rows_with(
            Some(path_env.as_os_str()),
            |driver| (driver.id == "opencode").then(|| "2.4.3".to_string()),
            &cache,
        );
        let row = board.iter().find(|row| row.id == "opencode").unwrap();
        assert_eq!(row.version_number.as_deref(), Some("2.4.3"));
        assert_eq!(row.built_version.as_deref(), Some("2.4.3"));
        assert_eq!(row.upstream_version.as_deref(), Some("2.4.4"));
        assert_eq!(row.relation, "behind-upstream");
        assert_eq!(row.update_available, Some(true));
        // The image and the vendor each got one request, and the row did not make a second.
        assert_eq!(server.requests().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_upstream_that_matches_the_binary_offers_nothing_and_the_cache_answers_the_second_read() {
        let dir = scratch("upstream-equal");
        let prefix = dir.join("data/harness");
        seed_binary(&prefix, "opencode", &script("opencode v2.4.3"));
        let server = FakeRelease::start(vec![(
            "/api/repos/anomalyco/opencode/releases",
            200,
            feed("v2.4.3", "opencode-linux-x64-musl.tar.gz", None),
        )]);
        let cache = UpstreamCache::new(UPSTREAM_TTL);
        let opencode = find("opencode").unwrap();
        runtime().block_on(cache.refresh_drivers(std::slice::from_ref(opencode), &server.endpoints()));
        assert_eq!(cache.known("opencode").as_deref(), Some("2.4.3"));

        // A second refresh inside the TTL is a cache hit: the vendor is not asked again.
        let asked = runtime()
            .block_on(cache.refresh_drivers(std::slice::from_ref(opencode), &server.endpoints()));
        assert_eq!(asked, 0);
        assert_eq!(server.requests().len(), 1, "one request, two reads");
        assert!(!cache.is_stale("opencode"));

        let path_env = path_with(&install_bin(&prefix));
        let board = rows_with(
            Some(path_env.as_os_str()),
            |driver| (driver.id == "opencode").then(|| "2.4.3".to_string()),
            &cache,
        );
        let row = board.iter().find(|row| row.id == "opencode").unwrap();
        assert_eq!(row.upstream_version.as_deref(), Some("2.4.3"));
        assert_eq!(row.relation, "in-step");
        assert_eq!(row.update_available, Some(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_upstream_lookup_is_null_and_falls_back_to_the_image_without_a_false_offer() {
        let dir = scratch("upstream-failure");
        let prefix = dir.join("data/harness");
        seed_binary(&prefix, "opencode", &script("opencode v2.4.3"));
        let server = FakeRelease::start(vec![(
            "/api/repos/anomalyco/opencode/releases",
            500,
            b"upstream is down".to_vec(),
        )]);
        let cache = UpstreamCache::new(UPSTREAM_TTL);
        let opencode = find("opencode").unwrap();
        runtime().block_on(cache.refresh_drivers(std::slice::from_ref(opencode), &server.endpoints()));
        assert_eq!(cache.known("opencode"), None, "a failure is not a version");

        let path_env = path_with(&install_bin(&prefix));
        let board = rows_with(
            Some(path_env.as_os_str()),
            |driver| (driver.id == "opencode").then(|| "2.4.3".to_string()),
            &cache,
        );
        let row = board.iter().find(|row| row.id == "opencode").unwrap();
        assert_eq!(row.upstream_version, None, "never invent a version");
        assert_eq!(row.relation, "in-step", "the image pin still answers");
        assert_eq!(row.update_available, Some(false), "no false offer");

        // The failure is cached for the TTL: a second read does not ask (and does not log) again.
        let asked = runtime()
            .block_on(cache.refresh_drivers(std::slice::from_ref(opencode), &server.endpoints()));
        assert_eq!(asked, 0);
        assert_eq!(server.requests().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_install_ahead_of_the_image_pin_is_in_step_when_upstream_matches_it() {
        let dir = scratch("upstream-ahead");
        let prefix = dir.join("data/harness");
        seed_binary(&prefix, "opencode", &script("opencode v2.4.4"));
        // The volume already carries a newer binary than the image baked. The vendor agrees with
        // the binary, so there is nothing to install and the row must not cry "ahead" at anyone.
        let cache = UpstreamCache::new(UPSTREAM_TTL);
        {
            let mut entries = cache.entries.lock().unwrap();
            entries.insert(
                "opencode",
                UpstreamEntry {
                    version: Some("2.4.4".to_string()),
                    checked: Instant::now(),
                },
            );
        }
        let path_env = path_with(&install_bin(&prefix));
        let board = rows_with(
            Some(path_env.as_os_str()),
            |driver| (driver.id == "opencode").then(|| "2.4.3".to_string()),
            &cache,
        );
        let row = board.iter().find(|row| row.id == "opencode").unwrap();
        assert_eq!(row.upstream_version.as_deref(), Some("2.4.4"));
        assert_eq!(row.relation, "in-step");
        assert_eq!(row.update_available, Some(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_npm_driver_reads_dist_tags_latest_from_the_registry() {
        let server = FakeRelease::start(vec![(
            "/npm/@openai/codex",
            200,
            br#"{"dist-tags":{"latest":"0.173.0"},"versions":{}}"#.to_vec(),
        )]);
        let cache = UpstreamCache::new(UPSTREAM_TTL);
        let codex = find("codex").unwrap();
        let asked = runtime()
            .block_on(cache.refresh_drivers(std::slice::from_ref(codex), &server.endpoints()));
        assert_eq!(asked, 1);
        assert_eq!(cache.known("codex").as_deref(), Some("0.173.0"));
        assert_eq!(server.requests(), vec!["/npm/@openai/codex".to_string()]);

        // A document without the tag is a failure, not a made-up version.
        assert_eq!(parse_npm_latest(r#"{"dist-tags":{"latest":"0.173.0"}}"#).unwrap(), "0.173.0");
        assert!(parse_npm_latest(r#"{"versions":{}}"#).is_err());
        assert!(parse_npm_latest("not json").is_err());
    }

    #[test]
    fn a_driver_with_no_asset_for_the_platform_names_the_platform_and_the_image() {
        let opencode = find("opencode").unwrap();
        let named = not_updatable_for(opencode, Some("dunebot:full-0.11.6"), "riscv64");
        assert!(named.contains("riscv64"), "{named}");
        assert!(named.contains("(`dunebot:full-0.11.6`)"), "{named}");
        assert_eq!(named.lines().count(), 1, "one sentence: {named}");

        let unnamed = not_updatable_for(opencode, None, "riscv64");
        assert!(!unnamed.contains("(`"), "no invented tag: {unnamed}");

        // The board carries the sentence, so the page and both apps print one copy of it.
        assert!(not_updatable(opencode).len() > 20);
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
        // And the target inside it is the program name the table gives, so PATH finds it.
        assert_eq!(
            install_bin(Path::new(VOLUME_PREFIX)).join("opencode"),
            PathBuf::from("/data/harness/bin/opencode")
        );
    }

    // ---- the npm path -----------------------------------------------------------------

    #[test]
    fn an_absent_package_manager_refuses_in_one_sentence_that_names_npm() {
        let driver = find("dsh").unwrap();
        // An empty `PATH` is the image's own answer: no npm, no installer.
        let empty = std::ffi::OsString::from("");
        assert!(!package_manager_installed(Some(&empty)));
        assert!(!package_manager_installed(None));
        let error = install_npm(driver, Path::new(VOLUME_PREFIX), Some(&empty), |_| {})
            .expect_err("no npm is not an install");
        assert!(error.contains("no `npm`"), "{error}");
        assert!(error.to_lowercase().contains("newer image"), "{error}");
        assert_eq!(error.lines().count(), 1, "a refusal is one sentence: {error}");
    }

    /// A stub npm that records its arguments and installs a `dsh` shim into `<prefix>/bin`.
    fn npm_stub(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let prefix = dir.join("data/harness");
        let bin = install_bin(&prefix);
        std::fs::create_dir_all(&bin).unwrap();
        let tools = dir.join("bin");
        std::fs::create_dir_all(&tools).unwrap();
        let recorded = dir.join("npm-args");
        let stub = tools.join("npm");
        std::fs::write(
            &stub,
            format!(
                "#!/bin/sh\n\
                 echo \"$@\" > '{recorded}'\n\
                 while [ $# -gt 0 ]; do\n\
                   if [ \"$1\" = \"--prefix\" ]; then shift; p=\"$1\"; fi\n\
                   shift\n\
                 done\n\
                 mkdir -p \"$p/bin\"\n\
                 printf '#!/bin/sh\\necho 0.2.3\\n' > \"$p/bin/dsh\"\n\
                 chmod 755 \"$p/bin/dsh\"\n\
                 echo 'added 1 package'\n",
                recorded = recorded.display()
            ),
        )
        .unwrap();
        set_mode(&stub, 0o755).unwrap();
        (prefix, bin, tools)
    }

    #[test]
    fn an_npm_install_lands_on_the_volume_and_a_fresh_process_reads_it_from_there() {
        let dir = scratch("npm-install");
        let (prefix, bin, tools) = npm_stub(&dir);
        let path_env = path_with(&tools);

        let version = install_npm(find("dsh").unwrap(), &prefix, Some(&path_env), |_| {})
            .expect("the stub should install");
        assert_eq!(version, "0.2.3");
        assert!(bin.join("dsh").is_file(), "the binary landed beside the prefix's bin");

        // The prefix is the volume (or the test's stand-in), never npm's own /usr/local.
        let args = std::fs::read_to_string(dir.join("npm-args")).unwrap();
        assert!(args.contains("--prefix"), "npm was not told a prefix: {args}");
        assert!(
            args.contains(&prefix.to_string_lossy().to_string()),
            "npm's prefix is not the volume's harness directory: {args}"
        );
        assert!(!args.contains("/usr/local"), "npm must not write the image: {args}");

        // A restart is a new process with no memory of the install: the version it reports comes
        // from the file on the volume and PATH's order, which is exactly what a container restart
        // does. Nothing below shares state with the install above.
        let fresh = drivers::version_text(&bin.join("dsh"), &["--version"], drivers::VERSION_TIMEOUT)
            .expect("the volume's binary answers in a fresh process");
        assert_eq!(fresh, "0.2.3");
        let board = rows(Some(&path_with(&bin)));
        let dsh = board.iter().find(|row| row.id == "dsh").unwrap();
        assert_eq!(dsh.version.as_deref(), Some("0.2.3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_npm_driver_refuses_the_release_path_and_the_release_driver_refuses_npm() {
        let opencode = find("opencode").unwrap();
        assert!(npm_packages(opencode).is_none());
        let error = install_npm(opencode, Path::new(VOLUME_PREFIX), None, |_| {}).unwrap_err();
        assert!(error.contains("OpenCode"), "{error}");
        assert!(error.contains("not an npm package"), "{error}");

        let codex = find("codex").unwrap();
        assert!(release_spec(codex).is_none());
        let error = runtime()
            .block_on(install_release(
                codex,
                Path::new("/tmp/not-used"),
                None,
                "x86_64",
                &Endpoints::vendor(),
                |_| {},
            ))
            .unwrap_err();
        assert!(error.contains("not installed from a vendor release"), "{error}");
    }

    // ---- the tar reader ---------------------------------------------------------------

    #[test]
    fn the_archive_member_is_extracted_by_name_and_its_absence_is_a_sentence() {
        let body = b"#!/bin/sh\necho 'opencode v9.9.9'\n";
        let archive = tar_gz("./opencode", body);
        assert_eq!(extract_tar_member(&archive, "opencode").unwrap(), body);
        let missing = extract_tar_member(&archive, "omp").unwrap_err();
        assert!(missing.contains("no omp entry"), "{missing}");
        let not_gzip = extract_tar_member(b"not a gzip", "opencode").unwrap_err();
        assert!(not_gzip.contains("not a gzip"), "{not_gzip}");
    }

    // ---- the release path -------------------------------------------------------------

    /// The whole release path: feed → digest → download → unpack → atomic install → the board.
    #[test]
    fn a_verified_release_lands_in_the_volume_and_the_board_reads_the_new_version() {
        let dir = scratch("release-install");
        let prefix = dir.join("data/harness");
        seed_binary(&prefix, "opencode", &script("opencode v2.4.3"));
        let new = script("opencode v2.4.4");
        let archive = tar_gz("opencode", &new);
        let digest = crate::update::sha256_hex(&archive);
        let server = FakeRelease::start(vec![
            (
                "/api/repos/anomalyco/opencode/releases",
                200,
                feed("v2.4.4", "opencode-linux-x64-musl.tar.gz", Some(&digest)),
            ),
            (
                "/dl/anomalyco/opencode/releases/download/v2.4.4/opencode-linux-x64-musl.tar.gz",
                200,
                archive.clone(),
            ),
        ]);
        let path_env = path_with(&install_bin(&prefix));

        let version = runtime()
            .block_on(install_release(
                find("opencode").unwrap(),
                &prefix,
                Some(&path_env),
                "x86_64",
                &server.endpoints(),
                |_| {},
            ))
            .expect("a verified release installs");
        assert_eq!(version, "opencode v2.4.4");

        // The new binary is in the volume's bin, executable, and the old one is kept.
        let bin = install_bin(&prefix);
        assert_eq!(std::fs::read(bin.join("opencode")).unwrap(), new);
        assert_eq!(
            std::fs::read(bin.join("opencode.previous")).unwrap(),
            script("opencode v2.4.3"),
            "the previous binary is kept for a hand rollback"
        );
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(bin.join("opencode")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
        }

        // A fresh process — a restarted container, with no warm state and no memory of the install
        // — runs the volume's copy because PATH names it first, and the board reports it.
        let fresh = drivers::version_text(&bin.join("opencode"), &["--version"], drivers::VERSION_TIMEOUT)
            .expect("the installed binary answers");
        assert_eq!(fresh, "opencode v2.4.4");
        let board = rows(Some(&path_env));
        let row = board.iter().find(|row| row.id == "opencode").unwrap();
        assert_eq!(row.version.as_deref(), Some("opencode v2.4.4"));
        assert_eq!(row.version_number.as_deref(), Some("2.4.4"));

        // Both the feed and the asset were fetched.
        let hits = server.requests();
        assert!(hits.iter().any(|path| path.ends_with("/releases")), "{hits:?}");
        assert!(
            hits.iter().any(|path| path.ends_with("opencode-linux-x64-musl.tar.gz")),
            "{hits:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_digest_mismatch_refuses_and_leaves_the_running_binary_in_place() {
        let dir = scratch("release-mismatch");
        let prefix = dir.join("data/harness");
        let old = script("opencode v2.4.3");
        seed_binary(&prefix, "opencode", &old);
        let archive = tar_gz("opencode", &script("opencode v9.9.9"));
        let wrong = crate::update::sha256_hex(b"something else entirely");
        let server = FakeRelease::start(vec![
            (
                "/api/repos/anomalyco/opencode/releases",
                200,
                feed("v2.4.4", "opencode-linux-x64-musl.tar.gz", Some(&wrong)),
            ),
            (
                "/dl/anomalyco/opencode/releases/download/v2.4.4/opencode-linux-x64-musl.tar.gz",
                200,
                archive,
            ),
        ]);
        let path_env = path_with(&install_bin(&prefix));

        let error = runtime()
            .block_on(install_release(
                find("opencode").unwrap(),
                &prefix,
                Some(&path_env),
                "x86_64",
                &server.endpoints(),
                |_| {},
            ))
            .expect_err("a mismatch is not an install");
        assert!(error.contains("does not match the checksum"), "{error}");
        assert!(error.contains("nothing was installed"), "{error}");
        // The old binary is untouched, no previous was written, and no staged file is left behind.
        let bin = install_bin(&prefix);
        assert_eq!(std::fs::read(bin.join("opencode")).unwrap(), old);
        assert!(!bin.join("opencode.previous").exists());
        let leftovers: Vec<_> = std::fs::read_dir(&bin)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.contains("incoming"))
            .collect();
        assert!(leftovers.is_empty(), "a refused download left files: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_release_with_no_checksum_is_refused_naming_the_asset() {
        let dir = scratch("release-no-checksum");
        let prefix = dir.join("data/harness");
        let old = script("opencode v2.4.3");
        seed_binary(&prefix, "opencode", &old);
        let server = FakeRelease::start(vec![(
            "/api/repos/anomalyco/opencode/releases",
            200,
            feed("v2.4.4", "opencode-linux-x64-musl.tar.gz", None),
        )]);
        let path_env = path_with(&install_bin(&prefix));

        let error = runtime()
            .block_on(install_release(
                find("opencode").unwrap(),
                &prefix,
                Some(&path_env),
                "x86_64",
                &server.endpoints(),
                |_| {},
            ))
            .expect_err("no checksum is not an install");
        assert!(error.contains("no checksum"), "{error}");
        assert!(error.contains("opencode-linux-x64-musl.tar.gz"), "the asset is named: {error}");
        assert!(error.contains("nothing was installed"), "{error}");
        assert_eq!(std::fs::read(install_bin(&prefix).join("opencode")).unwrap(), old);
        // Nothing was downloaded: the refusal happened before the asset was asked for.
        let hits = server.requests();
        assert!(!hits.iter().any(|path| path.ends_with(".tar.gz")), "{hits:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sums_entry_for_another_asset_is_a_refusal_naming_both_files() {
        let dir = scratch("release-sums");
        let prefix = dir.join("data/harness");
        seed_binary(&prefix, "omp", &script("omp/19.4.0"));
        let sums = format!(
            "{}  omp-linux-musl-arm64\n",
            crate::update::sha256_hex(b"arm")
        );
        let server = FakeRelease::start(vec![
            (
                "/api/repos/can1357/oh-my-pi/releases",
                200,
                feed("v19.4.2", "omp-linux-musl-x64", None),
            ),
            (
                "/dl/can1357/oh-my-pi/releases/download/v19.4.2/SHA256SUMS.txt",
                200,
                sums.into_bytes(),
            ),
        ]);
        let path_env = path_with(&install_bin(&prefix));

        let error = runtime()
            .block_on(install_release(
                find("omp").unwrap(),
                &prefix,
                Some(&path_env),
                "x86_64",
                &server.endpoints(),
                |_| {},
            ))
            .expect_err("a sums file without the asset is not an install");
        assert!(error.contains("SHA256SUMS.txt"), "{error}");
        assert!(error.contains("no entry for omp-linux-musl-x64"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_platform_with_no_asset_is_refused_before_the_network() {
        let dir = scratch("release-arch");
        let prefix = dir.join("data/harness");
        seed_binary(&prefix, "omp", &script("omp/19.4.0"));
        // No server at all: the refusal must not need one, which proves the platform is checked
        // before anything is downloaded.
        let endpoints = Endpoints {
            api: "http://127.0.0.1:9".to_string(),
            download: "http://127.0.0.1:9".to_string(),
            registry: "http://127.0.0.1:9".to_string(),
        };
        let path_env = path_with(&install_bin(&prefix));
        let error = runtime()
            .block_on(install_release(
                find("omp").unwrap(),
                &prefix,
                Some(&path_env),
                "riscv64",
                &endpoints,
                |_| {},
            ))
            .expect_err("no asset is not an install");
        assert!(error.contains("riscv64"), "the platform is named: {error}");
        assert!(error.contains("nothing was installed"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_vendors_newest_release_that_is_older_than_the_host_refuses() {
        let dir = scratch("release-older");
        let prefix = dir.join("data/harness");
        let old = script("opencode v2.4.3");
        seed_binary(&prefix, "opencode", &old);
        let archive = tar_gz("opencode", &script("opencode v1.19.6"));
        let digest = crate::update::sha256_hex(&archive);
        // The repository's newest tag is an older line; installing it would be a downgrade.
        let server = FakeRelease::start(vec![
            (
                "/api/repos/anomalyco/opencode/releases",
                200,
                feed("v1.19.6", "opencode-linux-x64-musl.tar.gz", Some(&digest)),
            ),
            (
                "/dl/anomalyco/opencode/releases/download/v1.19.6/opencode-linux-x64-musl.tar.gz",
                200,
                archive,
            ),
        ]);
        let path_env = path_with(&install_bin(&prefix));
        let error = runtime()
            .block_on(install_release(
                find("opencode").unwrap(),
                &prefix,
                Some(&path_env),
                "x86_64",
                &server.endpoints(),
                |_| {},
            ))
            .expect_err("a downgrade is not an update");
        assert!(error.contains("older than the 2.4.3 installed here"), "{error}");
        assert!(error.contains("nothing was changed"), "{error}");
        assert_eq!(std::fs::read(install_bin(&prefix).join("opencode")).unwrap(), old);
        let hits = server.requests();
        assert!(!hits.iter().any(|path| path.ends_with(".tar.gz")), "{hits:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_release_feed_picks_the_newest_version_not_the_latest_marker() {
        // GitHub's `latest` can point at an older maintenance line; the feed here wears the shape
        // the owner's host really sees, side-project tags included.
        let text = r#"[
            {"tag_name":"v1.19.6","draft":false,"prerelease":false,"assets":[]},
            {"tag_name":"process-daemon-v0.6.0","draft":false,"prerelease":false,"assets":[]},
            {"tag_name":"v2.4.3","draft":false,"prerelease":false,"assets":[]},
            {"tag_name":"v2.4.4","draft":false,"prerelease":false,"assets":[
                {"name":"opencode-linux-x64-musl.tar.gz","digest":"sha256:2a22da39d0b69681272f4daeb51316244eda5c3d606d9e507d61bbf5c1b868a2"}]},
            {"tag_name":"v2.5.0-rc.1","draft":false,"prerelease":true,"assets":[]}
        ]"#;
        let release = parse_vendor_releases(text).expect("a release");
        assert_eq!(release.version, "2.4.4");
        assert_eq!(release.tag, "v2.4.4");
        assert_eq!(
            release.assets[0].digest.as_deref(),
            Some("2a22da39d0b69681272f4daeb51316244eda5c3d606d9e507d61bbf5c1b868a2")
        );
        // A digest in another algorithm, or a truncated one, is no digest at all.
        let odd = r#"[{"tag_name":"v1.0.0","assets":[{"name":"x","digest":"md5:abc"}]}]"#;
        assert_eq!(parse_vendor_releases(odd).unwrap().assets[0].digest, None);
    }

    #[test]
    fn a_job_moves_from_the_old_version_to_the_new_one_and_names_its_prefix() {
        let dir = scratch("release-job");
        let prefix = dir.join("data/harness");
        seed_binary(&prefix, "opencode", &script("opencode v2.4.3"));
        let asset = host_opencode_asset();
        let archive = tar_gz("opencode", &script("opencode v2.4.4"));
        let digest = crate::update::sha256_hex(&archive);
        let feed_path = "/api/repos/anomalyco/opencode/releases";
        let asset_path = format!("/dl/anomalyco/opencode/releases/download/v2.4.4/{asset}");
        let server = FakeRelease::start(vec![
            (feed_path, 200, feed("v2.4.4", asset, Some(&digest))),
            (&asset_path, 200, archive),
        ]);
        let path_env = path_with(&install_bin(&prefix));

        runtime().block_on(async {
            let job = start_at(
                "opencode",
                prefix.clone(),
                Some(path_env.clone()),
                server.endpoints(),
            )
            .expect("the press starts a job");
            assert_eq!(job.state, RUNNING);
            assert_eq!(job.from.as_deref(), Some("opencode v2.4.3"));
            assert_eq!(job.install_prefix, prefix.to_string_lossy());

            // Poll the id the way an app does, with a deadline so a hung job fails the test.
            let deadline = Instant::now() + Duration::from_secs(30);
            let finished = loop {
                let current = job_of(&job.id).expect("the job is registered");
                if current.state != RUNNING {
                    break current;
                }
                if Instant::now() > deadline {
                    panic!("the job never settled: {current:?}");
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            };
            assert_eq!(finished.state, DONE, "{finished:?}");
            assert_eq!(finished.to.as_deref(), Some("opencode v2.4.4"));
            assert_eq!(finished.message, None);
            assert_eq!(finished.warm_closed, 0, "no warm children on a test host");
            assert!(finished.finished_at.is_some());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
