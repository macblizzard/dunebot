//! Bot lifecycle: create, read, edit and delete a harness bot — and the irreversible purge.
//!
//! Until this module answered `POST /v1/bots`, a host with no engine could list bots but never make
//! one: bots came from the engine's profiles, a Dunebot container has no profiles, and its bot list
//! stayed empty forever. These four routes are the host's own answer. They write exactly what the
//! roster (`bots_index.rs`) and the turn pipeline (`harness_turn.rs`) already read, so a bot created
//! here is a bot the apps can open, and nothing else had to learn a new format.
//!
//! ```text
//! GET    /v1/bots            → the roster (bots_index.rs), unchanged
//! POST   /v1/bots            → create  201 {bot, harness, model, persona, bound, live, answering, home, config}
//!                                    409  a bot with that name already exists
//!                                    422  invalid name / unknown driver / no driver installed / bad model
//! GET    /v1/bots/{bot}      → read one bot's settings (same shape as the create answer)
//!                                    404  no such bot
//! PATCH  /v1/bots/{bot}      → edit persona, model or driver  200 (same shape)
//!                                    404  no such bot
//!                                    409  the bot is answering a turn
//!                                    422  unknown driver / bad model / bad persona
//! DELETE /v1/bots/{bot}      → delete  200 {bot, deleted, home, messages_removed}
//!                                    404  no such bot
//!                                    409  the bot is answering a turn  (`turn_running`)
//! POST   /v1/bots/{profile}/purge → the engine bot's purge, unchanged (see below)
//! ```
//!
//! ## What create writes, and where
//!
//! One binding file and one home, both under the state directory, both derived by
//! `harness::binding` rather than composed here:
//!
//! ```text
//! $DUNE_HOME/bots/BOT/harness/binding.json   {"harness": …, "model": …, "persona": …}
//! $DUNE_HOME/bots/BOT/harness/workspace/     the turn's working directory
//! $DUNE_HOME/bots/BOT/harness/.config/…      the driver's own config, when a model was named
//! ```
//!
//! The binding *is* the persona's home: `harness::run_turn_with` reads `binding.persona` on every
//! turn, so there is no second copy to drift. `harness` is always written explicitly (never left to
//! the missing-file default) so the driver a bot runs is a fact on disk, not an inference.
//!
//! ## Defaults
//!
//! * **No driver named** → the first driver in the table whose program is actually installed. The
//!   probe is a `PATH` search for an executable file ([`installed_driver`]): a host that cannot run
//!   a driver must not be handed a bot bound to it. Naming a driver explicitly skips the probe — an
//!   operator may write the binding before installing the CLI, exactly as a hand-written file would.
//! * **No model named** → no `model` key, and nothing written into the driver's config. The driver
//!   decides, and the roster shows `null` rather than a value this route invented.
//!
//! ## What a delete destroys
//!
//! The bot's directory tree (binding, home, workspace, its login), its transcript rows in
//! `bridge.db`, its stored session id, its card snapshots, the browser app's own log and shelf, and
//! any `disabled` marker: a later bot with the same name starts empty. `messages_removed` reports the
//! transcript rows that went, because that is the one thing a directory listing cannot show.
//!
//! ## The engine bot's purge
//!
//! Mirrors `bot_admin.py::purge_bot` field for field. Deleting an engine bot is irreversible by
//! design, so the bridge archives the profile's bytes FIRST and refuses the delete when the archive
//! fails — an archive that silently failed is indistinguishable from no archive:
//!
//! ```text
//! POST /v1/bots/{profile}/purge -> {"profile": …, "deleted": true, "archive": "<path>"}
//!   403  this bot cannot be deleted          ("default" is the install's own profile)
//!   422  invalid profile name                (not a directory name)
//!   404  no such bot
//!   500  archive failed / profile remains    (refuse rather than delete what we could not copy)
//! ```
//!
//! One deliberate difference from the bridge: there is no dashboard to ask here, because duned
//! owns the profile directories itself (the same way `backup.rs` writes into them), so the delete
//! is `remove_dir_all` and the "did it really go" check is the same as the bridge's.

use crate::auth::random_token;
use crate::harness::binding::{self, Binding};
use crate::harness::drivers::{self, Driver};
use crate::routes::{require_device, AppState};
use crate::store::Store;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::path::Path as FsPath;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

type Fail = (StatusCode, Json<Value>);

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({"detail": msg.into()})))
}

// ---------------------------------------------------------------------------------------------
// The lifecycle: one implementation, two surfaces (`/v1` and the web app)
// ---------------------------------------------------------------------------------------------

/// A refusal a caller can act on: the HTTP status, a stable `code` a client can branch on, and a
/// sentence naming what to fix. The web app renders the same sentence.
#[derive(Debug)]
pub struct BotError {
    pub status: StatusCode,
    pub code: &'static str,
    pub detail: String,
}

impl BotError {
    fn new(status: StatusCode, code: &'static str, detail: impl Into<String>) -> Self {
        Self { status, code, detail: detail.into() }
    }

    /// The same value from another module — `model_catalogue::check_model` refuses a model before a
    /// create or an edit reaches the binding, and it must answer the shape this module's routes do
    /// (`{detail, code}`), not a second one a client would have to learn.
    pub fn refusal(status: StatusCode, code: &'static str, detail: impl Into<String>) -> Self {
        Self::new(status, code, detail)
    }
}

impl From<BotError> for Fail {
    fn from(error: BotError) -> Self {
        (error.status, Json(json!({"detail": error.detail, "code": error.code})))
    }
}

/// `POST /v1/bots`. `name` is the only required field; everything else has a documented default.
#[derive(Debug, Default, Deserialize)]
pub struct NewBot {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub persona: Option<String>,
    /// The driver id. `harness` is the field name in `binding.json` and in the roster; `driver` is
    /// accepted as the same field because that is what the CLI calls it (`--driver`).
    #[serde(default, alias = "driver")]
    pub harness: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

/// `PATCH /v1/bots/{bot}`. `None` means "leave it alone", `Some(None)` means "clear it" — so
/// `{"model": null}` returns a bot to "the driver decides" and an absent key changes nothing.
#[derive(Debug, Default, Deserialize)]
pub struct BotEdit {
    #[serde(default, alias = "driver")]
    pub harness: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub persona: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub model: Option<Option<String>>,
    /// The reasoning effort a driver with such a knob runs at (`low`, `medium`, `high`, or
    /// `default`). Recorded in the binding, so the next turn's binding carries it and the roster
    /// reports it; the driver table decides whether any driver translates it today (`None` does).
    #[serde(default, deserialize_with = "present")]
    pub effort: Option<Option<String>>,
    /// The model that looks at pictures. `"inherit"` (or an empty value) clears it, meaning the
    /// bot's own model handles images; anything else must be a model id this bot's catalogue accepts.
    #[serde(default, deserialize_with = "present")]
    pub aux_model: Option<Option<String>>,
    /// The host's automatic continuation for this bot (`auto_continue.rs`). `false` turns it off;
    /// `true` (or an absent key, which means on) leaves it at the host default. It is a field of
    /// the bot because the guard spends that bot's tokens.
    #[serde(default, deserialize_with = "present")]
    pub auto_continue: Option<Option<bool>>,
    /// The group this bot is filed under (`categories.rs`). `Some(None)` takes it out of its group
    /// (Uncategorized); an absent key changes nothing. A bot's category is a field of the bot, so
    /// it changes on the route every other field of a bot changes on.
    #[serde(default, deserialize_with = "present")]
    pub category: Option<Option<String>>,
}

/// Distinguishes an absent field (`None`) from an explicit `null` (`Some(None)`) in a `PATCH`.
fn present<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// A name an operator can give a bot, or the sentence explaining the rule.
///
/// Surrounding whitespace is trimmed first: a browser form field arrives with a trailing newline
/// sooner or later, and the name that gets stored is the slug either way — so " aria " and "aria"
/// are one bot, and the duplicate check catches the second.
fn check_name(name: &str) -> Result<String, BotError> {
    let name = name.trim().to_string();
    if binding::valid_bot_name(&name) {
        return Ok(name);
    }
    Err(BotError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_name",
        format!(
            "`{name}` is not a bot name: lowercase letters, digits, `-` and `_`, at most 64, \
             starting with a letter or digit. A name is a directory, so a path is refused."
        ),
    ))
}

/// Whether `program` is something this host can execute: an executable **file** on `PATH`.
///
/// The table's `program` is a bare name the OS resolves through `PATH` (`drivers::Driver::program`),
/// so the probe resolves it the same way. `which` is not used: it is not in the runtime image, and a
/// path baked into the table would hide the one thing that changes between hosts.
pub fn program_installed(program: &str, path_env: Option<&OsStr>) -> bool {
    if program.trim().is_empty() {
        return false;
    }
    let Some(path) = path_env else { return false };
    std::env::split_paths(path).any(|dir| {
        let candidate = dir.join(program);
        // `metadata` follows a symlink: a shim (`bin/opencode -> /usr/local/bin/opencode`) is
        // installed, and so is a symlink into a versioned install.
        let Ok(meta) = std::fs::metadata(&candidate) else { return false };
        if !meta.is_file() {
            return false;
        }
        executable(&meta)
    })
}

