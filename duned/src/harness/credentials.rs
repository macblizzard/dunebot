//! Host-level provider credentials: **one login per driver**, typed in the app, read by the CLI.
//!
//! A harness bot cannot answer until its CLI has a provider credential, and the only way to give it
//! one used to be `opencode auth login` in a shell on the host — a container the owner may never
//! open, and a secret typed where a shell history, a `ps` line or a chat message could catch it.
//! So the daemon owns the file instead:
//!
//! ```text
//! $DUNE_HOME/harness/opencode/auth.json                 0600, the shape `opencode` itself reads
//! $DUNE_HOME/harness/opencode/meta.json                 0600, labels and set-times (never a value)
//! $DUNE_HOME/bots/BOT/harness/.local/share/opencode/auth.json  → symlink to the file above
//! ```
//!
//! ## One credential, every bot
//!
//! The login is **host-global and per driver**: `opencode` has one API login on this machine, and
//! every bot that runs `opencode` uses it. There is no per-bot copy and no per-bot override
//! ([`link`] points each bot's own path at the one file; a turn reads the same bytes as every other
//! bot). That is what makes it enterable once, from a phone, on a host nobody shells into.
//!
//! The file is exactly the shape the CLI writes for itself — a top-level object keyed by provider
//! id, each value `{"type":"api","key":"…"}` — so nothing about how opencode reads a login changes.
//! Our own bookkeeping (a label, when it was set) lives beside it in `meta.json`, so a field
//! opencode does not know can never make its parser reject the login.
//!
//! ## The rules, and where each is enforced
//!
//! * **The value never leaves this module.** [`set`] takes it and writes it; [`Entry`], [`Report`]
//!   and every route answer carry a [`mask`] and nothing else. A public type here has no field a key
//!   could travel in — the same construction `audit::Event` uses.
//! * **A write is atomic and private**: temp file created `0600` (not `chmod`ed afterwards), fsynced,
//!   renamed over the target, so a driver reading mid-write sees the old file or the new one, and no
//!   version of the file was ever world-readable.
//! * **A second provider does not disturb the first**, and **re-setting the provider that is already
//!   there is refused** unless the caller says `replace: true`: silently overwriting the only working
//!   login on the host is the one mistake this route must not make by default.
//! * **An unparsable file is never rewritten.** If `auth.json` is not a JSON object the write is
//!   refused and the file is left exactly as it is — it may be the only copy of a login.
//! * **The audit line names the driver and the provider, never a character of the key**
//!   (`harness.credential_set` / `harness.credential_removed`).
//! * **A refusal never echoes the body**: every message is built from the *names* that were wrong.
//!
//! ## Verification
//!
//! A write is followed by [`verify`], which starts the driver with the credential in place and
//! speaks the same ACP `initialize` handshake `duned harness probe` uses. That answers "did the CLI
//! accept this login well enough to run" and nothing more: it creates no session and sends no prompt,
//! so it cannot prove the *provider* will accept the key — only a turn can. The report says which of
//! the two happened instead of pretending they are the same thing, and the driver's own words are
//! scrubbed of anything that appears in the stored file before they are returned.

use crate::harness::acp;
use crate::harness::drivers::{self, Driver};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The file each CLI reads a login from, inside the driver's host-level harness directory.
pub const AUTH_FILE: &str = "auth.json";
/// Labels and set-times. Never a value.
pub const META_FILE: &str = "meta.json";
/// `$DUNE_HOME/harness` — one directory per driver, not per bot.
pub const HOST_DIR: &str = "harness";

/// How long the post-write check may take. Long enough for a cold CLI start on a small box, short
/// enough that a save in the app is still a save and not a hang.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
/// A real API key is well under this; a pasted PEM or a whole config file is not a credential.
pub const MAX_KEY_BYTES: usize = 16 * 1024;
/// Provider ids are short slugs (`anthropic`, `github-copilot`, `openai-compatible`).
pub const MAX_PROVIDER_CHARS: usize = 64;
/// A label is a line a person reads in a list.
pub const MAX_LABEL_BYTES: usize = 120;
/// The mask's fixed part. Four characters is not enough of a key to be worth anything, and it is what
/// lets an owner tell two logins apart at a glance.
pub const MASK_FIXED: &str = "••••";
/// A key shorter than this is masked whole: showing "the last four of `abc123`" would show the key.
const MASK_TAIL_MIN: usize = 12;
/// Secrets at least this long are scrubbed by substring; shorter ones only as a whole word, because
/// replacing a three-character fragment would destroy the message rather than the secret.
const REDACT_SUBSTRING_MIN: usize = 8;

// ---------------------------------------------------------------------------------------------
// The value types that leave this module: none of them can hold a key.
// ---------------------------------------------------------------------------------------------

/// One configured provider, as a caller sees it: an id, a label, a mask, when it was set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// `••••` plus the last four characters, or `••••` alone for a short key.
    pub mask: String,
    /// The `type` the driver's own file records (`api`, `oauth`, …), not a value.
    pub kind: String,
    /// Seconds since the epoch, from `meta.json`; absent for an entry the owner set by shell before
    /// these routes existed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<f64>,
}

/// What the driver's own check said after a write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// The check actually ran (the CLI is installed and was started).
    pub ran: bool,
    /// The CLI accepted the login: it started and answered the ACP handshake.
    pub ok: bool,
    /// The driver's own words, scrubbed of anything the stored file holds.
    pub message: String,
}

/// The answer to a write: what was stored, what the driver said about it.
///
/// `stored` and `configured` are deliberately separate facts. A credential can be **stored** on a
/// host where the CLI is not installed yet (an operator may set it before the build lands), and a
/// stored credential can be one the CLI **rejects**. Collapsing the two would make the app say
/// "saved and accepted" about a login nobody accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub driver: String,
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub mask: String,
    pub stored: bool,
    /// The CLI is on `PATH` for this host.
    pub installed: bool,
    /// The CLI accepted it (equal to `check.ok`; stated at the top level because it is the one fact
    /// a save screen shows).
    pub configured: bool,
    pub message: String,
    pub check: Check,
    /// Where the file is. Not a secret, and the operator's next question.
    pub path: String,
}

/// One driver, as the list route draws it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DriverView {
    pub driver: String,
    pub display_name: String,
    /// The CLI is on `PATH` **and answers its version**. A path that cannot say what it is fails a
    /// turn later with a worse error, so it does not count as an install here.
    pub installed: bool,
    /// The driver has a credential file this host can write at all.
    pub supported: bool,
    /// Whether this driver queues a second prompt mid-turn — `Capabilities::session_steer`. It says
    /// **where** a mid-turn message goes, not whether one may be sent: a driver with `false` still
    /// takes it, on the host's queue, as the next turn in the same conversation. So this flag is for
    /// a client that wants to say "sent into the turn" or "waiting behind it" — never a reason to
    /// disable the composer or offer cancel-and-send in place of sending.
    pub steer: bool,
    /// The real path the driver reads a login from: its credential file when this host writes one,
    /// else its agent directory's config file. Never a path nothing reads.
    pub path: String,
    pub providers: Vec<Entry>,
    /// What this driver reads, structurally: paths and variable names, presence only.
    pub auth: AuthFacts,
    /// The same facts as sentences a panel prints, built once here so the web page and both apps
    /// cannot describe the same driver differently.
    pub lines: Vec<String>,
}

/// One file the driver reads a login (or a key) from, and whether it is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathFact {
    /// What the file is for (`config`, `credentials`), which is what a sentence calls it.
    pub label: String,
    pub path: String,
    pub present: bool,
}

/// One provider environment variable, by name, presence only. A value here would be a secret on a
/// web page; there is deliberately no field it could travel in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvFact {
    pub name: String,
    pub present: bool,
}

/// How one driver takes a provider credential.
///
/// Two shapes exist and the difference is not cosmetic: `json-file` is a login **this host writes**
/// (one owner-only file per driver, linked into every bot), and `agent-store` is a login the CLI
/// writes **itself** into its own agent directory — where writing from here would mean inventing a
/// schema. The panel can offer a form for the first and only a command for the second.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthFacts {
    /// `json-file` or `agent-store`.
    pub kind: String,
    /// The documented command a person runs on the host, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    pub files: Vec<PathFact>,
    pub env: Vec<EnvFact>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl CredentialError {
    fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into() }
    }

    fn unprocessable(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(422, code, message)
    }

    fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(404, code, message)
    }
}

impl std::fmt::Display for CredentialError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for CredentialError {}

// ---------------------------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------------------------

/// `$DUNE_HOME/harness` — the host's harness directory, parent of one folder per driver.
pub fn host_dir(dune_home: &Path) -> PathBuf {
    dune_home.join(HOST_DIR)
}

/// `$DUNE_HOME/harness/<driver>` — the host-level home for one driver's login.
pub fn driver_dir(dune_home: &Path, driver_id: &str) -> PathBuf {
    host_dir(dune_home).join(driver_id)
}

/// `$DUNE_HOME/harness/<driver>/auth.json` — **the** credential file for that driver, in the shape
/// the CLI reads. The one and only copy on the host.
///
/// A driver whose login is a CLI-owned store names its store file instead (`omp` keeps
/// `agent.db` there and reads it through `PI_CODING_AGENT_DIR`), so the one file per driver is still
/// one path, and [`link`] can point every bot at it.
pub fn credentials_path(dune_home: &Path, driver_id: &str) -> PathBuf {
    let name = match drivers::find(driver_id).map(|d| d.key_sink) {
        Some(drivers::KeySink::CliImport) => "agent.db",
        // DSH reads a flat YAML mapping, named the way its own Settings card writes it.
        Some(drivers::KeySink::CredentialsYaml) => ".credentials.yaml",
        _ => AUTH_FILE,
    };
    driver_dir(dune_home, driver_id).join(name)
}

