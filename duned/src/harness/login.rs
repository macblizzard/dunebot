//! The host's logins for its harnesses: how an owner signs one in, and where the secret lands.
//!
//! One shape serves all of them, because an app should not need a code path per driver to draw a
//! Providers panel:
//!
//! ```text
//! GET  /v1/providers                                  one row per driver, its login state and setup
//! POST /v1/providers/{id}/login                        start a login → {login_id, url, code, …}
//! GET  /v1/providers/{id}/login/{login_id}             {state, account, detail}
//! POST /v1/providers/{id}/login/cancel                 stop it, answer the state it stopped in
//! PUT  /v1/providers/{id}/providers/{provider}         write one key (never read back as a value)
//! DELETE /v1/providers/{id}/providers/{provider}       clear that key
//! GET  /v1/providers/{id}/models                       that driver's own catalogue
//! ```
//!
//! ## Where each secret lands
//!
//! Every driver has **one** host-level login file under `$DUNE_HOME/harness/<driver>/`, linked into
//! each bot's home by `credentials::link`, so one login serves every bot:
//!
//! | driver   | started with              | secret lands in                        | read by                     |
//! |----------|---------------------------|----------------------------------------|-----------------------------|
//! | codex    | `codex login --device-auth` | `harness/codex/auth.json`            | `codex-acp` → Codex App Server |
//! | opencode | provider picker + key     | `harness/opencode/auth.json`           | `opencode acp` (`XDG_DATA_HOME`) |
//! | omp      | provider picker + key     | `harness/omp/agent.db` (via `omp auth import -`) | `omp acp` (`PI_CODING_AGENT_DIR`) |
//!
//! Codex's `CODEX_HOME` is the driver directory itself, which is what puts `auth.json` at that exact
//! path; omp's store is its own encrypted SQLite file, so the host never writes it — it hands the key
//! to `omp auth import`, which is the CLI's documented importer.
//!
//! ## What a flow that cannot finish says
//!
//! Codex's device flow needs the account to have device login enabled. When `codex login` prints no
//! link and no code, the start route answers one sentence saying so and naming the API-key path —
//! never a spinner that never resolves. omp's key path needs omp installed; without it the write is
//! refused in one sentence naming the install.

use crate::harness::credentials;
use crate::harness::drivers::{self, Driver, KeySink, Login};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long a started login may print nothing before the route stops waiting for it.
const START_TIMEOUT: Duration = Duration::from_secs(8);
/// How long a pending login is offered before the host says plainly that it did not complete. Codex
/// device codes expire long before this; an unapproved browser flow never completes on a headless
/// host at all, and "pending for ever" is the answer this constant exists to prevent.
const LOGIN_WINDOW: Duration = Duration::from_secs(15 * 60);
/// How long a version probe may take. `codex --version` is instant, but a CLI that boots an embedded
/// runtime (omp takes ~4 s cold) must not be reported as having no version; the answer is cached per
/// process, so the panel pays this once.
const VERSION_TIMEOUT: Duration = Duration::from_secs(10);

/// The sentence a headless host gives when a flow needs a browser it does not have. One sentence, and
/// it names the way out.
pub const HEADLESS_SENTENCE: &str = "a login that needs a browser on this host cannot complete \
    here — paste an API key instead (Codex: https://platform.openai.com/api-keys), or enable device \
    login for the account and try again.";

// ---------------------------------------------------------------------------------------------
// Errors — one sentence, with a stable code
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl LoginError {
    fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into() }
    }

    fn unprocessable(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(422, code, message)
    }

    fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(404, code, message)
    }

    fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(409, code, message)
    }
}

impl std::fmt::Display for LoginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for LoginError {}

// ---------------------------------------------------------------------------------------------
// Paths and the driver id
// ---------------------------------------------------------------------------------------------

/// The driver an id names, or a 422 that lists the ones that exist. The id is not echoed back: it
/// arrives in a URL segment.
pub fn driver(id: &str) -> Result<&'static Driver, LoginError> {
    drivers::find(id.trim()).ok_or_else(|| {
        LoginError::unprocessable(
            "unknown_harness",
            format!(
                "that is not a harness this host runs (known: {}).",
                drivers::ids().join(", ")
            ),
        )
    })
}

/// `$DUNE_HOME/harness/<driver>` — the host-level home every login for that driver is written in.
pub fn driver_home(dune_home: &Path, driver: &Driver) -> PathBuf {
    credentials::driver_dir(dune_home, driver.id)
}

/// The one host-level login file for a driver (`harness/<id>/auth.json`, or `agent.db` for omp).
pub fn store_path(dune_home: &Path, driver: &Driver) -> PathBuf {
    credentials::credentials_path(dune_home, driver.id)
}

/// `harness/<id>/providers.json` — the host's own index of what it wrote: provider ids, masks and
/// times, never a key. omp's store cannot be read without its master key, so its picker is drawn from
/// this file; the other two are read from their own `auth.json` and merged with it.
fn index_path(dune_home: &Path, driver: &Driver) -> PathBuf {
    driver_home(dune_home, driver).join("providers.json")
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// A key this host holds for a driver: the provider, its mask, and when it was written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyRow {
    pub provider: String,
    pub mask: String,
    #[serde(default)]
    pub updated_at: f64,
}

fn read_index(dune_home: &Path, driver: &Driver) -> Vec<KeyRow> {
    let Ok(text) = std::fs::read_to_string(index_path(dune_home, driver)) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(providers) = value.get("providers").and_then(Value::as_object) else {
        return Vec::new();
    };
    providers
        .iter()
        .filter_map(|(provider, row)| {
            let mask = row.get("mask").and_then(Value::as_str)?.to_string();
            Some(KeyRow {
                provider: provider.clone(),
                mask,
                updated_at: row.get("updated_at").and_then(Value::as_f64).unwrap_or(0.0),
            })
        })
        .collect()
}

fn write_index(dune_home: &Path, driver: &Driver, rows: &[KeyRow]) -> Result<(), LoginError> {
    let mut providers = Map::new();
    for row in rows {
        providers.insert(
            row.provider.clone(),
            json!({"mask": row.mask, "updated_at": row.updated_at}),
        );
    }
    let text = serde_json::to_string_pretty(&json!({"providers": providers}))
        .map_err(|e| LoginError::new(500, "write_failed", e.to_string()))?;
    write_private(&index_path(dune_home, driver), &text)
        .map_err(|e| LoginError::new(500, "write_failed", format!("{}: {e}", index_path(dune_home, driver).display())))
}

fn upsert_index(dune_home: &Path, driver: &Driver, provider: &str, mask: &str) -> Result<(), LoginError> {
    let mut rows = read_index(dune_home, driver);
    rows.retain(|row| row.provider != provider);
    rows.push(KeyRow { provider: provider.to_string(), mask: mask.to_string(), updated_at: now() });
    write_index(dune_home, driver, &rows)
}

/// A temp file beside the target, `0600` from the moment it is created, then renamed over it. The
/// mode is set on `open`, not after the write: a `chmod` afterwards leaves a window in which a secret
/// is on disk with the umask's permissions.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
    }
    let temp = path.with_extension(format!("tmp.{}", std::process::id()));
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&temp, path)
}

