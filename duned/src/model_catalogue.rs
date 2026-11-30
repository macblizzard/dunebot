//! The model catalogue a Dunebot host can actually run, and the routes that serve it.
//!
//! The apps' model sheet was written against the engine's `model.options`, a list of providers of
//! lists of models that a host with no engine answers `502` to. The picking itself needed nothing
//! from the engine — a bot's model is a name in its binding, and `PATCH /v1/bots/{bot}` already
//! writes it — but the *list to choose from* had no host route, so on a Dunebot host the sheet
//! could not say what the driver could run. These two routes are that list:
//!
//! ```text
//! GET /v1/models                 → the catalogue of the host's driver
//! GET /v1/models?bot=aria        → …and `current`, the model this bot's next turn will use
//! GET /v1/models?driver=opencode → …for a named driver
//! GET /v1/harness/{driver}/models→ the same body for one driver, with no bot in it
//! ```
//!
//! ## Where the list comes from, in order
//!
//! The host does not invent a catalogue. It asks the driver, most authoritative first, and the
//! answer says which source won (`source`) so a reader can tell a real list from a stub:
//!
//! 1. **`driver-models`** — the model registry the CLI keeps in its own cache
//!    (`harness/<driver>/.cache/opencode/models.json`, the models.dev document `opencode` writes
//!    when it first talks to a provider). Every `provider.models` key is one entry. When the host
//!    also holds `auth.json` (the one login every bot shares), only the providers named there are
//!    kept: a model with no credential cannot run, and offering it would be a choice that fails
//!    after the owner made it.
//! 2. **`driver-config`** — the driver's own config file (`harness/<driver>/.config/opencode/opencode.json`):
//!    `provider.<name>.models` when it declares any, plus whatever `model` it names (the configured
//!    default is a model this host runs, by definition).
//! 3. **`builtin`** — a four-entry stub when the driver has told us nothing (never installed, never
//!    logged in). It exists so the sheet draws a list instead of an empty state, is marked
//!    `"source": "builtin"`, and [`BUILTIN_NOTE`] says so in a sentence both the sheet and the docs
//!    can quote.
//!
//! Nothing here spawns the CLI. `opencode models` would answer the same question, but a route that
//! runs a child on every sheet open is a latency and a failure mode the cached registry does not
//! have — and on a host where the CLI is missing the answer would be a 500 rather than the stub.
//!
//! ## The shape
//!
//! ```json
//! {
//!   "driver": "opencode",
//!   "source": "driver-models",
//!   "authoritative": true,
//!   "bot": "aria",                                  // only when ?bot= named one
//!   "current": {"id": "opencode-go/deepseek-v4.1-flash",
//!               "provider": "opencode-go",
//!               "label": "deepseek-v4.1-flash"},
//!   "default": "opencode-go/deepseek-v4.1-flash",
//!   "options": [{"id": "…", "provider": "…", "label": "…", "default": true}],
//!   "note": "…"                                     // only for the builtin stub
//! }
//! ```
//!
//! `id` is the string a `PATCH` writes (`provider/model`, or a bare model name when the provider is
//! unknown); `label` is the model alone, which is what the sheet prints beside the provider column.
//! `authoritative` is the one field a caller needs to decide whether a refusal is meaningful: when
//! the list came from the driver, a model outside it cannot run; when it is the stub, the host has
//! no basis to refuse anything.

use crate::harness::binding;
use crate::harness::drivers;
use crate::routes::{require_device, AppState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

/// The sentence both the sheet and `docs/HARNESS.md` quote for a stub catalogue. One string, so the
/// docs cannot describe a fallback the code does not do.
pub const BUILTIN_NOTE: &str =
    "The driver has not told this host which models it can run (no cached model list and no \
     provider in its config), so this is a short built-in list. Pick one, or sign the driver in and \
     reopen this sheet.";

/// The last resort: a few models a freshly installed OpenCode can run, named so the sheet has
/// something to choose from. Deliberately short — this is a stub, not a catalogue, and every entry
/// is marked `"source": "builtin"` in the answer.
pub const BUILTIN: &[(&str, &str)] = &[
    ("opencode-go", "deepseek-v4.1-flash"),
    ("anthropic", "claude-sonnet-4"),
    ("openai", "gpt-5"),
    ("google", "gemini-2.5-pro"),
];

/// Where a catalogue came from. Ordered most authoritative first, which is also the discovery order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The model registry in the driver's own cache.
    DriverModels,
    /// The models the driver's own config declares, plus the one it is pinned to.
    DriverConfig,
    /// The built-in stub.
    Builtin,
}