fn meta_path(dune_home: &Path, driver_id: &str) -> PathBuf {
    driver_dir(dune_home, driver_id).join(META_FILE)
}

/// The driver this id names, or a 422 that lists the ones that exist.
pub fn driver(id: &str) -> Result<&'static Driver, CredentialError> {
    drivers::find(id.trim()).ok_or_else(|| {
        // The id is **not** echoed: this value comes from a URL segment or a body, and a key pasted
        // into the wrong field must not be read back to its sender. The list is the useful part.
        CredentialError::unprocessable(
            "unknown_driver",
            format!(
                "that is not a harness this host knows (known: {}); the login is per driver, so a \
                 typo would write to a CLI nothing runs",
                drivers::ids().join(", ")
            ),
        )
    })
}

/// A driver with a credential file the daemon knows how to write, or a 422 saying it has none.
///
/// A driver whose login is a CLI-owned store (`omp`'s encrypted `agent.db`, Codex's `auth.json`
/// shape) is refused here: this writer produces opencode's `{provider:{type,key}}` document, and
/// writing that into another CLI's store would either be ignored or corrupt it. Those write through
/// `harness::login`, which uses the CLI's own importer.
fn writable_driver(id: &str) -> Result<&'static Driver, CredentialError> {
    let driver = driver(id)?;
    if driver.auth_file.is_none() {
        // A store-backed driver still has a login path — it just is not a file this host writes.
        let message = match driver.store {
            Some(store) => format!(
                "`{}` keeps its provider logins in its own agent directory ({}), not in a file this \
                 host writes; run `{}` on the host, or set a provider environment variable",
                driver.id,
                store.store_file,
                store.login.replace("{provider}", "<provider>")
            ),
            None => format!(
                "`{}` does not read a credential file this host knows about, so there is nowhere to \
                 put a login; configure it with its own CLI",
                driver.id
            ),
        };
        return Err(CredentialError::unprocessable("no_credential_file", message));
    }
    if driver.key_sink != drivers::KeySink::AuthJson
        && driver.key_sink != drivers::KeySink::CredentialsYaml
    {
        return Err(CredentialError::unprocessable(
            "use_provider_route",
            format!(
                "`{}` keeps its login in its own store, so a key for it is written through \
                 `PUT /v1/providers/{}/providers/{{provider}}` rather than here",
                driver.id, driver.id
            ),
        ));
    }
    Ok(driver)
}

// ---------------------------------------------------------------------------------------------
// Validation — every message names the field, never the value
// ---------------------------------------------------------------------------------------------

/// A provider id is a slug: it becomes a JSON key in the driver's file and a path segment in a route.
pub fn valid_provider(id: &str) -> bool {
    let bytes = id.as_bytes();
    let Some(first) = bytes.first() else { return false };
    if bytes.len() > MAX_PROVIDER_CHARS {
        return false;
    }
    if !(first.is_ascii_alphanumeric()) {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'))
}

fn check_provider(provider: &str) -> Result<(), CredentialError> {
    let provider = provider.trim();
    if valid_provider(provider) {
        return Ok(());
    }
    if provider.is_empty() {
        return Err(CredentialError::unprocessable(
            "invalid_provider",
            "`provider` is required: the provider id the CLI knows, e.g. `anthropic`",
        ));
    }
    // Not echoed, for the same reason the driver id is not: the field is where a key ends up when
    // someone pastes into the wrong box, and a refusal must never read a secret back.
    Err(CredentialError::unprocessable(
        "invalid_provider",
        format!(
            "`provider` must be a provider id — lowercase letters, digits, `-`, `_` and `.`, at most \
             {MAX_PROVIDER_CHARS} characters, starting with a letter or digit — e.g. `anthropic`"
        ),
    ))
}

fn check_key(key: &str) -> Result<(), CredentialError> {
    if key.is_empty() {
        return Err(CredentialError::unprocessable(
            "invalid_key",
            "`key` is required: the value the provider issued, and it is never sent back",
        ));
    }
    if key.len() > MAX_KEY_BYTES {
        return Err(CredentialError::unprocessable(
            "invalid_key",
            format!("`key` is longer than {MAX_KEY_BYTES} bytes — that is a file, not a credential"),
        ));
    }
    if key.chars().any(|c| c == '\n' || c == '\r' || c == '\0') {
        return Err(CredentialError::unprocessable(
            "invalid_key",
            "`key` holds a newline or a NUL — it was probably pasted together with something else",
        ));
    }
    Ok(())
}

fn check_label(label: Option<&str>) -> Result<Option<String>, CredentialError> {
    let Some(label) = label.map(str::trim).filter(|l| !l.is_empty()) else {
        return Ok(None);
    };
    if label.len() > MAX_LABEL_BYTES {
        return Err(CredentialError::unprocessable(
            "invalid_label",
            format!("`label` is longer than {MAX_LABEL_BYTES} bytes"),
        ));
    }
    if label.chars().any(char::is_control) {
        return Err(CredentialError::unprocessable(
            "invalid_label",
            "`label` holds a control character",
        ));
    }
    Ok(Some(label.to_string()))
}

// ---------------------------------------------------------------------------------------------
// Masking
// ---------------------------------------------------------------------------------------------

/// The only form of a key anyone outside this module sees.
///
/// A key of at least [`MASK_TAIL_MIN`] characters keeps its last four — enough to tell two logins
/// apart, far too little to use. Anything shorter is masked whole, because "the last four of
/// `ollama`" is `lama`, and four characters of a five-character key is most of the key.
pub fn mask(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    let fixed: String = MASK_FIXED.to_string();
    if chars.len() < MASK_TAIL_MIN {
        return fixed;
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{fixed}{tail}")
}

// ---------------------------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------------------------

/// The provider entries the file holds, **without their values**, plus the labels `meta.json` names.
///
/// A missing file is an empty list, not an error. A file that is not a JSON object *is* an error: a
/// caller that reported "no providers" for a corrupt file would invite a write over the only copy.
pub fn read(dune_home: &Path, driver_id: &str) -> Result<Vec<Entry>, CredentialError> {
    let path = credentials_path(dune_home, driver_id);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(CredentialError::new(
                500,
                "unreadable_credentials",
                format!("{}: {e}", path.display()),
            ))
        }
    };
    // A YAML credential file is keyed by environment variable name, so it is read into provider
    // rows through the table's own mapping rather than by pretending a variable is a provider.
    if let Some(driver) = drivers::find(driver_id) {
        if driver.key_sink == drivers::KeySink::CredentialsYaml {
            let pairs = parse_yaml_pairs(&text).ok_or_else(|| {
                CredentialError::new(
                    409,
                    "credentials_unparsable",
                    format!(
                        "{} is not the flat `VARIABLE: value` document {} writes; it is left \
                         untouched, so a login in it is still there",
                        path.display(),
                        driver.display_name
                    ),
                )
            })?;
            let meta = read_meta(dune_home, driver_id);
            let mut entries: Vec<Entry> = driver
                .credential_vars
                .iter()
                .filter_map(|(provider, name)| {
                    let secret = pairs
                        .iter()
                        .find(|(var, _)| var.as_str() == *name)
                        .map(|(_, value)| value.as_str())?;
                    let (label, updated_at) = match meta.get(*provider) {
                        Some(meta) => (
                            meta.get("label").and_then(Value::as_str).map(str::to_string),
                            meta.get("updated_at").and_then(Value::as_f64),
                        ),
                        None => (None, None),
                    };
                    Some(Entry {
                        provider: (*provider).to_string(),
                        label,
                        mask: mask(secret),
                        kind: "api".to_string(),
                        updated_at,
                    })
                })
                .collect();
            entries.sort_by(|a, b| a.provider.cmp(&b.provider));
            return Ok(entries);
        }
    }
    let object: Map<String, Value> = match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(object)) => object,
        _ => {
            // Deliberately without the file's text: it holds the login.
            return Err(CredentialError::new(
                409,
                "credentials_unparsable",
                format!(
                    "{} is not a JSON object (the shape a driver writes); it is left untouched, so a \
                     login in it is still there",
                    path.display()
                ),
            ));
        }
    };
    let meta = read_meta(dune_home, driver_id);
    let mut entries: Vec<Entry> = object
        .iter()
        .filter_map(|(provider, value)| {
            let kind = value
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("api")
                .to_string();
            // `api` entries carry `key`; an oauth entry carries `access`. Either way the mask is all
            // that leaves this function.
            let secret = value
                .get("key")
                .and_then(Value::as_str)
                .or_else(|| value.get("access").and_then(Value::as_str));
            let mask = secret.map(mask).unwrap_or_else(|| MASK_FIXED.to_string());
            let (label, updated_at) = match meta.get(provider) {
                Some(meta) => (
                    meta.get("label").and_then(Value::as_str).map(str::to_string),
                    meta.get("updated_at").and_then(Value::as_f64),
                ),
                None => (None, None),
            };
            Some(Entry { provider: provider.clone(), label, mask, kind, updated_at })
        })
        .collect();
    entries.sort_by(|a, b| a.provider.cmp(&b.provider));
    Ok(entries)
}