/// `0600` for a file that is already there (a CLI may have written it with a wider mode).
#[cfg(test)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).map(|m| m.permissions().mode() & 0o777).unwrap_or(0)
}

// ---------------------------------------------------------------------------------------------
// What is stored, in one shape
// ---------------------------------------------------------------------------------------------

fn read_json_object(path: &Path) -> Option<Map<String, Value>> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<Value>(&text).ok()? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

/// The keys this host holds for a driver, in one list: what its own store says (codex/opencode) and
/// what this host wrote (every driver). Masks only — the values are read to compute a mask and dropped.
pub fn keys(dune_home: &Path, driver: &Driver) -> Vec<KeyRow> {
    let path = store_path(dune_home, driver);
    let mut rows: Vec<KeyRow> = match driver.key_sink {
        KeySink::AuthJson => read_json_object(&path)
            .map(|object| {
                object
                    .iter()
                    .filter_map(|(provider, row)| {
                        let key = row.get("key").and_then(Value::as_str)
                            .or_else(|| row.get("access").and_then(Value::as_str));
                        let mask = key
                            .map(credentials::mask)
                            .or_else(|| row.get("email").and_then(Value::as_str).map(str::to_string))
                            .unwrap_or_else(|| "stored".to_string());
                        Some(KeyRow { provider: provider.clone(), mask, updated_at: 0.0 })
                    })
                    .collect()
            })
            .unwrap_or_default(),
        KeySink::CodexAuth => {
            let object = read_json_object(&path).unwrap_or_default();
            let has_key = object
                .get("OPENAI_API_KEY")
                .and_then(Value::as_str)
                .map(|key| !key.trim().is_empty())
                .unwrap_or(false);
            let has_tokens = object.get("tokens").map(|t| !t.is_null()).unwrap_or(false);
            if has_key {
                let mask = object
                    .get("OPENAI_API_KEY")
                    .and_then(Value::as_str)
                    .map(credentials::mask)
                    .unwrap_or_else(|| "stored".to_string());
                vec![KeyRow { provider: "openai".to_string(), mask, updated_at: 0.0 }]
            } else if has_tokens {
                vec![KeyRow {
                    provider: "openai".to_string(),
                    mask: "chatgpt".to_string(),
                    updated_at: 0.0,
                }]
            } else {
                Vec::new()
            }
        }
        KeySink::CliImport => Vec::new(),
        KeySink::CredentialsYaml => credentials::read(dune_home, driver.id)
            .map(|entries| {
                entries
                    .into_iter()
                    .map(|entry| KeyRow {
                        provider: entry.provider,
                        mask: entry.mask,
                        updated_at: entry.updated_at.unwrap_or(0.0),
                    })
                    .collect()
            })
            .unwrap_or_default(),
    };

    // The host's own index fills in what a CLI keeps encrypted (omp) and carries the write time for
    // the rest.
    for row in read_index(dune_home, driver) {
        match rows.iter_mut().find(|existing| existing.provider == row.provider) {
            Some(existing) => {
                existing.updated_at = row.updated_at;
                if existing.mask.is_empty() || existing.mask == "stored" {
                    existing.mask = row.mask;
                }
            }
            None => rows.push(row),
        }
    }
    rows.sort_by(|a, b| a.provider.cmp(&b.provider));
    rows
}

/// Whether this host can run a turn on the driver without a login prompt.
pub fn signed_in(dune_home: &Path, driver: &Driver) -> bool {
    if driver.key_sink == KeySink::CliImport && !store_path(dune_home, driver).is_file() {
        return false;
    }
    !keys(dune_home, driver).is_empty()
}

/// The account a UI can show: Codex reports the ChatGPT account in its `auth.json`, the pickers their
/// first provider.
pub fn account(dune_home: &Path, driver: &Driver) -> Option<String> {
    if driver.key_sink == KeySink::CodexAuth {
        let object = read_json_object(&store_path(dune_home, driver))?;
        if let Some(email) = object
            .get("tokens")
            .and_then(|t| t.get("id_token"))
            .and_then(Value::as_str)
            .and_then(jwt_email)
        {
            return Some(email);
        }
        if let Some(account) = object
            .get("tokens")
            .and_then(|t| t.get("account_id"))
            .and_then(Value::as_str)
        {
            return Some(account.to_string());
        }
        if object.get("OPENAI_API_KEY").and_then(Value::as_str).is_some() {
            return Some("API key".to_string());
        }
        return None;
    }
    let rows = keys(dune_home, driver);
    if rows.is_empty() {
        return None;
    }
    Some(if rows.len() == 1 {
        rows[0].provider.clone()
    } else {
        format!("{} (+{})", rows[0].provider, rows.len() - 1)
    })
}

// ---------------------------------------------------------------------------------------------
// Install state — what `codex --version` says, cached per process
// ---------------------------------------------------------------------------------------------

static VERSIONS: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();

/// `(installed, version)` for a driver, from `<program> --version`. Cached: the panel is opened far
/// more often than a CLI is upgraded, and a spawn per open would be a tax on every page.
pub fn install_state(driver: &Driver, path_env: Option<&OsStr>) -> (bool, Option<String>) {
    let installed = crate::bot_admin::program_installed(driver.program, path_env);
    if !installed {
        return (false, None);
    }
    let cache = VERSIONS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache.lock().ok().and_then(|map| map.get(driver.id).cloned()) {
        return (true, hit);
    }
    let (program, args) = driver.version_argv();
    let version = run_capture(&program, &args, &[], None, VERSION_TIMEOUT)
        .and_then(|run| run.lines.iter().find(|line| !line.trim().is_empty()).cloned())
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty());
    if let Ok(mut map) = cache.lock() {
        map.insert(driver.id.to_string(), version.clone());
    }
    (true, version)
}

/// A JSON line-safe version string, normalised the one way the whole host normalises one:
/// `codex-cli 0.172.0` → `0.172.0`, `omp/19.4.0` → `19.4.0`, `opencode v2.4.3` → `2.4.3`. A line
/// with no number in it is shown as the CLI printed it, because there is nothing to take.
pub fn version_of_line(line: &str) -> String {
    super::update::version_number(line).unwrap_or_else(|| line.trim().to_string())
}

// ---------------------------------------------------------------------------------------------
// Running a CLI: captured lines, a deadline, never a shell
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Run {
    pub ok: bool,
    pub lines: Vec<String>,
}

fn run_capture(
    program: &str,
    args: &[String],
    env: &[(String, String)],
    stdin: Option<&str>,
    timeout: Duration,
) -> Option<Run> {
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(env.iter().map(|(k, v)| (k.clone(), v.clone())))
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().ok()?;
    let lines = collect(&mut child, stdin, timeout);
    let status = child.wait().ok()?;
    Some(Run { ok: status.success(), lines })
}

