//! Per-bot binding: which harness runs this bot, with which model and persona, in which home.
//!
//! One JSON file per bot, at `$DUNE_HOME/bots/BOTID/harness/binding.json`:
//!
//! ```json
//! {
//!   "harness": "opencode",
//!   "model": "anthropic/claude-sonnet-4",
//!   "persona": "You are Aria, the shop's support bot. Be brief."
//! }
//! ```
//!
//! The **home is the isolation boundary**, so it is derived here and nowhere else: every harness
//! process for `BOTID` gets `$DUNE_HOME/bots/BOTID/harness` as `HOME` (plus that driver's XDG
//! variables, see `drivers::Driver::home_env`), which is what keeps one bot's session, config and
//! workspace out of another's, and keeps the MCP file tools confined to the `workspace/` inside that
//! same directory.
//!
//! The **provider login is deliberately not one of the things a home isolates**. `opencode` has one
//! API login on this machine, so `harness/credentials.rs` keeps a single host-level `auth.json` per
//! driver and [`BoundBot::prepare`] points this bot's own path at it with a symlink
//! (`$DUNE_HOME/bots/BOTID/harness/.local/share/opencode/auth.json` → `$DUNE_HOME/harness/opencode/auth.json`).
//! Every bot on the host therefore uses the login the owner typed once in the app; there is no
//! per-bot copy to drift and no per-bot override to get wrong.
//!
//! Validation is deliberately strict at the edge and forgiving in the middle: an unknown `harness`
//! is a hard error that names the drivers that do exist (a typo must not silently boot the default
//! harness with someone else's login), while absent fields take their defaults.

use crate::harness::drivers::{self, Driver};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const BINDING_FILE: &str = "binding.json";
/// The harness a bot runs when it has no binding file yet. OpenCode is first because it is the driver
/// this slice was built and tested against.
pub const DEFAULT_HARNESS: &str = "opencode";
/// A persona is instructions, not a knowledge base. This cap keeps a mis-pasted document from being
/// re-sent in every prompt.
pub const MAX_PERSONA_BYTES: usize = 32 * 1024;
pub const MAX_MODEL_BYTES: usize = 200;
/// The word that means "pictures go to the bot's own model" — the sheet's `Inherit the bot's
/// model` row, spelled the way a `PATCH` may send it. Stored as an absent `aux_model`.
pub const AUX_INHERIT: &str = "inherit";

/// The file's contents. `harness` is required; the other two have defaults because "no model" (the
/// driver's own) and "no persona" are both meaningful.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
    /// The reasoning effort this bot runs at, when its owner picked one (`low`, `medium`, `high`).
    /// Absent means the driver's own default — exactly what an absent `model` means — and it is
    /// written here rather than into the driver's config because no driver in the table declares an
    /// effort key yet: neither `opencode` nor `omp` documents one, and writing a guessed key into a
    /// CLI's config is how a bot stops starting. The field is recorded so the sheet can read back
    /// what it set, and so the day a driver grows the knob there is one place to translate it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The model that looks at pictures, when it is not the bot's own. `inherit` — spelled as an
    /// absent field, so an older binding keeps meaning what it meant — sends images to whatever
    /// answers the bot's turns; any other value is a `provider/model` id the catalogue accepts.
    ///
    /// Beside `model` on purpose: both are "which model answers", and a second file for one of them
    /// would be a second place a turn has to look.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aux_model: Option<String>,
    /// `Some(false)` turns off the host's automatic continuation for this bot (`auto_continue.rs`):
    /// a turn that ends on "I'll now…" is then left alone rather than pushed on. Absent means on,
    /// so every binding written before this field existed keeps the new behaviour, and the host
    /// default is the one the owner gets without configuring anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_continue: Option<bool>,
}

/// A validated binding plus the paths its turn will use. Holding this value is what "this bot may run"
/// means; nothing downstream re-reads the file.
#[derive(Debug, Clone)]
pub struct BoundBot {
    pub bot_id: String,
    /// `$DUNE_HOME` this binding was loaded from — the root the host-level credential file lives
    /// under (`harness/<driver>/auth.json`), which the turn needs to link at.
    pub dune_home: PathBuf,
    pub binding: Binding,
    pub driver: &'static Driver,
    pub harness_home: PathBuf,
    pub workspace: PathBuf,
    pub config_path: PathBuf,
    /// True when no `binding.json` existed and the defaults were used — `duned harness run` says so on
    /// stderr, so an operator is never surprised that a bot ran the default harness.
    pub from_default: bool,
}