/// `meta.json` — labels and set-times, one object per provider. Unreadable or absent is empty: this
/// file is a convenience, and losing it must not lose a login.
fn read_meta(dune_home: &Path, driver_id: &str) -> Map<String, Value> {
    std::fs::read_to_string(meta_path(dune_home, driver_id))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("providers").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

/// Every driver the table knows, with what is stored for it. Storage only — no subprocess: a settings
/// page draws this on every open, and spawning a CLI per driver for a list would be a hang.
pub fn list(dune_home: &Path, path_env: Option<&std::ffi::OsStr>) -> Result<Vec<DriverView>, CredentialError> {
    let mut out = Vec::new();
    for driver in drivers::DRIVERS {
        let supported = matches!(
            driver.key_sink,
            drivers::KeySink::AuthJson | drivers::KeySink::CredentialsYaml
        );
        let providers = if supported { read(dune_home, driver.id)? } else { Vec::new() };
        let home = driver_dir(dune_home, driver.id);
        let auth = auth_facts(driver, &home);
        out.push(DriverView {
            driver: driver.id.to_string(),
            display_name: driver.display_name.to_string(),
            installed: drivers::install_state(driver, path_env),
            supported,
            steer: driver.capabilities.session_steer,
            path: auth
                .files
                .first()
                .map(|file| file.path.clone())
                .unwrap_or_else(|| home.to_string_lossy().to_string()),
            providers,
            lines: auth_lines(driver, &auth),
            auth,
        });
    }
    Ok(out)
}

/// What one driver reads for a provider login, from the table alone plus the state of `home` — the
/// host-level directory `$DUNE_HOME/harness/<driver>`, which is where the host-level login lives.
///
/// Both shapes are reported the same way: real paths, presence, and the command a person runs. No
/// path is manufactured: a driver with no store and no JSON file gets no row, and a driver with one
/// does not get an invented other.
///
/// A store is checked **before** the credential file, because a store-backed driver names both: the
/// file is the store's own database (that is what `link` points every bot at), so calling it a
/// `json-file` would print `omp auth login`, a command this CLI does not have.
pub fn auth_facts(driver: &Driver, home: &Path) -> AuthFacts {
    if let Some(store) = driver.store {
        // The host-level copy of the store is `harness/<driver>/<store file>` — exactly the file
        // `credentials_path` writes and `link` points a bot at — so the agent directory this panel
        // names is the driver directory itself, with the CLI's config files beside the store.
        let dir = home.to_path_buf();
        let mut files: Vec<PathFact> = store
            .config_files
            .iter()
            .map(|name| {
                let path = dir.join(name);
                PathFact {
                    label: "config".to_string(),
                    path: path.to_string_lossy().to_string(),
                    present: path.is_file(),
                }
            })
            .collect();
        files.push(PathFact {
            label: "credentials".to_string(),
            path: dir.join(store.store_file).to_string_lossy().to_string(),
            // The store the CLI's own `login` writes. Its presence is a login having happened; it is
            // not a file this host may write.
            present: dir.join(store.store_file).is_file(),
        });
        return AuthFacts {
            kind: "agent-store".to_string(),
            login: Some(format!(
                "PI_CODING_AGENT_DIR={} {}",
                dir.display(),
                store.login.replace("{provider}", "<provider>")
            )),
            files,
            env: store
                .env
                .iter()
                .map(|name| EnvFact {
                    name: (*name).to_string(),
                    present: std::env::var_os(name).is_some_and(|value| !value.is_empty()),
                })
                .collect(),
        };
    }
    if let Some(relative) = driver.auth_file {
        let path = home.join(relative);
        if driver.key_sink == drivers::KeySink::CredentialsYaml {
            return AuthFacts {
                kind: "credentials-yaml".to_string(),
                // No login command: DSH's key is entered in its own Settings → Models card, or
                // written here. `dsh auth login` is not a command this CLI has.
                login: None,
                files: vec![PathFact {
                    label: "credentials".to_string(),
                    path: path.to_string_lossy().to_string(),
                    present: path.is_file(),
                }],
                env: driver
                    .credential_vars
                    .iter()
                    .map(|(_, name)| EnvFact {
                        name: (*name).to_string(),
                        present: std::env::var_os(name).is_some_and(|value| !value.is_empty()),
                    })
                    .collect(),
            };
        }
        return AuthFacts {
            kind: "json-file".to_string(),
            login: Some(format!("{} auth login", driver.program)),
            files: vec![PathFact {
                label: "credentials".to_string(),
                path: path.to_string_lossy().to_string(),
                present: path.is_file(),
            }],
            env: Vec::new(),
        };
    }
    AuthFacts {
        kind: "none".to_string(),
        login: None,
        files: Vec::new(),
        env: Vec::new(),
    }
}

/// The facts as the sentences a panel prints. One builder, so `/app/providers`, the Mac tab and the
/// iOS sheet cannot disagree — and so a test can assert the words rather than three renderers.
pub fn auth_lines(driver: &Driver, facts: &AuthFacts) -> Vec<String> {
    let mut lines = Vec::new();
    if facts.kind == "credentials-yaml" {
        if let Some(file) = facts.files.first() {
            lines.push(format!(
                "{} reads its provider credential from {} ({}), a flat `VARIABLE: value` file.",
                driver.display_name,
                file.path,
                if file.present { "present" } else { "not written yet" }
            ));
        }
        let variables = driver
            .credential_vars
            .iter()
            .map(|(_, name)| *name)
            .collect::<Vec<_>>()
            .join(", ");
        if !variables.is_empty() {
            lines.push(format!(
                "Add the key here, or export {variables} for the daemon — an exported variable wins \
                 over the stored one."
            ));
        }
        return lines;
    }
    if facts.kind == "json-file" {
        if let Some(file) = facts.files.first() {
            lines.push(format!(
                "{} reads its provider login from {} ({}).",
                driver.display_name,
                file.path,
                if file.present { "present" } else { "not written yet" }
            ));
        }
        if let Some(login) = &facts.login {
            lines.push(format!("Sign in on the host with `{login}`, or add a login here."));
        }
        return lines;
    }
    if facts.kind != "agent-store" {
        return vec![format!(
            "{} reads no credential this build can see or write; configure it with its own CLI.",
            driver.display_name
        )];
    }
    // `omp`'s answer: its own agent directory (config + credential store) and provider env vars.
    if let Some(config) = facts.files.iter().find(|file| file.label == "config") {
        lines.push(format!(
            "Config: {} ({}). A custom provider's `apiKey:` may be pinned there; this host does \
             not write it.",
            config.path,
            if config.present { "present" } else { "absent" }
        ));
    }
    if let Some(store) = facts.files.iter().find(|file| file.label == "credentials") {
        lines.push(format!(
            "Stored logins: {} ({}), written by the harness's own login command.",
            store.path,
            if store.present { "present" } else { "absent" }
        ));
    }
    if let Some(login) = &facts.login {
        lines.push(format!("Sign in on the host with `{login}`."));
    }
    if !facts.env.is_empty() {
        let listed = facts
            .env
            .iter()
            .map(|env| {
                format!(
                    "{} {}",
                    env.name,
                    if env.present { "(set)" } else { "(not set)" }
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "Provider keys may also come from the environment this daemon runs in: {listed}."
        ));
    }
    lines
}

// ---------------------------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------------------------

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Store one provider's key for one driver, then check it.
///
/// `replace` is the second-provider guard: an entry that is already there is a working login, and a
/// silent overwrite is how an owner loses the only one they had. Absent is `false`, so the safe
/// answer is the default one.
pub fn set(
    dune_home: &Path,
    driver_id: &str,
    provider: &str,
    key: &str,
    label: Option<&str>,
    replace: bool,
) -> Result<Entry, CredentialError> {
    let driver = writable_driver(driver_id)?;
    let provider = provider.trim();
    check_provider(provider)?;
    check_key(key)?;
    let label = check_label(label)?;

    let path = credentials_path(dune_home, driver.id);
    if driver.key_sink == drivers::KeySink::CredentialsYaml {
        return set_yaml(dune_home, driver, provider, key, label, replace);
    }
    let mut object: Map<String, Value> = match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(object)) => object,
            _ => {
                return Err(CredentialError::new(
                    409,
                    "credentials_unparsable",
                    format!(
                        "{} is not a JSON object; it is left untouched rather than overwritten",
                        path.display()
                    ),
                ))
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(e) => {
            return Err(CredentialError::new(
                500,
                "unreadable_credentials",
                format!("{}: {e}", path.display()),
            ))
        }
    };

    if object.contains_key(provider) && !replace {
        return Err(CredentialError::new(
            409,
            "credential_exists",
            format!(
                "`{}` already holds a credential for `{provider}`; send `replace: true` to overwrite \
                 it (the other providers in the file are kept either way)",
                driver.id
            ),
        ));
    }

    object.insert(
        provider.to_string(),
        json!({"type": "api", "key": key}),
    );
    let text = serde_json::to_string_pretty(&Value::Object(object))
        .map_err(|e| CredentialError::new(500, "write_failed", e.to_string()))?;
    write_private(&path, &text).map_err(|e| {
        CredentialError::new(500, "write_failed", format!("{}: {e}", path.display()))
    })?;

    // The label and the time go in `meta.json`: `auth.json` keeps exactly the shape the CLI reads.
    let mut meta = read_meta(dune_home, driver.id);
    let mut row = Map::new();
    if let Some(label) = &label {
        row.insert("label".to_string(), Value::String(label.clone()));
    }
    row.insert("updated_at".to_string(), json!(now()));
    meta.insert(provider.to_string(), Value::Object(row));
    if let Ok(text) = serde_json::to_string_pretty(&json!({"providers": Value::Object(meta)})) {
        // A failure here costs a label, not the login: the credential itself is already written.
        let _ = write_private(&meta_path(dune_home, driver.id), &text);
    }

    // Point every bot that already runs this driver at the file, so the next turn uses it without
    // waiting for a bot edit.
    let _ = link_all(dune_home, driver);

    Ok(Entry {
        provider: provider.to_string(),
        label,
        mask: mask(key),
        kind: "api".to_string(),
        updated_at: Some(now()),
    })
}

/// The environment variable a picker row's key belongs in, for a YAML-sink driver. `None` means the
/// row has no variable in the table, which [`drivers::validate`] already refuses at compile-adjacent
/// cost — this function is the runtime half of that rule.
pub fn provider_var(driver: &Driver, provider: &str) -> Option<&'static str> {
    driver
        .credential_vars
        .iter()
        .find(|(id, _)| *id == provider)
        .map(|(_, name)| *name)
}

