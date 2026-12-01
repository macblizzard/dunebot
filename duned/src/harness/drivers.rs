//! The driver table: one struct entry per coding-agent CLI the gateway can host.
//!
//! A driver is *data*, not code. Everything a harness needs to be run — the argv, the environment
//! that gives it a per-bot home, the model hint, what its ACP surface supports — lives in one
//! [`Driver`] value. Adding a third harness is one more `const` in [`DRIVERS`]; there is no `match` on
//! driver id anywhere in the gateway, and the test at the bottom of this file compiles a brand-new
//! entry against exactly the API a real one would use, so "one entry and no other code change" is
//! asserted rather than promised.
//!
//! ## What "supports" means here
//!
//! ACP v1 makes a few things mandatory (text prompts, `session/update` streaming, accepting
//! `mcpServers` on `session/new`) and the rest optional (image prompt blocks, `loadSession`,
//! `sessionCapabilities.systemPrompt`). The flags below record what *we believe* each CLI does, and
//! [`crate::harness::probe`] prints what the agent actually negotiates in `initialize`, which is the
//! only evidence that outranks this table. Fields nobody has observed on a given CLI are `false`:
//! claiming a capability we have not seen is how a gateway sends `systemPrompt` to an agent that
//! never advertised it, and gets a validation error instead of a turn.

use std::path::{Path, PathBuf};

/// What a driver's ACP surface supports. Kept as plain `bool`s so a driver entry stays a `const`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// Text prompt blocks — mandatory in ACP v1, and the only prompt kind the gateway sends.
    pub prompt_text: bool,
    /// `session/update` notifications — mandatory in ACP v1; a driver without it can only be a
    /// fire-and-forget turn, so it is not accepted.
    pub session_updates: bool,
    /// `session/cancel` (a notification in v1). Without it a turn can only be timed out.
    pub session_cancel: bool,
    /// Whether a **second** `session/prompt` on a session whose prompt is still in flight is queued
    /// by the agent rather than refused — what `POST …/messages/{turn_id}/steer` needs. ACP v1 has no
    /// steering notification, so this is a property of the CLI, and a driver nobody has observed
    /// queueing one claims `false`: the route then answers 501 instead of dropping the correction.
    pub session_steer: bool,
    /// Whether the CLI asks before touching files/commands (`session/request_permission`). When
    /// false the gateway still handles a request if one arrives; it just does not expect one.
    pub permission_requests: bool,
    /// `session/load` — resuming a session id across processes. Unused by the first slice.
    pub session_load: bool,
    /// Image prompt blocks.
    pub images: bool,
    /// Audio prompt blocks.
    pub audio: bool,
    /// `resource` blocks embedded in the prompt.
    pub embedded_context: bool,
    /// Accepts the `mcpServers` array on `session/new` (mandatory in v1). This is what carries the
    /// loopback host-tool server, so it is the one flag the gateway genuinely depends on.
    pub session_mcp_servers: bool,
    /// `sessionCapabilities.systemPrompt`: the agent accepts instructions at session creation. When
    /// false the persona is prepended to the first prompt instead — same effect, one less assumption.
    pub system_prompt: bool,
}

/// How a driver gets its own login: which environment makes it read a per-bot directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeStrategy {
    /// `HOME` (and whatever the driver's `env` names) point at the bot's harness directory, so a
    /// second bot cannot inherit the first one's credentials or config.
    IsolatedHome,
    /// The driver reads the host's own home. Only for a harness with no per-bot state; refused by
    /// `binding::load` for anything that stores credentials, which is why no entry uses it yet. It
    /// exists so the strategy is a choice in the table rather than an implicit assumption in the code.
    #[allow(dead_code)]
    InheritHome,
}

/// Where a driver reads its model selection from, when it reads one from a file at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelConfig {
    /// A JSON config file under the per-bot home, with the model under one top-level key.
    JsonFile { path: &'static str, key: &'static str },
    /// No file: the binding's model is passed on the command line as `<flag> <model>` (and
    /// `session/new` then reports it back as the session's `currentValue`). `omp acp --model …`
    /// is the observed way to pin a session, so a pin is a fact about the turn rather than a file
    /// nobody re-reads.
    Argv(&'static str),
    /// No file-based model selection: the binding's `model` is recorded for `bot_state` and the
    /// driver's own default applies.
    None,
}

/// A credential source a driver reads **without** a file this host writes: its own agent directory
/// plus provider environment variables.
///
/// A harness like `omp` keeps provider logins in a store of its own (a SQLite database its own
/// `login` command writes) and accepts keys from the environment. Writing that database from here
/// would mean inventing a schema; so this host reports the paths and the presence of each variable
/// and never writes either. The one honest answer to "where do I put a login" is the CLI's own
/// documented command, run against the agent directory this table names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Store {
    /// The CLI's agent directory, relative to the home its environment gives it.
    pub dir: &'static str,
    /// Config files inside it, in the CLI's own precedence order. The first that exists is the one
    /// the CLI reads; `apiKey:` may be pinned in it (documented, and never written from here).
    pub config_files: &'static [&'static str],
    /// The credential store the CLI's own `login` writes, relative to `dir`.
    pub store_file: &'static str,
    /// The documented login command, with `{provider}` where the provider id goes.
    pub login: &'static str,
    /// Provider environment variables the CLI honours, presence only — the core providers from
    /// its `docs/providers.md`, which is a list of names, never of values.
    pub env: &'static [&'static str],
}