/// Read both pipes on threads, write stdin, and wait at most `timeout` — then kill. Returns what the
/// child printed, in arrival order, which is what carries the URL and the code.
fn collect(child: &mut Child, stdin: Option<&str>, timeout: Duration) -> Vec<String> {
    let collected: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        readers.push(spawn_reader(out, collected.clone()));
    }
    if let Some(err) = child.stderr.take() {
        readers.push(spawn_reader(err, collected.clone()));
    }
    if let (Some(mut pipe), Some(text)) = (child.stdin.take(), stdin) {
        let _ = pipe.write_all(text.as_bytes());
        let _ = pipe.flush();
        // Dropping closes the pipe: an importer that reads to EOF must see it.
    }
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    for reader in readers {
        let _ = reader.join();
    }
    collected.lock().map(|lines| lines.clone()).unwrap_or_default()
}

/// Strip ANSI escape sequences (CSI colour codes, OSC links) from one line of a child's output.
///
/// Codex paints the link and the code even when stdout is a pipe (`\x1b[94mhttps://…\x1b[0m`), so the
/// escape bytes would sit inside the token and no parser would see a URL. Stripping at the reader
/// means every consumer — the URL, the code, the log line — reads plain text.
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            // CSI: ESC [ … final byte in 0x40..=0x7e
            Some('[') => {
                chars.next();
                for next in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&next) {
                        break;
                    }
                }
            }
            // OSC: ESC ] … BEL or ESC \
            Some(']') => {
                chars.next();
                while let Some(next) = chars.next() {
                    if next == '\u{7}' {
                        break;
                    }
                    if next == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {
                chars.next();
            }
        }
    }
    out
}

fn spawn_reader<R: std::io::Read + Send + 'static>(
    source: R,
    sink: Arc<Mutex<Vec<String>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(source).lines().map_while(Result::ok) {
            if let Ok(mut lines) = sink.lock() {
                lines.push(strip_ansi(&line));
            }
        }
    })
}

// ---------------------------------------------------------------------------------------------
// The URL and the code a login prints
// ---------------------------------------------------------------------------------------------