#[cfg(unix)]
fn executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(meta: &std::fs::Metadata) -> bool {
    let _ = meta;
    true
}

/// The first driver in the table this host can actually run. Table order is the preference order
/// (`drivers::DRIVERS`), so the answer is deterministic on a given host.
pub fn installed_driver(path_env: Option<&OsStr>) -> Option<&'static Driver> {
    drivers::DRIVERS
        .iter()
        .find(|driver| program_installed(driver.program, path_env))
}

/// The harness a bot is bound to when nothing names one: the first driver this host can actually
/// run, and [`binding::DEFAULT_HARNESS`] when none is installed.
///
/// `POST /v1/bots` never needs the last case — a create with no installed driver is refused, so a
/// bot the owner asked for is not born unable to answer. The backup import does need it: a bot that
/// arrives by file must be one the roster can show even if the CLI lands tomorrow, and the binding
/// written today is already the right one when it does. One function, so the create and the import
/// cannot pick a driver differently.
pub(crate) fn default_harness(path_env: Option<&OsStr>) -> &'static str {
    installed_driver(path_env)
        .map(|driver| driver.id)
        .unwrap_or(binding::DEFAULT_HARNESS)
}

/// The driver a request names, or the first installed one when it names none.
///
/// A named driver must be in the table (a typo must not boot a different harness with a different
/// login) but is *not* required to be installed: an operator may write the binding before the CLI
/// lands, exactly as a hand-written `binding.json` would be read. A *default* has no such excuse —
/// it has to name something this host can run, so it is probed.
fn resolve_driver(name: Option<&str>, path_env: Option<&OsStr>) -> Result<&'static Driver, BotError> {
    match name.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => {
            let driver = drivers::find(id).ok_or_else(|| {
                BotError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "unknown_driver",
                    format!(
                        "`{id}` is not a driver this host knows (known: {}); \
                         run `duned harness probe <driver>` to check one",
                        drivers::ids().join(", ")
                    ),
                )
            })?;
            drivers::validate(driver)
                .map_err(|e| BotError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_driver", e))?;
            Ok(driver)
        }
        None => installed_driver(path_env).ok_or_else(|| {
            let programs: Vec<String> = drivers::DRIVERS
                .iter()
                .map(|d| format!("`{}`", d.program))
                .collect();
            BotError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "no_driver",
                format!(
                    "no harness driver is installed on this host (looked for {} on PATH); \
                     install one, or name one in `harness`",
                    programs.join(", ")
                ),
            )
        }),
    }
}

/// The effort levels a driver may be pinned to — the same vocabulary the apps' model sheet offers
/// (`BotModelSettings.standardEfforts`), minus the empty id it uses for "provider default", which is
/// this module's `None`. `default` is accepted as that same word so a caller can send back what it
/// read without special-casing the empty string.
pub const EFFORTS: [&str; 8] = ["minimal", "low", "medium", "high", "xhigh", "max", "ultra", "none"];

/// Validate a reasoning-effort value. Only the names above: an effort is passed to a driver's own
/// config, and a free-form string there is a setting the driver will reject mid-turn.
fn check_effort(raw: Option<&str>) -> Result<Option<String>, BotError> {
    let Some(effort) = raw.map(str::trim).filter(|e| !e.is_empty()) else {
        return Ok(None);
    };
    let effort = effort.to_ascii_lowercase();
    // "Provider default" is the absence of a pin, not a level the driver reads.
    if effort == "default" {
        return Ok(None);
    }
    if !EFFORTS.contains(&effort.as_str()) {
        return Err(BotError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_effort",
            format!("`{effort}` is not an effort level (one of: {})", EFFORTS.join(", ")),
        ));
    }
    Ok(Some(effort))
}

/// Validate the aux/vision model a `PATCH` wants to store.
///
/// Two shapes are accepted, and they are the two the sheet offers: `inherit` (or an empty value,
/// which is the same answer) means the bot's own model handles pictures and the field is cleared;
/// anything else must be a model id the bot's catalogue accepts, checked with the same rule the main
/// model gets — so a refusal here is the same sentence, naming the provider the host does not know.
fn check_aux_model(
    home: &FsPath,
    driver: &str,
    raw: Option<&str>,
) -> Result<Option<String>, BotError> {
    let Some(value) = raw.map(str::trim).filter(|m| !m.is_empty()) else {
        return Ok(None);
    };
    if value.eq_ignore_ascii_case(binding::AUX_INHERIT) {
        return Ok(None);
    }
    crate::model_catalogue::check_model(home, driver, Some(value))
}

fn check_persona(raw: Option<&str>) -> Result<Option<String>, BotError> {
    let Some(persona) = raw.filter(|p| !p.trim().is_empty()) else {
        return Ok(None);
    };
    if persona.len() > binding::MAX_PERSONA_BYTES {
        return Err(BotError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_persona",
            format!("persona is longer than {} bytes", binding::MAX_PERSONA_BYTES),
        ));
    }
    Ok(Some(persona.to_string()))
}

fn write_failed(what: &str, path: &FsPath, error: impl std::fmt::Display) -> BotError {
    BotError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "write_failed",
        format!("could not {what} {}: {error}", path.display()),
    )
}

/// One bot's settings, in the shape both the create and the read answer carry. `harness` and
/// `model` are the *resolved* values (`binding::load`), which is what the roster shows too, so a bot
/// created with no model reads `model: null` and the app draws "driver default".
pub fn view(home: &FsPath, bot: &str) -> Result<Value, BotError> {
    if !binding::valid_bot_id(bot) {
        return Err(BotError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_bot",
            format!("`{bot}` is not a bot id"),
        ));
    }
    if !binding::has_binding_file(home, bot) {
        return Err(no_such_bot(bot));
    }
    let bound = binding::load(home, bot).map_err(|e| {
        BotError::new(StatusCode::UNPROCESSABLE_ENTITY, e.code, e.message)
    })?;
    // The model only when it belongs to the driver this bot runs: a stored id from a previous
    // harness is not what answers, and echoing it is the report this module exists to stop. The
    // note is the same one the roster carries, so the settings sheet and the list agree.
    let model = crate::model_catalogue::reported_model(
        home,
        bound.driver.id,
        bound.binding.model.as_deref(),
    );
    let mut body = json!({
        "bot": bot,
        "name": bot,
        "harness": bound.driver.id,
        "model": model,
        // The reasoning effort the binding carries, when the sheet set one. `null` means the
        // driver's own default, which is what the sheet draws as "provider default".
        "effort": bound.binding.effort,
        // The model that looks at pictures. `null` is the sheet's `inherit`: the bot's own model
        // answers for images, and the roster says so rather than inventing a second model name.
        "aux_model": bound.binding.aux_model,
        "persona": bound.binding.persona,
        // The owner's group for this bot, or `null` for Uncategorized. Read from the host's own
        // `categories.json`, the same fact `GET /v1/categories` lists — so the sheet and the
        // grouping cannot disagree about which heading this bot is under.
        "category": crate::categories::read(home)
            .ok()
            .and_then(|doc| doc.category_of(bot).map(str::to_string)),
        // A route only serves a bot that carries a binding, so this is always true here; it is the
        // same field the roster carries, and both surfaces read it.
        "bound": true,
        // `live` is the warm session being loaded; `answering` is a turn in flight. See
        // `bots_index::row` — the same pair, so the sheet and the roster cannot disagree about a
        // bot that is warm but idle.
        "live": crate::harness::warm::Pool::shared().is_warm(bot),
        "answering": crate::harness_turn::is_running(bot),
        "home": bound.harness_home.to_string_lossy(),
        "config": bound.config_path.to_string_lossy(),
    });
    if bound.binding.model.is_some() && body["model"].is_null() {
        body["model_note"] =
            json!(crate::model_catalogue::FOREIGN_MODEL_NOTE);
    }
    Ok(body)
}

fn no_such_bot(bot: &str) -> BotError {
    BotError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        format!("there is no bot called `{bot}` on this host"),
    )
}

/// Whether the name is taken. A bot's directory and an engine profile are the same alias to the
/// apps (they merge the two lists), so both refuse the name.
fn name_taken(home: &FsPath, data_home: &FsPath, name: &str) -> bool {
    binding::has_binding_file(home, name)
        || binding::bot_root(home, name).exists()
        || data_home.join("profiles").join(name).exists()
}