/// Parse the flat `VARIABLE: value` document DSH reads. A nested or malformed YAML file is `None`,
/// which the caller turns into a refusal — the same rule as an unparsable `auth.json`: never rewrite
/// a file that may hold the only login.
fn parse_yaml_pairs(text: &str) -> Option<Vec<(String, String)>> {
    let mut pairs = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, value) = line.split_once(':')?;
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        let value = value.trim();
        let value = if value.len() >= 2
            && ((value.starts_with('"') && value.ends_with('"'))
                || (value.starts_with('\'') && value.ends_with('\'')))
        {
            let inner = &value[1..value.len() - 1];
            if value.starts_with('"') {
                inner.replace("\\\"", "\"").replace("\\\\", "\\")
            } else {
                inner.replace("''", "'")
            }
        } else {
            value.to_string()
        };
        pairs.push((name.to_string(), value));
    }
    Some(pairs)
}

/// One YAML line for a `VARIABLE: secret` pair. The value is always double-quoted and its quotes and
/// backslashes escaped, so a key that contains `#`, `:` or a quote is still one scalar rather than a
/// second document.
fn yaml_line(name: &str, value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("{name}: \"{escaped}\"")
}

fn set_yaml(
    dune_home: &Path,
    driver: &'static Driver,
    provider: &str,
    key: &str,
    label: Option<String>,
    replace: bool,
) -> Result<Entry, CredentialError> {
    let Some(variable) = provider_var(driver, provider) else {
        return Err(CredentialError::unprocessable(
            "no_credential_variable",
            format!(
                "{} has no environment variable for provider `{provider}`; its credential file is \
                 keyed by variable name, and a key under a name the CLI never reads is a key that \
                 does nothing",
                driver.display_name
            ),
        ));
    };
    let path = credentials_path(dune_home, driver.id);
    let mut pairs: Vec<(String, String)> = match std::fs::read_to_string(&path) {
        Ok(text) => parse_yaml_pairs(&text).ok_or_else(|| {
            CredentialError::new(
                409,
                "credentials_unparsable",
                format!(
                    "{} is not a flat `VARIABLE: value` document; it is left untouched rather than \
                     overwritten",
                    path.display()
                ),
            )
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            return Err(CredentialError::new(
                500,
                "unreadable_credentials",
                format!("{}: {e}", path.display()),
            ))
        }
    };

    if pairs.iter().any(|(name, _)| name.as_str() == variable) && !replace {
        return Err(CredentialError::new(
            409,
            "credential_exists",
            format!(
                "`{}` already holds a credential for `{provider}`; send `replace: true` to overwrite \
                 it (the other variables in the file are kept either way)",
                driver.id
            ),
        ));
    }

    match pairs.iter_mut().find(|(name, _)| name.as_str() == variable) {
        Some(existing) => existing.1 = key.to_string(),
        None => pairs.push((variable.to_string(), key.to_string())),
    }
    let text = pairs
        .iter()
        .map(|(name, value)| yaml_line(name, value))
        .collect::<Vec<_>>()
        .join("\n");
    write_private(&path, &text).map_err(|e| {
        CredentialError::new(500, "write_failed", format!("{}: {e}", path.display()))
    })?;

    let mut meta = read_meta(dune_home, driver.id);
    let mut row = Map::new();
    if let Some(label) = &label {
        row.insert("label".to_string(), Value::String(label.clone()));
    }
    row.insert("updated_at".to_string(), json!(now()));
    meta.insert(provider.to_string(), Value::Object(row));
    if let Ok(text) = serde_json::to_string_pretty(&json!({"providers": Value::Object(meta)})) {
        let _ = write_private(&meta_path(dune_home, driver.id), &text);
    }

    let _ = link_all(dune_home, driver);

    Ok(Entry {
        provider: provider.to_string(),
        label,
        mask: mask(key),
        kind: "api".to_string(),
        updated_at: Some(now()),
    })
}

/// Remove one provider's credential, or every provider the driver holds when `provider` is `None`.
///
/// Returns the number of entries that went. A missing file or a provider that was never there is
/// `Ok(0)` — the caller decides whether that is a 404.
pub fn remove(dune_home: &Path, driver_id: &str, provider: Option<&str>) -> Result<usize, CredentialError> {
    let driver = writable_driver(driver_id)?;
    let path = credentials_path(dune_home, driver.id);
    match provider {
        None => {
            let existed = path.exists();
            if existed {
                std::fs::remove_file(&path).map_err(|e| {
                    CredentialError::new(500, "delete_failed", format!("{}: {e}", path.display()))
                })?;
            }
            let _ = std::fs::remove_file(meta_path(dune_home, driver.id));
            Ok(usize::from(existed))
        }
        Some(provider) => {
            let provider = provider.trim();
            check_provider(provider)?;
            if driver.key_sink == drivers::KeySink::CredentialsYaml {
                let Some(variable) = provider_var(driver, provider) else {
                    return Ok(0);
                };
                let path = credentials_path(dune_home, driver.id);
                let text = match std::fs::read_to_string(&path) {
                    Ok(text) => text,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
                    Err(e) => {
                        return Err(CredentialError::new(
                            500,
                            "unreadable_credentials",
                            format!("{}: {e}", path.display()),
                        ))
                    }
                };
                let mut pairs = parse_yaml_pairs(&text).ok_or_else(|| {
                    CredentialError::new(
                        409,
                        "credentials_unparsable",
                        format!(
                            "{} is not a flat `VARIABLE: value` document; it is left untouched",
                            path.display()
                        ),
                    )
                })?;
                let before = pairs.len();
                pairs.retain(|(name, _)| name.as_str() != variable);
                if pairs.len() == before {
                    return Ok(0);
                }
                if pairs.is_empty() {
                    let _ = std::fs::remove_file(&path);
                } else {
                    let text = pairs
                        .iter()
                        .map(|(name, value)| yaml_line(name, value))
                        .collect::<Vec<_>>()
                        .join("\n");
                    write_private(&path, &text).map_err(|e| {
                        CredentialError::new(500, "write_failed", format!("{}: {e}", path.display()))
                    })?;
                }
                let mut meta = read_meta(dune_home, driver.id);
                if meta.remove(provider).is_some() {
                    if let Ok(text) =
                        serde_json::to_string_pretty(&json!({"providers": Value::Object(meta)}))
                    {
                        let _ = write_private(&meta_path(dune_home, driver.id), &text);
                    }
                }
                return Ok(1);
            }
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
                Err(e) => {
                    return Err(CredentialError::new(
                        500,
                        "unreadable_credentials",
                        format!("{}: {e}", path.display()),
                    ))
                }
            };
            let mut object: Map<String, Value> = match serde_json::from_str::<Value>(&text) {
                Ok(Value::Object(object)) => object,
                _ => {
                    return Err(CredentialError::new(
                        409,
                        "credentials_unparsable",
                        format!("{} is not a JSON object", path.display()),
                    ))
                }
            };
            if object.remove(provider).is_none() {
                return Ok(0);
            }
            if object.is_empty() {
                // The file with no provider in it is not a login; remove it rather than leave a
                // `{}` behind that reads as "configured, with nothing".
                let _ = std::fs::remove_file(&path);
            } else {
                let text = serde_json::to_string_pretty(&Value::Object(object))
                    .map_err(|e| CredentialError::new(500, "write_failed", e.to_string()))?;
                write_private(&path, &text).map_err(|e| {
                    CredentialError::new(500, "write_failed", format!("{}: {e}", path.display()))
                })?;
            }
            let mut meta = read_meta(dune_home, driver.id);
            if meta.remove(provider).is_some() {
                if let Ok(text) = serde_json::to_string_pretty(&json!({"providers": Value::Object(meta)})) {
                    let _ = write_private(&meta_path(dune_home, driver.id), &text);
                }
            }
            Ok(1)
        }
    }
}