/// The first `https://…` URL in what a child printed.
pub fn first_url(lines: &[String]) -> Option<String> {
    for line in lines {
        for token in line.split(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '<' || c == '>') {
            if token.starts_with("https://") {
                let trimmed = token.trim_end_matches([',', '.', ')', ';']);
                if trimmed.len() > "https://".len() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

/// A one-time device code: two groups of upper-case letters/digits separated by one hyphen
/// (`ABCD-1234`, `WDJB-MJHT`). Deliberately narrow, so a version string or a path is never offered as
/// a code.
pub fn first_code(lines: &[String]) -> Option<String> {
    for line in lines {
        for token in line.split(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ':' || c == ',' || c == ';') {
            let token = token.trim();
            let Some((left, right)) = token.split_once('-') else { continue };
            let group = |s: &str| {
                (4..=8).contains(&s.len())
                    && s.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            };
            if group(left) && group(right) {
                return Some(token.to_string());
            }
        }
    }
    None
}

/// The one-line instruction under the link and the code. Never invents a code: when Codex prints only
/// a link (the localhost-callback flow), the sentence says so.
pub fn codex_instructions(url: &str, code: Option<&str>) -> String {
    match code {
        Some(_) => "Open the link and enter the code — this sheet flips on its own.".to_string(),
        None => {
            let callback = url.contains("localhost") || url.contains("127.0.0.1");
            if callback {
                "Open the link and sign in — no code is needed; the browser must come back to this \
                 host on port 1455, and this sheet flips on its own."
                    .to_string()
            } else {
                "Open the link and sign in — no code is needed, and this sheet flips on its own."
                    .to_string()
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Codex: the device flow, and the config line that keeps the login in `auth.json`
// ---------------------------------------------------------------------------------------------

/// Write `cli_auth_credentials_store = "file"` into the host's `config.toml` when the file does not
/// already choose a store. Without it Codex is free to use the OS keyring, and a container has none —
/// the file is the only place this host can read and link.
fn ensure_codex_config(home: &Path) -> std::io::Result<PathBuf> {
    let path = home.join("config.toml");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    if existing.contains("cli_auth_credentials_store") {
        return Ok(path);
    }
    let mut text = existing;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(
        "# Written by duned: keep Codex's login in auth.json beside this file, where every bot's\n\
         # `~/.codex/auth.json` symlink can reach it (a container has no OS keyring).\n\
         cli_auth_credentials_store = \"file\"\n",
    );
    write_private(&path, &text)?;
    Ok(path)
}

/// The environment that makes a CLI treat `harness/<driver>` as its home. `HOME` is always set;
/// `CODEX_HOME`/`PI_CODING_AGENT_DIR` aim each CLI at the file `credentials::link` points bots at.
fn login_env(driver: &Driver, home: &Path, path_env: Option<&OsStr>) -> Vec<(String, String)> {
    let home_str = home.to_string_lossy().to_string();
    let mut env = vec![("HOME".to_string(), home_str.clone())];
    if let Some(path) = path_env {
        env.push(("PATH".to_string(), path.to_string_lossy().to_string()));
    }
    match driver.id {
        // `codex` reads `$CODEX_HOME/auth.json`; the driver directory *is* that home, which is what
        // puts the file at `harness/codex/auth.json`.
        "codex" => env.push(("CODEX_HOME".to_string(), home_str.clone())),
        // `omp` reads `$PI_CODING_AGENT_DIR/agent.db`.
        "omp" => env.push(("PI_CODING_AGENT_DIR".to_string(), home_str.clone())),
        _ => {
            env.push(("XDG_CONFIG_HOME".to_string(), format!("{home_str}/.config")));
            env.push(("XDG_DATA_HOME".to_string(), format!("{home_str}/.local/share")));
            env.push(("XDG_CACHE_HOME".to_string(), format!("{home_str}/.cache")));
        }
    }
    env
}

// ---------------------------------------------------------------------------------------------
// Login sessions
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Started {
    pub login_id: String,
    pub url: Option<String>,
    pub code: Option<String>,
    pub instructions: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// `pending` or `ready`. A flow that failed answers `none` with the reason in `detail`, so the
    /// union a panel switches on stays three words.
    pub state: &'static str,
    pub account: Option<String>,
    pub detail: String,
}

struct Session {
    id: String,
    driver: String,
    url: Option<String>,
    code: Option<String>,
    instructions: String,
    detail: String,
    lines: Arc<Mutex<Vec<String>>>,
    child: Option<Child>,
    ready: bool,
    started: Instant,
}

static SESSIONS: OnceLock<Mutex<HashMap<String, Session>>> = OnceLock::new();

fn sessions() -> &'static Mutex<HashMap<String, Session>> {
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn new_id() -> String {
    // A session id is a handle, not a secret: it only has to be unguessable enough that a second app
    // cannot poll someone else's flow. Time plus the pid plus an address is plenty, and avoids a
    // dependency for a random source.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seed = format!("{nanos}-{}", std::process::id());
    let mut hash: u64 = 1469598103934665603;
    for byte in seed.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(1099511628211);
    }
    format!("lgn_{hash:016x}{:04x}", (nanos / 1000) as u64 & 0xffff)
}

/// `POST /v1/providers/{id}/login` — start the driver's own login.
pub fn start(dune_home: &Path, id: &str, path_env: Option<&OsStr>) -> Result<Started, LoginError> {
    let driver = driver(id)?;
    // A picker's "login" is a sheet, not a process: it can be opened before the CLI is installed, and
    // the panel's `installed` says whether the key that follows will be usable. A flow that spawns the
    // CLI cannot pretend, so it is refused here.
    if !matches!(driver.login, Login::ProviderPicker) {
        let (installed, _) = install_state(driver, path_env);
        if !installed {
            return Err(LoginError::conflict(
                "not_installed",
                format!("{} is not installed on this host, so there is no login to start", driver.display_name),
            ));
        }
    }
    let home = driver_home(dune_home, driver);
    std::fs::create_dir_all(&home)
        .map_err(|e| LoginError::new(500, "write_failed", format!("{}: {e}", home.display())))?;

    match driver.login {
        Login::ProviderPicker => {
            let providers: Vec<String> = driver
                .picker
                .iter()
                .map(|p| format!("{} ({})", p.label, p.id))
                .collect();
            let started = Started {
                login_id: String::new(),
                url: None,
                code: None,
                instructions: format!(
                    "Choose a provider and paste its API key — it is written to {} with mode 0600 and \
                     never read back (providers: {}).",
                    store_path(dune_home, driver).display(),
                    providers.join(", ")
                ),
            };
            let id = remember(driver, started.url.clone(), started.code.clone(), started.instructions.clone(), None, Arc::new(Mutex::new(Vec::new())));
            Ok(Started { login_id: id, ..started })
        }
        Login::ChatGpt { .. } => {
            ensure_codex_config(&home).map_err(|e| {
                LoginError::new(500, "write_failed", format!("{}: {e}", home.join("config.toml").display()))
            })?;
            let args: Vec<String> = driver.login.argv().iter().map(|a| a.to_string()).collect();
            let env = login_env(driver, &home, path_env);
            let mut child = Command::new(driver.program)
                .args(&args)
                .envs(env)
                .env("TERM", "dumb")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| {
                    LoginError::conflict(
                        "not_installed",
                        format!("{} could not be started: {e}", driver.program),
                    )
                })?;

            // Wait for the link and the code, then keep the child alive: it is the process that
            // completes the flow when the owner approves on another device.
            let lines = Arc::new(Mutex::new(Vec::new()));
            let mut readers = Vec::new();
            if let Some(out) = child.stdout.take() {
                readers.push(spawn_reader(out, lines.clone()));
            }
            if let Some(err) = child.stderr.take() {
                readers.push(spawn_reader(err, lines.clone()));
            }
            let deadline = Instant::now() + START_TIMEOUT;
            let (mut url, mut code, mut exited) = (None, None, false);
            loop {
                {
                    let printed = lines.lock().map(|l| l.clone()).unwrap_or_default();
                    url = url.or_else(|| first_url(&printed));
                    code = code.or_else(|| first_code(&printed));
                }
                if url.is_some() && code.is_some() {
                    break;
                }
                match child.try_wait() {
                    Ok(Some(_)) => {
                        exited = true;
                        break;
                    }
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(50))
                    }
                    _ => break,
                }
            }
            drop(readers);

            match (url.clone(), code.clone()) {
                (Some(url), code) => {
                    // A URL alone is a complete answer: the localhost-callback flow needs no code, and
                    // `codex_instructions` says so rather than inventing one. A flow nobody approves is
                    // reported by `status` after its window, never left pending for ever.
                    let instructions = codex_instructions(&url, code.as_deref());
                    let id = remember(driver, Some(url.clone()), code.clone(), instructions.clone(), Some(child), lines.clone());
                    let _ = exited;
                    Ok(Started { login_id: id, url: Some(url), code, instructions })
                }
                (None, _) => {
                    let printed = lines.lock().map(|l| l.clone()).unwrap_or_default();
                    // One line in the daemon log, so a build that prints nothing is diagnosable
                    // without guessing: how much it said, and the last thing it said (scrubbed).
                    eprintln!(
                        "harness/login: {} printed {} line(s) and no link; last: {:?}",
                        driver.program,
                        printed.len(),
                        printed.last().map(|line| credentials::redact(line, &[])).unwrap_or_default()
                    );
                    let _ = child.kill();
                    let _ = child.wait();
                    Err(LoginError::conflict(
                        "login_unavailable",
                        format!(
                            "{} printed no link or code: {HEADLESS_SENTENCE}",
                            driver.program
                        ),
                    ))
                }
            }
        }
        Login::ConfigFile => Err(LoginError::conflict(
            "no_login_route",
            format!("{} is signed in by editing a config file, and this host has no route for it", driver.display_name),
        )),
    }
}

fn remember(
    driver: &Driver,
    url: Option<String>,
    code: Option<String>,
    instructions: String,
    child: Option<Child>,
    lines: Arc<Mutex<Vec<String>>>,
) -> String {
    let id = new_id();
    let mut map = sessions().lock().unwrap();
    // One flow per driver: starting a second replaces the first, and the first child is killed so a
    // stale `codex login` cannot hold a port or a device code.
    if let Some(mut previous) = map.remove(driver.id) {
        if let Some(child) = previous.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    map.insert(
        driver.id.to_string(),
        Session {
            id: id.clone(),
            driver: driver.id.to_string(),
            url,
            code,
            instructions,
            detail: String::new(),
            lines,
            child,
            ready: false,
            started: Instant::now(),
        },
    );
    id
}

fn find_session<'a>(
    map: &'a mut HashMap<String, Session>,
    driver: &Driver,
    login_id: &str,
) -> Result<&'a mut Session, LoginError> {
    let session = map.get_mut(driver.id).ok_or_else(|| {
        LoginError::not_found(
            "unknown_login",
            format!("no login is in progress for {}, so that id is unknown", driver.display_name),
        )
    })?;
    if session.id != login_id {
        return Err(LoginError::not_found(
            "unknown_login",
            format!("no login with that id is in progress for {}", driver.display_name),
        ));
    }
    Ok(session)
}

/// `GET /v1/providers/{id}/login/{login_id}` — poll one flow. This is where a codex flow becomes
/// `ready`: the moment `auth.json` exists, the account it names is the answer.
pub fn status(dune_home: &Path, id: &str, login_id: &str, _path_env: Option<&OsStr>) -> Result<Status, LoginError> {
    let driver = driver(id)?;
    if signed_in(dune_home, driver) && sessions().lock().map(|map| !map.contains_key(driver.id)).unwrap_or(true) {
        return Ok(Status {
            state: "ready",
            account: account(dune_home, driver),
            detail: format!("{} is signed in on this host", driver.display_name),
        });
    }
    let mut map = sessions().lock().unwrap();
    let session = find_session(&mut map, driver, login_id)?;
    session.detail = String::new();
    {
        let printed = session.lines.lock().map(|l| l.clone()).unwrap_or_default();
        if session.url.is_none() {
            session.url = first_url(&printed);
        }
        if session.code.is_none() {
            session.code = first_code(&printed);
        }
    }
    if signed_in(dune_home, driver) {
        session.ready = true;
        if let Some(child) = session.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        return Ok(Status {
            state: "ready",
            account: account(dune_home, driver),
            detail: format!("{} is signed in on this host", driver.display_name),
        });
    }
    if session.ready {
        return Ok(Status {
            state: "ready",
            account: account(dune_home, driver),
            detail: format!("{} is signed in on this host", driver.display_name),
        });
    }
    // A pending flow that nobody approved is not pending for ever: after the window, say plainly that
    // it did not complete and how to finish instead.
    if session.started.elapsed() > LOGIN_WINDOW {
        if let Some(child) = session.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let detail = format!(
            "{} started a login and nothing approved it within fifteen minutes: {HEADLESS_SENTENCE}",
            driver.program
        );
        session.detail = detail.clone();
        return Ok(Status { state: "none", account: None, detail });
    }
    let exited = session
        .child
        .as_mut()
        .map(|child| matches!(child.try_wait(), Ok(Some(_))))
        .unwrap_or(false);
    if exited {
        let printed = session.lines.lock().map(|l| l.clone()).unwrap_or_default();
        let detail = if printed.iter().any(|line| !line.trim().is_empty()) {
            let said = printed
                .iter()
                .rev()
                .find(|line| !line.trim().is_empty())
                .map(|l| credentials::redact(l, &[]))
                .unwrap_or_default();
            format!(
                "the login process exited before it wrote a login, so sign in again or paste an API \
                 key instead ({}).",
                said.trim()
            )
        } else {
            "the login process exited before it wrote a login, so sign in again or paste an API key \
             instead."
                .to_string()
        };
        session.detail = detail.clone();
        return Ok(Status { state: "none", account: None, detail });
    }
    Ok(Status {
        state: "pending",
        account: None,
        detail: format!(
            "waiting for {} to write {}",
            driver.program,
            store_path(dune_home, driver).display()
        ),
    })
}

/// `POST /v1/providers/{id}/login/cancel` — stop the driver's flow and answer where it stopped. The
/// path names no login id: a driver has at most one flow, and cancelling "whatever is in progress" is
/// what a Cancel button in a panel means.
pub fn cancel(dune_home: &Path, id: &str) -> Result<Status, LoginError> {
    let driver = driver(id)?;
    let mut map = sessions().lock().unwrap();
    let Some(mut session) = map.remove(driver.id) else {
        return Err(LoginError::not_found(
            "unknown_login",
            format!("no login is in progress for {}.", driver.display_name),
        ));
    };
    if let Some(child) = session.child.as_mut() {
        let _ = child.kill();
        let _ = child.wait();
    }
    Ok(Status {
        state: if signed_in(dune_home, driver) { "ready" } else { "none" },
        account: account(dune_home, driver),
        detail: format!("the {} login was cancelled.", driver.display_name),
    })
}

/// The flow a driver has in flight, if any: `(url, code, instructions)`.
pub fn pending(driver: &Driver) -> Option<(Option<String>, Option<String>, String)> {
    let map = sessions().lock().ok()?;
    let session = map.get(driver.id)?;
    Some((session.url.clone(), session.code.clone(), session.instructions.clone()))
}

// ---------------------------------------------------------------------------------------------
// Writing and clearing one provider's key
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct KeyWrite {
    pub driver: String,
    pub provider: String,
    pub mask: String,
    pub stored: bool,
    pub path: String,
}

/// `PUT /v1/providers/{id}/providers/{provider}` — write one key where that CLI reads it.
pub fn set_key(
    dune_home: &Path,
    id: &str,
    provider: &str,
    key: &str,
    path_env: Option<&OsStr>,
) -> Result<KeyWrite, LoginError> {
    let driver = driver(id)?;
    let provider = provider.trim().to_lowercase();
    let key = key.trim();
    if !credentials::valid_provider(&provider) {
        return Err(LoginError::unprocessable(
            "invalid_provider",
            "a provider id is lower-case letters, digits, `-` and `_`, at most 64 characters",
        ));
    }
    if key.len() < 8 || key.len() > credentials::MAX_KEY_BYTES {
        return Err(LoginError::unprocessable(
            "invalid_key",
            "a key is at least 8 characters and at most 16 KiB",
        ));
    }
    if key.contains('\n') || key.contains('\r') || key.contains('\0') {
        return Err(LoginError::unprocessable("invalid_key", "a key cannot contain a newline"));
    }
    if !driver.picker.is_empty() && !driver.picker.iter().any(|p| p.id == provider) {
        let known: Vec<&str> = driver.picker.iter().map(|p| p.id).collect();
        return Err(LoginError::unprocessable(
            "unknown_provider",
            format!("{} has no provider `{}` (known: {})", driver.display_name, provider, known.join(", ")),
        ));
    }

    std::fs::create_dir_all(driver_home(dune_home, driver)).map_err(|e| {
        LoginError::new(500, "write_failed", format!("{}: {e}", driver_home(dune_home, driver).display()))
    })?;

    match driver.key_sink {
        KeySink::AuthJson => {
            let entry = credentials::set(dune_home, driver.id, &provider, key, None, true).map_err(|e| {
                LoginError::new(e.status, e.code, e.message)
            })?;
            upsert_index(dune_home, driver, &provider, &entry.mask)?;
            Ok(KeyWrite {
                driver: driver.id.to_string(),
                provider,
                mask: entry.mask,
                stored: true,
                path: store_path(dune_home, driver).to_string_lossy().to_string(),
            })
        }
        KeySink::CodexAuth => {
            let path = store_path(dune_home, driver);
            let mut object = read_json_object(&path).unwrap_or_default();
            if object.get("tokens").map(|t| !t.is_null()).unwrap_or(false) {
                return Err(LoginError::conflict(
                    "chatgpt_session_present",
                    "Codex is signed in with a ChatGPT account, so an API key would replace that \
                     session — sign out of Codex first if you want key auth.",
                ));
            }
            object.insert("OPENAI_API_KEY".to_string(), json!(key));
            let text = serde_json::to_string_pretty(&Value::Object(object))
                .map_err(|e| LoginError::new(500, "write_failed", e.to_string()))?;
            write_private(&path, &text).map_err(|e| {
                LoginError::new(500, "write_failed", format!("{}: {e}", path.display()))
            })?;
            let mask = credentials::mask(key);
            upsert_index(dune_home, driver, &provider, &mask)?;
            let _ = credentials::link_all(dune_home, driver);
            Ok(KeyWrite {
                driver: driver.id.to_string(),
                provider,
                mask,
                stored: true,
                path: path.to_string_lossy().to_string(),
            })
        }
        // DSH's credential file is a flat YAML map of variable → secret, so the provider row is
        // resolved to the one variable the table names for it.
        KeySink::CredentialsYaml => {
            let entry = credentials::set(dune_home, driver.id, &provider, key, None, true)
                .map_err(|e| LoginError::new(e.status, e.code, e.message))?;
            upsert_index(dune_home, driver, &provider, &entry.mask)?;
            let _ = credentials::link_all(dune_home, driver);
            Ok(KeyWrite {
                driver: driver.id.to_string(),
                provider,
                mask: entry.mask,
                stored: true,
                path: store_path(dune_home, driver).to_string_lossy().to_string(),
            })
        }
        KeySink::CliImport => {
            let (installed, _) = install_state(driver, path_env);
            if !installed {
                return Err(LoginError::conflict(
                    "not_installed",
                    format!(
                        "{} is not installed on this host, so there is no store to write a key into",
                        driver.program
                    ),
                ));
            }
            // omp's own importer: it parses this on stdin and encrypts it into `agent.db` with its
            // master key. The host never touches the database.
            let payload = json!({
                "version": 1,
                "credentials": [{
                    "provider": provider,
                    "credential": {"type": "api_key", "key": key},
                }],
            })
            .to_string();
            let home = driver_home(dune_home, driver);
            let env = login_env(driver, &home, path_env);
            let run = run_capture(
                &driver.program,
                &["auth".to_string(), "import".to_string(), "-".to_string()],
                &env,
                Some(&payload),
                Duration::from_secs(15),
            )
            .ok_or_else(|| {
                LoginError::conflict(
                    "not_installed",
                    format!("{} could not be started to import the key", driver.program),
                )
            })?;
            if !run.ok {
                let said = run
                    .lines
                    .iter()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .map(|line| credentials::redact(line, &[key.to_string()]))
                    .unwrap_or_else(|| "no reason was printed".to_string());
                return Err(LoginError::new(
                    502,
                    "import_failed",
                    format!("{} refused the key: {}", driver.program, said.trim()),
                ));
            }
            let mask = credentials::mask(key);
            upsert_index(dune_home, driver, &provider, &mask)?;
            let _ = credentials::link_all(dune_home, driver);
            Ok(KeyWrite {
                driver: driver.id.to_string(),
                provider,
                mask,
                stored: true,
                path: store_path(dune_home, driver).to_string_lossy().to_string(),
            })
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct KeyDelete {
    pub driver: String,
    pub provider: String,
    pub deleted: bool,
    pub cleared: usize,
}

/// `DELETE /v1/providers/{id}/providers/{provider}` — clear one key.
pub fn delete_key(dune_home: &Path, id: &str, provider: &str) -> Result<KeyDelete, LoginError> {
    let driver = driver(id)?;
    let provider = provider.trim().to_lowercase();
    if !credentials::valid_provider(&provider) {
        return Err(LoginError::unprocessable(
            "invalid_provider",
            "a provider id is lower-case letters, digits, `-` and `_`, at most 64 characters",
        ));
    }
    match driver.key_sink {
        KeySink::AuthJson => {
            let removed = credentials::remove(dune_home, driver.id, Some(&provider))
                .map_err(|e| LoginError::new(e.status, e.code, e.message))?;
            if removed == 0 {
                return Err(LoginError::not_found(
                    "unknown_provider",
                    format!("{} holds no key for `{provider}`", driver.display_name),
                ));
            }
            let rows: Vec<KeyRow> = read_index(dune_home, driver)
                .into_iter()
                .filter(|row| row.provider != provider)
                .collect();
            write_index(dune_home, driver, &rows)?;
            Ok(KeyDelete { driver: driver.id.to_string(), provider, deleted: true, cleared: removed })
        }
        KeySink::CodexAuth => {
            let path = store_path(dune_home, driver);
            let mut object = read_json_object(&path).ok_or_else(|| {
                LoginError::not_found("unknown_provider", "Codex holds no API key on this host")
            })?;
            if object.remove("OPENAI_API_KEY").is_none() {
                return Err(LoginError::not_found(
                    "unknown_provider",
                    "Codex holds no API key on this host (its ChatGPT login is not a key)",
                ));
            }
            if object.is_empty() {
                let _ = std::fs::remove_file(&path);
            } else {
                let text = serde_json::to_string_pretty(&Value::Object(object))
                    .map_err(|e| LoginError::new(500, "write_failed", e.to_string()))?;
                write_private(&path, &text).map_err(|e| {
                    LoginError::new(500, "write_failed", format!("{}: {e}", path.display()))
                })?;
            }
            let rows: Vec<KeyRow> = read_index(dune_home, driver)
                .into_iter()
                .filter(|row| row.provider != provider)
                .collect();
            write_index(dune_home, driver, &rows)?;
            Ok(KeyDelete { driver: driver.id.to_string(), provider, deleted: true, cleared: 1 })
        }
        // DSH's file is a flat map, so one provider can be cleared without touching the others.
        KeySink::CredentialsYaml => {
            let removed = credentials::remove(dune_home, driver.id, Some(&provider))
                .map_err(|e| LoginError::new(e.status, e.code, e.message))?;
            if removed == 0 {
                return Err(LoginError::not_found(
                    "unknown_provider",
                    format!("{} holds no key for `{provider}`", driver.display_name),
                ));
            }
            let rows: Vec<KeyRow> = read_index(dune_home, driver)
                .into_iter()
                .filter(|row| row.provider != provider)
                .collect();
            write_index(dune_home, driver, &rows)?;
            Ok(KeyDelete { driver: driver.id.to_string(), provider, deleted: true, cleared: removed })
        }
        KeySink::CliImport => {
            let rows = read_index(dune_home, driver);
            if !rows.iter().any(|row| row.provider == provider) {
                return Err(LoginError::not_found(
                    "unknown_provider",
                    format!("{} holds no key for `{provider}`", driver.display_name),
                ));
            }
            if rows.len() > 1 {
                return Err(LoginError::conflict(
                    "no_per_provider_delete",
                    "omp's store has no per-provider delete, so clear every key for omp by removing \
                     its agent.db — or sign out inside omp.",
                ));
            }
            let path = store_path(dune_home, driver);
            let _ = std::fs::remove_file(&path);
            write_index(dune_home, driver, &[])?;
            Ok(KeyDelete { driver: driver.id.to_string(), provider, deleted: true, cleared: 1 })
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The panel's row, and the turn gate
// ---------------------------------------------------------------------------------------------

/// One driver as `GET /v1/providers` draws it: identity, install, transport, and its login.
pub fn view(dune_home: &Path, driver: &Driver, path_env: Option<&OsStr>) -> Value {
    let (installed, version) = install_state(driver, path_env);
    let rows = keys(dune_home, driver);
    let pending = pending(driver);
    let state = if pending.is_some() && !signed_in(dune_home, driver) {
        "pending"
    } else if signed_in(dune_home, driver) {
        "ready"
    } else {
        "none"
    };
    let providers: Vec<Value> = driver
        .picker
        .iter()
        .map(|entry| {
            json!({
                "id": entry.id,
                "label": entry.label,
                "has_key": rows.iter().any(|row| row.provider == entry.id),
            })
        })
        .collect();
    let instructions = match driver.login {
        Login::ChatGpt { .. } => format!(
            "Start the login and open the link it prints, entering the code when it gives one — this \
             host is signed in as soon as {} exists.",
            store_path(dune_home, driver).display()
        ),
        Login::ProviderPicker => format!(
            "Choose a provider and paste its API key; it is written to {} with mode 0600 and only \
             ever answered as a mask.",
            store_path(dune_home, driver).display()
        ),
        Login::ConfigFile => format!(
            "{} is signed in by editing {}.",
            driver.display_name,
            driver.config_path(&driver_home(dune_home, driver)).display()
        ),
    };
    let setup = match driver.login {
        Login::ProviderPicker => json!({
            "kind": driver.login.kind(),
            "url": null,
            "code": null,
            "instructions": instructions,
            "providers": providers,
        }),
        _ => json!({
            "kind": driver.login.kind(),
            "url": pending.as_ref().and_then(|p| p.0.clone()),
            "code": pending.as_ref().and_then(|p| p.1.clone()),
            "instructions": instructions,
        }),
    };
    json!({
        "id": driver.id,
        "label": driver.display_name,
        "installed": installed,
        "version": version.map(|v| version_of_line(&v)),
        "transport": driver.transport(),
        "acp_installed": driver.acp_installed(path_env),
        "login": {
            "state": state,
            "account": account(dune_home, driver),
            "setup": setup,
        },
    })
}

/// The sentence a first turn gets when its harness has no login (or no adapter to run it). One
/// sentence, naming what is missing and where to fix it — never a CLI's own stderr.
pub fn turn_refusal(dune_home: &Path, bot: &str, driver: &Driver, path_env: Option<&OsStr>) -> Option<String> {
    let (installed, _) = install_state(driver, path_env);
    if !installed {
        return None;
    }
    if !driver.acp_installed(path_env) {
        return driver.missing_acp_install();
    }
    if signed_in(dune_home, driver) {
        return None;
    }
    Some(format!(
        "`{bot}` runs {}, which has no login on this host — sign it in from the Providers panel and \
         send the message again.",
        driver.display_name
    ))
}

// ---------------------------------------------------------------------------------------------
// JSON Web Token: the one claim Codex's auth.json carries that a person recognises
// ---------------------------------------------------------------------------------------------

/// The `email` claim from an id token's payload, when it has one. Deliberately tolerant: a token that
/// does not decode is simply no account, never an error.
pub fn jwt_email(token: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    let bytes = b64url(payload)?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    if let Some(email) = value.get("email").and_then(Value::as_str) {
        return Some(email.to_string());
    }
    value
        .get("https://api.openai.com/auth")
        .and_then(|auth| auth.get("chatgpt_account_id"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn b64url(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------------------------
// The write body
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct KeyBody {
    #[serde(default)]
    pub key: String,
    /// Accepted and ignored: a provider's label lives in the picker, not in the file.
    #[serde(default)]
    pub label: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A login flow lives in one process-global map keyed by driver, because the daemon serves one
    /// home and a driver has at most one flow in flight. Two tests here start an `opencode` flow in
    /// two different scratch homes, so whichever starts second replaces the first and the other's
    /// `status`/`cancel` answers `unknown_login` — a property of running many homes in one test
    /// binary, not of the host. They take this lock so the pair cannot interleave.
    static LOGIN_FLOW_GUARD: Mutex<()> = Mutex::new(());

    fn flow_guard() -> std::sync::MutexGuard<'static, ()> {
        LOGIN_FLOW_GUARD.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn scratch(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("duned-login-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    #[test]
    fn a_url_wrapped_in_colour_codes_is_still_a_url() {
        // The bytes codex 0.172 actually prints: the link and the code are colour-coded even when
        // stdout is a pipe.
        let raw = "   \u{1b}[94mhttps://auth.openai.com/codex/device\u{1b}[0m";
        let code = "   \u{1b}[94mDCUT-WGX9R\u{1b}[0m";
        let lines: Vec<String> = [raw, code].iter().map(|line| strip_ansi(line)).collect();
        assert_eq!(first_url(&lines).as_deref(), Some("https://auth.openai.com/codex/device"));
        assert_eq!(first_code(&lines).as_deref(), Some("DCUT-WGX9R"));
        // A hyperlink (OSC 8) carries its URL in the escape; stripping must not glue it to the text.
        let linked = "\u{1b}]8;;https://example.test\u{7}click\u{1b}]8;;\u{7}";
        assert_eq!(strip_ansi(linked), "click");
    }

    #[test]
    fn a_url_and_a_device_code_are_read_from_what_a_child_prints() {
        let lines = vec![
            "Starting device authorization...".to_string(),
            "Open https://chatgpt.com/auth/device and enter code: WDJB-MJHT".to_string(),
        ];
        assert_eq!(first_url(&lines).as_deref(), Some("https://chatgpt.com/auth/device"));
        assert_eq!(first_code(&lines).as_deref(), Some("WDJB-MJHT"));

        // A version string or a path must never be offered as a code.
        let noise = vec!["codex-cli 0.172.0".to_string(), "/usr/local/bin/codex-acp".to_string()];
        assert_eq!(first_code(&noise), None);
        assert_eq!(first_url(&noise), None);
    }

    #[test]
    fn the_codex_account_comes_from_its_auth_file() {
        // {"tokens":{"id_token":"…"}}, with an unsigned payload carrying the email.
        let payload = b64url_encode(br#"{"email":"owner@example.com"}"#);
        let auth = json!({"tokens": {"id_token": format!("header.{payload}.sig")}});
        let dir = scratch("codex-account");
        let driver = drivers::find("codex").expect("codex");
        write_private(&store_path(&dir, driver), &auth.to_string()).expect("auth");
        assert_eq!(account(&dir, driver).as_deref(), Some("owner@example.com"));
        assert!(signed_in(&dir, driver));

        let key = json!({"OPENAI_API_KEY": "sk-proj-abcdefghijklmnop"});
        write_private(&store_path(&dir, driver), &key.to_string()).expect("auth");
        assert_eq!(account(&dir, driver).as_deref(), Some("API key"));
    }

    fn b64url_encode(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
            out.push(ALPHABET[(n >> 18) as usize & 63] as char);
            out.push(ALPHABET[(n >> 12) as usize & 63] as char);
            if chunk.len() > 1 {
                out.push(ALPHABET[(n >> 6) as usize & 63] as char);
            }
            if chunk.len() > 2 {
                out.push(ALPHABET[n as usize & 63] as char);
            }
        }
        out
    }

    #[test]
    fn an_opencode_key_is_written_0600_and_answered_as_a_mask() {
        let dir = scratch("opencode-key");
        let written = set_key(&dir, "opencode", "anthropic", "sk-ant-api03-abcdefgh", None).expect("write");
        assert_eq!(written.provider, "anthropic");
        assert_ne!(written.mask, "sk-ant-api03-abcdefgh", "the mask must not be the key");
        assert!(!written.mask.contains("abcdefgh"), "the mask must not carry the key");
        let path = written.path.clone();
        assert_eq!(mode_of(Path::new(&path)), 0o600);
        let text = std::fs::read_to_string(&path).expect("file");
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["anthropic"]["type"], "api");
        assert_eq!(value["anthropic"]["key"], "sk-ant-api03-abcdefgh");

        let deleted = delete_key(&dir, "opencode", "anthropic").expect("delete");
        assert!(deleted.deleted);
        assert!(!Path::new(&path).exists());
        // A second delete is a 404, not a silent success.
        let again = delete_key(&dir, "opencode", "anthropic").expect_err("nothing left");
        assert_eq!(again.status, 404);
    }

    #[test]
    fn a_codex_key_lands_in_its_auth_json_and_a_chatgpt_session_is_left_alone() {
        let dir = scratch("codex-key");
        let written = set_key(&dir, "codex", "openai", "sk-proj-abcdefghijkl", None).expect("write");
        assert_eq!(written.provider, "openai");
        assert_eq!(mode_of(Path::new(&written.path)), 0o600);
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&written.path).expect("file")).expect("json");
        assert_eq!(value["OPENAI_API_KEY"], "sk-proj-abcdefghijkl");

        // A ChatGPT session in the same file is not something a key may quietly replace.
        let driver = drivers::find("codex").expect("codex");
        write_private(&store_path(&dir, driver), &json!({"tokens": {"access_token": "t"}}).to_string())
            .expect("auth");
        let refused = set_key(&dir, "codex", "openai", "sk-proj-zzzzzzzzzzzz", None).expect_err("refused");
        assert_eq!(refused.status, 409);
        assert!(refused.message.contains("ChatGPT"), "{}", refused.message);
    }

    #[test]
    fn an_unknown_driver_or_provider_is_refused_in_one_sentence() {
        let dir = scratch("refusals");
        let unknown = set_key(&dir, "aider", "anthropic", "sk-ant-abcdefgh", None).expect_err("no driver");
        assert_eq!(unknown.status, 422);
        assert!(unknown.message.contains("opencode, omp, codex"), "{}", unknown.message);

        let bad = set_key(&dir, "opencode", "Not A Provider", "sk-ant-abcdefgh", None).expect_err("bad slug");
        assert_eq!(bad.status, 422);

        let wrong = set_key(&dir, "codex", "anthropic", "sk-ant-abcdefgh", None).expect_err("codex has one");
        assert_eq!(wrong.status, 422);
        assert!(wrong.message.contains("openai"), "{}", wrong.message);
    }

    #[test]
    fn a_picker_login_is_pending_until_a_key_is_written() {
        let _flow = flow_guard();
        let dir = scratch("picker-login");
        let started = start(&dir, "opencode", None).expect("start");
        assert!(!started.login_id.is_empty());
        assert!(started.url.is_none());
        assert!(started.instructions.contains("0600"), "{}", started.instructions);
        let status = status_quiet(&dir, "opencode", &started.login_id);
        assert_eq!(status.state, "pending");
        set_key(&dir, "opencode", "openai", "sk-proj-abcdefghij", None).expect("write");
        let after = status_quiet(&dir, "opencode", &started.login_id);
        assert_eq!(after.state, "ready");
        assert_eq!(after.account.as_deref(), Some("openai"));
        cancel(&dir, "opencode").expect("cancel");
    }

    fn status_quiet(dune_home: &Path, id: &str, login_id: &str) -> Status {
        status(dune_home, id, login_id, None).expect("status")
    }

    #[test]
    fn an_unknown_login_id_is_a_404_for_that_driver() {
        let _flow = flow_guard();
        let dir = scratch("unknown-login");
        let started = start(&dir, "opencode", None).expect("start");
        let wrong = status(&dir, "opencode", "lgn_deadbeef", None).expect_err("unknown id");
        assert_eq!(wrong.status, 404);
        // …and a codex id does not answer for opencode's flow.
        let crossed = status(&dir, "codex", &started.login_id, None).expect_err("wrong driver");
        assert_eq!(crossed.status, 404);
    }

    #[test]
    fn a_link_without_a_code_is_answered_as_a_link_and_says_so() {
        // The device flow: a link and a code, one instruction.
        let both = codex_instructions("https://chatgpt.example/device", Some("WDJB-MJHT"));
        assert!(both.contains("enter the code"), "{both}");
        assert!(!both.contains("API key"), "{both}");
        // The localhost-callback flow: a link and no code. The instruction must say no code is needed
        // and name the one thing that can go wrong on a headless host, without inventing a code.
        let link_only = codex_instructions("http://localhost:1455/auth/callback?state=x", None);
        assert!(link_only.contains("no code"), "{link_only}");
        assert!(link_only.contains("1455"), "{link_only}");
        let remote = codex_instructions("https://chatgpt.example/auth", None);
        assert!(remote.contains("no code"), "{remote}");
        assert!(!remote.contains("1455"), "{remote}");
    }

    #[test]
    fn the_headless_sentence_is_one_sentence_and_names_the_way_out() {
        assert!(HEADLESS_SENTENCE.ends_with('.'), "{HEADLESS_SENTENCE}");
        assert!(!HEADLESS_SENTENCE.contains(". "), "one sentence: {HEADLESS_SENTENCE}");
        assert!(HEADLESS_SENTENCE.contains("API key"), "{HEADLESS_SENTENCE}");
        assert!(HEADLESS_SENTENCE.contains("device login"), "{HEADLESS_SENTENCE}");
    }

    #[test]
    fn a_turn_on_an_unsigned_harness_is_refused_in_one_sentence() {
        let dir = scratch("gate");
        let driver = drivers::find("opencode").expect("opencode");
        // Not installed here, so the gate defers to the spawn path instead of guessing.
        let refusal = turn_refusal(&dir, "aria", driver, Some(OsStr::new("/nonexistent")));
        assert!(refusal.is_none());

        let path = std::env::var_os("PATH");
        let installed = crate::bot_admin::program_installed(driver.program, path.as_deref());
        if installed && !signed_in(&dir, driver) {
            let sentence = turn_refusal(&dir, "aria", driver, path.as_deref()).expect("refused");
            assert_eq!(sentence.matches('.').count(), 1, "one sentence: {sentence}");
            assert!(sentence.contains("no login"), "{sentence}");
        }
    }

    #[test]
    fn the_version_line_is_the_version_not_the_program() {
        assert_eq!(version_of_line("codex-cli 0.172.0"), "0.172.0");
        // The three shapes the CLIs really print, all reduced to the number.
        assert_eq!(version_of_line("omp/19.4.0"), "19.4.0");
        assert_eq!(version_of_line("opencode v2.4.3"), "2.4.3");
        assert_eq!(version_of_line("2.4.3"), "2.4.3");
        // A line with no number is still shown as the CLI printed it.
        assert_eq!(version_of_line("nightly"), "nightly");
    }

    #[test]
    fn codex_config_keeps_the_login_in_the_file_store() {
        let dir = scratch("codex-config");
        let path = ensure_codex_config(&dir).expect("config");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("cli_auth_credentials_store = \"file\""), "{text}");
        // A file that already chooses a store is left exactly as it is.
        write_private(&path, "cli_auth_credentials_store = \"ephemeral\"\n").expect("write");
        ensure_codex_config(&dir).expect("config");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "cli_auth_credentials_store = \"ephemeral\"\n"
        );
    }
}