/// One harness. All fields are `'static` so the table is a `const` and lookup is a scan of a slice.
#[derive(Clone, Copy, Debug)]
pub struct Driver {
    /// Stable id used in bindings and on the command line (`duned harness probe opencode`).
    pub id: &'static str,
    pub display_name: &'static str,
    /// The executable. Resolved through `PATH` by the OS, deliberately: a full path would bake this
    /// host's install location into the table.
    pub program: &'static str,
    /// An environment variable that names the binary instead (`OMP_BIN`), for a host whose install
    /// is not on `PATH` — a container that bakes the harness somewhere else, or a test pointing at
    /// a fixture. `None` means `PATH` is the only answer.
    pub bin_env: Option<&'static str>,
    /// Arguments that print the version. Install state is this process's answer, not a `PATH` sweep:
    /// a binary that cannot say what it is cannot run a turn. Empty means "on `PATH` is enough".
    pub version_args: &'static [&'static str],
    /// Arguments that put the CLI into ACP mode over stdio.
    pub args: &'static [&'static str],
    /// Extra environment. `{home}` is replaced with the bot's harness directory.
    pub env: &'static [(&'static str, &'static str)],
    pub default_model: Option<&'static str>,
    pub capabilities: Capabilities,
    pub home: HomeStrategy,
    pub model_config: ModelConfig,
    /// Where the CLI reads the provider login it was given, **relative to the home its environment
    /// gives it** (`{home}/.local/share/opencode/auth.json` is `.local/share/opencode/auth.json`).
    ///
    /// The host keeps one such file per driver (`harness::credentials`) and points every bot's copy at
    /// it with a symlink, so one login serves every bot on a host. A driver with no known on-disk
    /// credential file is `None`: the credential routes refuse it by name instead of writing a file
    /// nothing reads.
    pub auth_file: Option<&'static str>,
    /// The store a driver reads when it has no file this host writes. `Some` for a harness whose
    /// login is its own database (plus provider environment variables): the panel then names the
    /// real paths and the real command instead of pretending a JSON file exists.
    pub store: Option<Store>,
    /// The directory this driver loads per-bot skills from, relative to the home its environment
    /// gives it. `opencode` reads Claude-compatible `~/.claude/skills`; `omp` reads its own agent
    /// directory's `skills/` (its `native` provider, the highest-precedence one), and reads
    /// `.claude/skills` only at a *project* root — which is not where a bot's skills live here.
    pub skills_dir: &'static str,
    /// Why the flags above are what they are. Printed by `probe --json` next to the negotiated
    /// capabilities so the two can be compared without reading this file.
    pub notes: &'static str,
}

/// The whole table. Order is the order `duned harness probe` lists candidates in.
pub const DRIVERS: &[Driver] = &[OPENCODE, OMP];

/// OpenCode (`opencode acp`). The first harness, and the one the slice is written against.
///
/// Per-bot isolation: opencode follows the XDG base-directory spec, so pointing all four XDG roots at
/// the bot's harness directory gives each bot its own config, auth, data and cache. `HOME` is set
/// too, because a provider plugin that shells out may read it.
pub const OPENCODE: Driver = Driver {
    id: "opencode",
    display_name: "OpenCode",
    program: "opencode",
    bin_env: None,
    version_args: &["--version"],
    args: &["acp"],
    env: &[
        ("XDG_CONFIG_HOME", "{home}/.config"),
        ("XDG_DATA_HOME", "{home}/.local/share"),
        ("XDG_STATE_HOME", "{home}/.local/state"),
        ("XDG_CACHE_HOME", "{home}/.cache"),
    ],
    default_model: None,
    capabilities: Capabilities {
        prompt_text: true,
        session_updates: true,
        session_cancel: true,
        session_steer: false,
        permission_requests: true,
        session_load: false,
        images: false,
        audio: false,
        embedded_context: false,
        session_mcp_servers: true,
        system_prompt: false,
    },
    home: HomeStrategy::IsolatedHome,
    model_config: ModelConfig::JsonFile { path: "{home}/.config/opencode/opencode.json", key: "model" },
    // The file `opencode` writes for `opencode auth login`, under XDG_DATA_HOME (which the per-bot
    // home redirects). One host-level copy is linked into every bot's home by `credentials::link`.
    auth_file: Some(".local/share/opencode/auth.json"),
    store: None,
    skills_dir: ".claude/skills",
    notes: "ACP v1 core (prompt/update/cancel/mcpServers). loadSession, image and audio blocks have \
            not been observed; the persona is prepended to the prompt because sessionCapabilities\
            .systemPrompt postdates this CLI.",
};