#[derive(Debug, Clone)]
pub struct BindingError {
    pub code: &'static str,
    pub message: String,
}

impl BindingError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

impl std::fmt::Display for BindingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for BindingError {}

/// A bot id becomes a path segment, so it is validated as one: no separators, no dots, no `..`.
pub fn valid_bot_id(bot_id: &str) -> bool {
    !bot_id.is_empty()
        && bot_id.len() <= 64
        && bot_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The name an operator may **give** a bot: the lowercase slug every profile directory in this
/// codebase already enforces (`parity_gaps::valid_profile`, and the copies in `bot_admin`,
/// `workspace`, `providers`, `backup`, `routines`).
///
/// It is deliberately stricter than [`valid_bot_id`], which still accepts uppercase because a
/// hand-written binding may predate the rule. A *new* name is a directory, an alias and (on the
/// engine side) a profile id, so it starts with a letter or digit, carries no separator and cannot
/// be a path. Refusing here is the only place that can refuse it before a directory exists.
pub fn valid_bot_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some(first) = bytes.first() else { return false };
    if bytes.len() > 64 {
        return false;
    }
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_')
}

/// Whether this bot is *harness-backed*: it carries a `binding.json`. The missing file is the
/// default binding for `duned harness run` (a CLI command names a bot deliberately), but a *route*
/// must not silently re-host every bot on a harness — one explicit file is the opt-in, and the
/// engine path stays the default for everything else.
pub fn has_binding_file(dune_home: &Path, bot_id: &str) -> bool {
    valid_bot_id(bot_id) && harness_home(dune_home, bot_id).join(BINDING_FILE).is_file()
}

/// `$DUNE_HOME/bots/BOTID` — the bot's own directory, whatever harness it runs.
pub fn bot_root(dune_home: &Path, bot_id: &str) -> PathBuf {
    dune_home.join("bots").join(bot_id)
}

/// `$DUNE_HOME/bots/BOTID/harness` — the directory that becomes the harness process's `HOME`.
pub fn harness_home(dune_home: &Path, bot_id: &str) -> PathBuf {
    bot_root(dune_home, bot_id).join("harness")
}

/// Every bot that carries a binding file, sorted — the roster of harness-backed bots on this
/// host, resolved once so the previews route does not stat per lookup.
pub fn bound_bots(dune_home: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dune_home.join("bots"))
        .map(|rd| {
            rd.flatten()
                .filter(|entry| entry.path().is_dir())
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| has_binding_file(dune_home, name))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out.dedup();
    out
}