impl Source {
    pub fn as_str(&self) -> &'static str {
        match self {
            Source::DriverModels => "driver-models",
            Source::DriverConfig => "driver-config",
            Source::Builtin => "builtin",
        }
    }

    /// Whether the list is the driver's own answer. Only an authoritative catalogue may refuse a
    /// model the host does not find in it; the stub has no standing to refuse anything.
    pub fn authoritative(&self) -> bool {
        !matches!(self, Source::Builtin)
    }
}

/// One model the sheet may offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub provider: String,
    pub model: String,
}

impl Model {
    /// The string a bot's binding stores: `provider/model`, or the model alone when the provider is
    /// unknown. Never `"/model"` — an empty provider is not a provider.
    pub fn id(&self) -> String {
        if self.provider.is_empty() {
            self.model.clone()
        } else {
            format!("{}/{}", self.provider, self.model)
        }
    }

    fn to_json(&self, default: Option<&str>) -> Value {
        let id = self.id();
        json!({
            "id": id,
            "provider": self.provider,
            "label": self.model,
            "default": default.map(|d| d == id).unwrap_or(false),
        })
    }
}

/// One host's answer: the driver, where the list came from, and the list itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Catalogue {
    pub driver: String,
    pub source: Source,
    pub models: Vec<Model>,
    /// The model the driver would use with no pin of its own.
    pub default: Option<String>,
}

impl Catalogue {
    /// Every id a bot may be pinned to, in the order the sheet draws them.
    pub fn ids(&self) -> Vec<String> {
        self.models.iter().map(Model::id).collect()
    }

    /// Whether `model` is one this catalogue offers. A model the driver names *as its default* is
    /// always accepted: it is the one string the driver itself has already chosen.
    pub fn contains(&self, model: &str) -> bool {
        let model = model.trim();
        if model.is_empty() {
            return false;
        }
        if self.default.as_deref() == Some(model) {
            return true;
        }
        self.models.iter().any(|m| m.id() == model || m.model == model)
    }

    /// The body both routes answer with. `current` is the bot's pin, when a bot was named.
    pub fn to_json(&self, bot: Option<&str>, current: Option<&str>) -> Value {
        let default = self.default.as_deref();
        let mut body = json!({
            "driver": self.driver,
            "source": self.source.as_str(),
            "authoritative": self.source.authoritative(),
            "default": default,
            "current": Value::Null,
            "options": self.models.iter().map(|m| m.to_json(default)).collect::<Vec<_>>(),
        });
        if let Some(model) = current.filter(|m| !m.is_empty()) {
            // A pinned model the catalogue does not list is still what the next turn uses — the
            // answer says so rather than pretending the bot runs the default.
            let found = self
                .models
                .iter()
                .find(|m| m.id() == model || m.model == model);
            let (provider, label) = match found {
                Some(m) => (m.provider.clone(), m.model.clone()),
                None => (split_model(model).0, split_model(model).1),
            };
            body["current"] = json!({"id": model, "provider": provider, "label": label});
        }
        if let Some(bot) = bot {
            body["bot"] = json!(bot);
        }
        if self.source == Source::Builtin {
            body["note"] = json!(BUILTIN_NOTE);
        }
        body
    }
}

/// `provider/model` → (`provider`, `model`). A bare name has no provider, and a name with more than
/// one slash keeps everything after the first as the model (`openrouter/anthropic/claude`).
pub fn split_model(value: &str) -> (String, String) {
    let value = value.trim();
    match value.split_once('/') {
        Some((provider, model)) if !provider.is_empty() && !model.is_empty() => {
            (provider.to_string(), model.to_string())
        }
        _ => (String::new(), value.to_string()),
    }
}

/// `$DUNE_HOME/harness/<driver>` — the host-level home the driver's cache and config live in.
fn driver_dir(dune_home: &FsPath, driver: &str) -> PathBuf {
    crate::harness::credentials::driver_dir(dune_home, driver)
}

/// The providers this host holds a credential for, from the one `auth.json` every bot shares.
///
/// `None` means "no file, so no narrowing" — not "no credentials". A host that has never logged the
/// driver in has no basis to filter a list it found on disk, and an empty filter would hide every
/// model the registry knows.
pub fn credentialed_providers(dune_home: &FsPath, driver: &str) -> Option<Vec<String>> {
    let path = driver_dir(dune_home, driver).join("auth.json");
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let object = value.as_object()?;
    let providers: Vec<String> = object
        .keys()
        .filter(|key| !key.trim().is_empty() && !key.starts_with('_'))
        .map(|key| key.to_string())
        .collect();
    (!providers.is_empty()).then_some(providers)
}