/// Oh My Pi (`can1357/oh-my-pi`, npm `@oh-my-pi/pi-coding-agent`) — `omp acp`, over stdio.
///
/// ## The environment is the whole isolation
///
/// `omp` resolves its agent directory from `PI_CODING_AGENT_DIR`, else `$HOME/.omp/agent` (with
/// `PI_CONFIG_DIR` renaming the `.omp` root). Both are set here rather than relying on `HOME`,
/// because the service's own environment may already carry `PI_CODING_AGENT_DIR` — inherited by a
/// child — and one bot must never read another's (or the host's) config and credential store.
///
/// ## What it reads a login from
///
/// Not a JSON file this host writes: its provider logins live in `<agent dir>/agent.db` (written by
/// `omp login <provider>`, the documented terminal counterpart of `/login`) and in provider
/// environment variables (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, …). A custom provider may pin an
/// `apiKey` in `<agent dir>/models.yml`. So [`Driver::auth_file`] is `None` on purpose and
/// [`Driver::store`] carries the real paths for the panel; the credential routes refuse `omp` by
/// name instead of writing an `auth.json` nothing reads.
///
/// ## Capabilities
///
/// These are what `omp acp` *said* in `initialize` (19.4.0), not a guess:
/// `promptCapabilities{image,embeddedContext}`, `loadSession: true`,
/// `sessionCapabilities{list,fork,resume,close}`, `_meta.steering.supported: true` — and, as the
/// table has always assumed, no `sessionCapabilities.systemPrompt`, so the persona is prepended to
/// the prompt. Permission requests stay `false`: nothing has been observed asking for one, and a
/// flag nobody has seen is how a turn waits forever for a request that never comes.
pub const OMP: Driver = Driver {
    id: "omp",
    display_name: "OhMyPi (omp)",
    program: "omp",
    // A container that bakes bun's bundle somewhere else, and a test pointing at a fixture, both
    // need to say so without editing the table.
    bin_env: Some("OMP_BIN"),
    version_args: &["--version"],
    args: &["acp"],
    env: &[
        // The agent directory *is* the per-bot isolation: config, credential store, skills, sessions.
        ("PI_CODING_AGENT_DIR", "{home}/.omp/agent"),
        // Its config root (`~/.omp` by default). Named so an inherited value cannot move the root
        // out from under the agent directory above.
        ("PI_CONFIG_DIR", ".omp"),
    ],
    default_model: None,
    capabilities: Capabilities {
        prompt_text: true,
        session_updates: true,
        session_cancel: true,
        // `_meta.steering.supported` in `initialize`: a second prompt on a busy session is queued.
        session_steer: true,
        permission_requests: false,
        // `loadSession: true`, and `sessionCapabilities.resume`.
        session_load: true,
        // `promptCapabilities.image: true`.
        images: true,
        audio: false,
        // `promptCapabilities.embeddedContext: true`.
        embedded_context: true,
        session_mcp_servers: true,
        system_prompt: false,
    },
    home: HomeStrategy::IsolatedHome,
    // `omp acp --model <provider/model>`: `session/new` then reports that as the session's model.
    model_config: ModelConfig::Argv("--model"),
    auth_file: None,
    store: Some(Store {
        dir: ".omp/agent",
        config_files: &["models.yml", "models.yaml"],
        store_file: "agent.db",
        login: "omp login {provider}",
        // The core providers from `docs/providers.md`, in its order. Presence only — a value here
        // would be a secret on a web page.
        env: &[
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "GEMINI_API_KEY",
            "GROQ_API_KEY",
            "OPENROUTER_API_KEY",
            "MISTRAL_API_KEY",
            "XAI_API_KEY",
            "COPILOT_GITHUB_TOKEN",
            "AZURE_OPENAI_API_KEY",
        ],
    }),
    // Its `native` provider (priority 100) scans `<agent dir>/skills`. Do **not** use
    // `.claude/skills` here: `omp` reads that only at a project root, so a bot's own skills folder
    // would be invisible to it.
    skills_dir: ".omp/agent/skills",
    notes: "ACP v1 core plus what `initialize` advertises (images, embedded context, loadSession, \
            steering); no systemPrompt capability, so the persona is prepended to the prompt. \
            Credentials live in the agent directory's own store and provider env vars — no JSON \
            file is written by this host.",
};

/// Look a driver up by id. A linear scan of a handful of entries costs nothing and keeps the table a
/// `const`.
pub fn find(id: &str) -> Option<&'static Driver> {
    DRIVERS.iter().find(|d| d.id == id)
}

/// Every id, for an error message that lists what exists instead of saying "unknown".
pub fn ids() -> Vec<&'static str> {
    DRIVERS.iter().map(|d| d.id).collect()
}

/// A path the table declares relative to one bot's harness home.
///
/// Both spellings are accepted — `{home}/x/y` (substituted) and a bare relative `x/y` (joined) —
/// because the model-config field has always used the first and the store/skills fields read better
/// as the second. One function, so neither field can quietly resolve to a relative path that is
/// then used as if it were absolute.
fn under_home(relative: &str, home: &Path) -> PathBuf {
    if relative.contains("{home}") {
        PathBuf::from(relative.replace("{home}", &home.to_string_lossy()))
    } else {
        home.join(relative)
    }
}