/// Create one harness bot: validate, choose a driver, write the binding and the home its turn needs.
///
/// Shared by `POST /v1/bots` and the web app's create form — one implementation, so the two surfaces
/// cannot disagree about what a name may be or which driver a fresh host picks.
///
/// It takes the two state roots rather than [`AppState`] on purpose: a host that serves harness bots
/// has no engine to dial, and a create must not depend on one existing.
pub fn create(
    home: &FsPath,
    data_home: &FsPath,
    path_env: Option<&OsStr>,
    new: &NewBot,
) -> Result<Value, BotError> {
    let name = check_name(&new.name)?;
    if name_taken(home, data_home, &name) {
        return Err(BotError::new(
            StatusCode::CONFLICT,
            "bot_exists",
            format!("a bot called `{name}` already exists on this host"),
        ));
    }
    let driver = resolve_driver(new.harness.as_deref(), path_env)?;
    // The model is checked against the catalogue the *driver* has, not against a table in this
    // module: a model the driver cannot run is refused here with the host's own sentence, and a
    // driver that has told us nothing refuses nothing (`model_catalogue::check_model`).
    let model = crate::model_catalogue::check_model(home, driver.id, new.model.as_deref())?;
    let persona = check_persona(new.persona.as_deref())?;

    let binding_file = Binding {
        harness: driver.id.to_string(),
        model: model.clone(),
        persona,
        effort: None,
        aux_model: None,
        auto_continue: None,
    };
    if let Err(error) = write_binding_and_prepare(home, &name, &binding_file) {
        discard(home, &name);
        return Err(error);
    }
    // The instructions this bot needs to reach the owner's Mac, written for its own harness home
    // now rather than at the next restart. Best effort, like the boot pass: a skill that cannot be
    // written must not undo a bot that was created successfully.
    let results = crate::skills::install_for_bot(
        home,
        &name,
        crate::skills::host_os(),
        &crate::skills::Endpoints::from_process_env(home),
    );
    for result in &results {
        if let crate::skills::Outcome::Failed(reason) = &result.outcome {
            eprintln!("skills: {} could not be written for bot {name}: {reason}", result.name);
        }
    }
    // A new bot starts from the soul the owner saved for new bots (`PUT /v1/bot-defaults/soul`),
    // or from the built-in baseline when nothing was saved, written as this bot's own `soul.md`
    // through the instruction path — the same file and the same ceiling
    // `PUT /v1/bots/{bot}/instructions/soul` writes, so the Soul pane lists it and the next turn
    // replays it. `default_soul` always answers a document now, so a fresh host's first bot is never
    // born without instructions. Best effort, like the skills above: a default that cannot be
    // written must not undo a bot that was created, and an existing bot's soul is never touched —
    // the default is read at create time only.
    if let Some(soul) = crate::bridge_routes::default_soul(home) {
        if let Err(why) = crate::instructions::seed_soul(home, &name, &soul) {
            eprintln!("soul: could not seed the default soul for bot {name}: {why}");
        }
    }
    view(home, &name)
}

/// Write a bot's binding and make it a bot a turn can start.
///
/// That is `bots/BOT/harness/`, the binding file, the two directories the turn needs, and the model
/// in the driver's own config (merged, never clobbering — the file belongs to the owner). The roster
/// reads only a bot with a binding, so this is the one step that turns a name into a bot the apps
/// list; everything downstream assumes it has happened.
///
/// The one implementation, shared by `create` and the backup import: a bot that arrives by file must
/// be set up exactly like one made by hand, or it is a directory with a binding and no workspace, and
/// its first turn fails somewhere the owner cannot see. Failure is the caller's to undo: `create`
/// discards the directory because the owner asked for nothing else, while the import keeps the
/// documents it also wrote only when the bot is real.
pub(crate) fn write_binding_and_prepare(
    home: &FsPath,
    name: &str,
    binding_file: &Binding,
) -> Result<binding::BoundBot, BotError> {
    let harness_home = binding::harness_home(home, name);
    std::fs::create_dir_all(&harness_home)
        .map_err(|e| write_failed("create", &harness_home, e))?;
    if let Err(error) = binding::write(home, name, binding_file) {
        return Err(BotError::new(StatusCode::INTERNAL_SERVER_ERROR, error.code, error.message));
    }

    // Load what was just written: the same validation a turn will apply, at the point the operator
    // can still be told what is wrong. Then the two directories the turn needs, then the model into
    // the driver's own config (`apply_model` is the one code path that knows where a driver reads
    // its model).
    let bound = binding::load(home, name).map_err(|error| {
        BotError::new(StatusCode::UNPROCESSABLE_ENTITY, error.code, error.message)
    })?;
    if let Err(e) = bound.prepare() {
        return Err(write_failed("prepare the home of", &bound.harness_home, e));
    }
    if let Err(error) = bound.apply_model() {
        return Err(BotError::new(StatusCode::INTERNAL_SERVER_ERROR, error.code, error.message));
    }
    Ok(bound)
}

/// Undo a half-made bot. A create that failed between the first `mkdir` and the last write must not
/// leave a directory behind: `bots/<name>` existing is what makes the next attempt a 409.
fn discard(home: &FsPath, name: &str) {
    let _ = std::fs::remove_dir_all(binding::bot_root(home, name));
}

/// Edit a bot's persona, model or driver. Absent fields are left alone; an explicit `null` clears.
///
/// Refused while a turn is running: the running turn already loaded its binding, so an edit would be
/// invisible to it and the operator would be told a change applied that has not.
pub fn edit(home: &FsPath, bot: &str, changes: &BotEdit) -> Result<Value, BotError> {
    if !binding::valid_bot_id(bot) {
        return Err(BotError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_bot",
            format!("`{bot}` is not a bot id"),
        ));
    }
    if !binding::has_binding_file(home, bot) {
        return Err(no_such_bot(bot));
    }
    if let Some(turn_id) = crate::harness_turn::running_turn(bot) {
        return Err(BotError::new(
            StatusCode::CONFLICT,
            "turn_running",
            format!("`{bot}` is answering a turn ({turn_id}); wait for it, or cancel it, then edit"),
        ));
    }
    let mut current = binding::read(home, bot)
        .map_err(|e| BotError::new(StatusCode::UNPROCESSABLE_ENTITY, e.code, e.message))?
        .ok_or_else(|| no_such_bot(bot))?;

    let previous_harness = current.harness.clone();
    let driver_changed = match changes.harness.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => {
            let driver = resolve_driver(Some(id), None)?;
            let changed = driver.id != current.harness;
            current.harness = driver.id.to_string();
            changed
        }
        None => false,
    };

    if let Some(next) = &changes.persona {
        current.persona = check_persona(next.as_deref())?;
    }
    if let Some(next) = &changes.effort {
        current.effort = check_effort(next.as_deref())?;
    }
    // Stored as given: `false` is the opt-out, `true`/absent means the host default. There is no
    // validation to do — a bool is either the switch or it is not — and writing it must not depend
    // on anything else in the PATCH succeeding.
    if let Some(next) = &changes.auto_continue {
        current.auto_continue = *next;
    }
    // A category is validated before anything is written: the refusal must be the whole answer,
    // and the binding must not have moved when the grouping was the part that was wrong.
    if let Some(target) = &changes.category {
        crate::categories::check_target(home, bot, target.as_deref())
            .map_err(|refusal| BotError::new(refusal.status, refusal.code, refusal.detail))?;
    }
    if let Some(next) = &changes.aux_model {
        // Checked against the driver the bot will run after this edit, exactly like `model`: the
        // aux model is a model id on the same catalogue.
        current.aux_model = check_aux_model(home, &current.harness, next.as_deref())?;
    }
    let model_changed = match &changes.model {
        None => false,
        Some(next) => {
            // Checked against the driver the bot will actually run *after* this edit: changing the
            // driver and the model in one PATCH must validate the pair, not the old pair.
            let value = crate::model_catalogue::check_model(home, &current.harness, next.as_deref())?;
            let changed = value != current.model;
            current.model = value;
            changed
        }
    };
    // A model the previous harness left is not a preference any more. A PATCH that changes only the
    // driver used to carry the old id into the new binding, so `opencode-go/…` answered for a `dsh`
    // bot on every surface that reads the file. Only a *carried* model is judged here: an explicit
    // one was just checked against the new driver above, and the host must accept what the owner
    // names. A model the new driver's catalogue does not offer is dropped, never replaced.
    let mut model_note: Option<&'static str> = None;
    if driver_changed && changes.model.is_none() {
        if let Some(carried) = current.model.clone() {
            if crate::model_catalogue::tenancy(home, &current.harness, &carried).foreign() {
                current.model = None;
                model_note = Some(crate::model_catalogue::FOREIGN_MODEL_CLEARED);
            }
        }
    }

    if let Err(error) = binding::write(home, bot, &current) {
        return Err(BotError::new(StatusCode::INTERNAL_SERVER_ERROR, error.code, error.message));
    }
    // After the binding is on disk: the grouping is a second fact, and the bot must exist before a
    // group can name it.
    if let Some(target) = &changes.category {
        crate::categories::assign_from_edit(home, bot, target.as_deref())
            .map_err(|refusal| BotError::new(refusal.status, refusal.code, refusal.detail))?;
    }
    let bound = binding::load(home, bot)
        .map_err(|e| BotError::new(StatusCode::UNPROCESSABLE_ENTITY, e.code, e.message))?;
    bound
        .prepare()
        .map_err(|e| write_failed("prepare the home of", &bound.harness_home, e))?;
    // Only touch the driver's config when the model (or the driver that reads it) actually moved.
    if model_changed || driver_changed {
        let result = if current.model.is_some() {
            bound.apply_model().map(|_| ())
        } else {
            bound.clear_model().map(|_| ())
        };
        if let Err(error) = result {
            return Err(BotError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                error.code,
                error.message,
            ));
        }
    }
    // The home a bot carries across a harness change still holds the *previous* driver's config,
    // model key and all. Left there, a later switch back would read it as a pin nobody chose, so it
    // goes with the model. Best effort: no two drivers share a config path, so this can never undo
    // the write above.
    if driver_changed {
        if let Some(previous) = drivers::find(&previous_harness) {
            if previous.model_config_path(&bound.harness_home)
                != bound.driver.model_config_path(&bound.harness_home)
            {
                let _ = bound.clear_model_for(previous);
            }
        }
    }
    let mut answer = view(home, bot)?;
    if let Some(note) = model_note {
        answer["model_note"] = json!(note);
    }
    Ok(answer)
}