/// Read one bot's binding *as the file holds it*, without the defaults [`load`] fills in: `None`
/// means the bot has no binding file yet.
///
/// The distinction matters to the edit path: [`load`] substitutes the driver's `default_model` for
/// an absent model, and writing that back would turn "the driver decides" into a pinned model on the
/// first edit. This is the reader that never invents a field.
pub fn read(dune_home: &Path, bot_id: &str) -> Result<Option<Binding>, BindingError> {
    if !valid_bot_id(bot_id) {
        return Err(BindingError::new(
            "invalid_bot_id",
            format!("`{bot_id}` is not a bot id (letters, digits, `-` and `_`, at most 64)"),
        ));
    }
    let path = harness_home(dune_home, bot_id).join(BINDING_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| BindingError::new("invalid_binding", format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(BindingError::new(
            "unreadable_binding",
            format!("{}: {e}", path.display()),
        )),
    }
}

/// Write one bot's binding file, creating `bots/BOTID/harness/` on the way. Temp file then rename,
/// so a turn that reads the file mid-write sees the old one or the new one, never half of either.
pub fn write(dune_home: &Path, bot_id: &str, binding: &Binding) -> Result<PathBuf, BindingError> {
    if !valid_bot_id(bot_id) {
        return Err(BindingError::new(
            "invalid_bot_id",
            format!("`{bot_id}` is not a bot id (letters, digits, `-` and `_`, at most 64)"),
        ));
    }
    let path = harness_home(dune_home, bot_id).join(BINDING_FILE);
    let text = serde_json::to_string_pretty(binding)
        .map_err(|e| BindingError::new("invalid_binding", e.to_string()))?;
    write_atomically(&path, &text)
        .map_err(|e| BindingError::new("unwritable_binding", format!("{}: {e}", path.display())))?;
    Ok(path)
}

/// Read and validate one bot's binding. A missing file is not an error — it is the default binding —
/// but a *malformed* or *unknown-harness* file always is.
pub fn load(dune_home: &Path, bot_id: &str) -> Result<BoundBot, BindingError> {
    if !valid_bot_id(bot_id) {
        return Err(BindingError::new(
            "invalid_bot_id",
            format!("`{bot_id}` is not a bot id (letters, digits, `-` and `_`, at most 64)"),
        ));
    }
    let home = harness_home(dune_home, bot_id);
    let config_path = home.join(BINDING_FILE);

    let (binding, from_default) = match std::fs::read_to_string(&config_path) {
        Ok(text) => {
            let binding: Binding = serde_json::from_str(&text).map_err(|e| {
                BindingError::new(
                    "invalid_binding",
                    format!("{}: {e}", config_path.display()),
                )
            })?;
            (binding, false)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
            Binding {
                harness: DEFAULT_HARNESS.to_string(),
                model: None,
                persona: None,
                effort: None,
                aux_model: None,
                auto_continue: None,
            },
            true,
        ),
        Err(e) => {
            return Err(BindingError::new(
                "unreadable_binding",
                format!("{}: {e}", config_path.display()),
            ))
        }
    };

    let harness = binding.harness.trim().to_string();
    if harness.is_empty() {
        return Err(BindingError::new(
            "invalid_binding",
            format!("{}: `harness` is empty; one of {}", config_path.display(), drivers::ids().join(", ")),
        ));
    }
    let driver = drivers::find(&harness).ok_or_else(|| {
        BindingError::new(
            "unknown_harness",
            format!(
                "{}: `{harness}` is not in the driver table (known: {})",
                config_path.display(),
                drivers::ids().join(", ")
            ),
        )
    })?;
    drivers::validate(driver).map_err(|e| BindingError::new("invalid_driver", e))?;

    let model = binding
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    if let Some(model) = &model {
        if model.len() > MAX_MODEL_BYTES {
            return Err(BindingError::new(
                "invalid_model",
                format!("model is longer than {MAX_MODEL_BYTES} bytes"),
            ));
        }
    }
    if let Some(persona) = &binding.persona {
        if persona.len() > MAX_PERSONA_BYTES {
            return Err(BindingError::new(
                "invalid_persona",
                format!("persona is longer than {MAX_PERSONA_BYTES} bytes"),
            ));
        }
    }

    // The same normalisation `model` gets: whitespace is not a model id, and an empty string means
    // "inherit" rather than a model called nothing.
    let aux_model = binding
        .aux_model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case(AUX_INHERIT))
        .map(str::to_string);
    if let Some(aux) = &aux_model {
        if aux.len() > MAX_MODEL_BYTES {
            return Err(BindingError::new(
                "invalid_model",
                format!("aux_model is longer than {MAX_MODEL_BYTES} bytes"),
            ));
        }
    }

    let model = model.or_else(|| driver.default_model.map(str::to_string));
    Ok(BoundBot {
        bot_id: bot_id.to_string(),
        dune_home: dune_home.to_path_buf(),
        binding: Binding {
            harness,
            model,
            persona: binding.persona,
            effort: binding.effort,
            aux_model,
            auto_continue: binding.auto_continue,
        },
        driver,
        workspace: home.join("workspace"),
        harness_home: home,
        config_path,
        from_default,
    })
}