/// Every `provider → models` pair a document declares, where a provider is an object with a
/// `models` object. Tolerant by design: the models.dev document and a hand-written `opencode.json`
/// are both accepted, and a provider object without a `models` map is skipped rather than guessed at.
fn declared_models(document: &Value) -> Vec<Model> {
    let mut out = Vec::new();
    let Some(providers) = document.as_object() else {
        return out;
    };
    for (slug, provider) in providers {
        let Some(models) = provider.get("models").and_then(Value::as_object) else {
            continue;
        };
        for name in models.keys() {
            if name.trim().is_empty() {
                continue;
            }
            out.push(Model { provider: slug.clone(), model: name.clone() });
        }
    }
    out
}

/// The model a driver config pins, as `(provider, model)`, when it names one.
fn configured_model(document: &Value) -> Option<Model> {
    let named = document.get("model")?.as_str()?.trim();
    if named.is_empty() {
        return None;
    }
    let (provider, model) = split_model(named);
    Some(Model { provider, model })
}

/// The catalogue for one driver on one host.
///
/// `path_env` is not consulted: the catalogue is about what the driver *can* run, and a host may
/// write a bot's binding before the CLI is installed (`bot_admin::resolve_driver` allows exactly
/// that). The sources are files the driver itself writes, so a missing CLI simply means the stub.
pub fn catalogue(dune_home: &FsPath, driver: &str) -> Catalogue {
    let dir = driver_dir(dune_home, driver);
    let credentialed = credentialed_providers(dune_home, driver);

    // 1. The driver's own cached model registry — the richest, and the one that changes when the
    //    owner signs a provider in.
    for relative in [
        ".cache/opencode/models.json",
        ".local/share/opencode/models.json",
        "models.json",
    ] {
        let path = dir.join(relative);
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Ok(document) = serde_json::from_str::<Value>(&text) else { continue };
        let mut models = declared_models(&document);
        models.sort_by(|a, b| a.provider.cmp(&b.provider).then_with(|| a.model.cmp(&b.model)));
        models.dedup();
        if models.is_empty() {
            continue;
        }
        if let Some(known) = &credentialed {
            let narrowed: Vec<Model> = models
                .iter()
                .filter(|m| known.iter().any(|p| p == &m.provider))
                .cloned()
                .collect();
            // An `auth.json` naming providers the registry does not know is not a reason to show an
            // empty sheet: the registry is still the best answer this host has.
            if !narrowed.is_empty() {
                models = narrowed;
            }
        }
        let default = configured_model(&document)
            .map(|m| m.id())
            .or_else(|| models.first().map(Model::id));
        return Catalogue { driver: driver.to_string(), source: Source::DriverModels, models, default };
    }

    // 2. The driver's config: what it declares, plus the model it is pinned to.
    for relative in [".config/opencode/opencode.json", "opencode.json"] {
        let path = dir.join(relative);
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Ok(document) = serde_json::from_str::<Value>(&text) else { continue };
        let mut models = declared_models(&document);
        let configured = configured_model(&document);
        if let Some(model) = &configured {
            if !models.iter().any(|m| m.id() == model.id()) {
                models.insert(0, model.clone());
            }
        }
        models.dedup();
        if models.is_empty() {
            continue;
        }
        let default = configured
            .map(|m| m.id())
            .or_else(|| models.first().map(Model::id));
        return Catalogue { driver: driver.to_string(), source: Source::DriverConfig, models, default };
    }

    // 3. Nothing on disk: the driver is new, or was never signed in here.
    let models: Vec<Model> = BUILTIN
        .iter()
        .map(|(provider, model)| Model {
            provider: (*provider).to_string(),
            model: (*model).to_string(),
        })
        .collect();
    Catalogue {
        driver: driver.to_string(),
        source: Source::Builtin,
        default: models.first().map(Model::id),
        models,
    }
}