/// Temp file beside the target, `0600` from the moment it is created, fsynced, renamed over it.
///
/// The mode is set on `open`, not after the write: a `chmod` afterwards leaves a window in which the
/// key is on disk with the umask's permissions, and "it was 0644 for a millisecond" is the same
/// disclosure as "it is 0644".
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt};
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    // The directory holds only this and `meta.json`, both private; 0700 keeps a stray `ls` out even
    // if the state dir above is ever loosened.
    let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
    let temp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("credentials"),
        std::process::id()
    ));
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(text.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
    }
    // `mode` is masked by the umask; this makes the 0600 certain rather than likely.
    std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&temp, path)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Pointing each bot at the one file
// ---------------------------------------------------------------------------------------------

/// Point `bot_home`'s credential path at the host-level file, creating the directories above it.
///
/// A **symlink, never a copy**: two bots must not have two logins that can drift, and rotating the
/// key must not need a write per bot. A regular file already at the bot's path is replaced — it is a
/// per-bot login from before this route existed (or one a CLI refreshed in place), and the owner has
/// just said what the host's credential is. `Ok(false)` when the global file is not there: a dangling
/// link would be a puzzle with no upside.
pub fn link(dune_home: &Path, bot_home: &Path, driver: &Driver) -> std::io::Result<bool> {
    let Some(target_rel) = driver.auth_file else { return Ok(false) };
    let target = credentials_path(dune_home, driver.id);
    if !target.is_file() {
        return Ok(false);
    }
    let link_path = bot_home.join(target_rel);
    if let Some(parent) = link_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Already the right link is the common case on every turn; do not churn the inode.
    if let Ok(meta) = std::fs::symlink_metadata(&link_path) {
        if meta.file_type().is_symlink() {
            if let Ok(existing) = std::fs::read_link(&link_path) {
                if existing == target {
                    return Ok(true);
                }
            }
        }
        std::fs::remove_file(&link_path)?;
    }
    std::os::unix::fs::symlink(&target, &link_path)?;
    Ok(true)
}

/// Point `bot_home`'s store config files (`omp`'s `models.yml`) at the host-level copy, creating the
/// store directory above them.
///
/// Same one-copy rule as [`link`]: a driver's host-level config in `harness/<driver>/` is shared by
/// every bot that runs it, so a model compat override (for example turning reasoning fully off)
/// reaches every bot and a new bot without touching per-bot directories. A regular file already at
/// the bot's path is left alone — it belongs to that bot's owner — and no link is made when the
/// host-level file does not exist. A symlink already pointing at the target is not churned.
pub fn link_config(dune_home: &Path, bot_home: &Path, driver: &Driver) -> std::io::Result<()> {
    let Some(store) = driver.store else { return Ok(()) };
    let host_dir = driver_dir(dune_home, driver.id);
    let bot_dir = bot_home.join(store.dir);
    for name in store.config_files {
        let target = host_dir.join(name);
        if !target.is_file() {
            continue;
        }
        std::fs::create_dir_all(&bot_dir)?;
        let link_path = bot_dir.join(name);
        if let Ok(meta) = std::fs::symlink_metadata(&link_path) {
            if meta.file_type().is_symlink() {
                if std::fs::read_link(&link_path).ok().as_deref() == Some(target.as_path()) {
                    continue;
                }
            } else {
                continue;
            }
            std::fs::remove_file(&link_path)?;
        }
        std::os::unix::fs::symlink(&target, &link_path)?;
    }
    Ok(())
}

/// Every bound bot that runs `driver`, pointed at the host-level file. Called after a write so a
/// credential set on the phone reaches a bot that was created last week.
pub fn link_all(dune_home: &Path, driver: &Driver) -> Vec<String> {
    let mut linked = Vec::new();
    for bot in crate::harness::binding::bound_bots(dune_home) {
        let Ok(bound) = crate::harness::binding::load(dune_home, &bot) else { continue };
        if bound.driver.id != driver.id {
            continue;
        }
        if link(dune_home, &bound.harness_home, driver).unwrap_or(false) {
            linked.push(bot);
        }
    }
    linked
}

// ---------------------------------------------------------------------------------------------
// Verification: the driver's own check
// ---------------------------------------------------------------------------------------------

/// Start the driver with the login in place and speak the ACP handshake; report what it said.
///
/// No session, no prompt, no model call: this answers "does the CLI start and accept this login",
/// which is what a save screen can honestly claim. A provider that rejects the key shows up on the
/// first turn, not here, and [`Report::message`] says so in as many words.
///
/// The check runs in a throwaway home whose credential path is a symlink to the real file, so it
/// never writes into a bot's home and never copies the secret. The home is removed afterwards.
pub async fn verify(dune_home: &Path, driver: &Driver) -> Check {
    let path = credentials_path(dune_home, driver.id);
    if !path.is_file() {
        return Check {
            ran: false,
            ok: false,
            message: format!("no credential is stored for `{}`", driver.id),
        };
    }
    // Re-read through the same parser the list uses: a file the driver cannot parse is a file it
    // will not accept, and saying so here beats a spawn error that blames the CLI.
    let secrets = stored_secrets(&path);
    let entries = match read(dune_home, driver.id) {
        Ok(entries) => entries,
        Err(error) => {
            return Check { ran: false, ok: false, message: error.message };
        }
    };
    if entries.is_empty() {
        return Check {
            ran: false,
            ok: false,
            message: format!("{} holds no provider login", path.display()),
        };
    }
    let Some(rel) = driver.auth_file else {
        return Check {
            ran: false,
            ok: false,
            message: format!("`{}` has no credential file this host knows", driver.id),
        };
    };
    let path_env = std::env::var_os("PATH");
    if !crate::bot_admin::program_installed(driver.program, path_env.as_deref()) {
        return Check {
            ran: false,
            ok: false,
            message: format!(
                "`{}` is not installed on this host; the login is stored and will be used once it is",
                driver.program
            ),
        };
    }

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let scratch = driver_dir(dune_home, driver.id).join(format!("check-{}-{nanos}", std::process::id()));
    let workspace = scratch.join("workspace");
    if let Err(e) = std::fs::create_dir_all(&workspace) {
        return Check {
            ran: false,
            ok: false,
            message: format!("cannot prepare a check home: {e}"),
        };
    }
    let link_path = scratch.join(rel);
    if let Some(parent) = link_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::os::unix::fs::symlink(&path, &link_path) {
        let _ = std::fs::remove_dir_all(&scratch);
        return Check {
            ran: false,
            ok: false,
            message: format!("cannot stage the check home: {e}"),
        };
    }

    let (program, args) = driver.spawn_argv();
    let spawn = acp::AcpClient::spawn(&program, &args, &driver.home_env(&scratch), &workspace);
    let client = match spawn {
        Ok(client) => client,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&scratch);
            return Check {
                ran: false,
                ok: false,
                message: format!("`{program}` could not be started: {e}"),
            };
        }
    };
    let initialized = client.initialize(CHECK_TIMEOUT).await;
    // The CLI's own stderr is where a rejected login is explained, so it is worth having — scrubbed,
    // because a CLI that prints its config would otherwise print the key into our response. It is
    // read only on failure, and only after the drain has finished: a tail read the moment the pipe
    // closed can be empty while the CLI said plenty, which is the worst moment to say nothing.
    let stderr = match &initialized {
        Ok(_) => Vec::new(),
        Err(_) => client.stderr_tail_drained(acp::STDERR_DRAIN).await,
    };
    let _ = client.shutdown().await;
    let _ = std::fs::remove_dir_all(&scratch);

    match initialized {
        Ok(initialized) => {
            let agent = initialized
                .agent_info
                .as_ref()
                .map(|i| format!("{} {}", i.name, i.version))
                .unwrap_or_else(|| driver.display_name.to_string());
            Check {
                ran: true,
                ok: true,
                message: format!(
                    "{agent} started and answered the ACP handshake with this login; a provider that \
                     rejects the key would still fail the first turn"
                ),
            }
        }
        Err(e) => {
            let tail = redact(&stderr.join(" | "), &secrets);
            let message = if tail.is_empty() {
                format!("`{program}` did not answer the ACP handshake: {e}")
            } else {
                format!("`{program}` did not answer the ACP handshake: {e} (stderr: {tail})")
            };
            Check { ran: true, ok: false, message }
        }
    }
}