impl BoundBot {
    /// Create the directories the turn needs, and point this bot's credential path at the host-level
    /// login.
    ///
    /// Separate from [`load`] so that reading a binding (for `bot_state`, or a dry run) writes
    /// nothing. The credential link is made here rather than at bot-creation time because the login
    /// may be set long after the bot was made — and it is re-made on every turn, so a bot whose link
    /// was removed (a restored backup, a hand-edited home) fixes itself. Failing to make it is not
    /// fatal: the driver may be configured by an environment variable, and a `prepare` that refused
    /// to run a turn over a missing login would report the wrong error.
    pub fn prepare(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.workspace)?;
        if let Some(parent) = self.driver.model_config_path(&self.harness_home).and_then(|p| p.parent().map(Path::to_path_buf)) {
            std::fs::create_dir_all(parent)?;
        }
        let _ = crate::harness::credentials::link(&self.dune_home, &self.harness_home, self.driver);
        let _ = crate::harness::credentials::link_config(&self.dune_home, &self.harness_home, self.driver);
        Ok(())
    }

    /// Write the binding's model into the driver's own config file, if the driver reads one there.
    ///
    /// **Merge, never clobber**: the file also holds the bot's provider settings, and rewriting it
    /// would throw away whatever the bot's owner configured. If it exists but is not a JSON object,
    /// it is left exactly as it is and an error is returned — a gateway that silently replaced an
    /// unreadable config would be destroying the only copy of a login.
    pub fn apply_model(&self) -> Result<Option<PathBuf>, BindingError> {
        let Some(model) = self.binding.model.as_deref() else {
            return Ok(None);
        };
        let (Some(path), Some(key)) = (
            self.driver.model_config_path(&self.harness_home),
            self.driver.model_config_key(),
        ) else {
            return Ok(None);
        };
        let mut object: Map<String, Value> = if path.exists() {
            let text = std::fs::read_to_string(&path).map_err(|e| {
                BindingError::new("model_config_unreadable", format!("{}: {e}", path.display()))
            })?;
            match serde_json::from_str::<Value>(&text) {
                Ok(Value::Object(object)) => object,
                _ => {
                    return Err(BindingError::new(
                        "model_config_unparsable",
                        format!(
                            "{} is not a JSON object; left untouched, so `{}` keeps the model its \
                             own config names",
                            path.display(),
                            self.bot_id
                        ),
                    ))
                }
            }
        } else {
            Map::new()
        };
        object.insert(key.to_string(), Value::String(model.to_string()));
        let text = serde_json::to_string_pretty(&Value::Object(object))
            .map_err(|e| BindingError::new("model_config_write", e.to_string()))?;
        write_atomically(&path, &text)
            .map_err(|e| BindingError::new("model_config_write", format!("{}: {e}", path.display())))?;
        Ok(Some(path))
    }

    /// Remove the model this binding wrote into the driver's own config, so "no model" really means
    /// the driver decides again. Best effort by design: the file belongs to the bot's owner, so a
    /// file that is not a JSON object, or that never carried the key, is left exactly as it is.
    ///
    /// Returns the path when the key was there and is now gone.
    pub fn clear_model(&self) -> Result<Option<PathBuf>, BindingError> {
        self.clear_model_for(self.driver)
    }

    /// [`clear_model`](Self::clear_model) for a named driver in **this bot's** home.
    ///
    /// A bot that changes harness leaves the previous driver's config file behind in the same home
    /// (`bots/BOT/harness/.config/opencode/opencode.json`), and a later switch back would read that
    /// file as a model nobody chose. The edit path calls this with the driver it just left.
    pub fn clear_model_for(&self, driver: &'static Driver) -> Result<Option<PathBuf>, BindingError> {
        let (Some(path), Some(key)) = (
            driver.model_config_path(&self.harness_home),
            driver.model_config_key(),
        ) else {
            return Ok(None);
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Ok(None);
        };
        let Ok(Value::Object(mut object)) = serde_json::from_str::<Value>(&text) else {
            return Ok(None);
        };
        if object.remove(key).is_none() {
            return Ok(None);
        }
        let text = serde_json::to_string_pretty(&Value::Object(object))
            .map_err(|e| BindingError::new("model_config_write", e.to_string()))?;
        write_atomically(&path, &text)
            .map_err(|e| BindingError::new("model_config_write", format!("{}: {e}", path.display())))?;
        Ok(Some(path))
    }
}

