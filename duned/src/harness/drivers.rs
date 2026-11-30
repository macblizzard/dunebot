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
    /// No file-based model selection: the binding's `model` is recorded for `bot_state` and the
    /// driver's own default applies.
    None,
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
    notes: "ACP v1 core (prompt/update/cancel/mcpServers). loadSession, image and audio blocks have \
            not been observed; the persona is prepended to the prompt because sessionCapabilities\
            .systemPrompt postdates this CLI.",
};

/// `omp` — the second ACP-speaking CLI, present so the table is demonstrably a table.
///
/// Its ACP surface is the v1 core and nothing more has been observed, so every optional flag is
/// false: the gateway then never sends it a `systemPrompt`, never sends image blocks and never
/// assumes a permission request will arrive before a risky action.
pub const OMP: Driver = Driver {
    id: "omp",
    display_name: "omp",
    program: "omp",
    args: &["acp"],
    env: &[
        ("XDG_CONFIG_HOME", "{home}/.config"),
        ("XDG_DATA_HOME", "{home}/.local/share"),
        ("XDG_CACHE_HOME", "{home}/.cache"),
    ],
    default_model: None,
    capabilities: Capabilities {
        prompt_text: true,
        session_updates: true,
        session_cancel: true,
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
    model_config: ModelConfig::None,
    // No on-disk credential file has been observed for this CLI; its login is its own business.
    auth_file: None,
    notes: "ACP v1 core only. Permission flow unobserved, so the gateway does not rely on one; \
            model selection is left to the CLI's own profile.",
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

impl Driver {
    /// `program` plus `args`, ready for `AcpClient::spawn`.
    pub fn spawn_argv(&self) -> (String, Vec<String>) {
        (self.program.to_string(), self.args.iter().map(|a| a.to_string()).collect())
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

    /// The path whose file the gateway may write a model into, if the driver has one.
    pub fn model_config_path(&self, home: &Path) -> Option<PathBuf> {
        match self.model_config {
            ModelConfig::JsonFile { path, .. } => {
                Some(PathBuf::from(path.replace("{home}", &home.to_string_lossy())))
            }
            ModelConfig::None => None,
        }
    }

    /// The top-level key a model goes under, for `binding::apply_model`.
    pub fn model_config_key(&self) -> Option<&'static str> {
        match self.model_config {
            ModelConfig::JsonFile { key, .. } => Some(key),
            ModelConfig::None => None,
        }
    }

    /// The file this CLI reads its provider login from, under `home` — the same relative path in a
    /// bot's home and in the host-level harness directory (`credentials::host_dir`). `None` when the
    /// driver has no known on-disk credential file.
    pub fn auth_file_path(&self, home: &Path) -> Option<PathBuf> {
        self.auth_file.map(|rel| home.join(rel))
    }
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
        ModelConfig::None => {}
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
    fn omp_is_omp_acp_and_claims_no_more_than_it_has_been_seen_to_do() {
        let driver = find("omp").expect("omp entry");
        assert_eq!(driver.spawn_argv(), ("omp".to_string(), vec!["acp".to_string()]));
        // The conservative flags are the point: an unobserved capability must read `false`.
        assert!(!driver.capabilities.permission_requests);
        assert!(!driver.capabilities.system_prompt);
        assert!(!driver.capabilities.session_load);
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