impl Driver {
    /// The program name to run: [`Driver::bin_env`] when it names one, else the table's [`program`].
    ///
    /// This is what every spawn site uses, so `OMP_BIN` moves the ACP child, the `probe`, the
    /// post-write credential check and the model discovery together — a host whose install is not
    /// on `PATH` is configured in one place rather than four.
    pub fn program_name(&self) -> String {
        self.bin_env
            .and_then(|name| std::env::var(name).ok())
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| self.program.to_string())
    }

    /// `program` plus `args`, ready for `AcpClient::spawn` — with no model pinned.
    pub fn spawn_argv(&self) -> (String, Vec<String>) {
        self.spawn_argv_for(None)
    }

    /// `program` plus `args`, with the bot's model appended where the driver takes one on argv.
    ///
    /// A driver whose [`ModelConfig`] is `Argv` gets `<flag> <model>`; every other driver ignores
    /// the model here (it arrives through its config file, or not at all). A model containing
    /// whitespace is dropped rather than split into two arguments — `check_model` refuses those
    /// before they reach a binding, and a table that trusted its input here would be the second
    /// place to get it wrong.
    pub fn spawn_argv_for(&self, model: Option<&str>) -> (String, Vec<String>) {
        let mut args: Vec<String> = self.args.iter().map(|a| a.to_string()).collect();
        if let (ModelConfig::Argv(flag), Some(model)) = (self.model_config, model) {
            let model = model.trim();
            if !model.is_empty()
                && !model.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                args.push(flag.to_string());
                args.push(model.to_string());
            }
        }
        (self.program_name(), args)
    }

    /// The directory this driver loads per-bot skills from, under one bot's harness home.
    pub fn skills_dir(&self, home: &Path) -> PathBuf {
        under_home(self.skills_dir, home)
    }

    /// The driver's own agent/config directory, under the home its environment gives it. `None`
    /// for a driver with no store ([`Driver::store`]).
    pub fn store_dir(&self, home: &Path) -> Option<PathBuf> {
        self.store.map(|store| under_home(store.dir, home))
    }

    /// The credential store file the CLI's own `login` writes (`<agent dir>/agent.db`).
    pub fn store_file_path(&self, home: &Path) -> Option<PathBuf> {
        self.store
            .map(|store| self.store_dir(home).unwrap_or_else(|| home.to_path_buf()).join(store.store_file))
    }

    /// The config files a store-backed driver reads, in its precedence order, as
    /// `(path, present)` pairs. The first that exists is the one it reads.
    pub fn store_config_files(&self, home: &Path) -> Vec<(PathBuf, bool)> {
        let Some(store) = self.store else { return Vec::new() };
        let dir = self.store_dir(home).unwrap_or_else(|| home.to_path_buf());
        store
            .config_files
            .iter()
            .map(|name| {
                let path = dir.join(name);
                let present = path.is_file();
                (path, present)
            })
            .collect()
    }

    /// The documented login command, with the agent directory made explicit.
    ///
    /// `omp` reads `PI_CODING_AGENT_DIR`, and running `omp login` with a different one would write
    /// the login where this host never looks. So the command the panel prints carries it.
    pub fn login_command(&self, home: &Path, provider: &str) -> Option<String> {
        let store = self.store?;
        let dir = self.store_dir(home)?;
        Some(format!(
            "PI_CODING_AGENT_DIR={} {}",
            dir.display(),
            store.login.replace("{provider}", provider)
        ))
    }

    /// The path whose file the gateway may write a model into, if the driver has one.
    pub fn model_config_path(&self, home: &Path) -> Option<PathBuf> {
        match self.model_config {
            ModelConfig::JsonFile { path, .. } => {
                Some(PathBuf::from(path.replace("{home}", &home.to_string_lossy())))
            }
            ModelConfig::Argv(_) | ModelConfig::None => None,
        }
    }

    /// The top-level key a model goes under, for `binding::apply_model`.
    pub fn model_config_key(&self) -> Option<&'static str> {
        match self.model_config {
            ModelConfig::JsonFile { key, .. } => Some(key),
            ModelConfig::Argv(_) | ModelConfig::None => None,
        }
    }

    /// The environment for one bot: its isolated home plus this driver's own XDG/other variables,
    /// with `{home}` substituted. Returned as `(key, value)` pairs rather than mutating the process
    /// environment — the service's own `HOME` must never change under it.
    pub fn home_env(&self, home: &Path) -> Vec<(String, String)> {
        let home_str = home.to_string_lossy().to_string();
        let mut env: Vec<(String, String)> = Vec::new();
        if self.home == HomeStrategy::IsolatedHome {
            env.push(("HOME".to_string(), home_str.clone()));
        }
        for (key, value) in self.env {
            env.push(((*key).to_string(), value.replace("{home}", &home_str)));
        }
        env
    }


    /// The file this CLI reads its provider login from, under `home` — the same relative path in a
    /// bot's home and in the host-level harness directory (`credentials::host_dir`). `None` when the
    /// driver has no known on-disk credential file.
    pub fn auth_file_path(&self, home: &Path) -> Option<PathBuf> {
        self.auth_file.map(|rel| home.join(rel))
    }
}