/// Delete one harness bot and everything this host holds for it.
///
/// The check for a running turn is not a lock: a send that starts in the window between the check
/// and the `remove_dir_all` fails its own `binding::load` and ends as an error event. That is the
/// harmless end of the race — the alternative (a turn writing into a half-deleted home) is not.
pub fn delete(home: &FsPath, store: &Store, bot: &str) -> Result<Value, BotError> {
    if !binding::valid_bot_id(bot) {
        return Err(BotError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_bot",
            format!("`{bot}` is not a bot id"),
        ));
    }
    let root = binding::bot_root(home, bot);
    // A symlink named like a bot must not become the thing we rmtree. Refused, not followed — the
    // same rule `purge` applies to a profile directory.
    let meta = std::fs::symlink_metadata(&root).map_err(|_| no_such_bot(bot))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(no_such_bot(bot));
    }
    if let Some(turn_id) = crate::harness_turn::running_turn(bot) {
        return Err(BotError::new(
            StatusCode::CONFLICT,
            "turn_running",
            format!(
                "`{bot}` is answering a turn ({turn_id}); delete it once the turn has finished or been cancelled"
            ),
        ));
    }
    std::fs::remove_dir_all(&root).map_err(|e| write_failed("remove", &root, e))?;
    if root.exists() {
        return Err(BotError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "delete_failed",
            format!("the host reported success but `{}` remains", root.display()),
        ));
    }

    let messages = store.forget_bot(bot);
    crate::harness_turn::forget_transcript(store, bot);
    // The browser app keeps its own log and attachment shelf beside the state directory, not inside
    // the bot's home; a delete that left them would show a re-created bot the old conversation.
    crate::web::forget_bot(home, bot);
    // A deleted bot must not keep a disabled marker that a later bot with the same name inherits.
    crate::bridge_routes::forget_disabled(store, bot);
    // …nor a group: a bot re-created under this name starts Uncategorized, like a new one.
    crate::categories::forget_bot(home, bot);

    Ok(json!({
        "bot": bot,
        "deleted": true,
        "home": root.to_string_lossy(),
        "messages_removed": messages,
    }))
}

/// Clear every binding whose stored model belongs to a different harness, once, at boot.
///
/// A binding is `{harness, model}` and the two can disagree: a bot whose harness was switched, a
/// binding copied by hand, or an import that carried OpenCode's model onto a driver that cannot run
/// it. [`crate::model_catalogue::tenancy`] is the judge, and it only clears what the driver's own
/// catalogue positively does not offer — never a model it has no evidence about, and never a
/// guessed replacement: the bot runs the driver's own model afterwards, which is what a binding with
/// no `model` has always meant.
///
/// Idempotent by construction: the second pass reads no `model`, so it clears nothing and logs
/// nothing. Returns the `(bot, model)` pairs it cleared, in roster order, for the tests and for the
/// boot line a caller may want to print.
pub fn repair_foreign_models(
    home: &FsPath,
    audit: &crate::audit::AuditLog,
) -> Vec<(String, String)> {
    let mut cleared: Vec<(String, String)> = Vec::new();
    for bot in binding::bound_bots(home) {
        let Ok(Some(mut stored)) = binding::read(home, &bot) else {
            continue;
        };
        let Some(model) = stored
            .model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(str::to_string)
        else {
            continue;
        };
        if !crate::model_catalogue::tenancy(home, &stored.harness, &model).foreign() {
            continue;
        }
        stored.model = None;
        if binding::write(home, &bot, &stored).is_err() {
            continue;
        }
        // The driver's own config can hold the same id — `opencode` keeps its model in
        // `opencode.json` — and a repaired binding whose config still names it would keep answering
        // with the model that was just cleared. Best effort, like every write into the owner's file.
        if let Ok(bound) = binding::load(home, &bot) {
            let _ = bound.clear_model();
        }
        eprintln!(
            "model: {bot} carried {model} from another driver; cleared it, so the driver's own \
             model answers"
        );
        audit.emit(
            "bots.model_cleared",
            crate::audit::Event {
                profile: Some(bot.as_str()),
                // A model id is not an audit token (`/` is not in the set), so the cleared id
                // travels slugged: `opencode-go_deepseek-v4.1-flash`. The bot it was on is
                // `profile`, and the exact id is on the line above.
                reason: Some(&crate::audit::slug(&model)),
                outcome: Some("cleared"),
                ..crate::audit::Event::default()
            },
        );
        cleared.push((bot, model));
    }
    cleared
}

// ---- the routes ------------------------------------------------------------------------------

fn parse_body<T: serde::de::DeserializeOwned>(body: &axum::body::Bytes) -> Result<T, Fail> {
    serde_json::from_slice(body)
        .map_err(|_| bad(StatusCode::UNPROCESSABLE_ENTITY, "body must be a JSON object"))
}

/// `POST /v1/bots` — create one harness bot.
pub async fn create_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<Value>), Fail> {
    require_device(&st, &headers)?;
    let new: NewBot = parse_body(&body)?;
    let path_env = std::env::var_os("PATH");
    let value = create(&st.home, &st.data_home, path_env.as_deref(), &new)?;
    Ok((StatusCode::CREATED, Json(value)))
}

/// `GET /v1/bots/{bot}` — one bot's settings.
pub async fn read_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    Ok(Json(view(&st.home, &bot)?))
}

/// `PATCH /v1/bots/{bot}` — change the persona, the model or the driver.
pub async fn edit_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let changes: BotEdit = parse_body(&body)?;
    Ok(Json(edit(&st.home, &bot, &changes)?))
}

/// `DELETE /v1/bots/{bot}` — remove the bot, its home and its history.
pub async fn delete_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    Ok(Json(delete(&st.home, &st.store, &bot)?))
}


/// The install's own home. Removing it would leave the host without the profile the engine serves.
const PROTECTED: [&str; 1] = ["default"];

/// How many deleted-bot archives to keep. They are mistake-catchers, not a backup service; without
/// a cap every delete leaves another tarball on the state disk forever.
const ARCHIVE_KEEP: usize = 20;

/// A profile name is a directory name and an alias; the engine enforces the same shape.
fn valid_profile(name: &str) -> bool {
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

/// `%Y%m%d-%H%M%S`, UTC: the stamp that keeps two archives of the same bot apart within a second.
/// The bridge stamps in local time; the only thing that reads this name back is a human un-tarring
/// a mistake, so UTC (what every other timestamp in this service uses) is fine.
fn stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let d = doy - (153 * mp + 2) / 5 + 1;
    let (hh, mm, ss) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    format!("{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}")
}

/// Keep the newest `ARCHIVE_KEEP` deleted-bot archives; the rest are stale copies.
fn prune_archives(archive_dir: &std::path::Path) {
    let mut archives: Vec<_> = std::fs::read_dir(archive_dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.extension().and_then(|e| e.to_str()) == Some("gz")
                        && p.to_string_lossy().ends_with(".tar.gz")
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    archives.sort_by_key(|path| {
        std::fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .map(|t| t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0))
            .unwrap_or(0)
    });
    archives.reverse(); // newest first
    for stale in archives.into_iter().skip(ARCHIVE_KEEP) {
        let _ = std::fs::remove_file(stale);
    }
}