/// The driver a catalogue request is about: the named one, else the bot's, else the first driver
/// this host can run, else the default harness. Every one of those falls back rather than refusing:
/// a sheet that cannot open is worse than a sheet showing the stub.
pub fn resolve_driver(
    dune_home: &FsPath,
    named: Option<&str>,
    bot: Option<&str>,
    path_env: Option<&std::ffi::OsStr>,
) -> String {
    if let Some(id) = named.map(str::trim).filter(|id| !id.is_empty()) {
        return id.to_string();
    }
    if let Some(bot) = bot {
        if let Ok(bound) = binding::load(dune_home, bot) {
            return bound.driver.id.to_string();
        }
    }
    crate::bot_admin::installed_driver(path_env)
        .map(|d| d.id.to_string())
        .unwrap_or_else(|| binding::DEFAULT_HARNESS.to_string())
}

// ---------------------------------------------------------------------------------------------
// The routes
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
pub struct ModelsQuery {
    /// The bot whose pin fills `current`.
    #[serde(default)]
    pub bot: Option<String>,
    /// An explicit driver, for a caller asking about one that is not the bot's.
    #[serde(default)]
    pub driver: Option<String>,
}

/// `GET /v1/models` — the host's catalogue, with the bot's current model when one was named.
///
/// A `bot=` that does not exist is a `404` with a sentence rather than a catalogue with no
/// `current`: the sheet is open *for* a bot, and answering for a different one would hide a typo.
pub async fn models_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<ModelsQuery>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let bot = query.bot.as_deref().map(str::trim).filter(|b| !b.is_empty());
    if let Some(bot) = bot {
        if !binding::has_binding_file(&st.home, bot) {
            return Err((
                StatusCode::NOT_FOUND,
                Json(json!({
                    "detail": format!("there is no bot called `{bot}` on this host"),
                    "code": "not_found",
                })),
            ));
        }
    }
    let driver = resolve_driver(&st.home, query.driver.as_deref(), bot, std::env::var_os("PATH").as_deref());
    let catalogue = catalogue(&st.home, &driver);
    let current = bot
        .and_then(|bot| binding::load(&st.home, bot).ok())
        .and_then(|bound| bound.binding.model);
    Ok(Json(catalogue.to_json(bot, current.as_deref())))
}

/// `GET /v1/harness/{driver}/models` — the same body for one driver, with no bot in it.
pub async fn driver_models_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(driver): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    // A named driver must be one this host knows: an unknown id would answer a catalogue for a
    // harness that cannot run, which is the shape of lie the feature matrix exists to prevent.
    if drivers::find(&driver).is_none() {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({
                "detail": format!(
                    "`{driver}` is not a driver this host knows (known: {})",
                    drivers::ids().join(", ")
                ),
                "code": "unknown_driver",
            })),
        ));
    }
    Ok(Json(catalogue(&st.home, &driver).to_json(None, None)))
}

/// Validate a model a caller wants to pin, against the catalogue the bot's driver actually has.
///
/// `Ok` carries the trimmed model. A refusal is a `422 unknown_model` naming the driver, the source
/// and the nearest options — a sentence the sheet can show verbatim. When the catalogue is the
/// built-in stub, nothing is refused: the host has no list to judge by, and refusing a model that
/// would have run is worse than accepting one that will not (the driver says so on the next turn,
/// with its own sentence).
pub fn check_model(
    dune_home: &FsPath,
    driver: &str,
    raw: Option<&str>,
) -> Result<Option<String>, crate::bot_admin::BotError> {
    let Some(model) = raw.map(str::trim).filter(|m| !m.is_empty()) else {
        return Ok(None);
    };
    if model.len() > binding::MAX_MODEL_BYTES {
        return Err(crate::bot_admin::BotError::refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_model",
            format!("a model name is at most {} bytes", binding::MAX_MODEL_BYTES),
        ));
    }
    // A model is a name the driver receives as one argv/config value: whitespace and control
    // characters are not a model, they are a second argument.
    if model.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(crate::bot_admin::BotError::refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_model",
            format!("`{model}` is not a model name: it contains whitespace or a control character"),
        ));
    }
    let catalogue = catalogue(dune_home, driver);
    if !catalogue.source.authoritative() || catalogue.contains(model) {
        return Ok(Some(model.to_string()));
    }
    let mut nearest: Vec<String> = catalogue
        .models
        .iter()
        .map(Model::id)
        .filter(|id| id.contains(model) || model.contains(id.split('/').next_back().unwrap_or("")))
        .take(3)
        .collect();
    if nearest.is_empty() {
        nearest = catalogue.ids().into_iter().take(3).collect();
    }
    Err(crate::bot_admin::BotError::refusal(
        StatusCode::UNPROCESSABLE_ENTITY,
        "unknown_model",
        format!(
            "`{model}` is not a model `{driver}` can run on this host — its list came from {} \
             ({} models, e.g. {}). Open the model sheet to see them all.",
            catalogue.source.as_str(),
            catalogue.models.len(),
            nearest.join(", ")
        ),
    ))
}