/// Temp file in the same directory, then rename: a harness reading its config mid-write must see the
/// old file or the new one, never half of either.
fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let temp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("config"),
        std::process::id()
    ));
    {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
    }
    std::fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-binding-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn write_binding(home: &Path, bot: &str, json: &str) -> PathBuf {
        let dir = harness_home(home, bot);
        std::fs::create_dir_all(&dir).expect("harness home");
        let path = dir.join(BINDING_FILE);
        std::fs::write(&path, json).expect("binding");
        path
    }

    #[test]
    fn a_missing_binding_loads_the_default_harness() {
        let home = scratch("default");
        let bot = load(&home, "aria").expect("default binding");
        assert!(bot.from_default);
        assert_eq!(bot.binding.harness, "opencode");
        assert_eq!(bot.driver.id, "opencode");
        assert_eq!(bot.harness_home, home.join("bots/aria/harness"));
        assert_eq!(bot.workspace, home.join("bots/aria/harness/workspace"));
        assert!(bot.binding.persona.is_none());
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn two_bots_get_two_homes_so_they_can_hold_two_logins() {
        let home = scratch("two");
        write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
        write_binding(&home, "bruno", r#"{"harness":"omp"}"#);
        let aria = load(&home, "aria").expect("aria");
        let bruno = load(&home, "bruno").expect("bruno");
        assert_ne!(aria.harness_home, bruno.harness_home);
        assert_ne!(aria.driver.id, bruno.driver.id);
        // And the env they would be spawned with is genuinely different.
        assert_ne!(
            aria.driver.home_env(&aria.harness_home),
            bruno.driver.home_env(&bruno.harness_home)
        );
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_binding_naming_an_unknown_harness_is_refused_by_name() {
        let home = scratch("unknown");
        let path = write_binding(&home, "aria", r#"{"harness":"codex-cli"}"#);
        let error = load(&home, "aria").expect_err("unknown harness");
        assert_eq!(error.code, "unknown_harness");
        assert!(error.message.contains("codex-cli"), "{}", error.message);
        // The message lists what does exist, so the fix is obvious.
        assert!(error.message.contains("opencode"), "{}", error.message);
        assert!(error.message.contains(path.to_string_lossy().as_ref()));
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_binding_that_is_not_json_says_which_file() {
        let home = scratch("broken");
        let path = write_binding(&home, "aria", "{ harness: opencode,");
        let error = load(&home, "aria").expect_err("broken json");
        assert_eq!(error.code, "invalid_binding");
        assert!(error.message.contains(&path.display().to_string()), "{}", error.message);
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn model_and_persona_are_trimmed_and_capped() {
        let home = scratch("values");
        write_binding(
            &home,
            "aria",
            r#"{"harness":"opencode","model":"  anthropic/claude  ","persona":"be brief"}"#,
        );
        let bot = load(&home, "aria").expect("binding");
        assert_eq!(bot.binding.model.as_deref(), Some("anthropic/claude"));
        assert_eq!(bot.binding.persona.as_deref(), Some("be brief"));

        let long = "x".repeat(MAX_PERSONA_BYTES + 1);
        write_binding(
            &home,
            "bruno",
            &serde_json::json!({"harness": "opencode", "persona": long}).to_string(),
        );
        let error = load(&home, "bruno").expect_err("persona cap");
        assert_eq!(error.code, "invalid_persona");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn an_empty_harness_is_refused_rather_than_defaulted() {
        let home = scratch("empty");
        write_binding(&home, "aria", r#"{"harness":"   "}"#);
        let error = load(&home, "aria").expect_err("empty harness");
        assert_eq!(error.code, "invalid_binding");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_bot_id_cannot_be_a_path() {
        let home = scratch("ids");
        for bad in ["..", ".", "a/b", "../etc", "", "a b", "a\0b"] {
            let error = load(&home, bad).expect_err("bad bot id");
            assert_eq!(error.code, "invalid_bot_id", "{bad:?} was accepted");
        }
        for good in ["aria", "bot-2", "bot_2", "A1"] {
            assert!(valid_bot_id(good), "{good} should be valid");
        }
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn the_model_is_written_into_the_drivers_config_without_clobbering_it() {
        let home = scratch("model");
        write_binding(&home, "aria", r#"{"harness":"opencode","model":"anthropic/claude"}"#);
        let bot = load(&home, "aria").expect("binding");
        bot.prepare().expect("prepare");
        // A config the bot's owner already made: the provider login lives here.
        let config = bot.driver.model_config_path(&bot.harness_home).expect("path");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, r#"{"provider":{"anthropic":{"apiKey":"sk-would-be-lost"}}}"#).unwrap();

        let written = bot.apply_model().expect("apply").expect("a path");
        assert_eq!(written, config);
        let after: Value = serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(after["model"], "anthropic/claude");
        assert_eq!(after["provider"]["anthropic"]["apiKey"], "sk-would-be-lost");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn an_unparsable_config_is_left_alone() {
        let home = scratch("noclobber");
        write_binding(&home, "aria", r#"{"harness":"opencode","model":"m"}"#);
        let bot = load(&home, "aria").expect("binding");
        let config = bot.driver.model_config_path(&bot.harness_home).expect("path");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, "// a comment, not JSON\n").unwrap();

        let error = bot.apply_model().expect_err("refused, not clobbered");
        assert_eq!(error.code, "model_config_unparsable");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "// a comment, not JSON\n");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_driver_without_a_config_file_writes_nothing() {
        let home = scratch("noconfig");
        write_binding(&home, "aria", r#"{"harness":"omp","model":"whatever"}"#);
        let bot = load(&home, "aria").expect("binding");
        assert!(bot.apply_model().expect("apply").is_none());
        std::fs::remove_dir_all(&home).ok();
    }
}