/// Every secret the file holds, for scrubbing. Read-only, never returned.
fn stored_secrets(path: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(&text) else { return Vec::new() };
    object
        .values()
        .filter_map(|value| {
            value
                .get("key")
                .and_then(Value::as_str)
                .or_else(|| value.get("access").and_then(Value::as_str))
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .collect()
}

/// Replace every stored secret in `text` with `[redacted]`, and cap the length.
///
/// A long secret is replaced wherever it appears; a short one only as a whole word, because
/// replacing `ollama` inside `ollama-proxy` would mangle the message without protecting anything.
pub fn redact(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        if secret.chars().count() >= REDACT_SUBSTRING_MIN {
            out = out.replace(secret.as_str(), "[redacted]");
        } else if !secret.is_empty() {
            let mut rebuilt = String::with_capacity(out.len());
            let mut rest = out.as_str();
            while let Some(at) = rest.find(secret.as_str()) {
                let before = &rest[..at];
                let after = &rest[at + secret.len()..];
                // `-` and `_` are word characters here: `ollama` inside `ollama-proxy` is a name,
                // not the secret, and replacing it would mangle the message for nothing.
                let word = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
                let starts_clean = before.chars().next_back().map(|c| !word(c)).unwrap_or(true);
                let ends_clean = after.chars().next().map(|c| !word(c)).unwrap_or(true);
                rebuilt.push_str(before);
                if starts_clean && ends_clean {
                    rebuilt.push_str("[redacted]");
                } else {
                    rebuilt.push_str(secret.as_str());
                }
                rest = after;
            }
            rebuilt.push_str(rest);
            out = rebuilt;
        }
    }
    out.chars().take(400).collect()
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-credentials-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn set_ok(home: &Path, provider: &str, key: &str) -> Entry {
        set(home, "opencode", provider, key, None, false).expect("set")
    }

    fn mode_of(path: &Path) -> u32 {
        std::fs::metadata(path).expect("metadata").permissions().mode() & 0o777
    }

    #[test]
    fn a_write_lands_in_the_drivers_own_shape_and_is_private() {
        let home = scratch("shape");
        let entry = set_ok(&home, "anthropic", "sk-ant-0123456789abcdef");
        assert_eq!(entry.provider, "anthropic");
        assert_eq!(entry.mask, "••••cdef");

        let path = credentials_path(&home, "opencode");
        assert_eq!(path, home.join("harness/opencode/auth.json"));
        let text = std::fs::read_to_string(&path).expect("file");
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["anthropic"]["type"], "api");
        assert_eq!(value["anthropic"]["key"], "sk-ant-0123456789abcdef");
        // No bookkeeping in the driver's file: a field it does not know must not break its parser.
        assert_eq!(value.as_object().unwrap().len(), 1);
        assert_eq!(value["anthropic"].as_object().unwrap().len(), 2);

        // 0600, and no temp file left behind.
        assert_eq!(mode_of(&path), 0o600, "the credential file is owner-only");
        assert_eq!(mode_of(&path) & 0o077, 0, "not world- or group-readable");
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left: {leftovers:?}");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn dsh_writes_its_flat_variable_yaml_and_links_it_into_a_bot() {
        let home = scratch("dsh-yaml");
        let entry = set(&home, "dsh", "deepseek", "sk-deep...abcd", None, false).expect("set");
        assert_eq!(entry.provider, "deepseek");
        assert_eq!(entry.mask, "••••abcd");

        // The file is DSH's own shape: a flat `VARIABLE: "value"` map, not a provider-keyed JSON
        // document, and it is owner-only.
        let path = credentials_path(&home, "dsh");
        assert_eq!(path, home.join("harness/dsh/.credentials.yaml"));
        let text = std::fs::read_to_string(&path).expect("file");
        assert_eq!(text.trim(), "DEEPSEEK_API_KEY: \"sk-deep...abcd\"");
        assert_eq!(mode_of(&path), 0o600, "the credential file is owner-only");

        // A silent overwrite is refused, exactly as for the other sinks.
        assert!(set(&home, "dsh", "deepseek", "sk-deep...zzzz", None, false).is_err());
        set(&home, "dsh", "deepseek", "sk-deep...zzzz", None, true).expect("replace");
        let entries = read(&home, "dsh").expect("read");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].mask, "••••zzzz");

        // A quote in the key stays inside one YAML scalar rather than splitting the line.
        set(&home, "dsh", "deepseek", "sk-\"quoted\"", None, true).expect("quoted key");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\\\""), "the quote is escaped: {text}");
        assert_eq!(text.lines().count(), 1);

        // One host-level file, linked into a bot's `$DSH_HOME` — the same rule as the other drivers.
        let bot = scratch("dsh-bot").join("harness");
        std::fs::create_dir_all(&bot).unwrap();
        let driver = drivers::find("dsh").expect("dsh entry");
        assert!(link(&home, &bot, driver).expect("link"));
        assert_eq!(
            std::fs::read_link(bot.join(".dsh/.credentials.yaml")).unwrap(),
            path
        );

        assert_eq!(remove(&home, "dsh", Some("deepseek")).unwrap(), 1);
        assert!(!path.exists(), "an empty credential file is not a login");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn the_mask_shows_four_characters_of_a_long_key_and_none_of_a_short_one() {
        assert_eq!(mask("sk-ant-0123456789abcdef"), "••••cdef");
        assert_eq!(mask("123456789012"), "••••9012");
        assert_eq!(mask("short"), MASK_FIXED);
        assert_eq!(mask("ollama"), MASK_FIXED);
        assert_eq!(mask(""), MASK_FIXED);
        // Never the whole key, whatever its shape.
        for key in ["a", "abcdefgh", "sk-ant-0123456789abcdef"] {
            assert!(!mask(key).contains(key) || key.chars().count() <= 4);
        }
    }

    #[test]
    fn a_second_provider_is_added_and_the_first_is_kept() {
        let home = scratch("two");
        set_ok(&home, "anthropic", "sk-ant-aaaaaaaaaaaa");
        set_ok(&home, "openai", "sk-openai-bbbbbbbbbb");
        let entries = read(&home, "opencode").expect("read");
        let ids: Vec<&str> = entries.iter().map(|e| e.provider.as_str()).collect();
        assert_eq!(ids, vec!["anthropic", "openai"]);
        let text = std::fs::read_to_string(credentials_path(&home, "opencode")).unwrap();
        assert!(text.contains("sk-ant-aaaaaaaaaaaa") && text.contains("sk-openai-bbbbbbbbbb"));
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn re_setting_the_same_provider_is_refused_until_replace_is_asked_for() {
        let home = scratch("replace");
        set_ok(&home, "anthropic", "sk-ant-first-111111");
        // Silent overwrite of the only working login is the mistake this guards.
        let refused = set(&home, "opencode", "anthropic", "sk-ant-second-222222", None, false)
            .expect_err("a second set without replace is refused");
        assert_eq!(refused.status, 409);
        assert_eq!(refused.code, "credential_exists");
        let text = std::fs::read_to_string(credentials_path(&home, "opencode")).unwrap();
        assert!(text.contains("sk-ant-first-111111"), "the first key is still there");
        assert!(!text.contains("sk-ant-second-222222"));

        let replaced = set(&home, "opencode", "anthropic", "sk-ant-second-222222", None, true)
            .expect("replace");
        assert_eq!(replaced.mask, "••••2222");
        let text = std::fs::read_to_string(credentials_path(&home, "opencode")).unwrap();
        assert!(text.contains("sk-ant-second-222222"));
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn an_unparsable_file_is_left_exactly_as_it_was() {
        let home = scratch("corrupt");
        let path = credentials_path(&home, "opencode");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{not json at all").unwrap();
        let error = set(&home, "opencode", "anthropic", "sk-ant-x-12345678", None, false)
            .expect_err("refused");
        assert_eq!(error.status, 409);
        assert_eq!(error.code, "credentials_unparsable");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json at all");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn removing_one_provider_keeps_the_rest_and_an_empty_file_goes() {
        let home = scratch("remove");
        set_ok(&home, "anthropic", "sk-ant-aaaaaaaaaaaa");
        set_ok(&home, "openai", "sk-openai-bbbbbbbbbb");
        assert_eq!(remove(&home, "opencode", Some("anthropic")).unwrap(), 1);
        let entries = read(&home, "opencode").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].provider, "openai");
        assert!(credentials_path(&home, "opencode").is_file());

        assert_eq!(remove(&home, "opencode", Some("openai")).unwrap(), 1);
        assert!(!credentials_path(&home, "opencode").exists(), "an empty file is not a login");
        assert_eq!(remove(&home, "opencode", Some("openai")).unwrap(), 0, "gone is not an error");
        assert_eq!(remove(&home, "opencode", None).unwrap(), 0);
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn an_unknown_driver_is_a_422_that_lists_the_ones_that_exist() {
        let home = scratch("driver");
        let error = set(&home, "ghost", "anthropic", "sk-ant-0123456789ab", None, false)
            .expect_err("no such driver");
        assert_eq!(error.status, 422);
        assert_eq!(error.code, "unknown_driver");
        assert!(error.message.contains("opencode"));
        assert!(!credentials_path(&home, "ghost").exists());
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_provider_that_is_not_a_slug_and_a_key_that_is_a_file_are_refused() {
        let home = scratch("validate");
        let too_long_provider = "x".repeat(70);
        for bad in ["../etc", "anthropic/key", "", "Anthropic", "a b", too_long_provider.as_str()] {
            let error = set(&home, "opencode", bad, "sk-ant-0123456789ab", None, false)
                .expect_err("bad provider");
            assert_eq!(error.status, 422, "{bad:?}");
            assert_eq!(error.code, "invalid_provider", "{bad:?}");
        }
        let too_long = "k".repeat(MAX_KEY_BYTES + 1);
        let error = set(&home, "opencode", "anthropic", &too_long, None, false).expect_err("long");
        assert_eq!(error.code, "invalid_key");
        let error = set(&home, "opencode", "anthropic", "line\nbreak", None, false).expect_err("nl");
        assert_eq!(error.code, "invalid_key");
        let error = set(&home, "opencode", "anthropic", "", None, false).expect_err("empty");
        assert_eq!(error.code, "invalid_key");
        let long_label = "l".repeat(200);
        let error = set(&home, "opencode", "anthropic", "km-0123456789", Some(long_label.as_str()), false)
            .expect_err("label");
        assert_eq!(error.code, "invalid_label");
        assert!(!credentials_path(&home, "opencode").exists());
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn no_answer_this_module_builds_can_carry_the_key() {
        let home = scratch("leak");
        let key = "sk-ant-very-secret-0123456789";
        let entry = set_ok(&home, "anthropic", key);
        let report = Report {
            driver: "opencode".into(),
            provider: entry.provider.clone(),
            label: None,
            mask: entry.mask.clone(),
            stored: true,
            installed: false,
            configured: false,
            message: "a message".into(),
            check: Check { ran: false, ok: false, message: "nothing ran".into() },
            path: credentials_path(&home, "opencode").to_string_lossy().to_string(),
        };
        let entry_json = serde_json::to_string(&entry).unwrap();
        let report_json = serde_json::to_string(&report).unwrap();
        let view_json = serde_json::to_string(&list(&home, None).unwrap()).unwrap();
        for answer in [entry_json, report_json, view_json] {
            assert!(!answer.contains(key), "an answer carried the key: {answer}");
            assert!(!answer.contains("very-secret"), "{answer}");
        }
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn the_drivers_words_are_scrubbed_of_the_stored_secret() {
        let home = scratch("redact");
        let key = "sk-ant-very-secret-0123456789";
        set_ok(&home, "anthropic", key);
        let secrets = stored_secrets(&credentials_path(&home, "opencode"));
        assert_eq!(secrets, vec![key.to_string()]);

        let echoed = format!("opencode: using key {key} for anthropic");
        let scrubbed = redact(&echoed, &secrets);
        assert!(!scrubbed.contains(key), "{scrubbed}");
        assert!(scrubbed.contains("[redacted]"), "{scrubbed}");
        assert!(scrubbed.contains("anthropic"), "the useful part is kept: {scrubbed}");

        // A short secret is only replaced as a whole word.
        let short = redact("provider ollama-proxy refused token ollama", &["ollama".to_string()]);
        assert!(short.contains("ollama-proxy"), "{short}");
        assert!(short.contains("[redacted]"), "{short}");

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn every_bot_runs_the_one_file_by_symlink_not_a_copy() {
        use std::os::unix::fs::MetadataExt;
        let home = scratch("link");
        let driver = drivers::find("opencode").unwrap();
        set_ok(&home, "anthropic", "sk-ant-0123456789abcdef");

        let mut links = Vec::new();
        let mut bot_homes = Vec::new();
        for bot in ["aria", "bo"] {
            let bot_home = crate::harness::binding::harness_home(&home, bot);
            std::fs::create_dir_all(&bot_home).unwrap();
            assert!(link(&home, &bot_home, driver).unwrap());
            let path = bot_home.join(".local/share/opencode/auth.json");
            bot_homes.push(bot_home);
            let meta = std::fs::symlink_metadata(&path).expect("link");
            assert!(meta.file_type().is_symlink(), "{} is a copy, not a link", path.display());
            assert_eq!(std::fs::read_link(&path).unwrap(), credentials_path(&home, "opencode"));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), std::fs::read_to_string(credentials_path(&home, "opencode")).unwrap());
            links.push(path);
        }
        // One file holds the key: the two bot paths are names for it.
        let text = std::fs::read_to_string(credentials_path(&home, "opencode")).unwrap();
        assert_eq!(text.matches("sk-ant-0123456789abcdef").count(), 1);
        for path in &links {
            assert_eq!(std::fs::metadata(path).unwrap().ino(), std::fs::metadata(credentials_path(&home, "opencode")).unwrap().ino());
        }

        // A per-bot copy from before this route existed is replaced by the link.
        std::fs::remove_file(&links[0]).unwrap();
        std::fs::write(&links[0], r#"{"anthropic":{"type":"api","key":"old"}}"#).unwrap();
        assert!(link(&home, &bot_homes[0], driver).unwrap());
        assert!(std::fs::symlink_metadata(&links[0]).unwrap().file_type().is_symlink());
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn store_config_files_are_linked_by_symlink_and_never_overwrite_a_bot_copy() {
        let home = scratch("config-link");
        let driver = drivers::find("omp").unwrap();
        let host = driver_dir(&home, "omp");
        std::fs::create_dir_all(&host).unwrap();
        std::fs::write(host.join("models.yml"), "providers: {}\n").unwrap();

        let aria = crate::harness::binding::harness_home(&home, "aria");
        std::fs::create_dir_all(&aria).unwrap();
        link_config(&home, &aria, driver).unwrap();
        let link_path = aria.join(".omp/agent/models.yml");
        assert!(std::fs::symlink_metadata(&link_path).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_link(&link_path).unwrap(), host.join("models.yml"));
        assert_eq!(std::fs::read_to_string(&link_path).unwrap(), "providers: {}\n");

        // A per-bot file is that bot's own config and is left alone.
        let bo = crate::harness::binding::harness_home(&home, "bo");
        std::fs::create_dir_all(bo.join(".omp/agent")).unwrap();
        std::fs::write(bo.join(".omp/agent/models.yml"), "bot: own\n").unwrap();
        link_config(&home, &bo, driver).unwrap();
        assert!(std::fs::symlink_metadata(bo.join(".omp/agent/models.yml")).unwrap().is_file());
        assert_eq!(std::fs::read_to_string(bo.join(".omp/agent/models.yml")).unwrap(), "bot: own\n");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_link_is_not_made_when_there_is_nothing_to_link_to() {
        let home = scratch("nolink");
        let driver = drivers::find("opencode").unwrap();
        let bot_home = home.join("bots/aria/harness");
        std::fs::create_dir_all(&bot_home).unwrap();
        assert!(!link(&home, &bot_home, driver).unwrap(), "a dangling link is not made");
        assert!(!bot_home.join(".local/share/opencode/auth.json").exists());
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_driver_with_no_credential_file_points_at_the_provider_route() {
        // `omp` keeps its key in its own encrypted store, so this route must point at the provider
        // route instead of pretending there is an auth file to write.
        let home = scratch("omp");
        let error = set(&home, "omp", "anthropic", "sk-ant-0123456789ab", None, false)
            .expect_err("omp has no auth.json");
        assert_eq!(error.status, 422);
        assert_eq!(error.code, "use_provider_route");
        assert!(!error.message.is_empty());
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_label_is_kept_beside_the_file_not_inside_it() {
        let home = scratch("label");
        set(&home, "opencode", "anthropic", "sk-ant-0123456789ab", Some("team key"), false).unwrap();
        let entry = read(&home, "opencode").unwrap().remove(0);
        assert_eq!(entry.label.as_deref(), Some("team key"));
        assert!(entry.updated_at.unwrap_or(0.0) > 0.0);
        let auth = std::fs::read_to_string(credentials_path(&home, "opencode")).unwrap();
        assert!(!auth.contains("team key"), "the driver's file holds only what it reads");
        assert_eq!(mode_of(&meta_path(&home, "opencode")), 0o600);
        std::fs::remove_dir_all(&home).ok();
    }
}

// ---------------------------------------------------------------------------------------------
// Routes — host-scoped, behind the same bearer gate as the rest of `/v1`
// ---------------------------------------------------------------------------------------------
//
// ```text
// GET    /v1/harness/providers                        → {drivers:[{driver,displayName,installed,
//                                                        supported,path,providers:[{provider,label,
//                                                        mask,kind,updated_at}]}]}
// POST   /v1/harness/{driver}/credentials             {provider,key,label?,replace?}
//                                                   → 200 {driver,provider,label?,mask,stored,
//                                                          installed,configured,message,check,path}
//                                                     409 credential_exists   (no `replace`)
//                                                     409 credentials_unparsable (file left as it was)
//                                                     422 unknown_driver / invalid_provider /
//                                                         invalid_key / invalid_label /
//                                                         no_credential_file
// DELETE /v1/harness/{driver}/credentials             → {driver,removed,configured:false}
// DELETE /v1/harness/{driver}/credentials/{provider}  → {driver,provider,removed,configured}
//                                                     404 credential_missing
// ```
//
// There is **no bot id in any path**: one credential serves every bot on the host, which is the
// whole point. A refusal carries `detail` and `code` and is built from names only — the request body
// is never read back into a message.

use crate::routes::{require_device, AppState};
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

fn fail(error: CredentialError) -> Fail {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(json!({"detail": error.message, "code": error.code})))
}

/// The write body. Every field but `provider`/`key` is optional, so an older caller keeps working.
#[derive(Debug, Deserialize)]
pub struct SetBody {
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub label: Option<String>,
    /// Overwrite an entry that is already there. Absent is `false` — a second provider entry is
    /// refused rather than written silently.
    #[serde(default)]
    pub replace: bool,
}

fn audit(st: &AppState, caller: &str, event: &str, driver: &str, outcome: &str, reason: &str) {
    use crate::audit::Event;
    st.audit.emit(
        event,
        Event {
            device: Some(caller),
            method: Some(driver),
            outcome: Some(outcome),
            reason: Some(reason),
            ..Default::default()
        },
    );
}

/// `GET /v1/harness/providers` — one row per driver, with the masks it holds. No subprocess.
pub async fn list_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let path_env = std::env::var_os("PATH");
    let drivers = list(&st.home, path_env.as_deref()).map_err(fail)?;
    Ok(Json(json!({"drivers": drivers, "maxKeyBytes": MAX_KEY_BYTES})))
}

/// `POST /v1/harness/{driver}/credentials` — store one provider's key, then run the driver's check.
pub async fn set_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(driver_id): AxumPath<String>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, Fail> {
    let caller = require_device(&st, &headers)?;
    // A fixed sentence, not the parser's: a body that is not JSON may carry a key in the part the
    // parser quoted, and this route never repeats what it was sent.
    let body: SetBody = serde_json::from_slice(&body).map_err(|_| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "detail": "body must be a JSON object with `provider` and `key`",
                "code": "invalid_body",
            })),
        )
    })?;

    let entry = match set(&st.home, &driver_id, &body.provider, &body.key, body.label.as_deref(), body.replace) {
        Ok(entry) => entry,
        Err(error) => {
            let name = driver_id.trim();
            if drivers::find(name).is_some() {
                audit(&st, &caller, "harness.credential_set", name, "refused", error.code);
            }
            return Err(fail(error));
        }
    };

    let driver = driver(&driver_id).map_err(fail)?;
    audit(&st, &caller, "harness.credential_set", driver.id, "stored", &entry.provider);

    // The check is the second half of the write: the answer to "saved" is not enough, the app needs
    // to be able to say "saved and the CLI accepted it" or "saved and it did not".
    let check = verify(&st.home, driver).await;
    let installed = crate::bot_admin::program_installed(
        driver.program,
        std::env::var_os("PATH").as_deref(),
    );
    Ok(Json(json!({
        "driver": driver.id,
        "provider": entry.provider,
        "label": entry.label,
        "mask": entry.mask,
        "stored": true,
        "installed": installed,
        "configured": check.ok,
        "message": check.message,
        "check": check,
        "path": credentials_path(&st.home, driver.id).to_string_lossy(),
    })))
}

/// `DELETE /v1/harness/{driver}/credentials` — every provider for one driver.
pub async fn delete_all_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(driver_id): AxumPath<String>,
) -> Result<Json<Value>, Fail> {
    let caller = require_device(&st, &headers)?;
    let removed = match remove(&st.home, &driver_id, None) {
        Ok(removed) => removed,
        Err(error) => {
            let name = driver_id.trim();
            if drivers::find(name).is_some() {
                audit(&st, &caller, "harness.credential_removed", name, "refused", error.code);
            }
            return Err(fail(error));
        }
    };
    let driver = driver(&driver_id).map_err(fail)?;
    audit(
        &st,
        &caller,
        "harness.credential_removed",
        driver.id,
        if removed > 0 { "removed" } else { "missing" },
        "all",
    );
    Ok(Json(json!({
        "driver": driver.id,
        "removed": removed,
        "configured": false,
    })))
}