/// The catalogue's own `Map` of `provider → [models]`, for a caller that wants the engine's shape.
/// Unused by the routes above; kept so the two shapes cannot drift silently in a test.
pub fn grouped(catalogue: &Catalogue) -> Map<String, Value> {
    let mut grouped: Map<String, Value> = Map::new();
    for model in &catalogue.models {
        let entry = grouped
            .entry(model.provider.clone())
            .or_insert_with(|| json!([]));
        if let Some(list) = entry.as_array_mut() {
            list.push(json!(model.model));
        }
    }
    grouped
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-models-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn write(path: &FsPath, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn a_drivers_cached_registry_is_the_first_source_and_the_shape_is_the_one_the_sheet_reads() {
        let home = scratch("registry");
        let dir = driver_dir(&home, "opencode");
        write(
            &dir.join(".cache/opencode/models.json"),
            r#"{
                "opencode-go": {"id": "opencode-go", "models": {"deepseek-v4.1-flash": {}, "kimi-k2": {}}},
                "anthropic": {"id": "anthropic", "models": {"claude-sonnet-4": {}}}
            }"#,
        );
        write(&dir.join("auth.json"), r#"{"opencode-go": {"type": "api", "key": "x"}}"#);

        let catalogue = catalogue(&home, "opencode");
        assert_eq!(catalogue.source, Source::DriverModels);
        assert!(catalogue.source.authoritative());
        // The login narrows the list: a provider with no credential cannot run.
        assert_eq!(catalogue.ids(), vec!["opencode-go/deepseek-v4.1-flash", "opencode-go/kimi-k2"]);

        let body = catalogue.to_json(Some("aria"), Some("opencode-go/kimi-k2"));
        assert_eq!(body["driver"], "opencode");
        assert_eq!(body["source"], "driver-models");
        assert_eq!(body["bot"], "aria");
        assert_eq!(body["current"]["id"], "opencode-go/kimi-k2");
        assert_eq!(body["current"]["provider"], "opencode-go");
        assert_eq!(body["current"]["label"], "kimi-k2");
        assert_eq!(body["options"][0]["label"], "deepseek-v4.1-flash");
        assert_eq!(body["options"][0]["default"], true, "the first entry is the default");
        assert!(body.get("note").is_none(), "a real catalogue carries no caveat");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_drivers_config_is_the_second_source_and_its_pin_is_the_default() {
        let home = scratch("config");
        let dir = driver_dir(&home, "opencode");
        write(
            &dir.join(".config/opencode/opencode.json"),
            r#"{"model": "opencode-go/deepseek-v4.1-flash",
                "provider": {"opencode-go": {"models": {"deepseek-v4.1-flash": {}}}}}"#,
        );
        let catalogue = catalogue(&home, "opencode");
        assert_eq!(catalogue.source, Source::DriverConfig);
        assert_eq!(catalogue.default.as_deref(), Some("opencode-go/deepseek-v4.1-flash"));
        assert_eq!(catalogue.ids(), vec!["opencode-go/deepseek-v4.1-flash"]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_config_that_only_names_a_model_still_offers_it() {
        let home = scratch("pin-only");
        write(
            &driver_dir(&home, "opencode").join("opencode.json"),
            r#"{"model": "openrouter/anthropic/claude"}"#,
        );
        let catalogue = catalogue(&home, "opencode");
        assert_eq!(catalogue.source, Source::DriverConfig);
        assert_eq!(catalogue.ids(), vec!["openrouter/anthropic/claude"]);
        assert!(catalogue.contains("openrouter/anthropic/claude"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_driver_with_nothing_on_disk_answers_the_stub_and_says_so() {
        let home = scratch("stub");
        let catalogue = catalogue(&home, "opencode");
        assert_eq!(catalogue.source, Source::Builtin);
        assert!(!catalogue.source.authoritative(), "a stub may not refuse a model");
        assert_eq!(catalogue.models.len(), BUILTIN.len());
        let body = catalogue.to_json(None, None);
        assert_eq!(body["source"], "builtin");
        assert_eq!(body["authoritative"], false);
        assert_eq!(body["note"], BUILTIN_NOTE);
        // A stub still marks a default, so the sheet has something checked.
        assert_eq!(body["options"][0]["default"], true);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_pin_the_catalogue_does_not_list_is_echoed_back_rather_than_replaced_by_the_default() {
        let home = scratch("unlisted");
        let catalogue = catalogue(&home, "opencode");
        let body = catalogue.to_json(Some("aria"), Some("some-provider/some-model"));
        assert_eq!(body["current"]["id"], "some-provider/some-model");
        assert_eq!(body["current"]["provider"], "some-provider");
        assert_eq!(body["current"]["label"], "some-model");
        assert_eq!(body["default"], "opencode-go/deepseek-v4.1-flash");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn an_authoritative_catalogue_refuses_an_unknown_model_with_a_sentence() {
        let home = scratch("refuse");
        let dir = driver_dir(&home, "opencode");
        write(
            &dir.join(".cache/opencode/models.json"),
            r#"{"opencode-go": {"models": {"deepseek-v4.1-flash": {}}}}"#,
        );
        let error = check_model(&home, "opencode", Some("nope/nope"))
            .expect_err("a model the driver does not list");
        assert_eq!(error.code, "unknown_model");
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(error.detail.contains("opencode"), "{}", error.detail);
        assert!(error.detail.contains("driver-models"), "{}", error.detail);
        assert!(error.detail.contains("deepseek-v4.1-flash"), "{}", error.detail);

        // The model it does list, and the driver's own default, both pass.
        assert_eq!(
            check_model(&home, "opencode", Some("opencode-go/deepseek-v4.1-flash")).expect("listed"),
            Some("opencode-go/deepseek-v4.1-flash".to_string())
        );
        assert_eq!(check_model(&home, "opencode", None).expect("no model"), None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_stub_catalogue_refuses_only_what_is_not_a_name() {
        let home = scratch("lenient");
        // No list: anything well-formed is accepted, because the host cannot know better.
        assert_eq!(
            check_model(&home, "opencode", Some("whatever/thing")).expect("the stub does not judge"),
            Some("whatever/thing".to_string())
        );
        let error = check_model(&home, "opencode", Some("two words")).expect_err("not a name");
        assert_eq!(error.code, "invalid_model");
        let long = "x".repeat(binding::MAX_MODEL_BYTES + 1);
        assert_eq!(
            check_model(&home, "opencode", Some(&long)).expect_err("too long").code,
            "invalid_model"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_driver_a_request_is_about_falls_back_rather_than_refusing() {
        let home = scratch("resolve");
        // Nothing installed, no bot: the default harness.
        std::fs::create_dir_all(home.join("bin")).unwrap();
        let empty = std::env::join_paths([home.join("bin")]).unwrap();
        assert_eq!(
            resolve_driver(&home, None, None, Some(OsStr::new(&empty))),
            binding::DEFAULT_HARNESS
        );
        // A named driver wins over everything.
        assert_eq!(resolve_driver(&home, Some("omp"), None, None), "omp");
        // A bot's own driver answers when nothing is named.
        let dir = binding::harness_home(&home, "aria");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(binding::BINDING_FILE), r#"{"harness":"omp"}"#).unwrap();
        assert_eq!(resolve_driver(&home, None, Some("aria"), None), "omp");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_model_name_splits_once_and_a_bare_name_has_no_provider() {
        assert_eq!(
            split_model("opencode-go/deepseek-v4.1-flash"),
            ("opencode-go".to_string(), "deepseek-v4.1-flash".to_string())
        );
        assert_eq!(
            split_model("openrouter/anthropic/claude"),
            ("openrouter".to_string(), "anthropic/claude".to_string())
        );
        assert_eq!(split_model("bare"), (String::new(), "bare".to_string()));
        assert_eq!(split_model("/leading"), (String::new(), "/leading".to_string()));
    }

    #[test]
    fn an_unreadable_auth_file_is_no_narrowing_rather_than_no_providers() {
        let home = scratch("auth");
        let dir = driver_dir(&home, "opencode");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(credentialed_providers(&home, "opencode"), None, "no file");
        std::fs::write(dir.join("auth.json"), "not json").unwrap();
        assert_eq!(credentialed_providers(&home, "opencode"), None, "unreadable");
        std::fs::write(dir.join("auth.json"), "{}").unwrap();
        assert_eq!(credentialed_providers(&home, "opencode"), None, "empty is not a filter");
        std::fs::write(dir.join("auth.json"), r#"{"opencode-go": {"type": "api"}}"#).unwrap();
        assert_eq!(
            credentialed_providers(&home, "opencode"),
            Some(vec!["opencode-go".to_string()])
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}
