//! Bundled agent skills: the instructions that make a capability *real* for a bot.
//!
//! Port of `dune_bridge/agent_skills.py`. A bot that cannot see how to reach the owner's Mac will
//! try SSH and fail, so the capability only exists if the **instructions** are present too. The
//! bridge used to be the only thing that wrote them; on a host where duned is the only service
//! left, every bot was blind to the Mac, to its own desktop screen, to sign-in cards and to the
//! owner's connected accounts, with nothing in the log saying so.
//!
//! What this module does, mirroring the Python one:
//!
//! 1. **Materialises the scripts** next to this service's state (`<state>/bin/*.py`), mode `0755`.
//!    The skills' examples call them by absolute path, so the path must survive the install.
//! 2. **Renders each `SKILL.md`** with that absolute CLI path, its directory, and this service's
//!    loopback URL baked in — no placeholder ever reaches a bot.
//! 3. **Writes it where bots load skills**: the shared skills dir when the engine is configured with
//!    one, otherwise the engine home's shared root plus every profile's own `skills/` directory
//!    (`skills.manage list` enumerates the profile's own tree, so the per-profile copies are what
//!    put the rows on the Skills page).
//!
//! The safety story is the `managed_by:` marker in the frontmatter, exactly as in the bridge:
//!
//! * a skill of the same name **without** it belongs to the owner and is never touched;
//! * a file **with** it is ours: a changed template replaces it, and the text that was there is
//!   kept beside it as `SKILL.md.previous` (a bot's hand edit is never silently destroyed);
//! * identical content is left completely alone, which is what makes every boot a no-op.
//!
//! Everything is embedded (`include_str!`/`include_bytes!`): a deployed duned must not depend on
//! a source checkout, and the bridge's own installer deletes its checkout.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The skill whose row Settings → Computer is about. Every bundled skill is installed; this one is
/// the primary in the install report, as in the bridge.
pub const SKILL_NAME: &str = "mac-local-computer";

/// Frontmatter line that marks a file as ours to update. Absence of it means "hands off".
///
/// Deliberately the bridge's marker rather than a new one: a host that has run both services must
/// not see its own files become "foreign" (and therefore frozen at an old template) when the other
/// service writes next.
pub const MANAGED_MARKER: &str = "managed_by: dune-bridge";

pub const CLI_PLACEHOLDER: &str = "@@CLI@@";
pub const BIN_PLACEHOLDER: &str = "@@BIN@@";
/// Base URL of the main API (device-authenticated routes), e.g. `http://127.0.0.1:8788`.
pub const API_PLACEHOLDER: &str = "@@API@@";
/// Base URL of the browser channel (`/v1/browser/*`), e.g. `http://127.0.0.1:8790`.
pub const BROWSER_PLACEHOLDER: &str = "@@BROWSER@@";
/// Absolute path of the local bearer the scripts read, e.g. `<state>/local.token`.
pub const TOKEN_FILE_PLACEHOLDER: &str = "@@TOKEN_FILE@@";

/// The script every "run something on the Mac" instruction in the Mac skill goes through.
pub const CLI_SCRIPT: &str = "local_computer.py";

/// What a host that cannot write the scripts is told inside a template that only names siblings.
const NO_SCRIPTS_NOTE: &str = "(the bundled scripts are not installed on this host)";

/// One bundled skill: its directory name (also the name Dune shows) and its template.
pub struct Skill {
    pub name: &'static str,
    pub template: &'static str,
}

/// One bundled script, installed beside the CLI so a skill can name a sibling of it.
pub struct Script {
    pub name: &'static str,
    pub bytes: &'static [u8],
}

/// Every skill duned bundles, each a directory under `assets/agent-skills/`.
///
/// One instruction is not enough: the Mac skill teaches a bot how to drive the owner's laptop, and
/// `bot-desktop` teaches it which X display is its own. A bot with only the first lands on whatever
/// display it finds — on this host a bot picked the owner's personal `:10` session, opened a
/// browser there, exited 0 and reported success, while the owner's viewer showed an empty screen.
pub const BUNDLED_SKILLS: &[Skill] = &[
    Skill {
        name: SKILL_NAME,
        template: include_str!("../assets/agent-skills/mac-local-computer/SKILL.md"),
    },
    Skill {
        name: "bot-desktop",
        template: include_str!("../assets/agent-skills/bot-desktop/SKILL.md"),
    },
    Skill {
        name: "signin",
        template: include_str!("../assets/agent-skills/signin/SKILL.md"),
    },
    Skill {
        name: "integrations",
        template: include_str!("../assets/agent-skills/integrations/SKILL.md"),
    },
    // The optional desktop sidecar is invisible without this: a bot asked to use it searched the
    // filesystem and the engine for the word "sidecar", found nothing, and spent a turn on guesses.
    // The skill is the contract — six routes, what works on a native window, and what does not.
    Skill {
        name: "desktop-sidecar",
        template: include_str!("../assets/agent-skills/desktop-sidecar/SKILL.md"),
    },
    // Cards are the only way a question renders in the native apps: `clarify` draws on Dune Desktop
    // and nowhere else, so a bot that asks in prose is a bot the owner cannot answer.
    Skill {
        name: "agent-cards",
        template: include_str!("../assets/agent-skills/agent-cards/SKILL.md"),
    },
    // A block list is an answer drawn instead of written — four numbers, a chart, a table — and the
    // host refuses one that breaks `docs/BLOCKS.md`. A bot that does not know the card exists writes
    // the paragraph the owner has to re-read, so it ships with the host like every other capability.
    Skill {
        name: "agent-blocks",
        template: include_str!("../assets/agent-skills/agent-blocks/SKILL.md"),
    },
    // Documents are the one thing a bot cannot read for itself on every host (no PDF library, no
    // spreadsheet parser), so the host reads them and this skill teaches the two halves: how the text
    // arrives, and how a file the bot writes gets back to the owner's app.
    Skill {
        name: "office-files",
        template: include_str!("../assets/agent-skills/office-files/SKILL.md"),
    },
    // The host's own file store: a bot that does not know it exists writes into a directory that
    // is not there and hands the owner a link to nothing — the promise the default soul used to
    // make. The script prints the signed link *and* the `file` card that draws it in the chat.
    Skill {
        name: "file-share",
        template: include_str!("../assets/agent-skills/file-share/SKILL.md"),
    },
    // The bot's **own** computer: the desktop and Chromium inside this image, driven by
    // `bot_browser.rs`. Separate from `bot-desktop`, which teaches the engine install's shared screen
    // (a different machine, a different browser, a different set of files) — a bot that conflated the
    // two drove the wrong screen, which is the failure that skill already documents.
    Skill {
        name: "bot-computer",
        template: include_str!("../assets/agent-skills/bot-computer/SKILL.md"),
    },
    // A bot that believes a message ends its turn stops between stages and leaves the task
    // unfinished — the owner's own report. The host already streams mid-turn text into the same
    // reply; this skill says so, so the habit has a written rule to point at. It needs no script.
    Skill {
        name: "progress-notes",
        template: include_str!("../assets/agent-skills/progress-notes/SKILL.md"),
    },
];

/// Every script the bundled skills name, byte for byte as the bridge ships it.
pub const BUNDLED_SCRIPTS: &[Script] = &[
    Script {
        name: CLI_SCRIPT,
        bytes: include_bytes!("../assets/agent-skills/bin/local_computer.py"),
    },
    Script {
        name: "dune_browser.py",
        bytes: include_bytes!("../assets/agent-skills/bin/dune_browser.py"),
    },
    Script {
        name: "dune_desktop.py",
        bytes: include_bytes!("../assets/agent-skills/bin/dune_desktop.py"),
    },
    Script {
        name: "dune_integrations.py",
        bytes: include_bytes!("../assets/agent-skills/bin/dune_integrations.py"),
    },
    Script {
        name: "dune_signin.py",
        bytes: include_bytes!("../assets/agent-skills/bin/dune_signin.py"),
    },
    Script {
        name: "share_file",
        bytes: include_bytes!("../assets/agent-skills/bin/share_file"),
    },
];

/// What happened to one skill in one target directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The file was created or replaced (a changed template, or the first install).
    Written,
    /// Identical content was already there; nothing was written.
    Current,
    /// A skill by that name exists without our marker: the owner's, left exactly as it is.
    Foreign,
    /// This host cannot host the skill (its `platforms:` list excludes the OS).
    PlatformSkipped,
    /// The template needs the local-computer CLI and this host could not write it.
    NoCli,
    /// The write failed; the reason is kept for the log and the route's answer.
    Failed(String),
}

impl Outcome {
    /// The lowercase token used in the log line and the JSON answer.
    pub fn as_str(&self) -> &str {
        match self {
            Outcome::Written => "written",
            Outcome::Current => "current",
            Outcome::Foreign => "foreign",
            Outcome::PlatformSkipped => "platform-skipped",
            Outcome::NoCli => "no-cli",
            Outcome::Failed(_) => "failed",
        }
    }
}

/// One skill's result in one target directory.
#[derive(Debug, Clone)]
pub struct SkillResult {
    pub name: &'static str,
    pub outcome: Outcome,
}

/// Everything that happened in one target directory. `profile` is the directory's name, or
/// `shared` for the engine's shared skills root.
#[derive(Debug, Clone, Default)]
pub struct ProfileReport {
    pub profile: String,
    pub dir: PathBuf,
    pub results: Vec<SkillResult>,
}

impl ProfileReport {
    /// How many skills ended in this state. `Outcome::Failed` matches whatever reason it carries.
    pub fn count(&self, outcome: &Outcome) -> usize {
        self.results
            .iter()
            .filter(|r| same_kind(&r.outcome, outcome))
            .count()
    }