pub async fn purge(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
) -> Result<Json<Value>, Fail> {
    let _caller = require_device(&st, &headers)?;
    if PROTECTED.contains(&profile.as_str()) {
        return Err(bad(StatusCode::FORBIDDEN, "this bot cannot be deleted"));
    }
    if !valid_profile(&profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid profile name"));
    }

    let root = st.data_home.join("profiles");
    let directory = root.join(&profile);
    // A symlink named like a bot must not become the thing we tar up and rmtree: it is refused
    // rather than followed, the same rule the backup routes apply to every profile file.
    let meta = std::fs::symlink_metadata(&directory)
        .map_err(|_| bad(StatusCode::NOT_FOUND, "no such bot"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(bad(StatusCode::NOT_FOUND, "no such bot"));
    }

    // The archive is a mistake-catcher, so it has to succeed before the point of no return.
    // Beside this service's own state — the same place the bridge keeps its deleted-bots.
    let archive_dir = st
        .attachments_dir
        .parent()
        .map(|parent| parent.join("deleted-bots"))
        .unwrap_or_else(|| st.attachments_dir.clone());
    std::fs::create_dir_all(&archive_dir)
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, format!("archive failed: {e}")))?;

    let final_name = format!("{profile}-{}.tar.gz", stamp());
    let tmp = archive_dir.join(format!(".{}.{}.tmp", random_token(6), final_name));
    let output = std::process::Command::new("tar")
        .arg("-czf")
        .arg(&tmp)
        .arg("-C")
        .arg(&root)
        .arg(&profile)
        .output()
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, format!("archive failed: {e}")))?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp);
        let stderr = String::from_utf8_lossy(&output.stderr);
        // The last line of tar's complaint is the diagnosis; cap it so a runaway cannot flood the log.
        let reason = stderr
            .trim()
            .lines()
            .last()
            .unwrap_or("")
            .chars()
            .take(160)
            .collect::<String>();
        return Err(bad(StatusCode::INTERNAL_SERVER_ERROR, format!("archive failed: {reason}")));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    let archive = archive_dir.join(&final_name);
    std::fs::rename(&tmp, &archive)
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, format!("archive failed: {e}")))?;
    prune_archives(&archive_dir);

    // The delete itself. Refuse rather than delete what we could not verify is gone.
    std::fs::remove_dir_all(&directory)
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, format!("archive failed: {e}")))?;
    if directory.exists() {
        return Err(bad(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the host reported success but the profile remains",
        ));
    }

    // A deleted bot must not keep a disabled marker that a later bot with the same name inherits.
    crate::bridge_routes::forget_disabled(&st.store, &profile);

    Ok(Json(json!({
        "profile": profile,
        "deleted": true,
        "archive": archive.to_string_lossy(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-bot-admin-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    /// A PATH holding empty executable files called `programs`. The probe asks whether a file on
    /// `PATH` can be executed, not what it does, so the bytes are irrelevant — which is why this
    /// needs no harness and no interpreter.
    fn path_with(dir: &FsPath, programs: &[&str]) -> std::ffi::OsString {
        std::fs::create_dir_all(dir).expect("bin dir");
        for program in programs {
            let file = dir.join(program);
            std::fs::write(&file, b"").expect("write");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))
                    .expect("chmod");
            }
        }
        std::env::join_paths([dir]).expect("path")
    }

    /// A bot that names its driver: only the default-driver test may leave `harness` out, because
    /// no driver is installed on the machine that runs these tests.
    fn new_bot(name: &str) -> NewBot {
        NewBot { name: name.to_string(), harness: Some("opencode".to_string()), ..Default::default() }
    }

    /// The same, but with nothing named — for the probe.
    fn bare_bot(name: &str) -> NewBot {
        NewBot { name: name.to_string(), ..Default::default() }
    }

    #[test]
    fn create_writes_the_binding_and_the_home_a_turn_reads() {
        let dir = scratch("create");
        let engine = dir.join("engine");
        let new = NewBot {
            name: "aria".to_string(),
            persona: Some("You are Aria. Be brief.".to_string()),
            harness: Some("opencode".to_string()),
            model: Some("claude-sonnet-4".to_string()),
        };
        let value = create(&dir, &engine, None, &new).expect("create");
        assert_eq!(value["bot"], "aria");
        assert_eq!(value["name"], "aria");
        assert_eq!(value["harness"], "opencode");
        assert_eq!(value["model"], "claude-sonnet-4");
        assert_eq!(value["persona"], "You are Aria. Be brief.");
        assert_eq!(value["bound"], true);
        assert_eq!(value["live"], false);
        assert_eq!(value["answering"], false, "a new bot has no turn in flight: {value}");

        // The file the turn pipeline reads its harness, model and persona from.
        let home = binding::harness_home(&dir, "aria");
        let written: Value = serde_json::from_str(
            &std::fs::read_to_string(home.join(binding::BINDING_FILE)).expect("binding file"),
        )
        .expect("json");
        assert_eq!(written["harness"], "opencode");
        assert_eq!(written["model"], "claude-sonnet-4");
        assert_eq!(written["persona"], "You are Aria. Be brief.");

        // The two directories a turn needs, and the model in the driver's own config.
        assert!(home.join("workspace").is_dir(), "the workspace the file tools are confined to");
        let config = drivers::find("opencode")
            .expect("opencode")
            .model_config_path(&home)
            .expect("a config path");
        let config: Value =
            serde_json::from_str(&std::fs::read_to_string(&config).expect("config")).expect("json");
        assert_eq!(config["model"], "claude-sonnet-4");

        // The roster the apps read sees the bot immediately, in the shape it already returns.
        let store = Store::open(&dir.join("bridge.db")).expect("store");
        let roster = crate::bots_index::row(
            &dir, &store, "aria", &Default::default(),
            &crate::categories::read(&dir).unwrap_or_default());
        assert_eq!(roster["bot"], "aria");
        assert_eq!(roster["harness"], "opencode");
        assert_eq!(roster["model"], "claude-sonnet-4");
        assert_eq!(roster["persona"], "You are Aria. Be brief.");
        assert_eq!(roster["bound"], true);
        assert!(roster["problem"].is_null(), "{roster}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_fresh_state_dir_holds_exactly_one_bot_after_one_create() {
        let dir = scratch("fresh");
        let engine = dir.join("engine");
        assert!(binding::bound_bots(&dir).is_empty(), "a fresh state dir starts with no bots");
        let new = NewBot { name: "solo".to_string(), harness: Some("omp".to_string()), ..Default::default() };
        create(&dir, &engine, None, &new).expect("create");
        assert_eq!(binding::bound_bots(&dir), vec!["solo".to_string()]);
        let store = Store::open(&dir.join("bridge.db")).expect("store");
        assert_eq!(
            crate::bots_index::row(
                &dir, &store, "solo", &Default::default(),
                &crate::categories::read(&dir).unwrap_or_default()
            )["harness"],
            "omp"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The settings screen's own save, not a hand-written document: `PUT /v1/bot-defaults/soul` is
    /// what the Bots pane calls, so the guard pins the bytes that route stores.
    fn auth() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer test-local-token".parse().unwrap(),
        );
        headers
    }

    async fn save_default_soul(dir: &FsPath, text: &str) {
        let st = Arc::new(crate::test_support::state(dir));
        let saved = crate::bridge_routes::put_defaults_soul(
            State(st),
            auth(),
            Json(json!({ "text": text })),
        )
        .await
        .expect("the default soul is saved");
        // The route's own answer, so a save that quietly dropped the text fails here rather than
        // in a create two steps later.
        assert_eq!(saved.0["soul"]["text"], text);
    }

    /// The one file a bot's soul is, at the path the instructions route reads: `soul.md` beside the
    /// persona. Spelled out rather than reached through a helper, so a change to the convention
    /// fails this file instead of following it.
    fn soul_path(dir: &FsPath, bot: &str) -> std::path::PathBuf {
        binding::harness_home(dir, bot)
            .join("instructions")
            .join(format!("{}.md", crate::instructions::SOUL))
    }

    /// What the Soul pane reads: the instructions route's own list, so "the file is there" and "the
    /// pane shows it" cannot disagree.
    async fn listed_documents(dir: &FsPath, bot: &str) -> Value {
        let st = Arc::new(crate::test_support::state(dir));
        crate::instructions::list(State(st), auth(), Path(bot.to_string()))
            .await
            .expect("the document list")
            .0
    }

    #[tokio::test]
    async fn a_new_bot_starts_from_the_saved_default_soul() {
        let dir = scratch("default-soul");
        let engine = dir.join("engine");
        save_default_soul(&dir, "You are Nova. Be brief.").await;

        create(&dir, &engine, None, &new_bot("aria")).expect("create");

        // The owner's sentence, in the bot's own document — written at create, not at the next turn.
        assert_eq!(
            std::fs::read_to_string(soul_path(&dir, "aria")).expect("a seeded soul"),
            "You are Nova. Be brief."
        );
        // And it is the same `soul` document the route and the pane read, not a second file.
        let listed = listed_documents(&dir, "aria").await;
        let soul = listed["documents"]
            .as_array()
            .expect("documents")
            .iter()
            .find(|doc| doc["name"] == crate::instructions::SOUL)
            .expect("the seeded soul is a document the pane lists");
        assert_eq!(soul["text"], "You are Nova. Be brief.");
        assert_eq!(soul["present"], true, "{listed}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_fresh_host_births_a_bot_with_the_builtin_soul() {
        for (tag, saved) in [("unset", None), ("blank", Some("   \n  "))] {
            let dir = scratch(&format!("builtin-soul-{tag}"));
            let engine = dir.join("engine");
            if let Some(text) = saved {
                save_default_soul(&dir, text).await;
            }

            create(&dir, &engine, None, &new_bot("aria")).expect("create");

            // Nothing saved, or only whitespace: the built-in baseline is the soul, never an empty
            // document. This is the owner's report — a fresh host used to create a bot with nothing
            // to follow.
            let written = std::fs::read_to_string(soul_path(&dir, "aria"))
                .expect("a fresh host seeds the built-in soul");
            assert_eq!(written, crate::bridge_routes::BUILTIN_SOUL.trim_end(), "{tag}");
            assert!(
                written.contains("The fleet's shared rules arrive with every turn"),
                "{tag}: the built-in soul says where the shared rules come from"
            );
            assert!(
                !written.contains("Never work silently"),
                "{tag}: the fleet rules are host text now, not a second copy in the soul"
            );
            let listed = listed_documents(&dir, "aria").await;
            let soul = listed["documents"]
                .as_array()
                .expect("documents")
                .iter()
                .find(|doc| doc["name"] == crate::instructions::SOUL)
                .expect("the built-in soul is a document the pane lists");
            assert_eq!(soul["present"], true, "{tag}: {listed}");
            assert_eq!(soul["text"], written, "{tag}: the pane shows the same bytes");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[tokio::test]
    async fn changing_the_default_soul_leaves_existing_bots_alone() {
        let dir = scratch("default-soul-unchanged");
        let engine = dir.join("engine");
        save_default_soul(&dir, "The first default.").await;
        create(&dir, &engine, None, &new_bot("aria")).expect("create aria");

        // The settings screen promises "existing bots keep their own soul": this is that sentence.
        save_default_soul(&dir, "The second default.").await;
        assert_eq!(
            std::fs::read_to_string(soul_path(&dir, "aria")).expect("aria's own soul"),
            "The first default."
        );

        // The new default is not ignored either — the next bot created starts from it.
        create(&dir, &engine, None, &new_bot("bruno")).expect("create bruno");
        assert_eq!(
            std::fs::read_to_string(soul_path(&dir, "bruno")).expect("bruno's seed"),
            "The second default."
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_duplicate_name_is_refused_with_409() {
        let dir = scratch("duplicate");
        let engine = dir.join("engine");
        let new = NewBot { name: "aria".to_string(), harness: Some("opencode".to_string()), ..Default::default() };
        create(&dir, &engine, None, &new).expect("first create");
        let error = create(&dir, &engine, None, &new).expect_err("second create");
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code, "bot_exists");
        assert!(error.detail.contains("aria"), "{}", error.detail);

        // An engine profile with the same name is the same alias to the apps: also refused.
        std::fs::create_dir_all(engine.join("profiles/bruno")).expect("profile");
        let error = create(&dir, &engine, None, &new_bot("bruno")).expect_err("engine profile");
        assert_eq!(error.status, StatusCode::CONFLICT);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unknown_driver_is_a_422_that_lists_the_ones_that_exist() {
        let dir = scratch("driver-unknown");
        let engine = dir.join("engine");
        let new = NewBot { name: "aria".to_string(), harness: Some("codex-cli".to_string()), ..Default::default() };
        let error = create(&dir, &engine, None, &new).expect_err("unknown driver");
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "unknown_driver");
        assert!(error.detail.contains("codex-cli"), "{}", error.detail);
        for known in drivers::ids() {
            assert!(error.detail.contains(known), "{} does not list `{known}`", error.detail);
        }
        // Nothing was created on the way to the refusal.
        assert!(!binding::bot_root(&dir, "aria").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_name_that_is_a_path_is_refused_and_nothing_is_created() {
        let dir = scratch("names");
        let engine = dir.join("engine");
        let long = "a".repeat(65);
        for bad in [
            "", " ", "\n", "../etc", "a/b", "/abs", "..", ".hidden", "Aria", "-aria", "_aria",
            "a b", "aria.json", &long,
        ] {
            let proposed = NewBot { name: bad.to_string(), harness: Some("omp".to_string()), ..Default::default() };
            let error = match create(&dir, &engine, None, &proposed) {
                Err(error) => error,
                Ok(value) => panic!("`{bad:?}` should be refused, got {value}"),
            };
            assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY, "{bad:?}");
            assert_eq!(error.code, "invalid_name", "{bad:?}");
        }
        // Surrounding whitespace is trimmed rather than refused: the stored name is the slug, so a
        // form field that arrives with a newline still creates exactly `aria` — once.
        let trimmed = create(&dir, &engine, None, &NewBot {
            name: "aria\n".to_string(),
            harness: Some("opencode".to_string()),
            ..Default::default()
        })
        .expect("a trailing newline is trimmed");
        assert_eq!(trimmed["bot"], "aria");
        assert_eq!(binding::bound_bots(&dir), vec!["aria".to_string()]);
        let _ = std::fs::remove_dir_all(binding::bot_root(&dir, "aria"));

        // No directory was made under `bots/`, and nothing outside it either.
        assert!(!dir.join("bots").exists() || std::fs::read_dir(dir.join("bots")).unwrap().next().is_none());
        // The rule itself: a lowercase slug, and every accepted name is also a usable bot id.
        for good in ["aria", "bot-2", "bot_2", "a1"] {
            assert!(binding::valid_bot_name(good), "{good}");
            assert!(binding::valid_bot_id(good), "{good}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_default_driver_is_the_first_one_this_host_can_actually_run() {
        let dir = scratch("driver-default");
        let engine = dir.join("engine");
        // Only `omp` is installed: the table's order must not override what the host can run.
        let only_omp = path_with(&dir.join("bin-omp"), &["omp"]);
        let value = create(&dir, &engine, Some(&only_omp), &bare_bot("bruno")).expect("default driver");
        assert_eq!(value["harness"], "omp");

        // Both installed: the table's order decides, so the answer is stable across hosts.
        let both = path_with(&dir.join("bin-both"), &["opencode", "omp"]);
        assert_eq!(installed_driver(Some(&both)).map(|d| d.id), Some("opencode"));
        assert_eq!(installed_driver(Some(&only_omp)).map(|d| d.id), Some("omp"));

        // Nothing installed: refused, and the sentence says what was looked for.
        let empty = dir.join("bin-empty");
        std::fs::create_dir_all(&empty).expect("empty");
        let none = std::env::join_paths([&empty]).expect("path");
        let error = create(&dir, &engine, Some(&none), &bare_bot("cody")).expect_err("no driver");
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "no_driver");
        for driver in drivers::DRIVERS {
            assert!(error.detail.contains(driver.program), "{}", error.detail);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_created_bot_with_no_model_leaves_it_unset() {
        let dir = scratch("no-model");
        let engine = dir.join("engine");
        let new = NewBot { name: "aria".to_string(), harness: Some("opencode".to_string()), ..Default::default() };
        let value = create(&dir, &engine, None, &new).expect("create");
        assert!(value["model"].is_null(), "the driver decides, and the answer says so");
        // Nothing written into the driver's config either: an absent model is not a model.
        let home = binding::harness_home(&dir, "aria");
        let config = drivers::find("opencode").unwrap().model_config_path(&home).unwrap();
        assert!(!config.exists(), "a create with no model must not write a config");
        let written: Value = serde_json::from_str(
            &std::fs::read_to_string(home.join(binding::BINDING_FILE)).expect("binding"),
        )
        .expect("json");
        assert!(written.get("model").is_none(), "{written}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_edit_changes_and_clears_the_persona_and_the_model() {
        let dir = scratch("edit");
        let engine = dir.join("engine");
        create(&dir, &engine, None, &new_bot("aria")).expect("create");

        let edited = edit(
            &dir,
            "aria",
            &BotEdit {
                harness: None,
                persona: Some(Some("be brief".to_string())),
                model: Some(Some("claude-sonnet-4".to_string())),
                effort: Some(Some("high".to_string())),
                aux_model: Some(Some("gpt-5".to_string())),
                auto_continue: None,
                // The category is a field of the bot too; an absent one changes nothing, and these
                // fixtures name every field so a new one cannot slip in silently.
                category: None,
            },
        )
        .expect("edit");
        assert_eq!(edited["persona"], "be brief");
        assert_eq!(edited["model"], "claude-sonnet-4");
        assert_eq!(edited["effort"], "high");
        assert_eq!(edited["aux_model"], "gpt-5");

        // `null` clears: the model goes out of the file and out of the driver's config, so the
        // driver decides again rather than the binding pinning the last value forever.
        let cleared = edit(
            &dir,
            "aria",
            &BotEdit {
                harness: None,
                persona: Some(None),
                model: Some(None),
                effort: Some(None),
                aux_model: Some(None),
                auto_continue: None,
                category: None,
            },
        )
        .expect("clear");
        assert!(cleared["persona"].is_null(), "{cleared}");
        assert!(cleared["model"].is_null(), "{cleared}");
        assert!(cleared["effort"].is_null(), "{cleared}");
        assert!(cleared["aux_model"].is_null(), "{cleared}");
        let home = binding::harness_home(&dir, "aria");
        let config = drivers::find("opencode").unwrap().model_config_path(&home).unwrap();
        let config: Value = serde_json::from_str(&std::fs::read_to_string(&config).expect("config"))
            .expect("json");
        assert!(config.get("model").is_none(), "{config}");

        // A field left out is left alone; the driver can be changed as long as it is in the table.
        let driver = edit(
            &dir,
            "aria",
            &BotEdit { harness: Some("omp".to_string()), ..Default::default() },
        )
        .expect("driver change");
        assert_eq!(driver["harness"], "omp");

        let error = edit(&dir, "aria", &BotEdit { harness: Some("codex-cli".to_string()), ..Default::default() })
            .expect_err("unknown driver");
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "unknown_driver");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn editing_or_deleting_a_bot_that_does_not_exist_is_a_404() {
        let dir = scratch("missing");
        let store = Store::open(&dir.join("bridge.db")).expect("store");
        assert_eq!(view(&dir, "ghost").unwrap_err().status, StatusCode::NOT_FOUND);
        assert_eq!(
            edit(&dir, "ghost", &BotEdit { persona: Some(Some("x".into())), ..Default::default() })
                .unwrap_err()
                .status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(delete(&dir, &store, "ghost").unwrap_err().status, StatusCode::NOT_FOUND);
        // A name that is a path is a 422, never a lookup outside `bots/`.
        assert_eq!(view(&dir, "../etc").unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(delete(&dir, &store, "a/b").unwrap_err().status, StatusCode::UNPROCESSABLE_ENTITY);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_removes_the_home_the_binding_and_the_history() {
        let dir = scratch("delete");
        let engine = dir.join("engine");
        create(&dir, &engine, None, &new_bot("aria")).expect("create");
        let store = Store::open(&dir.join("bridge.db")).expect("store");
        store.append_harness_message("aria", "harness-aria", "turn-1", "user", "hello");
        store.append_harness_message("aria", "harness-aria", "turn-1", "assistant", "hi");
        store.append_harness_message("other", "harness-other", "turn-1", "user", "hands off");
        store.set_bot_session("aria", "acp-session-1");

        let value = delete(&dir, &store, "aria").expect("delete");
        assert_eq!(value["deleted"], true);
        assert_eq!(value["messages_removed"], 2);

        assert!(!binding::bot_root(&dir, "aria").exists(), "the binding and the home are gone");
        assert_eq!(store.harness_total("aria"), 0);
        assert_eq!(store.get_bot_session("aria"), None, "the stored session id goes too");
        assert!(view(&dir, "aria").is_err(), "it is no longer readable");
        // Another bot's conversation is untouched: a delete is scoped to the bot it names.
        assert_eq!(store.harness_total("other"), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_and_edit_are_refused_while_a_turn_is_running() {
        let dir = scratch("running");
        let engine = dir.join("engine");
        create(&dir, &engine, None, &new_bot("runner")).expect("create");
        let store = Store::open(&dir.join("bridge.db")).expect("store");
        crate::harness_turn::claim_for_tests("runner", "turn-42").expect("claim");

        let error = delete(&dir, &store, "runner").expect_err("delete while running");
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code, "turn_running");
        assert!(error.detail.contains("turn-42"), "{}", error.detail);
        assert!(binding::has_binding_file(&dir, "runner"), "a refused delete changes nothing");

        let error = edit(&dir, "runner", &BotEdit { persona: Some(Some("x".into())), ..Default::default() })
            .expect_err("edit while running");
        assert_eq!(error.status, StatusCode::CONFLICT);

        // Once the turn is gone the same delete is allowed. Release **this** bot's slot: clearing
        // every slot would free a turn a parallel test is holding.
        crate::harness_turn::release_for_tests("runner");
        assert!(delete(&dir, &store, "runner").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_delete_never_follows_a_symlink_named_like_a_bot() {
        let dir = scratch("symlink");
        let store = Store::open(&dir.join("bridge.db")).expect("store");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).expect("outside");
        std::fs::write(outside.join("keep.txt"), b"keep").expect("file");
        std::fs::create_dir_all(dir.join("bots")).expect("bots");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, dir.join("bots/aria")).expect("symlink");

        let error = delete(&dir, &store, "aria").expect_err("symlink");
        assert_eq!(error.status, StatusCode::NOT_FOUND);
        assert!(outside.join("keep.txt").exists(), "the link target must still be there");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The two settings the model sheet owns beyond the model: the effort level and the aux/vision
    /// model. Both live in the binding, both are written by the same `PATCH`, and both read back —
    /// this is the half of the complaint that was `The bot's config could not be read.`
    #[test]
    fn the_effort_and_the_aux_model_round_trip_through_the_binding() {
        let dir = scratch("settings-fields");
        let engine = dir.join("engine");
        create(&dir, &engine, None, &new_bot("aria")).expect("create");

        for level in ["minimal", "low", "medium", "high", "xhigh", "max", "ultra", "none"] {
            let edited = edit(
                &dir,
                "aria",
                &BotEdit { effort: Some(Some(level.to_string())), ..Default::default() },
            )
            .unwrap_or_else(|e| panic!("{level} must be accepted: {}", e.detail));
            assert_eq!(edited["effort"], level);
        }
        // `default` and the empty string are both "provider default", which is the absence of a pin.
        for cleared in ["default", ""] {
            let edited = edit(
                &dir,
                "aria",
                &BotEdit { effort: Some(Some(cleared.to_string())), ..Default::default() },
            )
            .expect("provider default is a value");
            assert!(edited["effort"].is_null(), "{cleared} must clear it, not store it");
        }

        assert_eq!(view(&dir, "aria").expect("view")["aux_model"], Value::Null);
        let aux = edit(
            &dir,
            "aria",
            &BotEdit { aux_model: Some(Some("gpt-5".to_string())), ..Default::default() },
        )
        .expect("aux model");
        assert_eq!(aux["aux_model"], "gpt-5");
        // Read back from the file, not from the answer: a PATCH that reports what it meant to write
        // and not what landed is how a setting silently fails to stick.
        let written: Value = serde_json::from_str(
            &std::fs::read_to_string(binding::harness_home(&dir, "aria").join(binding::BINDING_FILE))
                .expect("binding"),
        )
        .expect("json");
        assert_eq!(written["aux_model"], "gpt-5");
        assert!(written.get("effort").is_none(), "an absent effort is the driver's default");

        // `inherit` is the sheet's `Inherit the bot's model` row: the field goes, it does not become
        // a model called "inherit".
        let inherited = edit(
            &dir,
            "aria",
            &BotEdit { aux_model: Some(Some(binding::AUX_INHERIT.to_string())), ..Default::default() },
        )
        .expect("inherit");
        assert!(inherited["aux_model"].is_null(), "{inherited}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A refused write says what is wrong, in a sentence the sheet can print as-is.
    #[test]
    fn an_unknown_effort_is_refused_with_the_levels_that_exist() {
        let dir = scratch("bad-effort");
        let engine = dir.join("engine");
        create(&dir, &engine, None, &new_bot("aria")).expect("create");

        let error = edit(
            &dir,
            "aria",
            &BotEdit { effort: Some(Some("turbo".to_string())), ..Default::default() },
        )
        .expect_err("turbo is not a level");
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "invalid_effort");
        assert_eq!(
            error.detail,
            format!("`turbo` is not an effort level (one of: {})", EFFORTS.join(", "))
        );
        // Every level the sheet draws is in that sentence, including `Off`'s `none`.
        for level in ["minimal", "low", "medium", "high", "xhigh", "max", "ultra", "none"] {
            assert!(error.detail.contains(level), "{} is missing from {}", level, error.detail);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The aux model is a model id on the same catalogue as the main one, so a provider this host
    /// knows nothing about is refused with the catalogue's own sentence.
    #[test]
    fn an_aux_model_from_an_unknown_provider_is_refused_with_the_hosts_sentence() {
        let dir = scratch("bad-aux");
        let engine = dir.join("engine");
        create(&dir, &engine, None, &new_bot("aria")).expect("create");
        // A registry the driver really has, narrowed to the one provider this host is signed in to:
        // now the catalogue is authoritative, and a provider outside it is a refusal rather than a
        // typo it cannot see.
        let driver = dir.join("harness/opencode");
        std::fs::create_dir_all(driver.join(".cache/opencode")).unwrap();
        std::fs::write(
            driver.join(".cache/opencode/models.json"),
            r#"{"opencode-go": {"id": "opencode-go", "models": {"deepseek-v4.1-flash": {}}}}"#,
        )
        .unwrap();
        std::fs::write(driver.join("auth.json"), r#"{"opencode-go": {"type": "api", "key": "x"}}"#)
            .unwrap();

        let error = edit(
            &dir,
            "aria",
            &BotEdit { aux_model: Some(Some("anthropic/claude-sonnet-4".to_string())), ..Default::default() },
        )
        .expect_err("anthropic is not configured here");
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "unknown_provider");
        assert!(error.detail.contains("anthropic"), "{}", error.detail);
        assert!(error.detail.contains("opencode-go"), "the sentence names what it does know: {}", error.detail);

        // …and a model from the configured provider is accepted even when the list does not print it,
        // which is the same rule the main model follows.
        let ok = edit(
            &dir,
            "aria",
            &BotEdit { aux_model: Some(Some("opencode-go/some-new-model".to_string())), ..Default::default() },
        )
        .expect("a configured provider's model is accepted");
        assert_eq!(ok["aux_model"], "opencode-go/some-new-model");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The driver's own registry, listing one `opencode-go` model — the shape the live host has.
    fn opencode_registry(dir: &FsPath) {
        let driver = dir.join("harness/opencode");
        std::fs::create_dir_all(driver.join(".cache/opencode")).expect("cache dir");
        std::fs::write(
            driver.join(".cache/opencode/models.json"),
            r#"{"opencode-go": {"id": "opencode-go", "models": {"deepseek-v4.1-flash": {}}}}"#,
        )
        .expect("registry");
    }

    /// A binding written by hand — the state an older build left behind, before this rule existed.
    fn hand_written(dir: &FsPath, bot: &str, json: &str) {
        let home = binding::harness_home(dir, bot);
        std::fs::create_dir_all(&home).expect("harness home");
        std::fs::write(home.join(binding::BINDING_FILE), json).expect("binding");
    }

    /// **The report this exists to fix.** Switching a bot from OpenCode to `dsh` used to keep the old
    /// model, so the binding said `opencode-go/deepseek-v4.1-flash` while `dsh` answered with its own
    /// model. The carried id is cleared (never replaced), the answer says why, and the previous
    /// driver's config loses the key so a switch back cannot resurrect it.
    #[test]
    fn changing_the_harness_drops_a_model_the_new_driver_does_not_offer() {
        let dir = scratch("harness-drops-model");
        let engine = dir.join("engine");
        opencode_registry(&dir);
        let new = NewBot {
            name: "jason".to_string(),
            harness: Some("opencode".to_string()),
            model: Some("opencode-go/deepseek-v4.1-flash".to_string()),
            ..Default::default()
        };
        create(&dir, &engine, None, &new).expect("create");
        let config = dir.join("bots/jason/harness/.config/opencode/opencode.json");
        assert!(config.is_file(), "the model was written into the driver's config");

        let answer = edit(
            &dir,
            "jason",
            &BotEdit { harness: Some("dsh".to_string()), ..Default::default() },
        )
        .expect("the harness change is allowed");
        assert_eq!(answer["harness"], "dsh");
        assert!(answer["model"].is_null(), "a dsh bot cannot run an opencode-go model: {answer}");
        let note = answer["model_note"].as_str().expect("the answer says what it did");
        assert!(
            note.contains("cleared") && note.contains("previous harness"),
            "the app can show this sentence: {note}"
        );

        // The file, not just the answer: the model is gone from the binding…
        let stored: Value = serde_json::from_str(
            &std::fs::read_to_string(binding::harness_home(&dir, "jason").join(binding::BINDING_FILE))
                .expect("binding"),
        )
        .expect("json");
        assert_eq!(stored["harness"], "dsh");
        assert!(stored.get("model").is_none(), "{stored}");
        // …and from the config file the previous driver read.
        let config: Value =
            serde_json::from_str(&std::fs::read_to_string(&config).expect("config")).expect("json");
        assert!(config.get("model").is_none(), "the old driver's config still pins it: {config}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The other half: a model the new driver *does* offer is kept. The bot arrives on `dsh` (by
    /// hand, as an old build would have left it) carrying a model OpenCode's registry lists, and a
    /// switch to OpenCode keeps it.
    #[test]
    fn changing_the_harness_keeps_a_model_the_new_driver_offers() {
        let dir = scratch("harness-keeps-model");
        opencode_registry(&dir);
        hand_written(
            &dir,
            "aria",
            r#"{"harness":"dsh","model":"opencode-go/deepseek-v4.1-flash"}"#,
        );

        let answer = edit(
            &dir,
            "aria",
            &BotEdit { harness: Some("opencode".to_string()), ..Default::default() },
        )
        .expect("the harness change is allowed");
        assert_eq!(answer["harness"], "opencode");
        assert_eq!(answer["model"], "opencode-go/deepseek-v4.1-flash", "{answer}");
        assert!(answer.get("model_note").is_none(), "nothing was cleared: {answer}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A model is stored only for the driver it was validated against, whichever door it came in
    /// through: `create` with an OpenCode id on a `dsh` bot is a refusal, not a binding.
    #[test]
    fn create_refuses_a_model_another_driver_owns() {
        let dir = scratch("create-foreign");
        let engine = dir.join("engine");
        let new = NewBot {
            name: "jason".to_string(),
            harness: Some("dsh".to_string()),
            model: Some("opencode-go/deepseek-v4.1-flash".to_string()),
            ..Default::default()
        };
        let error = create(&dir, &engine, None, &new).expect_err("dsh cannot run it");
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "unknown_provider");
        assert!(error.detail.contains("dsh"), "{}", error.detail);
        assert!(
            !binding::bot_root(&dir, "jason").exists(),
            "a refused create leaves no half-made bot"
        );

        // The same name on a driver that may hold it: a bare id names no provider, so `dsh` stores
        // what its owner wrote while OpenCode's model is refused.
        let ok = NewBot {
            name: "jason".to_string(),
            harness: Some("dsh".to_string()),
            model: Some("deepseek-v4-flash".to_string()),
            ..Default::default()
        };
        let answer = create(&dir, &engine, None, &ok).expect("a bare id is not another driver's");
        assert_eq!(answer["model"], "deepseek-v4-flash");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The repair: a binding that already carries another harness's model is cleared once, audited by
    /// name, and left alone on the next pass.
    #[test]
    fn the_boot_repair_clears_a_foreign_model_once_and_is_idempotent() {
        let dir = scratch("repair");
        opencode_registry(&dir);
        hand_written(
            &dir,
            "jason",
            r#"{"harness":"dsh","model":"opencode-go/deepseek-v4.1-flash"}"#,
        );
        hand_written(
            &dir,
            "cody",
            r#"{"harness":"opencode","model":"opencode-go/deepseek-v4.1-flash"}"#,
        );
        let audit = crate::audit::AuditLog::at(dir.join("audit.jsonl"), 1_000_000);

        let first = repair_foreign_models(&dir, &audit);
        assert_eq!(
            first,
            vec![(
                "jason".to_string(),
                "opencode-go/deepseek-v4.1-flash".to_string()
            )],
            "only the bot whose driver cannot run it is touched"
        );
        let jason: Value = serde_json::from_str(
            &std::fs::read_to_string(binding::harness_home(&dir, "jason").join(binding::BINDING_FILE))
                .expect("binding"),
        )
        .expect("json");
        assert!(jason.get("model").is_none(), "{jason}");
        assert_eq!(jason["harness"], "dsh", "the driver is not touched");
        let cody: Value = serde_json::from_str(
            &std::fs::read_to_string(binding::harness_home(&dir, "cody").join(binding::BINDING_FILE))
                .expect("binding"),
        )
        .expect("json");
        assert_eq!(cody["model"], "opencode-go/deepseek-v4.1-flash", "a model its driver offers stays");

        let log = std::fs::read_to_string(dir.join("audit.jsonl")).expect("audit log");
        assert!(log.contains("bots.model_cleared"), "{log}");
        assert!(log.contains("\"profile\":\"jason\""), "the record names the bot: {log}");
        assert!(
            log.contains("opencode-go_deepseek-v4.1-flash"),
            "…and the id it cleared, in the log's own token alphabet: {log}"
        );

        // Second pass: nothing left to clear, nothing written, no new line.
        let before = std::fs::read_to_string(dir.join("audit.jsonl")).expect("audit log");
        assert!(repair_foreign_models(&dir, &audit).is_empty(), "the repair is idempotent");
        assert_eq!(
            std::fs::read_to_string(dir.join("audit.jsonl")).expect("audit log"),
            before,
            "a pass that clears nothing logs nothing"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