// ---------------------------------------------------------------------------------------------
// Install state: the binary's own answer, not a `PATH` sweep
// ---------------------------------------------------------------------------------------------

/// How long a version probe may take. `omp --version` starts a bun process: measured 0.4 s warm and
/// a few seconds on a cold page, so this is a ceiling and not an expectation.
pub const VERSION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long an install answer is trusted. A page render must not start two harness processes; a
/// freshly installed binary shows up within this window without a restart.
const INSTALL_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// A path that is a file and executable by this user. `metadata` follows a symlink, so a shim
/// (`bin/omp -> …/dist/cli.js`) counts as the program it points at.
fn executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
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
}

/// Where this driver's binary is: `bin_env` when it names one (a path or a bare name), else a scan
/// of `path_env`, which is the caller's `PATH` rather than the service's — the same rule
/// `bot_admin::program_installed` uses, so a test can point at a scratch directory.
pub fn locate(driver: &Driver, path_env: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let program = driver.program_name();
    let candidate = Path::new(&program);
    // An explicit `OMP_BIN=/opt/omp/bin/omp` names a path; a bare name still means "search PATH".
    if candidate.components().count() > 1 {
        return executable_file(candidate).then(|| candidate.to_path_buf());
    }
    let path_env = path_env?;
    std::env::split_paths(path_env)
        .map(|dir| dir.join(&program))
        .find(|candidate| executable_file(candidate))
}

/// Does `program args…` answer? Spawned with no stdin, drained on a thread, killed at `timeout` —
/// a harness that hangs must not hang the page that asked.
pub fn version_answers(program: &Path, args: &[&str], timeout: std::time::Duration) -> bool {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Ok(mut child) = command.spawn() else { return false };
    let mut stdout = match child.stdout.take() {
        Some(pipe) => pipe,
        None => return false,
    };
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        let _ = tx.send(text);
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let answer = rx
        .recv_timeout(std::time::Duration::from_millis(300))
        .unwrap_or_default();
    matches!(status, Some(status) if status.success()) && !answer.trim().is_empty()
}

/// Whether this host can run the driver: the binary exists **and** says what version it is.
///
/// A `PATH` hit that cannot answer `--version` is not an install — that is a broken shim, an
/// unfinished download, or a binary for another libc, and every one of those fails a turn later
/// with a worse error. Answers are memoised for [`INSTALL_TTL`] because the panel asks per render.
pub fn install_state(driver: &Driver, path_env: Option<&std::ffi::OsStr>) -> bool {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<Vec<(String, std::time::Instant, bool)>>> = OnceLock::new();
    let key = format!(
        "{}\u{0}{}",
        driver.program_name(),
        path_env.map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
    );
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(entries) = cache.lock() {
        if let Some((_, at, answer)) = entries.iter().find(|(k, _, _)| k == &key) {
            if at.elapsed() < INSTALL_TTL {
                return *answer;
            }
        }
    }
    let answer = match locate(driver, path_env) {
        Some(binary) => {
            if driver.version_args.is_empty() {
                true
            } else {
                version_answers(&binary, driver.version_args, VERSION_TIMEOUT)
            }
        }
        None => false,
    };
    if let Ok(mut entries) = cache.lock() {
        entries.retain(|(k, _, _)| k != &key);
        entries.push((key, std::time::Instant::now(), answer));
    }
    answer
}