    /// `written=2 current=2 skipped_platform=none user_owned=none failed=none` — the one shape both
    /// the log line and the route's answer use, so a reader can compare them.
    pub fn summary(&self) -> String {
        format!(
            "written={} current={} skipped_platform={} user_owned={} no_cli={} failed={}",
            self.count(&Outcome::Written),
            self.count(&Outcome::Current),
            list(&self.results, "platform-skipped"),
            list(&self.results, "foreign"),
            list(&self.results, "no-cli"),
            list(&self.results, "failed"),
        )
    }
}

/// `Outcome::Failed` carries a reason, so equality would compare the message rather than the state.
fn same_kind(a: &Outcome, b: &Outcome) -> bool {
    matches!(
        (a, b),
        (Outcome::Failed(_), Outcome::Failed(_))
            | (Outcome::Written, Outcome::Written)
            | (Outcome::Current, Outcome::Current)
            | (Outcome::Foreign, Outcome::Foreign)
            | (Outcome::PlatformSkipped, Outcome::PlatformSkipped)
            | (Outcome::NoCli, Outcome::NoCli)
    )
}

fn list(results: &[SkillResult], token: &str) -> String {
    let names: Vec<&str> = results
        .iter()
        .filter(|r| r.outcome.as_str() == token)
        .map(|r| r.name)
        .collect();
    if names.is_empty() {
        "none".to_string()
    } else {
        names.join(",")
    }
}

/// The whole install: scripts, then every target directory.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub cli: Option<PathBuf>,
    pub scripts_written: usize,
    pub script_error: Option<String>,
    pub profiles: Vec<ProfileReport>,
}

impl Report {
    pub fn written(&self) -> usize {
        self.profiles.iter().map(|p| p.count(&Outcome::Written)).sum()
    }

    pub fn current(&self) -> usize {
        self.profiles.iter().map(|p| p.count(&Outcome::Current)).sum()
    }

    /// Targets where at least one skill could not be written.
    pub fn failed(&self) -> Vec<String> {
        self.profiles
            .iter()
            .filter(|p| p.count(&Outcome::Failed(String::new())) > 0)
            .map(|p| p.profile.clone())
            .collect()
    }

    /// The bot targets this report touched, as `(bot, dir)` — `bot:` labels only.
    ///
    /// This is what "installed for N bots" counts: the shared root is one directory serving whoever
    /// reads it, and a bot is one harness home that actually got its own copy.
    pub fn bots(&self) -> Vec<(String, PathBuf)> {
        self.profiles
            .iter()
            .filter_map(|p| {
                p.profile
                    .strip_prefix("bot:")
                    .map(|name| (name.to_string(), p.dir.clone()))
            })
            .collect()
    }

    /// How many bots the primary skill reached (written now or already current).
    pub fn installed_for(&self) -> usize {
        self.profiles
            .iter()
            .filter(|p| p.profile.starts_with("bot:"))
            .filter(|p| {
                p.results
                    .iter()
                    .any(|r| r.name == SKILL_NAME && matches!(r.outcome, Outcome::Written | Outcome::Current))
            })
            .count()
    }

    /// The primary skill's target directories — what the bridge's `installed` answer means.
    pub fn installed(&self) -> Vec<String> {
        self.profiles
            .iter()
            .filter(|p| {
                p.results
                    .iter()
                    .any(|r| r.name == SKILL_NAME && matches!(r.outcome, Outcome::Written | Outcome::Current))
            })
            .map(|p| p.dir.to_string_lossy().to_string())
            .collect()
    }

    /// `{skill: {dir, outcome}}` for the primary skill, keyed as the app's row expects.
    pub fn skill_outcomes(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut out = serde_json::Map::new();
        for profile in &self.profiles {
            for result in &profile.results {
                out.insert(
                    result.name.to_string(),
                    serde_json::json!({
                        "outcome": result.outcome.as_str(),
                        "dir": profile.dir.to_string_lossy(),
                        "profile": profile.profile,
                        "error": match &result.outcome {
                            Outcome::Failed(e) => Some(e.clone()),
                            _ => None,
                        },
                    }),
                );
            }
        }
        out
    }
}

// ---- platform gating ---------------------------------------------------------------------------

/// This host's OS, in `std::env::consts::OS` terms (`linux`, `macos`, `windows`).
pub fn host_os() -> &'static str {
    std::env::consts::OS
}

/// `sys.platform`-style name, so a template's `platforms:` list means the same thing here as in the
/// engine (`macos` → `darwin`, `windows` → `win32`, otherwise the name itself).
fn sys_platform(host_os: &str) -> String {
    match host_os {
        "macos" | "osx" | "mac" => "darwin".to_string(),
        "windows" | "win" => "win32".to_string(),
        other => other.to_string(),
    }
}

fn mapped_platform(declared: &str) -> String {
    match declared.trim().to_lowercase().as_str() {
        "macos" | "osx" | "mac" => "darwin".to_string(),
        "windows" | "win" => "win32".to_string(),
        other => other.to_string(),
    }
}

/// The skill's frontmatter as a mapping (empty when it has none, or is not valid YAML).
fn frontmatter(text: &str) -> serde_yaml_ng::Value {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text.strip_prefix("---") else {
        return serde_yaml_ng::Value::Null;
    };
    let rest = rest.trim_start_matches(['\r', '\n']);
    let Some(end) = rest.find("\n---") else {
        return serde_yaml_ng::Value::Null;
    };
    serde_yaml_ng::from_str(&rest[..end]).unwrap_or(serde_yaml_ng::Value::Null)
}

/// Whether this host may receive the skill.
///
/// The gate is the template's own `platforms:` list — the same field the engine reads when it builds
/// its skill index (`agent/skill_utils.py::skill_matches_platform_list`): absent or empty means every
/// platform. Writing a skill the engine will then hide would be the worst of both worlds: the app
/// reports an install, the bot never sees the row.
pub fn applies_on(template: &str, host_os: &str) -> bool {
    let front = frontmatter(template);
    let declared = match front.get("platforms") {
        None | Some(serde_yaml_ng::Value::Null) => return true,
        Some(serde_yaml_ng::Value::Sequence(items)) if items.is_empty() => return true,
        Some(value) => value.clone(),
    };
    let current = sys_platform(host_os);
    let mut wanted: Vec<String> = Vec::new();
    match declared {
        serde_yaml_ng::Value::Sequence(items) => {
            for item in items {
                if let Some(text) = item.as_str() {
                    wanted.push(text.to_string());
                }
            }
        }
        serde_yaml_ng::Value::String(text) => wanted.push(text),
        _ => return true,
    }
    wanted
        .iter()
        .any(|platform| current.starts_with(&mapped_platform(platform)))
}