/// `DELETE /v1/harness/{driver}/credentials/{provider}` — one provider.
pub async fn delete_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath((driver_id, provider)): AxumPath<(String, String)>,
) -> Result<Json<Value>, Fail> {
    let caller = require_device(&st, &headers)?;
    let removed = match remove(&st.home, &driver_id, Some(&provider)) {
        Ok(removed) => removed,
        Err(error) => {
            let name = driver_id.trim();
            if drivers::find(name).is_some() {
                audit(&st, &caller, "harness.credential_removed", name, "refused", error.code);
            }
            return Err(fail(error));
        }
    };
    let driver = driver(&driver_id).map_err(fail)?;
    if removed == 0 {
        audit(&st, &caller, "harness.credential_removed", driver.id, "missing", "provider");
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({
                "detail": format!("`{}` holds no credential for `{provider}`", driver.id),
                "code": "credential_missing",
            })),
        ));
    }
    audit(&st, &caller, "harness.credential_removed", driver.id, "removed", provider.trim());
    Ok(Json(json!({
        "driver": driver.id,
        "provider": provider.trim(),
        "removed": removed,
        "configured": false,
    })))
}

// ---------------------------------------------------------------------------------------------
// `duned auth set|list|rm` — the same writes, from a shell, with the key on stdin
// ---------------------------------------------------------------------------------------------