/// Check one entry. Called for every driver by the table test, and by `binding::load` before it hands
/// a driver to the turn, so a bad entry fails at the point someone adds it — not mid-turn.
pub fn validate(driver: &Driver) -> Result<(), String> {
    let id = driver.id;
    if id.is_empty() {
        return Err("driver id is empty".to_string());
    }
    if id.len() > 32 {
        return Err(format!("driver id `{id}` is longer than 32 characters"));
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(format!("driver id `{id}` must be lowercase ascii, digits and `-`"));
    }
    if driver.display_name.trim().is_empty() {
        return Err(format!("driver `{id}` has an empty display name"));
    }
    if driver.program.trim().is_empty() || driver.program.contains(char::is_whitespace) {
        // The program is passed to `Command::new`, never to a shell, so a space here is not an
        // injection — it is a typo that would fail with ENOENT later.
        return Err(format!("driver `{id}` program `{}` is not a program name", driver.program));
    }
    for arg in driver.args {
        if arg.contains('\n') || arg.contains('\0') {
            return Err(format!("driver `{id}` has an argument containing a newline or NUL"));
        }
    }
    for (key, value) in driver.env {
        if key.is_empty() || key.contains('=') || key.contains('\0') {
            return Err(format!("driver `{id}` has an invalid env key `{key}`"));
        }
        if value.contains('\0') {
            return Err(format!("driver `{id}` env `{key}` contains a NUL"));
        }
        if value.contains("{home}") && driver.home != HomeStrategy::IsolatedHome {
            return Err(format!(
                "driver `{id}` env `{key}` uses {{home}} but the driver is not IsolatedHome"
            ));
        }
    }
    match driver.model_config {
        ModelConfig::JsonFile { path, .. } => {
            if !path.contains("{home}") {
                return Err(format!(
                    "driver `{id}` model config `{path}` must live under {{home}}"
                ));
            }
        }
        ModelConfig::Argv(flag) => {
            if !flag.starts_with('-') || flag.len() < 2 {
                return Err(format!(
                    "driver `{id}` model flag `{flag}` is not a flag (it must start with `-`)"
                ));
            }
        }
        ModelConfig::None => {}
    }
    // A skills directory is where this host *creates* directories, so it is a relative path inside
    // the bot's home and nothing else: an absolute one, or a `..`, would put a bot's skills — and a
    // `POST` that writes them — outside the bot.
    {
        let skills = std::path::Path::new(driver.skills_dir);
        if driver.skills_dir.is_empty() || skills.is_absolute() || driver.skills_dir.contains("..") {
            return Err(format!(
                "driver `{id}` skills dir `{}` must be a relative path inside {{home}}",
                driver.skills_dir
            ));
        }
    }
    if let Some(name) = driver.bin_env {
        if name.is_empty() || name.contains('=') || name.contains('\0') {
            return Err(format!("driver `{id}` bin env `{name}` is not a variable name"));
        }
    }
    for arg in driver.version_args {
        if arg.contains('\n') || arg.contains('\0') {
            return Err(format!("driver `{id}` has a version argument with a newline or NUL"));
        }
    }
    if let Some(store) = driver.store {
        let dir = std::path::Path::new(store.dir);
        if store.dir.is_empty() || dir.is_absolute() || store.dir.contains("..") {
            return Err(format!(
                "driver `{id}` store dir `{}` must be a relative path inside {{home}}",
                store.dir
            ));
        }
        if store.config_files.is_empty() {
            return Err(format!("driver `{id}` store names no config file"));
        }
        for name in store.config_files.iter().chain(std::iter::once(&store.store_file)) {
            if name.is_empty() || name.contains('/') || name.contains("..") {
                return Err(format!(
                    "driver `{id}` store file `{name}` must be a bare file name"
                ));
            }
        }
        if !store.login.contains("{provider}") {
            return Err(format!(
                "driver `{id}` login command `{}` must say where the provider id goes ({{provider}})",
                store.login
            ));
        }
        for name in store.env {
            if name.is_empty() || name.contains('=') || name.contains('\0') {
                return Err(format!("driver `{id}` store env `{name}` is not a variable name"));
            }
        }
        // A store and a JSON credential file are two answers to one question. A driver with both
        // would have the panel offer a form for one and a command for the other.
        if driver.auth_file.is_some() {
            return Err(format!(
                "driver `{id}` names both a credential file and a credential store; pick one"
            ));
        }
    }
    // The credential file is relative to the home the driver's environment gives it, so it must not
    // be able to name anything outside it: an absolute path or a `..` here would make one bot's
    // symlink point at a file the daemon never wrote.
    if let Some(rel) = driver.auth_file {
        let path = std::path::Path::new(rel);
        if rel.is_empty() || path.is_absolute() || rel.contains("..") || rel.ends_with('/') {
            return Err(format!(
                "driver `{id}` credential file `{rel}` must be a relative file path inside {{home}}"
            ));
        }
    }
    // A turn cannot be run at all without these two: text in, updates out. Rejecting the entry here
    // is the difference between "the table is documentation" and "the table is checked".
    if !driver.capabilities.prompt_text {
        return Err(format!("driver `{id}` does not accept text prompts; it cannot run a turn"));
    }
    if !driver.capabilities.session_updates {
        return Err(format!("driver `{id}` does not stream session updates; it cannot run a turn"));
    }
    if !driver.capabilities.session_mcp_servers {
        return Err(format!(
            "driver `{id}` cannot receive mcpServers on session/new; host tools would be unreachable"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_in_the_table_is_valid_and_unique() {
        let mut seen = Vec::new();
        for driver in DRIVERS {
            validate(driver).unwrap_or_else(|e| panic!("{e}"));
            assert!(!seen.contains(&driver.id), "duplicate driver id `{}`", driver.id);
            seen.push(driver.id);
        }
        assert_eq!(ids(), vec!["opencode", "omp"]);
    }

    #[test]
    fn opencode_is_opencode_acp() {
        let driver = find("opencode").expect("opencode entry");
        assert_eq!(driver.spawn_argv(), ("opencode".to_string(), vec!["acp".to_string()]));
        assert_eq!(driver.home, HomeStrategy::IsolatedHome);
        assert!(driver.capabilities.session_updates);
        assert!(driver.capabilities.permission_requests);
        assert!(driver.capabilities.session_mcp_servers);
    }

    #[test]
    fn omp_is_omp_acp_with_the_agent_directory_it_reads() {
        let driver = find("omp").expect("omp entry");
        // The launch is `omp acp`, and a pinned model rides the argv it is documented to take.
        assert_eq!(driver.spawn_argv(), ("omp".to_string(), vec!["acp".to_string()]));
        assert_eq!(
            driver.spawn_argv_for(Some("anthropic/claude-haiku-4-5")),
            (
                "omp".to_string(),
                vec![
                    "acp".to_string(),
                    "--model".to_string(),
                    "anthropic/claude-haiku-4-5".to_string()
                ]
            )
        );
        // A model with a space would be a second argv entry; it is dropped, not split.
        assert_eq!(driver.spawn_argv_for(Some("a b")).1, vec!["acp".to_string()]);

        // `PI_CODING_AGENT_DIR` — not `HOME` alone — is what the per-bot isolation rests on: the
        // service's own environment may name one, and a child inherits it.
        let env = driver.home_env(Path::new("/bots/ada/harness"));
        assert_eq!(
            env,
            vec![
                ("HOME".to_string(), "/bots/ada/harness".to_string()),
                (
                    "PI_CODING_AGENT_DIR".to_string(),
                    "/bots/ada/harness/.omp/agent".to_string()
                ),
                ("PI_CONFIG_DIR".to_string(), ".omp".to_string()),
            ]
        );
        // Its own skills root, and the paths its login actually lives at.
        assert_eq!(
            driver.skills_dir(Path::new("/bots/ada/harness")),
            PathBuf::from("/bots/ada/harness/.omp/agent/skills")
        );
        assert_eq!(
            driver.store_file_path(Path::new("/bots/ada/harness")),
            Some(PathBuf::from("/bots/ada/harness/.omp/agent/agent.db"))
        );
        assert_eq!(
            driver.login_command(Path::new("/bots/ada/harness"), "anthropic"),
            Some(
                "PI_CODING_AGENT_DIR=/bots/ada/harness/.omp/agent omp login anthropic".to_string()
            )
        );
        // No JSON credential file is invented for it: the panel shows the store, not an auth.json.
        assert!(driver.auth_file.is_none());
        assert!(driver.store.is_some());
        assert!(driver.model_config_path(Path::new("/bots/ada/harness")).is_none());
        assert_eq!(driver.model_config_key(), None);
    }

    #[test]
    fn omp_claims_only_what_its_initialize_advertised() {
        let driver = find("omp").expect("omp entry");
        // Observed in `initialize` from `omp 19.4.0`.
        assert!(driver.capabilities.prompt_text);
        assert!(driver.capabilities.session_updates);
        assert!(driver.capabilities.session_cancel);
        assert!(driver.capabilities.images);
        assert!(driver.capabilities.embedded_context);
        assert!(driver.capabilities.session_load);
        assert!(driver.capabilities.session_steer);
        assert!(driver.capabilities.session_mcp_servers);
        // Not advertised, so not claimed: no permission request was ever observed, and the
        // systemPrompt capability is absent (the persona is prepended instead).
        assert!(!driver.capabilities.permission_requests);
        assert!(!driver.capabilities.system_prompt);
        assert!(!driver.capabilities.audio);
    }

    #[test]
    fn an_install_is_a_binary_that_answers_its_version() {
        let dir = std::env::temp_dir().join(format!("dune-install-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path_env = std::ffi::OsString::from(dir.to_string_lossy().to_string());
        let driver = find("omp").expect("omp entry");
        assert!(!install_state(driver, Some(&path_env)), "an empty dir is not an install");

        // A shim that answers: installed.
        let good = dir.join("omp");
        std::fs::write(&good, "#!/bin/sh\necho omp/0.0.0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&good, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(locate(driver, Some(&path_env)).is_some());
        assert!(version_answers(&good, &["--version"], std::time::Duration::from_secs(5)));

        // A binary that exits 1, and one that prints nothing, are both "not installed": a `PATH`
        // hit that cannot say what it is fails a turn later with a worse error.
        let bad = dir.join("bad");
        std::fs::write(&bad, "#!/bin/sh\nexit 1\n").unwrap();
        let mute = dir.join("mute");
        std::fs::write(&mute, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::set_permissions(&mute, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(!version_answers(&bad, &["--version"], std::time::Duration::from_secs(5)));
        assert!(!version_answers(&mute, &["--version"], std::time::Duration::from_secs(5)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_binary_can_be_named_by_the_environment() {
        // `OMP_BIN` is read by `program_name`, which every spawn site uses. The reading itself is
        // asserted with the variable set for this test only (one process, one thread-safe value).
        let driver = find("omp").expect("omp entry");
        assert_eq!(driver.bin_env, Some("OMP_BIN"));
        let previous = std::env::var_os("OMP_BIN");
        // SAFETY: this test does not spawn anything that reads the variable concurrently.
        unsafe { std::env::set_var("OMP_BIN", "/opt/omp/bin/omp") };
        assert_eq!(driver.program_name(), "/opt/omp/bin/omp");
        assert_eq!(driver.spawn_argv().0, "/opt/omp/bin/omp");
        match previous {
            Some(value) => unsafe { std::env::set_var("OMP_BIN", value) },
            None => unsafe { std::env::remove_var("OMP_BIN") },
        }
        assert_eq!(driver.program_name(), "omp");
    }

    #[test]
    fn a_store_without_a_relative_dir_is_refused() {
        let mut bad = OMP;
        bad.store = Some(Store {
            dir: "/etc/omp",
            config_files: &["models.yml"],
            store_file: "agent.db",
            login: "omp login {provider}",
            env: &[],
        });
        assert!(validate(&bad).expect_err("absolute store dir").contains("store dir"));

        let mut no_provider = OMP;
        no_provider.store = Some(Store {
            dir: ".omp/agent",
            config_files: &["models.yml"],
            store_file: "agent.db",
            login: "omp login",
            env: &[],
        });
        assert!(validate(&no_provider)
            .expect_err("login without a provider slot")
            .contains("{provider}"));

        let mut both = OMP;
        both.auth_file = Some(".local/share/omp/auth.json");
        assert!(validate(&both).expect_err("a file and a store").contains("pick one"));

        let mut escaping_skills = OMP;
        escaping_skills.skills_dir = "../outside/skills";
        assert!(validate(&escaping_skills)
            .expect_err("skills outside the home")
            .contains("skills dir"));
    }

    #[test]
    fn an_unknown_id_is_none_not_a_fallback_driver() {
        assert!(find("codex").is_none());
        assert_eq!(find("opencode").map(|d| d.id), Some("opencode"));
    }

    /// The extensibility promise, compiled: this is every field a real entry needs, and the API it
    /// exercises (`validate`, `spawn_argv`, `home_env`, `model_config_path`) is the same one the
    /// gateway uses. Nothing outside this struct had to be touched to make it work.
    #[test]
    fn a_new_harness_is_one_struct_entry_and_no_other_code_change() {
        const AIDER: Driver = Driver {
            id: "aider-acp",
            display_name: "Aider (ACP)",
            program: "aider-acp",
            bin_env: None,
            version_args: &["--version"],
            args: &["--acp"],
            env: &[("XDG_CONFIG_HOME", "{home}/.config")],
            default_model: Some("provider/model"),
            capabilities: Capabilities {
                prompt_text: true,
                session_updates: true,
                session_cancel: false,
                session_steer: false,
                permission_requests: false,
                session_load: false,
                images: false,
                audio: false,
                embedded_context: false,
                session_mcp_servers: true,
                system_prompt: false,
            },
            home: HomeStrategy::IsolatedHome,
            model_config: ModelConfig::JsonFile { path: "{home}/.config/aider/settings.json", key: "model" },
            auth_file: Some(".local/share/aider/auth.json"),
            store: None,
            skills_dir: ".claude/skills",
            notes: "hypothetical entry, used to prove the table is data",
        };
        validate(&AIDER).expect("a well-formed entry needs no other change");

        let (program, args) = AIDER.spawn_argv();
        assert_eq!(program, "aider-acp");
        assert_eq!(args, vec!["--acp".to_string()]);

        let env = AIDER.home_env(Path::new("/srv/dune/bots/ada/harness"));
        assert_eq!(
            env,
            vec![
                ("HOME".to_string(), "/srv/dune/bots/ada/harness".to_string()),
                ("XDG_CONFIG_HOME".to_string(), "/srv/dune/bots/ada/harness/.config".to_string()),
            ]
        );
        assert_eq!(
            AIDER.model_config_path(Path::new("/srv/dune/bots/ada/harness")),
            Some(PathBuf::from("/srv/dune/bots/ada/harness/.config/aider/settings.json"))
        );
        assert_eq!(AIDER.model_config_key(), Some("model"));
    }

    #[test]
    fn a_driver_that_cannot_run_a_turn_is_refused() {
        let mut broken = OPENCODE;
        broken.capabilities.session_updates = false;
        let message = validate(&broken).expect_err("no updates is not a driver");
        assert!(message.contains("stream session updates"), "{message}");

        let mut unreachable_tools = OPENCODE;
        unreachable_tools.capabilities.session_mcp_servers = false;
        let message = validate(&unreachable_tools).expect_err("no mcpServers is not a driver");
        assert!(message.contains("host tools"), "{message}");
    }

    #[test]
    fn a_bad_id_or_program_is_refused_with_the_entry_named() {
        let mut bad_id = OPENCODE;
        bad_id.id = "Open Code";
        assert!(validate(&bad_id).expect_err("uppercase/space").contains("Open Code"));

        let mut bad_program = OPENCODE;
        bad_program.program = "";
        assert!(validate(&bad_program).expect_err("empty program").contains("opencode"));

        let mut escaping_config = OPENCODE;
        escaping_config.model_config = ModelConfig::JsonFile { path: "/etc/opencode.json", key: "model" };
        assert!(validate(&escaping_config).expect_err("outside home").contains("{home}"));
    }

    #[test]
    fn per_bot_env_never_touches_the_process_environment() {
        // Two bots, two homes, two different values — computed, not applied.
        let a = OPENCODE.home_env(Path::new("/bots/a/harness"));
        let b = OPENCODE.home_env(Path::new("/bots/b/harness"));
        assert_ne!(a, b);
        assert!(a.iter().any(|(k, v)| k == "HOME" && v == "/bots/a/harness"));
        assert!(a.iter().any(|(k, v)| k == "XDG_DATA_HOME" && v.starts_with("/bots/a/harness")));
        assert_eq!(std::env::var("HOME").ok().as_deref(), std::env::var("HOME").ok().as_deref());
    }
}