/// The `version:` line of a template's frontmatter, for the app to show next to the row.
///
/// `1.0.0` is a string in YAML, but `1.0` is a number: both are answered as text so a template that
/// writes a bare decimal does not report an empty version.
pub fn version(template: &str) -> String {
    match frontmatter(template).get("version") {
        Some(serde_yaml_ng::Value::String(text)) => text.clone(),
        Some(serde_yaml_ng::Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

// ---- rendering ---------------------------------------------------------------------------------

/// Where a bot's shell reaches this host, baked into every rendered skill.
///
/// A duned-only host has **two** listeners, and conflating them is what made the scripts useless:
/// `/v1/browser/*` lives on the browser channel (8788's `DUNED_BROWSER_PORT`, 8790) and needs no
/// device credential, while everything the scripts otherwise call — credentials, integrations,
/// local computers — is on the main API and does. The scripts resolve these themselves (they are
/// installed verbatim); the values here are what the skills' prose and `curl` examples use.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub api: String,
    pub browser: String,
    pub token_file: PathBuf,
}

impl Endpoints {
    /// From the same environment the listeners read, so a moved port is not a stale instruction.
    /// The browser channel always binds `127.0.0.1` (see `main.rs`), whatever `DUNED_BIND` says.
    pub fn from_env(bind: &str, api_port: u16, browser_port: u16, token_file: PathBuf) -> Self {
        Self {
            api: loopback_url(bind, api_port),
            browser: format!("http://127.0.0.1:{browser_port}"),
            token_file,
        }
    }

    /// The same thing, read straight from this process's environment. Used by the reinstall route,
    /// which has no copy of the listener variables.
    pub fn from_process_env(state_home: &Path) -> Self {
        let bind = std::env::var("DUNED_BIND").unwrap_or_else(|_| "127.0.0.1".to_string());
        let port = std::env::var("DUNED_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8788);
        let browser = std::env::var("DUNED_BROWSER_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8790);
        Self::from_env(&bind, port, browser, crate::local_token::token_path(state_home))
    }
}

/// Whether a template is only meaningful with the local-computer CLI path in it.
///
/// The Mac skill is: every command in it is that CLI. The desktop and sign-in skills name siblings
/// of it instead, so a host that cannot write the CLI must still receive them — the capabilities are
/// separate and one failing must not silently withhold the other.
pub fn needs_cli(skill: &Skill) -> bool {
    skill.template.contains(CLI_PLACEHOLDER)
}

/// The skill text with this host's paths substituted.
///
/// The substitutions are shared by every bundled skill, so a template that does not use one is left
/// exactly as written rather than needing a second renderer.
pub fn render(skill: &Skill, cli: Option<&Path>, endpoints: &Endpoints) -> String {
    let mut body = skill.template.to_string();
    match cli {
        Some(path) => {
            body = body.replace(CLI_PLACEHOLDER, &path.to_string_lossy());
            let bin = path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            body = body.replace(BIN_PLACEHOLDER, &bin);
        }
        None => {
            // A host that cannot write the scripts still gets this skill — the separation the owner
            // asked for. The command cannot work there, so say that rather than leaving a literal
            // placeholder in a bot's instructions and letting it run "<placeholder>/dune_desktop.py".
            body = body.replace(BIN_PLACEHOLDER, NO_SCRIPTS_NOTE);
        }
    }
    body.replace(API_PLACEHOLDER, &endpoints.api)
        .replace(BROWSER_PLACEHOLDER, &endpoints.browser)
        .replace(TOKEN_FILE_PLACEHOLDER, &endpoints.token_file.to_string_lossy())
}

// ---- writing -----------------------------------------------------------------------------------

/// 0644: a skill is read by every agent process on the host, and an atomic write lands 0600.
/// Not a failure if it cannot be done — the mode is a convenience, the content is the point.
fn relax_mode(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn set_mode(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
}

/// Write via a temp file in the same directory and rename, so a reader never sees half a skill and
/// a crash mid-install cannot leave one.
fn atomic_write(path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", path.display()))?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "skill".to_string());
    let tmp = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    if let Err(e) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", tmp.display()));
    }
    set_mode(&tmp, mode);
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(())
}

fn read_text(path: &Path) -> Option<String> {
    std::fs::read(path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).to_string())
}

/// The file's text, `None` when it does not exist, and an error when it exists but cannot be read —
/// "cannot read it" is not permission to replace it (the bridge answers `failed` there too).
fn read_existing(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Write one copy. Returns `written` / `current` / `foreign` / `failed: …`.
///
/// `foreign` is a real answer, not a failure: the owner has a skill by that name, so their file stays
/// exactly as it is and this install leaves it alone. A file carrying our marker is ours to refresh;
/// what was in it is preserved as `SKILL.md.previous` first, because a bot's hand edit is never
/// silently destroyed.
pub fn write_skill(root: &Path, name: &str, body: &str) -> Outcome {
    let dir = root.join(name);
    let path = dir.join("SKILL.md");
    let existing = match read_existing(&path) {
        Ok(existing) => existing,
        Err(e) => return Outcome::Failed(e),
    };
    if let Some(existing) = existing {
        if existing == body {
            relax_mode(&path); // an install that predates this may still be 0600
            return Outcome::Current;
        }
        if !existing.contains(MANAGED_MARKER) {
            return Outcome::Foreign;
        }
        let previous = dir.join("SKILL.md.previous");
        if let Err(e) = atomic_write(&previous, existing.as_bytes(), 0o644) {
            return Outcome::Failed(e);
        }
        relax_mode(&previous);
    }
    match atomic_write(&path, body.as_bytes(), 0o644) {
        Ok(()) => {
            relax_mode(&path);
            Outcome::Written
        }
        Err(e) => Outcome::Failed(e),
    }
}

/// Put every bundled script at `<state_home>/bin` and hand back the CLI's path.
///
/// `<state>` is the one writable, non-temporary directory this process owns (the systemd unit allows
/// it by name), so it is the only place a bot on an installed host can rely on. Identical content is
/// left untouched; `0755` is applied either way, because a script that lost its mode must still be
/// runnable.
pub fn install_scripts(state_home: &Path) -> Result<(PathBuf, usize), String> {
    let bin = state_home.join("bin");
    std::fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
    let mut written = 0usize;
    for script in BUNDLED_SCRIPTS {
        let target = bin.join(script.name);
        let existing = std::fs::read(&target).ok();
        if existing.as_deref() != Some(script.bytes) {
            atomic_write(&target, script.bytes, 0o755)?;
            written += 1;
        }
        set_mode(&target, 0o755);
    }
    Ok((bin.join(CLI_SCRIPT), written))
}

/// Install every bundled skill into one target directory (`<profile>/skills`).
///
/// Never returns an error: one skill failing is one line in the report, not a stopped install. A
/// target directory that does not exist yet is created — a bot profile created after this service
/// started must still be able to get its instructions.
pub fn install_into(
    root: &Path,
    skills: &[Skill],
    host_os: &str,
    cli: Option<&Path>,
    endpoints: &Endpoints,
) -> Vec<SkillResult> {
    let mut results = Vec::with_capacity(skills.len());
    for skill in skills {
        let outcome = if !applies_on(skill.template, host_os) {
            Outcome::PlatformSkipped
        } else if cli.is_none() && needs_cli(skill) {
            Outcome::NoCli
        } else {
            write_skill(root, skill.name, &render(skill, cli, endpoints))
        };
        results.push(SkillResult {
            name: skill.name,
            outcome,
        });
    }
    results
}

// ---- target resolution -------------------------------------------------------------------------

fn expand_home(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}

/// `skills.external_dirs` out of the engine's config, when it has one.
///
/// A configured shared dir serves every profile at once, so writing the same file into twenty profile
/// dirs as well would only give the next reader twenty copies to keep in step.
fn external_dirs(config: &Path) -> Vec<PathBuf> {
    let Some(text) = read_text(config) else {
        return Vec::new();
    };
    let parsed: serde_yaml_ng::Value = match serde_yaml_ng::from_str(&text) {
        Ok(value) => value,
        Err(_) => return Vec::new(),
    };
    let Some(list) = parsed
        .get("skills")
        .and_then(|skills| skills.get("external_dirs"))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match list {
        serde_yaml_ng::Value::Sequence(items) => {
            for item in items {
                if let Some(text) = item.as_str() {
                    out.push(expand_home(text));
                }
            }
        }
        serde_yaml_ng::Value::String(one) => out.push(expand_home(one)),
        _ => {}
    }
    out
}

/// Every place a bot may load a skill from: `(label, skills root)`.
///
/// Order matters and mirrors the bridge: an explicit `DUNE_SKILLS_DIR`, then the engine's
/// `skills.external_dirs`, then — the stock install, and this host — the engine home's shared root
/// followed by every profile's own `skills/` directory.
pub fn targets(engine_home: &Path) -> Vec<(String, PathBuf)> {
    if let Ok(explicit) = std::env::var("DUNE_SKILLS_DIR") {
        if !explicit.trim().is_empty() {
            return vec![("shared".to_string(), expand_home(explicit.trim()))];
        }
    }
    let configured = external_dirs(&engine_home.join("config.yaml"));
    if !configured.is_empty() {
        return configured
            .into_iter()
            .map(|dir| ("shared".to_string(), dir))
            .collect();
    }

    let mut out = vec![("shared".to_string(), engine_home.join("skills"))];
    let profiles = engine_home.join("profiles");
    let mut names: Vec<String> = std::fs::read_dir(&profiles)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .filter(|entry| entry.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    for name in names {
        out.push((name.clone(), profiles.join(&name).join("skills")));
    }
    out
}

/// The fallback skills root for a harness bot: `<harness home>/.claude/skills/<name>/SKILL.md`.
///
/// This is `opencode`'s root — the harness child runs with `HOME` (and the XDG roots) pointed at
/// `$DUNE_HOME/bots/<bot>/harness`, so that directory **is** the bot's `~/.claude/skills`, and it
/// belongs to one bot: two bots cannot read each other's.
///
/// It is a fallback, not the rule: a driver may read somewhere else (`omp` reads its agent
/// directory's `skills/`), so every caller asks [`harness_skills_root`], which asks the driver.
pub const HARNESS_SKILLS_DIR: &str = ".claude/skills";

/// Where **this bot's driver** loads skills from, under `$DUNE_HOME`: the table's `skills_dir`, or
/// [`HARNESS_SKILLS_DIR`] for a bot with no binding to ask.
///
/// One function, because two answers to "where does a bot's skill go" is how the Computer tab came
/// to say "installed" while no bot could see the file.
pub fn harness_skills_root(state_home: &Path, bot: &str) -> PathBuf {
    harness_skills_root_or_reason(state_home, bot).0
}

/// The same answer, with the reason when it had to fall back — for the install, which says the
/// reason out loud instead of writing into a folder the bot's harness may never read and logging a
/// cheerful `written=N`.
pub fn harness_skills_root_or_reason(state_home: &Path, bot: &str) -> (PathBuf, Option<String>) {
    let home = crate::harness::binding::harness_home(state_home, bot);
    match crate::harness::binding::load(state_home, bot) {
        Ok(bound) => (bound.driver.skills_dir(&home), None),
        Err(err) => (home.join(HARNESS_SKILLS_DIR), Some(err.to_string())),
    }
}

/// Every **bot** on this host that can receive a skill: `(label, skills root)`.
///
/// [`targets`] answers for an engine host — the engine's shared root and its `profiles/*`. A
/// Dunebot host with no engine has neither: its bots are `$DUNE_HOME/bots/<bot>/harness`, created by
/// `POST /v1/bots` and not by anything the engine ever wrote. Installing only into the engine's
/// shared root is why the Computer tab could say "installed" while not one bot could see the
/// skill — the file was written into a directory no harness child ever reads.
///
/// Labels are `bot:<name>` so an answer can count bots without counting the shared root.
pub fn bot_targets(state_home: &Path) -> Vec<(String, PathBuf)> {
    crate::harness::binding::bound_bots(state_home)
        .into_iter()
        .map(|bot| {
            let root = harness_skills_root(state_home, &bot);
            (format!("bot:{bot}"), root)
        })
        .collect()
}

/// Every target this host has: the engine's own roots first (a host that has one), then one per
/// harness-backed bot.
///
/// This is the **read** view — [`inspect`] reports this set, so the Computer row counts the same
/// bots the boot install writes. The install itself does not walk this list: it asks
/// [`install_for_bot`] for each bound bot, so that boot and creation share one per-bot path.
pub fn all_targets(engine_home: &Path, state_home: &Path) -> Vec<(String, PathBuf)> {
    let mut out = targets(engine_home);
    for (label, dir) in bot_targets(state_home) {
        if out.iter().any(|(_, existing)| existing == &dir) {
            continue;
        }
        out.push((label, dir));
    }
    out
}

/// The loopback URL a bot's shell should reach this service on.
///
/// The bind address may be `localhost` or `::1`; the CLI needs something it can dial, so the
/// wildcard-ish names are answered with the loopback literal they mean.
pub fn loopback_url(bind: &str, port: u16) -> String {
    if bind.trim() == "::1" {
        format!("http://[::1]:{port}")
    } else {
        format!("http://127.0.0.1:{port}")
    }
}

// ---- the install -------------------------------------------------------------------------------

/// Make every bundled skill available to every bot on this host.
///
/// Called on every boot, so it must be safe to repeat: identical content is left untouched, and a
/// changed template is picked up on the next start (a template update ships with the binary).
///
/// A **bot** is installed through [`install_for_bot`], the same call `POST /v1/bots` and the backup
/// import make, rather than by building a target list here. Boot used to walk [`all_targets`] and
/// call [`install_into`] on each directory in it: a second answer to "where does this bot's skills
/// go", built from a different list than the create path's. The two agreed only while both happened
/// to ask the driver, and a bot whose binding could not be read still had its skills written into
/// the `.claude/skills` fallback — a folder an `omp` or `dsh` child never opens — while the run
/// reported `written=1`. One function, called per bot, decides that folder in one place for boot,
/// creation and the backup import.
///
/// The engine's own roots (a shared directory and one per profile) are whole directories rather
/// than bots, so they keep the plain [`install_into`] pass; they come first, as before.
///
/// Best effort on purpose, exactly as in the bridge: a skills directory this process cannot write
/// must not stop the service from serving, and the next start simply tries again.
pub fn install(
    engine_home: &Path,
    state_home: &Path,
    host_os: &str,
    endpoints: &Endpoints,
) -> Report {
    let mut report = Report::default();
    match install_scripts(state_home) {
        Ok((cli, written)) => {
            report.cli = Some(cli);
            report.scripts_written = written;
        }
        Err(e) => {
            // Recorded, not fatal: only the skills that actually run that CLI are held back.
            eprintln!("skills: bundled scripts could not be written: {e}");
            report.script_error = Some(e);
        }
    }

    let cli = report.cli.clone();
    let mut seen: Vec<PathBuf> = Vec::new();
    for (label, root) in targets(engine_home) {
        let results = install_into(&root, BUNDLED_SKILLS, host_os, cli.as_deref(), endpoints);
        seen.push(root.clone());
        record_target(&mut report, label, root, results);
    }
    // Every bound bot, by name, through the create path's function: a bot missing one skill gets it
    // on the next restart without being recreated, because the pass is per skill and per bot.
    for bot in crate::harness::binding::bound_bots(state_home) {
        let root = harness_skills_root(state_home, &bot);
        // An engine profile and a bot cannot share a harness home in practice, but writing the same
        // directory twice would double-count it in the "N targets" line.
        if seen.contains(&root) {
            continue;
        }
        seen.push(root.clone());
        let results = install_for_bot(state_home, &bot, host_os, endpoints);
        record_target(&mut report, format!("bot:{bot}"), root, results);
    }

    eprintln!(
        "skills: {} targets, {} written, {} already current, cli={} ({} script(s) written){}",
        report.profiles.len(),
        report.written(),
        report.current(),
        report
            .cli
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "unavailable".to_string()),
        report.scripts_written,
        if report.failed().is_empty() {
            String::new()
        } else {
            format!(", FAILED in {}", report.failed().join(","))
        }
    );
    report
}

/// One line per target, naming it: "written=0 current=4" on every boot is the healthy case, and a
/// target that lost its skills shows up as written=4 with no other explanation needed. Shared by
/// the engine pass and the per-bot pass so both read the same way in the log.
fn record_target(report: &mut Report, profile: String, dir: PathBuf, results: Vec<SkillResult>) {
    let entry = ProfileReport {
        profile,
        dir,
        results,
    };
    eprintln!(
        "skills: {} {} ({})",
        entry.profile,
        entry.summary(),
        entry.dir.display()
    );
    report.profiles.push(entry);
}


// ---- inspection (read only) --------------------------------------------------------------------

/// What one target directory holds, decided exactly as [`write_skill`] would decide it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetState {
    /// The file is there and identical to what an install would write: nothing to do.
    Current,
    /// Ours, but an older render: installing would update it.
    Stale,
    /// No file at all.
    Missing,
    /// A file without our marker — the owner's own skill, which an install leaves alone.
    Foreign,
    /// This host cannot host the skill (`platforms:` excludes its OS).
    NotApplicable,
    /// Present but unreadable; an install would refuse to replace it, so the reason is reported.
    Unreadable(String),
}

/// One target directory and what it holds.
#[derive(Debug, Clone)]
pub struct TargetStatus {
    pub profile: String,
    pub dir: PathBuf,
    pub state: TargetState,
}

/// The answer to `GET /v1/local-computers/skill`: the install's own view of this host, read only.
///
/// Nothing here writes. The Mac's row asks on every appearance of Settings and after every press,
/// so this has to be a read — a status check that *installed* would turn "look at it" into a write.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub version: String,
    /// The CLI the skill points at, and whether it is on disk.
    pub cli: Option<PathBuf>,
    pub cli_present: bool,
    pub targets: Vec<TargetStatus>,
}

impl Status {
    fn labels(&self, wanted: &[&str]) -> Vec<String> {
        self.targets
            .iter()
            .filter(|t| wanted.contains(&state_token(&t.state)))
            .map(|t| t.profile.clone())
            .collect()
    }

    /// Directories where the skill is on disk — ours or the owner's.
    pub fn present(&self) -> Vec<String> {
        self.labels(&["current", "stale", "foreign"])
    }

    /// Directories with nothing there.
    pub fn missing(&self) -> Vec<String> {
        self.labels(&["missing"])
    }

    /// Directories holding an older render of ours.
    pub fn stale(&self) -> Vec<String> {
        self.labels(&["stale"])
    }

    /// Directories where the owner's own skill by that name is in the way.
    pub fn foreign(&self) -> Vec<String> {
        self.labels(&["foreign"])
    }

    /// Read failures, each `<dir>: <reason>` — the row says these out loud instead of showing a
    /// cheerful "Installed" over a directory it could not look into.
    pub fn errors(&self) -> Vec<String> {
        self.targets
            .iter()
            .filter_map(|t| match &t.state {
                TargetState::Unreadable(reason) => {
                    Some(format!("{}: {reason}", t.dir.display()))
                }
                _ => None,
            })
            .collect()
    }

    /// Whether every directory that can host this skill has the current render and the CLI is in
    /// place. A directory the host cannot read is not "up to date"; neither is a missing CLI, which
    /// is what the skill's own commands run through.
    pub fn up_to_date(&self) -> bool {
        self.cli_present
            && !self.targets.is_empty()
            && self.targets.iter().all(|t| {
                matches!(t.state, TargetState::Current | TargetState::NotApplicable)
            })
    }

    /// The whole picture as the route's JSON body.
    pub fn body(&self, host_os: &str) -> serde_json::Value {
        let missing = self.missing();
        let stale = self.stale();
        let foreign = self.foreign();
        serde_json::json!({
            "host": host_os,
            "version": self.version,
            // The Mac's row reads these five. `present` is "on disk somewhere", which is a
            // different question from "up to date" on purpose: the row has words for both.
            "present": !self.present().is_empty(),
            "up_to_date": self.up_to_date(),
            "owned_by_the_user": foreign,
            "cli_present": self.cli_present,
            "cli": self.cli.as_ref().map(|p| p.to_string_lossy().to_string()),
            "missing": missing,
            "stale": stale,
            "errors": self.errors(),
            // How many *bots* already have their own copy, and which ones: the row says "Installed
            // for N bots" from this rather than inferring it from a shared directory.
            "installed_for": self.targets.iter().filter(|t| {
                t.profile.starts_with("bot:") && matches!(t.state, TargetState::Current)
            }).count(),
            "bots": self.targets.iter().filter(|t| t.profile.starts_with("bot:")).map(|t| {
                serde_json::json!({
                    "bot": t.profile.trim_start_matches("bot:"),
                    "dir": t.dir.to_string_lossy(),
                    "state": state_token(&t.state),
                })
            }).collect::<Vec<_>>(),
            "targets": self.targets.iter().map(|t| serde_json::json!({
                "profile": t.profile,
                "dir": t.dir.to_string_lossy(),
                "state": state_token(&t.state),
                "detail": match &t.state {
                    TargetState::Unreadable(reason) => Some(reason.clone()),
                    _ => None,
                },
            })).collect::<Vec<_>>(),
        })
    }
}

/// The lowercase token the route publishes; one vocabulary with [`Outcome::as_str`] so the status
/// and the install report read the same.
fn state_token(state: &TargetState) -> &'static str {
    match state {
        TargetState::Current => "current",
        TargetState::Stale => "stale",
        TargetState::Missing => "missing",
        TargetState::Foreign => "foreign",
        TargetState::NotApplicable => "platform-skipped",
        TargetState::Unreadable(_) => "unreadable",
    }
}

/// Give one bot its own copy of the bundled skills — the same pass boot makes, for a single
/// harness home, with the CLI path the install already put on disk.
///
/// This is *the* per-bot install: boot calls it for every bound bot, and so do bot creation and the
/// backup import. It resolves the folder through [`harness_skills_root`], which asks the bot's
/// driver, so a bot is never written somewhere its harness cannot read.
///
/// Called when a bot is created: without it, a bot made minutes after launch is blind to the Mac
/// until the next restart or until somebody presses Install, which is exactly the state the owner
/// cannot see from the app (the row says "Installed" for the host, not for *that* bot).
pub fn install_for_bot(
    state_home: &Path,
    bot: &str,
    host_os: &str,
    endpoints: &Endpoints,
) -> Vec<SkillResult> {
    let cli = state_home.join("bin").join(CLI_SCRIPT);
    let cli = cli.is_file().then_some(cli);
    let (root, fallback) = harness_skills_root_or_reason(state_home, bot);
    if let Some(reason) = fallback {
        // Say it rather than swallow it: a fallback root is a folder this bot's driver may never
        // read, so a `written=10` here would otherwise look like a healthy install of a bot that
        // can see none of it.
        eprintln!(
            "skills: bot {bot} has no usable binding ({reason}); writing to {}",
            root.display()
        );
    }
    install_into(&root, BUNDLED_SKILLS, host_os, cli.as_deref(), endpoints)
}

/// Read this host's install state without touching it.
///
/// The Mac's settings row used to get a 404 placeholder here and draw "Unavailable" beside a button
/// whose writes nobody could see. The decision at each target is [`write_skill`]'s, in the same
/// order, so what this reports and what a press would do cannot disagree: identical content is
/// `current`, our marker with older content is `stale`, no marker is `foreign` and stays the
/// owner's, and a platform the template excludes is skipped rather than "missing".
pub fn inspect(
    engine_home: &Path,
    state_home: &Path,
    host_os: &str,
    endpoints: &Endpoints,
) -> Status {
    let Some(skill) = BUNDLED_SKILLS.iter().find(|s| s.name == SKILL_NAME) else {
        return Status::default();
    };
    // The same path `install_scripts` hands back, so a status and a press agree about the CLI.
    let cli = state_home.join("bin").join(CLI_SCRIPT);
    let cli_present = cli.is_file();
    // Rendered the way the install would render it: with the CLI's path when the scripts made it
    // to disk, and with the "no scripts on this host" note when they did not. Comparing against a
    // body an install could never write would report `stale` for ever.
    let body = if cli_present {
        render(skill, Some(cli.as_path()), endpoints)
    } else {
        render(skill, None, endpoints)
    };
    let mut status = Status {
        version: version(skill.template),
        cli: Some(cli),
        cli_present,
        targets: Vec::new(),
    };
    for (profile, dir) in all_targets(engine_home, state_home) {
        let path = dir.join(SKILL_NAME).join("SKILL.md");
        let state = if !applies_on(skill.template, host_os) {
            TargetState::NotApplicable
        } else {
            match read_existing(&path) {
                Err(reason) => TargetState::Unreadable(reason),
                Ok(None) => TargetState::Missing,
                Ok(Some(text)) if text == body => TargetState::Current,
                Ok(Some(text)) if !text.contains(MANAGED_MARKER) => TargetState::Foreign,
                Ok(Some(_)) => TargetState::Stale,
            }
        };
        status.targets.push(TargetStatus {
            profile,
            dir,
            state,
        });
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-skills-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// What a duned-only host bakes into every skill: the API, the browser channel, the bearer.
    fn endpoints() -> Endpoints {
        Endpoints {
            api: "http://127.0.0.1:8788".to_string(),
            browser: "http://127.0.0.1:8790".to_string(),
            token_file: PathBuf::from("/var/lib/dune/local.token"),
        }
    }

    fn outcome<'a>(results: &'a [SkillResult], name: &str) -> &'a Outcome {
        &results
            .iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("no result for {name}"))
            .outcome
    }

    /// A skill that declares itself macOS-only, as a template in the bot's own frontmatter would.
    const MAC_ONLY: Skill = Skill {
        name: "apple-notes",
        template: "---\nname: apple-notes\ndescription: \"Manage Apple Notes.\"\nversion: 1.0.1\nplatforms: [macos]\nmanaged_by: dune-bridge\n---\n\n# Apple Notes\n",
    };

    #[test]
    fn install_into_an_empty_dir_writes_every_applicable_skill() {
        let root = scratch("empty");
        let cli = root.join("bin").join(CLI_SCRIPT);
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        std::fs::write(&cli, b"#!/usr/bin/env python3\n").unwrap();

        let results = install_into(&root.join("skills"), BUNDLED_SKILLS, "linux", Some(&cli), &endpoints());

        assert_eq!(results.len(), BUNDLED_SKILLS.len());
        for result in &results {
            assert_eq!(result.outcome, Outcome::Written, "{} was not written", result.name);
            let path = root.join("skills").join(result.name).join("SKILL.md");
            assert!(path.is_file(), "{} missing", path.display());
        }
        let dir = root.join("skills");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn second_install_is_a_no_op() {
        let root = scratch("noop");
        let cli = root.join("bin").join(CLI_SCRIPT);
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        std::fs::write(&cli, b"#!/usr/bin/env python3\n").unwrap();
        let skills = root.join("skills");

        let first = install_into(&skills, BUNDLED_SKILLS, "linux", Some(&cli), &endpoints());
        assert_eq!(first.iter().filter(|r| r.outcome == Outcome::Written).count(), BUNDLED_SKILLS.len());
        let watched = skills.join(SKILL_NAME).join("SKILL.md");
        let before = std::fs::metadata(&watched).unwrap().modified().unwrap();
        let bytes_before = std::fs::read(&watched).unwrap();

        std::thread::sleep(std::time::Duration::from_millis(20));
        let second = install_into(&skills, BUNDLED_SKILLS, "linux", Some(&cli), &endpoints());

        assert!(second.iter().all(|r| r.outcome == Outcome::Current), "{second:?}");
        assert_eq!(std::fs::metadata(&watched).unwrap().modified().unwrap(), before);
        assert_eq!(std::fs::read(&watched).unwrap(), bytes_before);
        assert!(!skills.join(SKILL_NAME).join("SKILL.md.previous").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn macos_only_skill_is_not_installed_on_linux() {
        let root = scratch("platform");
        let cli = root.join("bin").join(CLI_SCRIPT);
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        std::fs::write(&cli, b"#!/usr/bin/env python3\n").unwrap();
        let skills = root.join("skills");
        let bundle = [MAC_ONLY];

        let on_linux = install_into(&skills, &bundle, "linux", Some(&cli), &endpoints());
        assert_eq!(outcome(&on_linux, "apple-notes"), &Outcome::PlatformSkipped);
        assert!(!skills.join("apple-notes").join("SKILL.md").exists());

        let on_mac = install_into(&skills, &bundle, "macos", Some(&cli), &endpoints());
        assert_eq!(outcome(&on_mac, "apple-notes"), &Outcome::Written);
        assert!(skills.join("apple-notes").join("SKILL.md").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_skill_without_our_marker_is_never_touched() {
        let root = scratch("foreign");
        let ours_dir = root.join("skills");
        let theirs = ours_dir.join(SKILL_NAME);
        std::fs::create_dir_all(&theirs).unwrap();
        let body = "---\nname: mac-local-computer\ndescription: mine\n---\n\n# my own instructions\n";
        std::fs::write(theirs.join("SKILL.md"), body).unwrap();
        let cli = root.join("bin").join(CLI_SCRIPT);
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        std::fs::write(&cli, b"#!/usr/bin/env python3\n").unwrap();

        let results = install_into(&ours_dir, BUNDLED_SKILLS, "linux", Some(&cli), &endpoints());

        assert_eq!(outcome(&results, SKILL_NAME), &Outcome::Foreign);
        assert_eq!(std::fs::read_to_string(theirs.join("SKILL.md")).unwrap(), body);
        assert!(!theirs.join("SKILL.md.previous").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_managed_skill_is_refreshed_and_the_old_text_kept() {
        // The bridge's semantics, matched deliberately: our marker means the bundled template wins;
        // the text that was there is kept beside it rather than silently destroyed. No version
        // comparison happens — an equal-content check is what makes a re-run a no-op.
        let root = scratch("managed");
        let dir = root.join("skills").join(SKILL_NAME);
        std::fs::create_dir_all(&dir).unwrap();
        let old = "---\nname: mac-local-computer\nversion: 0.9.0\nmanaged_by: dune-bridge\n---\n\nold instructions\n";
        std::fs::write(dir.join("SKILL.md"), old).unwrap();
        let cli = root.join("bin").join(CLI_SCRIPT);
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        std::fs::write(&cli, b"#!/usr/bin/env python3\n").unwrap();

        let results = install_into(&root.join("skills"), BUNDLED_SKILLS, "linux", Some(&cli), &endpoints());

        assert_eq!(outcome(&results, SKILL_NAME), &Outcome::Written);
        assert_eq!(std::fs::read_to_string(dir.join("SKILL.md.previous")).unwrap(), old);
        let now = std::fs::read_to_string(dir.join("SKILL.md")).unwrap();
        assert!(now.contains("http://127.0.0.1:8788"), "API URL not rendered");
        for placeholder in [CLI_PLACEHOLDER, BIN_PLACEHOLDER, API_PLACEHOLDER,
                            BROWSER_PLACEHOLDER, TOKEN_FILE_PLACEHOLDER] {
            assert!(!now.contains(placeholder), "{placeholder} survived rendering");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_profile_directory_is_created() {
        let root = scratch("missing");
        let profile = root.join("profiles").join("newbot");
        assert!(!profile.exists());
        let cli = root.join("bin").join(CLI_SCRIPT);
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        std::fs::write(&cli, b"#!/usr/bin/env python3\n").unwrap();

        let results = install_into(&profile.join("skills"), BUNDLED_SKILLS, "linux", Some(&cli), &endpoints());

        assert_eq!(results.len(), BUNDLED_SKILLS.len());
        assert!(profile.join("skills").join(SKILL_NAME).join("SKILL.md").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scripts_land_executable_beside_the_cli_and_render_their_path() {
        let root = scratch("scripts");
        let (cli, written) = install_scripts(&root).expect("scripts installed");

        assert_eq!(written, BUNDLED_SCRIPTS.len());
        assert_eq!(cli, root.join("bin").join(CLI_SCRIPT));
        assert!(cli.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for script in BUNDLED_SCRIPTS {
                let mode = std::fs::metadata(root.join("bin").join(script.name))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777;
                assert_eq!(mode, 0o755, "{} is {mode:o}", script.name);
            }
        }

        // A second run is a no-op as well: the same bytes are left alone.
        let (_, again) = install_scripts(&root).expect("scripts installed again");
        assert_eq!(again, 0);

        let results = install_into(&root.join("skills"), BUNDLED_SKILLS, "linux", Some(&cli), &endpoints());
        let desktop = std::fs::read_to_string(
            root.join("skills").join("bot-desktop").join("SKILL.md"),
        )
        .unwrap();
        let bin = cli.parent().unwrap().to_string_lossy().to_string();
        assert!(desktop.contains(&format!("{bin}/dune_desktop.py")), "sibling path not rendered");
        assert!(!desktop.contains(BIN_PLACEHOLDER));
        assert!(results.iter().all(|r| r.outcome == Outcome::Written));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn without_the_cli_only_the_skill_that_needs_it_is_held_back() {
        let root = scratch("nocli");
        let results = install_into(&root.join("skills"), BUNDLED_SKILLS, "linux", None, &endpoints());

        assert_eq!(outcome(&results, SKILL_NAME), &Outcome::NoCli);
        assert!(!root.join("skills").join(SKILL_NAME).join("SKILL.md").exists());
        for name in ["bot-desktop", "signin", "integrations"] {
            assert_eq!(outcome(&results, name), &Outcome::Written, "{name}");
            let text = std::fs::read_to_string(root.join("skills").join(name).join("SKILL.md")).unwrap();
            assert!(text.contains(NO_SCRIPTS_NOTE), "{name} kept a literal placeholder");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn frontmatter_drives_platform_and_version() {
        assert!(!applies_on(MAC_ONLY.template, "linux"));
        assert!(applies_on(MAC_ONLY.template, "macos"));
        assert_eq!(version(MAC_ONLY.template), "1.0.1");

        // Every bundled skill ships without a `platforms:` list, so every host gets it — the Mac
        // skill is what a *Linux* host needs, since that is the machine the bot runs on.
        for skill in BUNDLED_SKILLS {
            assert!(applies_on(skill.template, "linux"), "{}", skill.name);
            assert!(applies_on(skill.template, "macos"), "{}", skill.name);
        }
        assert!(needs_cli(&BUNDLED_SKILLS[0]));
        assert!(!needs_cli(&BUNDLED_SKILLS[1]));
        assert_eq!(version(BUNDLED_SKILLS[0].template), "1.0.0");
    }

    #[test]
    fn a_full_install_covers_the_shared_root_and_every_profile() {
        let root = scratch("full");
        let engine = root.join("engine");
        std::fs::create_dir_all(engine.join("skills")).unwrap();
        for profile in ["alpha", "beta"] {
            std::fs::create_dir_all(engine.join("profiles").join(profile)).unwrap();
        }
        // A stray file where a profile should be: it must not be mistaken for a bot.
        std::fs::write(engine.join("profiles").join("README"), b"not a profile").unwrap();

        let report = install(&engine, &root, "linux", &endpoints());

        let labels: Vec<&str> = report.profiles.iter().map(|p| p.profile.as_str()).collect();
        assert_eq!(labels, vec!["shared", "alpha", "beta"]);
        assert_eq!(report.cli, Some(root.join("bin").join(CLI_SCRIPT)));
        assert_eq!(report.scripts_written, BUNDLED_SCRIPTS.len());
        assert_eq!(report.written(), BUNDLED_SKILLS.len() * 3);
        assert_eq!(report.failed(), Vec::<String>::new());
        for profile in ["alpha", "beta"] {
            for skill in BUNDLED_SKILLS {
                let path = engine
                    .join("profiles")
                    .join(profile)
                    .join("skills")
                    .join(skill.name)
                    .join("SKILL.md");
                assert!(path.is_file(), "{}", path.display());
            }
        }
        assert_eq!(report.current(), 0);

        // Second boot: nothing to do anywhere.
        let again = install(&engine, &root, "linux", &endpoints());
        assert_eq!(again.written(), 0);
        assert_eq!(again.current(), BUNDLED_SKILLS.len() * 3);
        assert_eq!(again.scripts_written, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn one_unwritable_slot_does_not_stop_the_others() {
        let root = scratch("blocked");
        let skills = root.join("skills");
        std::fs::create_dir_all(&skills).unwrap();
        // A FILE where the skill's directory must be: every other skill must still land.
        std::fs::write(skills.join("signin"), b"in the way").unwrap();
        let cli = root.join("bin").join(CLI_SCRIPT);
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        std::fs::write(&cli, b"#!/usr/bin/env python3\n").unwrap();

        let results = install_into(&skills, BUNDLED_SKILLS, "linux", Some(&cli), &endpoints());

        assert!(matches!(outcome(&results, "signin"), Outcome::Failed(_)), "{results:?}");
        for name in [SKILL_NAME, "bot-desktop", "integrations"] {
            assert_eq!(outcome(&results, name), &Outcome::Written, "{name}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_configured_shared_skill_dir_replaces_the_per_profile_fan_out() {
        let root = scratch("external");
        let engine = root.join("engine");
        std::fs::create_dir_all(engine.join("profiles").join("alpha")).unwrap();
        let shared = root.join("one-shared-tree");
        std::fs::write(
            engine.join("config.yaml"),
            format!("skills:\n  external_dirs: [\"{}\"]\n", shared.display()),
        )
        .unwrap();

        assert_eq!(external_dirs(&engine.join("config.yaml")), vec![shared.clone()]);

        // A config this parser cannot follow yields no dirs, so the per-profile fan-out still works.
        std::fs::write(engine.join("config.yaml"), b"skills: [unclosed\n").unwrap();
        assert!(external_dirs(&engine.join("config.yaml")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn loopback_url_names_something_a_cli_can_dial() {
        assert_eq!(loopback_url("127.0.0.1", 8788), "http://127.0.0.1:8788");
        assert_eq!(loopback_url("localhost", 8788), "http://127.0.0.1:8788");
        assert_eq!(loopback_url("::1", 8788), "http://[::1]:8788");
    }

    /// The scripts are installed verbatim, so their defaults are the only thing that decides which
    /// service a bot reaches. All four HTTP scripts must know both ports and the local bearer.
    #[test]
    fn bundled_scripts_default_to_duned_and_never_the_retired_bridge() {
        for script in BUNDLED_SCRIPTS {
            let text = std::str::from_utf8(script.bytes).expect("scripts are UTF-8");
            assert!(
                !text.contains("8787"),
                "{} still names the retired bridge's port",
                script.name
            );
        }
        for name in ["dune_browser.py", "dune_signin.py", "dune_integrations.py", "local_computer.py"] {
            let text = std::str::from_utf8(
                BUNDLED_SCRIPTS.iter().find(|s| s.name == name).expect("bundled").bytes,
            )
            .unwrap();
            assert!(text.contains("8788"), "{name} does not know the main API port");
            assert!(text.contains("8790"), "{name} does not know the browser-channel port");
            assert!(text.contains("DUNED_LOCAL_TOKEN"), "{name} cannot take a bearer from the env");
            assert!(text.contains("local.token"), "{name} has no token-file fallback");
        }
    }

    #[test]
    fn rendered_skills_name_both_ports_and_the_token_file_with_no_leftovers() {
        let cli = PathBuf::from("/var/lib/dune/bin/local_computer.py");
        for skill in BUNDLED_SKILLS {
            let body = render(skill, Some(&cli), &endpoints());
            assert!(!body.contains("@@"), "{} kept a placeholder", skill.name);
            assert!(!body.contains("8787"), "{} still names the retired bridge", skill.name);
        }
        let mac = render(&BUNDLED_SKILLS[0], Some(&cli), &endpoints());
        assert!(mac.contains("http://127.0.0.1:8788"), "the Mac skill must name the API");
        assert!(mac.contains("/var/lib/dune/local.token"), "the Mac skill must name the token file");
        assert!(mac.contains("Authorization: Bearer"), "the Mac skill's curl must send the bearer");
        let desktop = render(&BUNDLED_SKILLS[1], Some(&cli), &endpoints());
        assert!(
            desktop.contains("http://127.0.0.1:8790/v1/browser/act"),
            "the desktop skill's probe must use the browser channel"
        );
        let signin = render(&BUNDLED_SKILLS[2], Some(&cli), &endpoints());
        assert!(signin.contains("http://127.0.0.1:8788") && signin.contains("http://127.0.0.1:8790"));
    }

    #[test]
    fn an_install_leaves_no_placeholder_in_any_installed_file() {
        let root = scratch("placeholders");
        let engine = root.join("engine");
        let report = install(&engine, &root, "linux", &endpoints());
        assert!(report.cli.is_some(), "scripts must install on a writable state dir");

        for (_, dir) in targets(&engine) {
            for skill in BUNDLED_SKILLS {
                let path = dir.join(skill.name).join("SKILL.md");
                if !path.is_file() {
                    continue; // NoCli for the Mac skill on a host that could not write it.
                }
                let text = std::fs::read_to_string(&path).unwrap();
                assert!(!text.contains("@@"), "{} kept a placeholder", path.display());
                assert!(!text.contains("8787"), "{} names the retired bridge", path.display());
            }
        }
        for script in BUNDLED_SCRIPTS {
            let text = std::str::from_utf8(script.bytes).unwrap();
            assert!(!text.contains("@@"), "{} ships a literal placeholder", script.name);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    // ---- the scripts' own behaviour, exercised with the interpreter they ship for ---------------

    fn python3() -> Option<&'static str> {
        let ok = std::process::Command::new("python3")
            .arg("--version")
            .output()
            .map(|out| out.status.success())
            .unwrap_or(false);
        if ok {
            Some("python3")
        } else {
            None
        }
    }

    fn python_command(envs: &[(&str, &str)]) -> std::process::Command {
        let mut command = std::process::Command::new("python3");
        command.env_clear().env("PATH", "/usr/local/bin:/usr/bin:/bin");
        for (key, value) in envs {
            command.env(key, value);
        }
        command
    }

    fn run_python(script: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
        python_command(envs)
            .arg(script)
            .args(args)
            .output()
            .expect("python3 runs")
    }

    /// Import a script and print its resolved defaults, endpoints and bearer.
    const PROBE: &str = r#"
import importlib.util, json, sys
spec = importlib.util.spec_from_file_location("bundled", sys.argv[1])
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
print(json.dumps({
    "api": module.DEFAULT_API,
    "browser": module.DEFAULT_BROWSER,
    "pair": list(module.endpoints()),
    "compat": list(module.endpoints("http://127.0.0.1:9999")),
    "token": module.local_token(),
}))
"#;

    #[test]
    fn the_scripts_resolve_duned_defaults_and_env_beats_the_token_file() {
        let Some(_) = python3() else {
            eprintln!("skipping: python3 is not on PATH on this build host");
            return;
        };
        let root = scratch("pydefaults");
        let (cli, _) = install_scripts(&root).expect("scripts installed");
        let bin = cli.parent().unwrap().to_path_buf();
        let token_file = root.join("local.token");
        std::fs::write(&token_file, "file-token-0123456789abcdef0123456789abcdef\n").unwrap();

        let probe = |script: &str, extra: &[(&str, &str)]| -> serde_json::Value {
            let mut envs = vec![("DUNED_LOCAL_TOKEN_FILE", token_file.to_str().unwrap())];
            envs.extend_from_slice(extra);
            let out = python_command(&envs)
                .args(["-c", PROBE])
                .arg(bin.join(script))
                .output()
                .expect("python3 runs");
            assert!(out.status.success(), "{}: {}", script, String::from_utf8_lossy(&out.stderr));
            serde_json::from_slice(&out.stdout).expect("probe printed JSON")
        };

        for script in ["dune_browser.py", "dune_signin.py", "dune_integrations.py", "local_computer.py"] {
            let value = probe(script, &[]);
            assert_eq!(value["api"], "http://127.0.0.1:8788", "{script}");
            assert_eq!(value["browser"], "http://127.0.0.1:8790", "{script}");
            assert_eq!(value["pair"], serde_json::json!(["http://127.0.0.1:8788", "http://127.0.0.1:8790"]));
            assert_eq!(value["token"], "file-token-0123456789abcdef0123456789abcdef", "{script}");

            // Env wins over the file: a caller with the value never needs the state dir.
            let value = probe(script, &[("DUNED_LOCAL_TOKEN", "env-token")]);
            assert_eq!(value["token"], "env-token", "{script} ignored its env var");

            // An explicit bridge override still governs both channels, old-host style — whether it
            // arrives as the environment variable or as the `--bridge` argument.
            let value = probe(script, &[("DUNE_BRIDGE_URL", "http://127.0.0.1:9999")]);
            assert_eq!(
                value["pair"],
                serde_json::json!(["http://127.0.0.1:9999", "http://127.0.0.1:9999"]),
                "{script} ignored DUNE_BRIDGE_URL"
            );
            assert_eq!(
                value["compat"],
                serde_json::json!(["http://127.0.0.1:9999", "http://127.0.0.1:9999"]),
                "{script} ignored an explicit --bridge"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_token_file_is_a_clear_error_not_a_traceback() {
        let Some(_) = python3() else {
            eprintln!("skipping: python3 is not on PATH on this build host");
            return;
        };
        let root = scratch("pymissing");
        let (cli, _) = install_scripts(&root).expect("scripts installed");
        let bin = cli.parent().unwrap().to_path_buf();
        let missing = root.join("no-such-local.token");
        let envs = [("DUNED_LOCAL_TOKEN_FILE", missing.to_str().unwrap())];

        for (script, args) in [
            ("dune_integrations.py", vec!["list"]),
            ("dune_signin.py", vec!["ask", "--site", "example.invalid"]),
            ("local_computer.py", vec!["observe"]),
        ] {
            let out = run_python(&bin.join(script), &args, &envs);
            assert!(!out.status.success(), "{script} should fail without a bearer");
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains("no local bearer"), "{script}: {err}");
            assert!(err.contains("local.token"), "{script} must name the file it looked for: {err}");
            assert!(!err.contains("Traceback"), "{script} printed a traceback: {err}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    // ---- the status read (`GET /v1/local-computers/skill`) --------------------------------------

    /// The bug this replaced: a fresh host answered the read with a 404, so the Mac's row said
    /// "Unavailable" for ever. A host with no install must *say* "nothing here", not stay silent.
    #[test]
    fn inspect_on_a_bare_host_reports_nothing_installed() {
        let root = scratch("inspect-empty");
        let engine = root.join("engine");
        let state = root.join("state");
        std::fs::create_dir_all(&engine).unwrap();

        let status = inspect(&engine, &state, "linux", &endpoints());

        assert!(!status.cli_present);
        assert!(status.present().is_empty(), "{:?}", status.targets);
        assert!(!status.up_to_date());
        assert_eq!(status.missing(), vec!["shared".to_string()]);
        assert!(status.foreign().is_empty() && status.stale().is_empty());
        let body = status.body("linux");
        assert_eq!(body["present"], serde_json::json!(false));
        assert_eq!(body["up_to_date"], serde_json::json!(false));
        assert_eq!(body["missing"], serde_json::json!(["shared"]));
        // And it wrote nothing: the directories it named are still absent.
        assert!(!engine.join("skills").exists());
        assert!(!state.join("bin").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The healthy answer a paired Mac has to be able to see, or the row can never leave
    /// "Unavailable".
    #[test]
    fn inspect_after_an_install_is_up_to_date_and_writes_nothing() {
        let root = scratch("inspect-current");
        let engine = root.join("engine");
        let state = root.join("state");
        std::fs::create_dir_all(&engine).unwrap();
        let report = install(&engine, &state, "linux", &endpoints());
        assert_eq!(report.written(), BUNDLED_SKILLS.len());

        let watched = engine.join("skills").join(SKILL_NAME).join("SKILL.md");
        let before = std::fs::read(&watched).unwrap();
        // Rebuild the render a second time *by inspecting only*: a status check that installed
        // would bump this file, and the row would then be reporting on its own side effect.
        let status = inspect(&engine, &state, "linux", &endpoints());

        assert!(status.cli_present, "the scripts install wrote no CLI");
        assert_eq!(std::fs::read(&watched).unwrap(), before);
        assert!(!watched.with_extension("md.previous").exists());
        assert_eq!(status.version, version(BUNDLED_SKILLS[0].template));
        assert_eq!(status.missing(), Vec::<String>::new());
        assert!(status.up_to_date(), "{:?}", status.targets);
        let body = status.body("linux");
        assert_eq!(body["present"], serde_json::json!(true));
        assert_eq!(body["up_to_date"], serde_json::json!(true));
        assert_eq!(body["owned_by_the_user"], serde_json::json!([]));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// "Yours" and "Update available" are different answers, and the read has to tell them apart
    /// from the file — the same way `write_skill` does when the button is pressed.
    #[test]
    fn inspect_tells_the_owners_skill_apart_from_an_old_render() {
        let root = scratch("inspect-foreign");
        let engine = root.join("engine");
        let state = root.join("state");
        let mine = engine.join("skills").join(SKILL_NAME);
        std::fs::create_dir_all(&mine).unwrap();
        let skill = mine.join("SKILL.md");

        std::fs::write(&skill, "---\nname: mac-local-computer\ndescription: mine\n---\n\n# my own\n").unwrap();
        let owned = inspect(&engine, &state, "linux", &endpoints());
        assert_eq!(owned.foreign(), vec!["shared".to_string()]);
        assert!(owned.present().contains(&"shared".to_string()));
        assert!(!owned.up_to_date());
        assert_eq!(owned.body("linux")["owned_by_the_user"], serde_json::json!(["shared"]));

        std::fs::write(
            &skill,
            format!("---\nname: mac-local-computer\nversion: 0.9.0\n{MANAGED_MARKER}\n---\n\nold\n"),
        )
        .unwrap();
        let ours = inspect(&engine, &state, "linux", &endpoints());
        assert!(ours.foreign().is_empty());
        assert_eq!(ours.stale(), vec!["shared".to_string()]);
        assert!(!ours.up_to_date());
        // Nothing was rewritten by asking.
        assert!(std::fs::read_to_string(&skill).unwrap().contains("old\n"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A directory the host cannot read is named, not silently counted as fine.
    #[test]
    fn inspect_reports_a_directory_it_cannot_read() {
        let root = scratch("inspect-unreadable");
        let engine = root.join("engine");
        let state = root.join("state");
        let dir = engine.join("skills").join(SKILL_NAME);
        std::fs::create_dir_all(&dir).unwrap();
        // A directory where the file should be: `read` fails with something that is not NotFound.
        std::fs::create_dir_all(dir.join("SKILL.md")).unwrap();

        let status = inspect(&engine, &state, "linux", &endpoints());
        assert_eq!(status.errors().len(), 1, "{:?}", status.targets);
        assert!(status.errors()[0].contains(SKILL_NAME), "{:?}", status.errors());
        assert!(!status.up_to_date());
        assert_eq!(status.body("linux")["errors"].as_array().map(Vec::len), Some(1));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A host with no engine has no `profiles/`: its bots are `$DUNE_HOME/bots/<bot>/harness`, and
    /// an ACP child reads skills from its own `~/.claude/skills`. This is the target that was
    /// missing — installing only into the engine's shared root wrote the file somewhere no bot
    /// could read, while the Computer row said "Installed".
    #[test]
    fn a_harness_bot_home_is_a_target_and_the_install_reaches_it() {
        let root = scratch("bot-targets");
        let engine = root.join("engine");
        let state = root.join("state");
        std::fs::create_dir_all(&engine).unwrap();
        // Two bots, made the way `POST /v1/bots` makes them: a binding file and a harness home.
        for bot in ["aria", "bruno"] {
            let home = state.join("bots").join(bot).join("harness");
            std::fs::create_dir_all(&home).unwrap();
            std::fs::write(
                home.join("binding.json"),
                format!("{{\"harness\":\"opencode\"}}"),
            )
            .unwrap();
            // A directory with no binding is not a bot and must not become a target.
            std::fs::create_dir_all(state.join("bots").join(format!("{bot}-notes"))).unwrap();
        }

        let labels: Vec<String> = bot_targets(&state).into_iter().map(|(l, _)| l).collect();
        assert_eq!(labels, vec!["bot:aria".to_string(), "bot:bruno".to_string()]);
        assert!(
            all_targets(&engine, &state).iter().any(|(_, d)| d
                == &state.join("bots/aria/harness/.claude/skills")),
            "the bot's own skills root is where its harness looks"
        );

        let report = install(&engine, &state, "linux", &endpoints());
        assert_eq!(report.installed_for(), 2, "both bots took the skill");
        for bot in ["aria", "bruno"] {
            let file = state
                .join("bots")
                .join(bot)
                .join("harness/.claude/skills")
                .join(SKILL_NAME)
                .join("SKILL.md");
            assert!(file.is_file(), "{} was not written", file.display());
            let body = std::fs::read_to_string(&file).unwrap();
            assert!(body.contains(MANAGED_MARKER), "an installable copy, not the owner's");
            assert!(body.contains(&state.join("bin").join(CLI_SCRIPT).to_string_lossy().to_string()),
                    "the CLI path is rendered for this host");
        }

        // The status read agrees with the install, and counts bots rather than directories.
        let status = inspect(&engine, &state, "linux", &endpoints());
        assert_eq!(status.body("linux")["installed_for"].as_u64(), Some(2));
        assert_eq!(status.body("linux")["bots"].as_array().map(Vec::len), Some(2));
        assert!(status.up_to_date());

        // A bot created later gets its own copy from the same helper the create path calls.
        let later = state.join("bots/later/harness");
        std::fs::create_dir_all(&later).unwrap();
        std::fs::write(later.join("binding.json"), "{\"harness\":\"opencode\"}").unwrap();
        let results = install_for_bot(&state, "later", "linux", &endpoints());
        assert!(matches!(outcome(&results, SKILL_NAME), Outcome::Written | Outcome::Current));
        assert!(later.join(".claude/skills").join(SKILL_NAME).join("SKILL.md").is_file());

        let _ = std::fs::remove_dir_all(&root);
    }

    /// The owner's requirement: every bot knows how to share a file. A bot created after the host
    /// is running gets the `file-share` skill through the same call `POST /v1/bots` makes, and the
    /// helper it names is installed and executable — a skill that names a command nobody can run is
    /// the same lie as the soul text this feature replaced.
    #[test]
    fn a_new_bot_gets_the_file_share_skill_and_its_helper_runs() {
        let root = scratch("file-share");
        let state = root.join("state");
        let engine = root.join("engine");
        std::fs::create_dir_all(&engine).unwrap();
        let home = state.join("bots/newbot/harness");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("binding.json"), "{\"harness\":\"opencode\"}").unwrap();

        let results = install_for_bot(&state, "newbot", "linux", &endpoints());
        assert!(
            matches!(outcome(&results, "file-share"), Outcome::Written | Outcome::Current),
            "a new bot must receive the file-share skill: {:?}",
            results.iter().map(|r| (r.name, r.outcome.as_str())).collect::<Vec<_>>()
        );

        let skill = home.join(".claude/skills/file-share/SKILL.md");
        let body = std::fs::read_to_string(&skill).expect("the skill is written for the new bot");
        assert!(body.contains("share_file"), "the skill names the helper");
        assert!(body.contains("100 MB"), "the cap is in the skill");
        assert!(body.contains("seven days"), "the expiry is in the skill");
        assert!(body.contains("\"type\":\"file\""), "the card block is shown verbatim");

        // The helper the skill names is a script the boot install puts in `<state>/bin`.
        install_scripts(&state).expect("scripts install");
        let helper = state.join("bin/share_file");
        assert!(helper.is_file(), "{} was not installed", helper.display());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&helper).unwrap().permissions().mode();
            assert_ne!(mode & 0o111, 0, "the helper must be executable, mode {mode:o}");
        }
        let source = std::fs::read_to_string(&helper).unwrap();
        assert!(source.contains("DUNED_LOCAL_TOKEN"), "the token comes from the harness env");
        assert!(!source.contains("Bearer eyJ"), "no token is hardcoded");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A boot must leave *every* bound bot with *every* bundled skill, in the folder its own driver
    /// reads — and must repair a bot whose folder is stale, emptied, or holding only the legacy
    /// `.claude/skills` tree from when it ran `opencode`.
    ///
    /// This is the shape the live host was in: `cody`/`aria` run `omp` and `jason` runs `dsh`, so
    /// their skills live in `.omp/agent/skills` and `.dsh/skills`; their `.claude/skills` folders are
    /// leftovers nothing reads. A pass that installs "a bot" somewhere other than the driver's
    /// folder looks healthy (`written=N`) while the harness sees nothing, which is why the assertion
    /// is per driver folder and per skill rather than a count.
    #[test]
    fn a_boot_reaches_a_bot_of_every_driver_and_repairs_a_stale_or_empty_folder() {
        let root = scratch("mixed-drivers");
        let engine = root.join("engine");
        let state = root.join("state");
        std::fs::create_dir_all(&engine).unwrap();
        let bots = [
            ("aria", "opencode", ".claude/skills"),
            ("cody", "omp", ".omp/agent/skills"),
            ("jason", "dsh", ".dsh/skills"),
            ("tinker", "codex", ".agents/skills"),
        ];
        for (bot, harness, _) in bots {
            let home = state.join("bots").join(bot).join("harness");
            std::fs::create_dir_all(&home).unwrap();
            std::fs::write(
                home.join("binding.json"),
                format!("{{\"harness\":\"{harness}\"}}"),
            )
            .unwrap();
        }
        // One bot holds an older render of ours, one has an empty folder, and one has a populated
        // legacy `.claude/skills` tree that its driver never opens — the misleading state the host
        // was measured in.
        let cody = state.join("bots/cody/harness/.omp/agent/skills");
        std::fs::create_dir_all(cody.join("file-share")).unwrap();
        std::fs::write(
            cody.join("file-share/SKILL.md"),
            b"---\nname: file-share\nversion: 0.9.0\nmanaged_by: dune-bridge\n---\n\nold\n",
        )
        .unwrap();
        std::fs::create_dir_all(state.join("bots/jason/harness/.dsh/skills")).unwrap();
        let legacy = state.join("bots/jason/harness/.claude/skills");
        std::fs::create_dir_all(legacy.join(SKILL_NAME)).unwrap();
        std::fs::write(
            legacy.join(SKILL_NAME).join("SKILL.md"),
            format!("---\nname: {SKILL_NAME}\nversion: 0.9.0\n{MANAGED_MARKER}\n---\n\nold\n"),
        )
        .unwrap();

        let first = install(&engine, &state, "linux", &endpoints());
        assert_eq!(first.installed_for(), bots.len(), "every bound bot must be reached");
        assert!(first.failed().is_empty(), "{:?}", first.failed());

        for (bot, _, rel) in bots {
            for skill in BUNDLED_SKILLS {
                let path = state
                    .join("bots")
                    .join(bot)
                    .join("harness")
                    .join(rel)
                    .join(skill.name)
                    .join("SKILL.md");
                assert!(path.is_file(), "{} was not written for {bot}", path.display());
                let body = std::fs::read_to_string(&path).unwrap();
                assert!(body.contains(MANAGED_MARKER), "{bot}/{} is not an installable copy", skill.name);
                for placeholder in [CLI_PLACEHOLDER, BIN_PLACEHOLDER, API_PLACEHOLDER,
                                    BROWSER_PLACEHOLDER, TOKEN_FILE_PLACEHOLDER] {
                    assert!(!body.contains(placeholder), "{bot}/{} kept {placeholder}", skill.name);
                }
            }
        }
        // The stale render was refreshed in place, with the old text kept beside it.
        assert!(cody.join("file-share/SKILL.md.previous").is_file());

        // A bot that loses one skill (deleted by hand, or a half-written install) gets exactly that
        // one back on the next boot, without being recreated.
        std::fs::remove_dir_all(state.join("bots/aria/harness/.claude/skills/file-share")).unwrap();
        let second = install(&engine, &state, "linux", &endpoints());
        assert_eq!(second.written(), 1, "only the missing skill is written");
        assert!(second.failed().is_empty(), "{:?}", second.failed());
        assert!(state
            .join("bots/aria/harness/.claude/skills/file-share/SKILL.md")
            .is_file());

        // Nothing left to do, anywhere: every bot's own folder, per bot label.
        let third = install(&engine, &state, "linux", &endpoints());
        assert_eq!(third.written(), 0);
        for profile in third.profiles.iter().filter(|p| p.profile.starts_with("bot:")) {
            assert!(
                profile.results.iter().all(|r| r.outcome == Outcome::Current),
                "{} is not fully current: {:?}",
                profile.profile,
                profile.summary()
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

}