/// Read the key without echoing it and without ever putting it in a message.
///
/// One line from stdin, or a prompt with echo off when a person is typing. The reader is
/// `accounts::read_secret`, the one implementation of echo-off input in this binary, so
/// `duned user add` and `duned auth set` cannot disagree about what "the secret is not an argument"
/// means.
fn read_key(driver: &str, provider: &str) -> Result<String, String> {
    let key = crate::accounts::read_secret(&format!("Key for {provider} ({driver}): "))
        .map_err(|e| format!("cannot read the key: {e}"))?;
    // A pasted key often arrives with whitespace from a clipboard or a `printf` without a newline.
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err("the key was empty; nothing was changed".to_string());
    }
    Ok(key)
}

/// `duned auth <subcommand>`. Returns the process exit status: 0 done, 1 refused.
pub async fn run_auth(home: &Path, command: &crate::cli::AuthCommand) -> i32 {
    let path_env = std::env::var_os("PATH");
    match command {
        crate::cli::AuthCommand::List { json } => {
            let drivers = match list(home, path_env.as_deref()) {
                Ok(drivers) => drivers,
                Err(error) => {
                    eprintln!("duned auth: {}", error.message);
                    return 1;
                }
            };
            if *json {
                let value = json!({"drivers": drivers, "maxKeyBytes": MAX_KEY_BYTES});
                println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default());
                return 0;
            }
            let mut printed = false;
            for view in &drivers {
                if view.providers.is_empty() {
                    continue;
                }
                printed = true;
                println!("{} ({})", view.driver, view.display_name);
                for entry in &view.providers {
                    let label = entry.label.as_deref().map(|l| format!("  {l}")).unwrap_or_default();
                    println!("  {:<24} {}{}", entry.provider, entry.mask, label);
                }
                println!("  file: {}", view.path);
            }
            if !printed {
                println!(
                    "no harness login on this host yet; `duned auth set opencode <provider>` stores one"
                );
            }
            0
        }
        crate::cli::AuthCommand::Set { driver, provider, json } => {
            // Validate the names before asking for the key: a typo must not cost a paste.
            if let Err(error) = driver_fn(driver) {
                eprintln!("duned auth: {}", error.message);
                return 1;
            }
            if let Err(error) = check_provider(provider) {
                eprintln!("duned auth: {}", error.message);
                return 1;
            }
            let key = match read_key(driver, provider) {
                Ok(key) => key,
                Err(message) => {
                    eprintln!("duned auth: {message}");
                    return 1;
                }
            };
            let entry = match set(home, driver, provider, &key, None, false) {
                Ok(entry) => entry,
                Err(error) => {
                    eprintln!("duned auth: {}", error.message);
                    // The 409 for a login that is already there is worth its own sentence: the
                    // fix is a different command, not a retype of the key.
                    if error.code == "credential_exists" {
                        eprintln!(
                            "duned auth: remove it first (`duned auth rm {driver} {provider}`), or \
                             overwrite it from the app with `replace`"
                        );
                    }
                    return 1;
                }
            };
            let driver = match driver_fn(driver) {
                Ok(driver) => driver,
                Err(error) => {
                    eprintln!("duned auth: {}", error.message);
                    return 1;
                }
            };
            let check = verify(home, driver).await;
            let installed = crate::bot_admin::program_installed(driver.program, path_env.as_deref());
            let path = credentials_path(home, driver.id);

            // The audit line, from the CLI too: the route is not the only writer.
            let audit = crate::audit::AuditLog::in_dir(home);
            audit.emit(
                "harness.credential_set",
                crate::audit::Event {
                    device: Some("cli"),
                    method: Some(driver.id),
                    outcome: Some("stored"),
                    reason: Some(entry.provider.as_str()),
                    ..Default::default()
                },
            );

            if *json {
                let report = json!({
                    "driver": driver.id,
                    "provider": entry.provider,
                    "label": entry.label,
                    "mask": entry.mask,
                    "stored": true,
                    "installed": installed,
                    "configured": check.ok,
                    "message": check.message,
                    "check": check,
                    "path": path.to_string_lossy(),
                });
                println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
                return 0;
            }
            println!("{}: {} saved ({})", driver.id, entry.provider, entry.mask);
            println!("  file: {}", path.display());
            if check.ok {
                println!("  check: accepted — {}", check.message);
            } else {
                println!("  check: not accepted — {}", check.message);
            }
            0
        }
        crate::cli::AuthCommand::Remove { driver: id, provider, json } => {
            let removed = match remove(home, id, provider.as_deref()) {
                Ok(removed) => removed,
                Err(error) => {
                    eprintln!("duned auth: {}", error.message);
                    return 1;
                }
            };
            let driver = match driver_fn(id) {
                Ok(driver) => driver,
                Err(error) => {
                    eprintln!("duned auth: {}", error.message);
                    return 1;
                }
            };
            let audit = crate::audit::AuditLog::in_dir(home);
            audit.emit(
                "harness.credential_removed",
                crate::audit::Event {
                    device: Some("cli"),
                    method: Some(driver.id),
                    outcome: Some(if removed > 0 { "removed" } else { "missing" }),
                    reason: Some(provider.as_deref().unwrap_or("all")),
                    ..Default::default()
                },
            );
            if removed == 0 {
                eprintln!(
                    "duned auth: `{}` holds no credential for {}; nothing was removed",
                    driver.id,
                    provider.as_deref().unwrap_or("any provider")
                );
                return 1;
            }
            if *json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "driver": driver.id,
                        "provider": provider,
                        "removed": removed,
                        "configured": false,
                    }))
                    .unwrap_or_default()
                );
                return 0;
            }
            println!(
                "{}: removed {} {}",
                driver.id,
                removed,
                if provider.is_some() { "credential" } else { "credential(s)" }
            );
            0
        }
    }
}

/// `driver` shadows the parameter name in the match arms above; this is the free function.
fn driver_fn(id: &str) -> Result<&'static Driver, CredentialError> {
    driver(id)
}
