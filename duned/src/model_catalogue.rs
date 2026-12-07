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
//! 2. **`driver-cli`** — the driver's own command, `opencode models` (run with `--standalone` so a
//!    second foreground invocation cannot fight the host's background service for its port). One
//!    non-empty line is one `provider/model` id; the provider is the part before the first `/`. It
//!    is asked with a 4 s deadline and its answer is cached for ten minutes at
//!    `harness/<driver>/models.cache.json` (0600), invalidated when `auth.json`'s mtime changes.
//!    This is the list the CLI itself would print, so it is authoritative.
//! 3. **`driver-config`** — the driver's own config file (`harness/<driver>/.config/opencode/opencode.json`):
//!    `provider.<name>.models` when it declares any, plus whatever `model` it names (the configured
//!    default is a model this host runs, by definition).
//! 4. **`builtin`** — a four-entry stub when the driver has told us nothing (never installed, never
//!    logged in). It exists so the sheet draws a list instead of an empty state, is marked
//!    `"source": "builtin"`, and [`BUILTIN_NOTE`] says so in a sentence both the sheet and the docs
//!    can quote.
//!
//! `opencode auth list` is not a source: on the CLI this host runs (v2.4.3) it prints display labels
//! ("OpenCode Go  API key  stored"), not the `opencode-go` provider key the model ids use. The
//! machine-readable provider keys are the keys of `auth.json`, which is what the augmentation below
//! reads. A configured provider the CLI's list omits is still offered: one entry comes from the
//! bot's pin (else the config's model, else the built-in default for that provider) and the answer's
//! `note` says so. That is how `opencode-go` stays selectable on a host whose `opencode models`
//! answers only the anonymous `opencode/*` entries.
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
//! `authoritative` is the one field a caller needs to decide whether a refusal is meaningful: a list
//! from the driver means the host knows what it can run, but a model outside it is still accepted
//! when its provider is configured (the owner may know one the CLI has not printed); a stub has no
//! basis to refuse anything. Only an explicit unknown provider is refused, with a sentence naming it.

use crate::harness::binding;
use crate::harness::drivers;
use crate::routes::{require_device, AppState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::path::{Path as FsPath, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type Fail = (StatusCode, Json<Value>);

/// The sentence both the sheet and `docs/HARNESS.md` quote for a stub catalogue. One string, so the
/// docs cannot describe a fallback the code does not do.
pub const BUILTIN_NOTE: &str =
    "The driver has not told this host which models it can run (no cached model list and no \
     provider in its config), so this is a short built-in list. Pick one, or sign the driver in and \
     reopen this sheet.";

/// What the roster says in place of a model it will not report, and what a `PATCH` that cleared one
/// repeats in its answer. Two tenses of one fact: the binding carried a model from another harness.
pub const FOREIGN_MODEL_NOTE: &str =
    "This bot's stored model belongs to another harness, so it is not shown; the driver's own model \
     answers until you pick one for this driver.";

/// The same fact, said by a route that has just cleared the stored model.
pub const FOREIGN_MODEL_CLEARED: &str =
    "The model was cleared because it belongs to the previous harness; the driver's own model \
     answers now. Pick a model for the new driver to pin one.";

/// The sentence a sheet shows for a driver that has no list here at all.
///
/// Not the stub's sentence: there is nothing to pick from, so a sheet that said "pick one" would be
/// pointing at an empty list. `dsh` is the case today — its model is chosen in its own profile, and
/// `GET /v1/models` showing it OpenCode's four models is exactly how a dsh bot came to carry an
/// `opencode-go/…` id that nothing could run.
fn no_list_note(driver: &str) -> String {
    format!(
        "`{driver}` has not told this host which models it can run: it has no model list command \
         here and keeps no registry of its own, because its model is chosen in its own \
         configuration. There is nothing to offer until that driver reports a list, and the \
         driver's own model answers in the meantime."
    )
}

/// The sentence a sheet shows for a store-backed driver (`omp`) that reported no models. Its own
/// words, in effect: `omp models --json` answers `{"models":[]}` until a provider credential exists,
/// and `session/prompt` refuses with "No model selected. Use /login, set an API key environment
/// variable, or create <agent dir>/agent.db". Quoted here so the sheet and `docs/HARNESS.md` say the
/// same thing as the CLI.
pub const OMP_NO_MODELS_NOTE: &str =
    "omp listed no models, because this host holds no provider credential it can use. Sign a \
     provider in on the host (`omp login <provider>`, with PI_CODING_AGENT_DIR set to this \
     harness's agent directory) or set a provider API key in this daemon's environment, then \
     reopen this sheet. omp says the same thing itself: \"No model selected. Use /login, set an API \
     key environment variable, or create …/agent.db\".";

/// The last resort for **OpenCode**: a few models a freshly installed CLI can run, named so the
/// sheet has something to choose from. Deliberately short — this is a stub, not a catalogue, and
/// every entry is marked `"source": "builtin"` in the answer.
///
/// These four are OpenCode's models, so no other driver falls back to them. A bot on `dsh` offered
/// this list is offered a `provider/model` its driver cannot run, which is the same lie as a stale
/// binding reported by the roster (see [`tenancy`]).
pub const BUILTIN: &[(&str, &str)] = &[
    ("opencode-go", "deepseek-v4.1-flash"),
    ("anthropic", "claude-sonnet-4"),
    ("openai", "gpt-5"),
    ("google", "gemini-2.5-pro"),
];

/// How long the driver's own answer is trusted. Ten minutes keeps a sheet open fast without asking a
/// child process every time, while an owner who signs a provider in sees it on the next open: the
/// cache also records `auth.json`'s mtime, and a login rewrite invalidates it immediately.
const CLI_CACHE_TTL: Duration = Duration::from_secs(600);

/// How long a driver's own `models` command may take, per driver.
///
/// Measured on this bench: `opencode models --standalone` needs 4–8 s the first time, and
/// `omp models --json` needs **10.6 s** cold (a bun process start plus reading its bundled catalog),
/// 4–6 s warm. One deadline for both was 8 s — which silently dropped `omp` to the empty answer and
/// made a signed-in host show no models at all. The warm-at-boot path still keeps the first sheet a
/// file read; this deadline is only ever paid once.
fn cli_timeout(driver: &str) -> Duration {
    if driver == "omp" {
        Duration::from_secs(25)
    } else {
        CLI_TIMEOUT
    }
}

/// The most a catalogue request will wait for the driver.
///
/// Measured on a fresh container: the **first** `opencode models --standalone` after boot took
/// longer than 4 s — it builds its own database before printing anything — so the first
/// `GET /v1/models` fell past the deadline and answered the four-entry stub while the second call
/// (cache warm) answered `driver-cli` with forty models. Two changes fix that at the source: this
/// deadline is 8 s, and [`warm`] asks the driver once at boot so the first sheet is already served
/// from the cache. The warm path never reaches this constant at all — a fresh cache is a file read.
const CLI_TIMEOUT: Duration = Duration::from_secs(8);

/// `harness/<driver>/models.cache.json` — the CLI's own answer, cached between opens.
const CLI_CACHE_FILE: &str = "models.cache.json";

/// Where a catalogue came from. Ordered most authoritative first, which is also the discovery order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The model registry in the driver's own cache.
    DriverModels,
    /// The driver's own command (`opencode models`), cached for ten minutes.
    DriverCli,
    /// The models the driver's own config declares, plus the one it is pinned to.
    DriverConfig,
    /// The built-in stub.
    Builtin,
}

impl Source {
    pub fn as_str(&self) -> &'static str {
        match self {
            Source::DriverModels => "driver-models",
            Source::DriverCli => "driver-cli",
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

    fn to_json(&self, default: Option<&str>, context: Option<u64>) -> Value {
        let id = self.id();
        json!({
            "id": id,
            "provider": self.provider,
            "label": self.model,
            "default": default.map(|d| d == id).unwrap_or(false),
            // How much this model can hold, in tokens, from the driver's own registry. Null when
            // the driver never said: the composer then prints the count without a denominator
            // rather than against a window nobody measured.
            "context_window": context,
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
    /// The host's own sentence when the list needs one: the built-in stub, or a CLI list that had a
    /// configured provider added to it. Quoted verbatim by both sheets.
    pub note: Option<String>,
    /// `provider/model` (and, for a bare id, the id) → the context the model can hold, in tokens,
    /// from the driver's own registry. Empty when the driver has told this host nothing.
    ///
    /// This is what the composer's gauge divides by: the owner asked for `used/window`, not a
    /// session total, and the window is a fact about the model rather than about the chat. It rides
    /// the catalogue because that is the answer that already names the model; a second route would
    /// be a second answer to "which model, and how big".
    pub contexts: std::collections::HashMap<String, u64>,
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

    /// The context window of `model` in tokens, from the driver's registry. `None` when the driver
    /// has never stated one for it — a gauge with no denominator is better than an invented `1M`.
    pub fn context_window(&self, model: &str) -> Option<u64> {
        let model = model.trim();
        if model.is_empty() {
            return None;
        }
        if let Some(window) = self.contexts.get(model) {
            return Some(*window);
        }
        // A bare id names no provider: match it against the model half of every entry, which is the
        // same rule `contains` applies to a list.
        let bare = split_model(model).1;
        self.contexts
            .iter()
            .find(|(id, _)| split_model(id).1 == bare)
            .map(|(_, window)| *window)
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
            // The window of the model that will actually answer (`current`, else `default`): one
            // number a composer can divide by without walking `options`.
            "context_window": self
                .context_window(current.unwrap_or_default())
                .or_else(|| default.and_then(|id| self.context_window(id))),
            "options": self
                .models
                .iter()
                .map(|m| m.to_json(default, self.context_window(&m.id())))
                .collect::<Vec<_>>(),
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
        let note = if self.source == Source::Builtin {
            // A driver with its own sentence for "no list" keeps it; the stub's sentence is only for
            // the built-in list itself, which `omp` never falls back to.
            Some(self.note.clone().unwrap_or_else(|| BUILTIN_NOTE.to_string()))
        } else {
            self.note.clone()
        };
        if let Some(note) = note {
            body["note"] = json!(note);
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

// ---------------------------------------------------------------------------------------------
// Context windows: how much a model holds, from the driver's own registry
// ---------------------------------------------------------------------------------------------

/// The registry documents a driver may have left on disk, in the order they are read. `models.json`
/// is what `opencode` used to write into its cache; current builds keep the same models.dev document
/// in their own SQLite kv store, which [`registry_from_db`] reads.
const REGISTRY_FILES: [&str; 3] = [
    ".cache/opencode/models.json",
    ".local/share/opencode/models.json",
    "models.json",
];

/// The driver's database, and the key in its `kv` table that holds the models.dev document.
const DRIVER_DB: &str = "opencode.db";
const REGISTRY_KEY: &str = "models-dev:v4:catalog";

/// The registry document from a JSON file, when the driver keeps one.
fn registry_json(dir: &FsPath) -> Option<Value> {
    for relative in REGISTRY_FILES {
        let Ok(text) = std::fs::read_to_string(dir.join(relative)) else { continue };
        if let Ok(document) = serde_json::from_str::<Value>(&text) {
            if document.is_object() {
                return Some(document);
            }
        }
    }
    None
}

/// The same document out of the driver's SQLite kv store (`kv.key = models-dev:v4:catalog`, whose
/// value is `{updatedAt, digest, body}` with the document itself in `body` as a string).
///
/// Read **only**: the driver owns this file and may be writing to it, so the connection is opened
/// read-only with a short busy timeout, and any failure is a `None` — a catalogue without limits is
/// a smaller loss than a catalogue request that blocks on the driver's lock.
fn registry_from_db(dir: &FsPath) -> Option<Value> {
    let path = dir.join(DRIVER_DB);
    if !path.is_file() {
        return None;
    }
    let conn = rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(500));
    let value: String = conn
        .query_row("SELECT value FROM kv WHERE key = ?1", [REGISTRY_KEY], |row| row.get(0))
        .ok()?;
    let envelope: Value = serde_json::from_str(&value).ok()?;
    let body = envelope.get("body")?.as_str()?;
    serde_json::from_str(body).ok()
}

/// How much context one registry entry can hold, in tokens.
///
/// models.dev states it as `limit.context`; a hand-written document may call it something else, and
/// every spelling either file uses is accepted. A zero is not a window.
fn registry_limit(entry: &Value) -> Option<u64> {
    let positive = |value: Option<&Value>| value.and_then(Value::as_u64).filter(|n| *n > 0);
    if let Some(limit) = entry.get("limit") {
        for key in ["context", "context_window", "contextWindow", "context_length", "input"] {
            if let Some(window) = positive(limit.get(key)) {
                return Some(window);
            }
        }
    }
    for key in ["context_window", "context_length", "contextLength", "contextWindow"] {
        if let Some(window) = positive(entry.get(key)) {
            return Some(window);
        }
    }
    None
}

/// `provider/model` → context window, plus the bare model name for a caller that names no provider.
///
/// The bare name is a convenience, not an identity: two providers can label different models the
/// same way, so the first one wins and a caller that cares passes `provider/model`.
pub fn registry_contexts(dir: &FsPath) -> std::collections::HashMap<String, u64> {
    contexts_cached(dir)
}

/// The registry document, from whichever place this driver keeps it.
pub fn registry_document(dir: &FsPath) -> Option<Value> {
    registry_json(dir).or_else(|| registry_from_db(dir))
}

/// How long a parsed registry is reused. Every request that names a model — the model sheet, the
/// usage route, the web page's own render — asks for the same document, and it is megabytes of
/// models.dev JSON (or a `kv` row of the same size in the driver's database) that changes when the
/// driver pulls a new catalogue, not between two requests. Thirty seconds keeps a fresh login or an
/// updated registry visible while the owner is still in the sheet.
///
/// The boot warm fills this, which is the rest of the cold-start fix: parsing the driver's registry
/// the first time on this host took ~4 s (models.dev, 329 providers), and that was the first picker
/// open. Now the warm pays it, off the request path.
const REGISTRY_TTL: Duration = Duration::from_secs(30);

/// One driver's registry, parsed once, with the windows derived from it.
struct CachedRegistry {
    read_at: Instant,
    document: Arc<Value>,
    windows: Arc<std::collections::HashMap<String, u64>>,
}

fn registry_cache() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, Arc<CachedRegistry>>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, Arc<CachedRegistry>>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// The driver's registry document, parsed, with its windows — from the cache when it is fresh.
///
/// A miss (no document at all) is **not** cached: a driver installed a moment later must not be
/// shadowed by a remembered absence.
fn registry_cached(dir: &FsPath) -> Option<Arc<CachedRegistry>> {
    if let Ok(cache) = registry_cache().lock() {
        if let Some(entry) = cache.get(dir) {
            if entry.read_at.elapsed() < REGISTRY_TTL {
                return Some(Arc::clone(entry));
            }
        }
    }
    let document = registry_document(dir)?;
    let entry = Arc::new(CachedRegistry {
        read_at: Instant::now(),
        windows: Arc::new(contexts_from(&document)),
        document: Arc::new(document),
    });
    if let Ok(mut cache) = registry_cache().lock() {
        cache.insert(dir.to_path_buf(), Arc::clone(&entry));
    }
    Some(entry)
}

/// The windows a registry states for one driver directory.
fn contexts_cached(dir: &FsPath) -> std::collections::HashMap<String, u64> {
    registry_cached(dir)
        .map(|entry| (*entry.windows).clone())
        .unwrap_or_default()
}

/// The windows a registry document states, keyed `provider/model` and by bare model name.
fn contexts_from(document: &Value) -> std::collections::HashMap<String, u64> {
    let mut out = std::collections::HashMap::new();
    let Some(providers) = document.as_object() else {
        return out;
    };
    for (slug, provider) in providers {
        let Some(models) = provider.get("models").and_then(Value::as_object) else { continue };
        for (name, entry) in models {
            let Some(window) = registry_limit(entry) else { continue };
            out.insert(format!("{slug}/{name}"), window);
            out.entry(name.clone()).or_insert(window);
        }
    }
    out
}

/// One model's context window on this host, without ever spawning the driver.
///
/// Two sources, in the order the catalogue itself prefers them:
///
/// 1. the **driver's own cached answer** (`models.cache.json`) — `omp models --json` states
///    `contextWindow` per model, and that is a statement about this install. `GET
///    /v1/bots/{bot}/usage` and the turn's final frame read the cache rather than asking the CLI
///    again, so a composer's gauge has a denominator even when the engine sends no `usage_update`;
/// 2. the downloaded **registry** (models.dev), which may predate the model.
///
/// A window is a property of the model, not of the login, so the CLI cache is read whatever its
/// `auth_mtime` says: a stale list can only fail to name a model, never misstate one.
pub fn context_window(dune_home: &FsPath, driver: &str, model: Option<&str>) -> Option<u64> {
    let model = model.map(str::trim).filter(|m| !m.is_empty())?;
    let dir = driver_dir(dune_home, driver);
    window_in(&cached_cli_windows(&dir), model)
        .or_else(|| window_in(&contexts_cached(&dir), model))
}

/// One window out of a `provider/model`-keyed map, exact first and then by bare model name.
fn window_in(contexts: &std::collections::HashMap<String, u64>, model: &str) -> Option<u64> {
    if let Some(window) = contexts.get(model) {
        return Some(*window);
    }
    let bare = split_model(model).1;
    contexts
        .iter()
        .find(|(id, _)| split_model(id).1 == bare)
        .map(|(_, window)| *window)
}

/// The windows the driver's own command stated, as `provider/model` and bare name.
///
/// `models.cache.json` is written by [`discover_cli`]'s caller; an absent, unreadable or older file
/// (one written before `context` existed) is an empty map, never a guess.
fn cached_cli_windows(dir: &FsPath) -> std::collections::HashMap<String, u64> {
    let mut out = std::collections::HashMap::new();
    let Some(text) = std::fs::read_to_string(cache_path(dir)).ok() else { return out };
    let Ok(cache) = serde_json::from_str::<CliCache>(&text) else { return out };
    for model in cache.models {
        let Some(window) = model.context else { continue };
        if model.provider.is_empty() || model.label.is_empty() {
            continue;
        }
        out.insert(format!("{}/{}", model.provider, model.label), window);
        out.entry(model.label).or_insert(window);
    }
    out
}

/// Pay the driver's cold-start cost at boot instead of in the owner's face.
///
/// Measured on a fresh container: the first `GET /v1/models` after boot answered `source: builtin`
/// with four entries, because the first `opencode models --standalone` needed longer than the old
/// 4 s deadline; the second call answered `driver-cli` with forty models. This asks every driver in
/// the table once, from a background thread after the listener is up, so the answer it writes to
/// `models.cache.json` is what the first picker open reads.
///
/// Best effort: a driver that is not installed, not signed in, or slow returns its stub and the
/// first request does exactly what it did before. Nothing here is on the request path.
pub fn warm(dune_home: &FsPath) {
    for driver in drivers::ids() {
        let _ = catalogue(dune_home, driver);
    }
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

// ---------------------------------------------------------------------------------------------
// The driver's own command
// ---------------------------------------------------------------------------------------------

/// The command that asks a driver for its models, if it has one that answers on stdout.
///
/// `--standalone` gives `opencode models` a private server instead of the host's managed background
/// service. The service is started from the process environment (the host's `HOME`), so it does not
/// see the per-driver `auth.json`; a second managed invocation also collides with its port. A private
/// server reads the environment given below and prints the list the driver itself would use.
///
/// `omp models --json` is its own machine-readable mode (`{"models":[…]}`), which is why the JSON
/// parser below exists: the plain listing is a human table, and re-parsing a table is how a picker
/// grows a row that is not a model.
pub fn cli_argv(driver: &str) -> Option<(String, &'static [&'static str])> {
    match driver {
        "opencode" => Some(("opencode".to_string(), &["models", "--standalone"])),
        // Codex's own catalogue, printed as JSON. `--bundled` skips the refresh from the remote models
        // endpoint, so the answer is the binary's own list and costs no network round trip.
        "codex" => Some(("codex".to_string(), &["debug", "models", "--bundled"])),
        // omp's own registry: `{"models":[…]}` for the providers it is signed in to (an empty list
        // before the first login, which is a truthful "nothing to offer yet"). The table's `bin_env`
        // (`OMP_BIN`) moves discovery with the ACP child, so a host whose install is not on `PATH`
        // needs one setting rather than two.
        "omp" => {
            let program = drivers::find("omp")
                .map(|d| d.program_name())
                .unwrap_or_else(|| "omp".to_string());
            Some((program, &["models", "--json"]))
        }
        _ => None,
    }
}

/// The environment that makes the CLI read the host-level driver home.
///
/// `opencode`'s login is `<data>/opencode/auth.json`, so its `XDG_DATA_HOME` is the *parent* of
/// `harness/<driver>` — that is where `credentials` writes and what it links into every bot.
/// `omp` and Codex keep everything under one agent home, and on this host `harness/<driver>` **is**
/// that home: `PI_CODING_AGENT_DIR` / `CODEX_HOME` name it, which is where `harness/omp/agent.db`
/// and `harness/codex/auth.json` are. The table's own env is not reused here because the table's
/// `{home}` is a *bot's* harness directory, while this is the one host-level directory.
fn cli_env(driver: &str, driver_dir: &FsPath) -> Vec<(String, String)> {
    let parent = driver_dir.parent().unwrap_or(driver_dir);
    let mut env: Vec<(String, String)> = [
        ("HOME", driver_dir.to_path_buf()),
        ("XDG_CONFIG_HOME", driver_dir.join(".config")),
        ("XDG_DATA_HOME", parent.to_path_buf()),
        ("XDG_STATE_HOME", driver_dir.join(".local/state")),
        ("XDG_CACHE_HOME", driver_dir.join(".cache")),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value.to_string_lossy().to_string()))
    .collect();
    if driver == "codex" {
        // Codex keeps everything under `$CODEX_HOME`; the driver directory *is* that home on this
        // host, so `auth.json` and `config.toml` sit at the top of it.
        env.push(("CODEX_HOME".to_string(), driver_dir.to_string_lossy().to_string()));
    }
    if driver == "omp" {
        // omp's credential store, config and caches live in `$PI_CODING_AGENT_DIR`; on this host that
        // is the driver directory, which is where `harness/omp/agent.db` is.
        env.push(("PI_CODING_AGENT_DIR".to_string(), driver_dir.to_string_lossy().to_string()));
    }
    env
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `auth.json`'s mtime in whole nanoseconds, or `None` when the host holds no login. A rewrite
/// changes this stamp, which is what makes the cached CLI list expire the moment the owner signs in.
/// Nanoseconds, not seconds: a login written twice inside one second must still invalidate.
fn auth_stamp(dune_home: &FsPath, driver: &str) -> Option<u64> {
    let meta = std::fs::metadata(crate::harness::credentials::credentials_path(dune_home, driver)).ok()?;
    meta.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_nanos() as u64)
}

/// One `omp models --json` answer → the chat models it lists, plus the context window each reports.
///
/// The document is `{"models":[{"provider":"anthropic","kind":"chat","id":"claude-haiku-4-5",
/// "selector":"anthropic/claude-haiku-4-5","name":"…","contextWindow":200000,…}]}` — captured from
/// `omp 19.4.0`, and in `fixtures/omp-models.json`. Only `kind: "chat"` is kept: the same document
/// carries `tiny`, `stt`, `image` and `embedding` entries (with `omp models --kind all`), and a
/// picker that offered a speech-to-text model would be offering a model that cannot answer a chat.
///
/// A model is named `provider/id`, which is exactly the string a binding stores, so nothing is
/// re-derived from the display name. `contextWindow: null` is *no window stated*: it is left out of
/// the map rather than guessed.
pub fn parse_omp_models_json(text: &str) -> (Vec<Model>, std::collections::HashMap<String, u64>) {
    let mut models: Vec<Model> = Vec::new();
    let mut contexts: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let trimmed = text.trim();
    // A line-oriented answer from a future build is not this document; the caller falls back to
    // `parse_cli_models`, which is tolerant by design.
    if !trimmed.starts_with('{') {
        return (models, contexts);
    }
    let Ok(document) = serde_json::from_str::<Value>(trimmed) else {
        return (models, contexts);
    };
    let Some(entries) = document.get("models").and_then(Value::as_array) else {
        return (models, contexts);
    };
    for entry in entries {
        // Absent `kind` is treated as a chat model (the plain listing has no kind field at all);
        // an explicit non-chat kind is not.
        let kind = entry.get("kind").and_then(Value::as_str).unwrap_or("chat");
        if kind != "chat" {
            continue;
        }
        let provider = entry.get("provider").and_then(Value::as_str).unwrap_or("").trim();
        let id = entry.get("id").and_then(Value::as_str).unwrap_or("").trim();
        if provider.is_empty() || id.is_empty() || id.chars().any(char::is_whitespace) {
            continue;
        }
        let model = Model { provider: provider.to_string(), model: id.to_string() };
        if let Some(window) = entry.get("contextWindow").and_then(Value::as_u64) {
            if window > 0 {
                contexts.insert(model.id(), window);
            }
        }
        if !models.contains(&model) {
            models.push(model);
        }
    }
    (models, contexts)
}

/// The parser for one driver's answer, and the context windows that came with it.
fn parse_answer(driver: &str, text: &str) -> (Vec<Model>, std::collections::HashMap<String, u64>) {
    if driver == "codex" {
        // `codex debug models --bundled` prints Codex's raw catalogue as JSON; it states no context
        // window in a field this parser reads, so the map stays empty rather than guessed at.
        return (parse_codex_catalog(text), std::collections::HashMap::new());
    }
    if driver == "omp" {
        let (models, contexts) = parse_omp_models_json(text);
        if !models.is_empty() {
            return (models, contexts);
        }
        // `omp models --json` answered a document with no chat models, or something that is not a
        // document at all. The line parser is the fallback; it accepts `provider/model` lines.
    }
    (parse_cli_models(text), std::collections::HashMap::new())
}

/// One line of `opencode models` → one entry. The rule is deliberately strict: a non-empty,
/// whitespace-free line with a `/`, a non-empty provider before the first `/` and a non-empty model
/// after it. Anything else (a log line, a banner, a blank line) is not a model and is skipped.
pub fn parse_cli_models(text: &str) -> Vec<Model> {
    let mut out: Vec<Model> = Vec::new();
    for line in text.lines() {
        let id = line.trim();
        if id.is_empty() || id.chars().any(char::is_whitespace) {
            continue;
        }
        let Some((provider, model)) = id.split_once('/') else { continue };
        if provider.is_empty()
            || model.is_empty()
            || !provider.chars().next().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false)
            || !id.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/' | ':' | '@' | '+')
            })
        {
            continue;
        }
        let entry = Model { provider: provider.to_string(), model: model.to_string() };
        if !out.contains(&entry) {
            out.push(entry);
        }
    }
    out
}

/// `codex debug models --bundled` → one entry per model, `provider/model`.
///
/// Codex prints its raw catalogue as JSON rather than one id per line. The shape is Codex's own and
/// may grow, so this reads it structurally: any object that names a model with a string `slug`,
/// `model` or `id` is one entry, and its `provider` (or `openai`, the only provider Codex ships) is
/// the other half of the id. A document that does not parse — a banner, an error, a future format —
/// is an empty list, which is the same fall-through every other source has.
pub fn parse_codex_catalog(text: &str) -> Vec<Model> {
    parse_json_catalog(text, "openai")
}

/// A JSON catalogue — Codex's `debug models` document or omp's `models --json` — read structurally:
/// any object that names a model with a string `slug`, `model` or `id` is one entry, and its
/// `provider` (or `default_provider`) is the other half of the id. A document that does not parse is
/// an empty list, which is the same fall-through every other source has.
pub fn parse_json_catalog(text: &str, default_provider: &str) -> Vec<Model> {
    let Ok(value) = serde_json::from_str::<Value>(text.trim()) else {
        return Vec::new();
    };
    let mut out: Vec<Model> = Vec::new();
    collect_json_models(&value, default_provider, &mut out);
    out
}

fn collect_json_models(value: &Value, default_provider: &str, out: &mut Vec<Model>) {
    match value {
        Value::Object(map) => {
            let id = ["slug", "model", "id"]
                .iter()
                .find_map(|key| map.get(*key).and_then(Value::as_str))
                .map(str::trim)
                .filter(|id| {
                    !id.is_empty()
                        && id.len() <= 128
                        && id.chars().all(|c| {
                            c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '@' | '+' | '/')
                        })
                });
            if let Some(id) = id {
                let (provider, model) = match id.split_once('/') {
                    Some((provider, model)) => (provider.to_string(), model.to_string()),
                    None => (
                        map.get("provider")
                            .and_then(Value::as_str)
                            .unwrap_or(default_provider)
                            .to_string(),
                        id.to_string(),
                    ),
                };
                let entry = Model { provider, model };
                if !out.contains(&entry) {
                    out.push(entry);
                }
            }
            for child in map.values() {
                collect_json_models(child, default_provider, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_json_models(item, default_provider, out);
            }
        }
        _ => {}
    }
}

/// Spawn `program args…`, drain stdout, and give up at `timeout`. `None` for a missing binary, a
/// non-zero exit, or a process still running at the deadline — the caller then falls through to the
/// next source. A child that hangs must not hold the catalogue route open forever.
fn run_cli(
    program: &FsPath,
    args: &[&str],
    env: &[(String, String)],
    cwd: &FsPath,
    timeout: Duration,
) -> Option<String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(env.iter().map(|(k, v)| (k.clone(), v.clone())))
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    // Drain on a thread: a pipe that fills while we poll `try_wait` would deadlock the child.
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        let _ = tx.send(text);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let text = rx.recv_timeout(Duration::from_millis(500)).unwrap_or_default();
    match status {
        Some(status) if status.success() && !text.is_empty() => Some(text),
        _ => None,
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct CachedModel {
    provider: String,
    label: String,
    /// The window the driver stated for this model, when it stated one. Absent in a cache written
    /// before `omp` existed, which is why it is `default`: an old file still reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct CliCache {
    /// Unix seconds when the command answered.
    fetched_at: u64,
    /// `auth.json`'s mtime at that moment; a different stamp means the login changed under it.
    auth_mtime: Option<u64>,
    models: Vec<CachedModel>,
}

fn cache_path(driver_dir: &FsPath) -> PathBuf {
    driver_dir.join(CLI_CACHE_FILE)
}

/// What the CLI said: its models, and the context window of each it named.
#[derive(Debug, Clone, PartialEq)]
pub struct Discovered {
    pub models: Vec<Model>,
    /// `provider/model` → tokens, only for the models the driver stated a window for.
    pub contexts: std::collections::HashMap<String, u64>,
}

/// The cached answer, when it is younger than [`CLI_CACHE_TTL`] and the login has not changed.
fn read_cli_cache(
    driver_dir: &FsPath,
    auth_mtime: Option<u64>,
    now: u64,
) -> Option<Discovered> {
    let text = std::fs::read_to_string(cache_path(driver_dir)).ok()?;
    let cache: CliCache = serde_json::from_str(&text).ok()?;
    if cache.auth_mtime != auth_mtime || now.saturating_sub(cache.fetched_at) > CLI_CACHE_TTL.as_secs() {
        return None;
    }
    let mut contexts = std::collections::HashMap::new();
    let models: Vec<Model> = cache
        .models
        .into_iter()
        .filter(|m| !m.provider.is_empty() && !m.label.is_empty())
        .map(|m| {
            let entry = Model { provider: m.provider, model: m.label };
            if let Some(window) = m.context {
                contexts.insert(entry.id(), window);
            }
            entry
        })
        .collect();
    (!models.is_empty()).then_some(Discovered { models, contexts })
}

/// Write the CLI's answer `0600`, replacing any older one. A cache the owner cannot read is not a
/// credential, but it is a list of what this host can run and is kept as private as `auth.json`.
fn write_cli_cache(
    driver_dir: &FsPath,
    auth_mtime: Option<u64>,
    now: u64,
    discovered: &Discovered,
) {
    let document = CliCache {
        fetched_at: now,
        auth_mtime,
        models: discovered
            .models
            .iter()
            .map(|m| CachedModel {
                provider: m.provider.clone(),
                label: m.model.clone(),
                context: discovered.contexts.get(&m.id()).copied(),
            })
            .collect(),
    };
    let Ok(bytes) = serde_json::to_vec(&document) else { return };
    let path = cache_path(driver_dir);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let Ok(mut file) = options.open(&path) else { return };
    if file.write_all(&bytes).is_err() {
        return;
    }
    // An existing file keeps its old mode through `open`; make it private explicitly.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
}

/// Ask the driver's CLI, cache the answer, and return it. `None` for a driver with no discovery
/// command, a missing binary, a timeout or an empty answer — every one of which is a fall-through,
/// never an error.
pub fn discover_cli(dune_home: &FsPath, driver: &str) -> Option<Discovered> {
    let (program, args) = cli_argv(driver)?;
    discovery(dune_home, driver, FsPath::new(&program), args, cli_timeout(driver))
}

/// [`discover_cli`] with only the model list — the shape the tests and the older callers use.
pub fn discover_cli_models(dune_home: &FsPath, driver: &str) -> Option<Vec<Model>> {
    discover_cli(dune_home, driver).map(|found| found.models)
}

/// The body of [`discover_cli`], with the program and deadline injectable so a test can point it at
/// a script instead of the real driver and can use a deadline of milliseconds.
pub fn discover_cli_with(
    dune_home: &FsPath,
    driver: &str,
    program: &FsPath,
    args: &[&str],
    timeout: Duration,
) -> Option<Vec<Model>> {
    discovery(dune_home, driver, program, args, timeout).map(|found| found.models)
}

fn discovery(
    dune_home: &FsPath,
    driver: &str,
    program: &FsPath,
    args: &[&str],
    timeout: Duration,
) -> Option<Discovered> {
    let dir = driver_dir(dune_home, driver);
    if !dir.is_dir() {
        // A driver whose home has never been written (`omp` has no `auth.json` to create it) still
        // starts from that directory — it is the agent directory the CLI reads, and `omp` will make
        // it anyway. Creating it here, `0700`, means the catalogue works on a bot's *first* sheet
        // rather than only after its first turn.
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir).ok()?;
    }
    let auth_mtime = auth_stamp(dune_home, driver);
    let now = now_secs();
    if let Some(found) = read_cli_cache(&dir, auth_mtime, now) {
        return Some(found);
    }
    let text = run_cli(program, args, &cli_env(driver, &dir), &dir, timeout)?;
    let (models, contexts) = parse_answer(driver, &text);
    if models.is_empty() {
        return None;
    }
    let found = Discovered { models, contexts };
    write_cli_cache(&dir, auth_mtime, now, &found);
    Some(found)
}

/// Add one entry for each configured provider the CLI's own list omits, so a provider this host holds
/// a credential for is always selectable. The candidate is the bot's pin, else the driver config's
/// model, else the built-in default for that provider. Returns the note naming what was added and
/// where each entry came from, or `None` when nothing had to be added.
fn include_configured_providers(
    models: &mut Vec<Model>,
    configured: &[String],
    pin: Option<&str>,
    config_default: Option<&str>,
) -> Option<String> {
    let mut added: Vec<(String, &'static str)> = Vec::new();
    for provider in configured {
        if models.iter().any(|m| &m.provider == provider) {
            continue;
        }
        let from_pin = pin.and_then(|id| {
            let (p, model) = split_model(id);
            (p == provider.as_str() && !model.is_empty()).then_some(Model { provider: p, model })
        });
        let from_config = config_default.and_then(|id| {
            let (p, model) = split_model(id);
            (p == provider.as_str() && !model.is_empty()).then_some(Model { provider: p, model })
        });
        let from_builtin = BUILTIN
            .iter()
            .find(|(p, _)| *p == provider.as_str())
            .map(|(p, model)| Model { provider: (*p).to_string(), model: (*model).to_string() });
        let (model, origin) = match (from_pin, from_config, from_builtin) {
            (Some(model), _, _) => (model, "this bot's pin"),
            (_, Some(model), _) => (model, "the driver config's model"),
            (_, _, Some(model)) => (model, "the built-in default for that provider"),
            _ => continue,
        };
        models.push(model);
        let id = models.last().map(Model::id).unwrap_or_default();
        added.push((id, origin));
    }
    if added.is_empty() {
        return None;
    }
    let entries = added
        .iter()
        .map(|(id, origin)| format!("`{id}` (from {origin})"))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "`{CLI_PROGRAM}` listed no model for a provider this host is signed in to, so the list also \
         carries {entries}. The rest came from the driver's own command; a model id outside this \
         list is still accepted when its provider is configured."
    ))
}

/// The program name quoted in the note above. One driver has a discovery command today, and its
/// name is what the sentence should say.
const CLI_PROGRAM: &str = "opencode models";

/// The catalogue for one driver on one host. `pin` is the bot's own model when the caller is asking
/// for a bot: a configured provider the CLI's list omits borrows that id, so the bot's current pin is
/// always among the options.
pub fn catalogue_for(dune_home: &FsPath, driver: &str, pin: Option<&str>) -> Catalogue {
    catalogue_inner(dune_home, driver, pin, true)
}

/// The catalogue **without ever spawning the driver**.
///
/// A page render must not sit behind an agent CLI: a fresh `HOME` can make the vendor command spend
/// its whole deadline before it prints anything, and a web page that blocks on that is a page that
/// times out. The registry, the driver's config and the built-in stub are all file reads, and they
/// are what a composer's model pill needs; the model sheet's own route still asks the CLI (and
/// [`warm`] fills the cache at boot so even that is usually a file read).
pub fn catalogue_fast(dune_home: &FsPath, driver: &str, pin: Option<&str>) -> Catalogue {
    catalogue_inner(dune_home, driver, pin, false)
}

fn catalogue_inner(dune_home: &FsPath, driver: &str, pin: Option<&str>, use_cli: bool) -> Catalogue {
    let dir = driver_dir(dune_home, driver);
    // …and how big each of those models is, from the driver's registry. Read once here rather than
    // once per option: the list may come from the CLI or the config even when the registry is
    // absent, so the two reads are deliberately independent. The parse is shared (see
    // `contexts_cached`): a page render asks for it twice.
    let registry = registry_cached(&dir);
    let mut contexts = registry
        .as_ref()
        .map(|entry| (*entry.windows).clone())
        .unwrap_or_default();
    let credentialed = credentialed_providers(dune_home, driver);
    // The model a driver's own config pins. `opencode` states it in `opencode.json`; `omp` keeps
    // model selection in `config.yml`/settings, which this build does not read — its pin arrives
    // as `--model` on the turn instead, so there is nothing to fall back to here.
    let config_default = if driver == "opencode" {
        std::fs::read_to_string(dir.join(".config/opencode/opencode.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|document| configured_model(&document))
            .map(|m| m.id())
    } else {
        None
    };

    // 1. The driver's own cached model registry — the richest, and the one that changes when the
    //    owner signs a provider in.
    if let Some(document) = registry.as_ref().map(|entry| entry.document.as_ref()) {
        let mut models = declared_models(document);
        models.sort_by(|a, b| a.provider.cmp(&b.provider).then_with(|| a.model.cmp(&b.model)));
        models.dedup();
        if models.is_empty() {
            // Nothing declared in it: fall through to the CLI and the config, keeping the windows
            // it did state for whatever list wins.
        } else {
            if let Some(known) = &credentialed {
                let narrowed: Vec<Model> = models
                    .iter()
                    .filter(|m| known.iter().any(|p| p == &m.provider))
                    .cloned()
                    .collect();
                // An `auth.json` naming providers the registry does not know is not a reason to show
                // an empty sheet: the registry is still the best answer this host has.
                if !narrowed.is_empty() {
                    models = narrowed;
                }
            }
            let default = configured_model(document)
                .map(|m| m.id())
                .or_else(|| models.first().map(Model::id));
            return Catalogue {
                driver: driver.to_string(),
                source: Source::DriverModels,
                models,
                default,
                note: None,
                contexts,
            };
        }
    }

    // 2. The driver's own command. Its answer is the list `opencode models` prints; a configured
    //    provider it leaves out is appended from the pin/config/built-in default, with a note.
    if use_cli {
    if let Some(found) = discover_cli(dune_home, driver) {
        let mut models = found.models;
        // The driver's own window wins over the registry's: it is a statement about *this* install,
        // and `omp models --json` states it per model (`contextWindow`), where the registry is a
        // downloaded document that may predate the model.
        for (id, window) in found.contexts {
            contexts.insert(id, window);
        }
        let mut seen: Vec<Model> = Vec::new();
        models.retain(|m| {
            if seen.contains(m) {
                false
            } else {
                seen.push(m.clone());
                true
            }
        });
        let note = credentialed.as_deref().and_then(|configured| {
            include_configured_providers(&mut models, configured, pin, config_default.as_deref())
        });
        return Catalogue {
            driver: driver.to_string(),
            source: Source::DriverCli,
            default: config_default
                .clone()
                .filter(|id| models.iter().any(|m| &m.id() == id))
                .or_else(|| models.first().map(Model::id)),
            models,
            note,
            contexts,
        };
    }
    }

    // 3. The driver's config: what it declares, plus the model it is pinned to.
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
        return Catalogue {
            driver: driver.to_string(),
            source: Source::DriverConfig,
            models,
            default,
            note: None,
            contexts,
        };
    }

    // 4. A store-backed driver whose own command answered "no models": that is a login this host
    //    does not have, and an empty list plus the driver's own instruction is the truth. The
    //    built-in stub is OpenCode's list; showing it for `omp` would offer models the bot cannot
    //    run, which is the shape of lie this catalogue exists to avoid.
    if driver == "omp" {
        return Catalogue {
            driver: driver.to_string(),
            source: Source::Builtin,
            models: Vec::new(),
            default: None,
            note: Some(OMP_NO_MODELS_NOTE.to_string()),
            contexts,
        };
    }

    // 5. Nothing on disk. The built-in four are OpenCode's models, so only OpenCode falls back to
    //    them; every other driver offers nothing and says why. Handing `dsh` OpenCode's list is how
    //    a sheet came to offer a model the bot cannot run — and how a binding came to store one.
    if driver != "opencode" {
        return Catalogue {
            driver: driver.to_string(),
            source: Source::Builtin,
            models: Vec::new(),
            default: None,
            note: Some(no_list_note(driver)),
            contexts,
        };
    }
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
        note: None,
        contexts,
    }
}

/// The catalogue with no bot pin — for `/v1/harness/{driver}/models` and for validation.
pub fn catalogue(dune_home: &FsPath, driver: &str) -> Catalogue {
    catalogue_for(dune_home, driver, None)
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
    let current = bot
        .and_then(|bot| binding::load(&st.home, bot).ok())
        // The pin only when it belongs to the driver that will answer: echoing a stale id from a
        // previous harness is the `current` this sheet would tick, and it would be a lie.
        .and_then(|bound| {
            reported_model(&st.home, bound.driver.id, bound.binding.model.as_deref())
        });
    let catalogue = catalogue_for(&st.home, &driver, current.as_deref());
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

// ---------------------------------------------------------------------------------------------
// Which driver a stored model belongs to
// ---------------------------------------------------------------------------------------------

/// The three answers to "does this model belong to this driver?" — a different question from "may a
/// binding store it", and the one the roster, an edit and the boot repair all need.
///
/// A binding keeps a `provider/model` id beside the harness that runs it. When the harness changes,
/// the id used to stay behind, so `opencode-go/deepseek-v4.1-flash` sat on a `dsh` bot and every
/// reader of `binding.json` — the apps' composer, a script, the hardware sheet — reported the wrong
/// provider. Each answer below says what the evidence was, because the same fact needs three
/// treatments:
///
/// * [`Tenancy::Offered`] — the driver's own catalogue names it (its list, its own default, or the
///   provider its config pins). This is the driver's model; report it.
/// * [`Tenancy::Unknown`] — this host holds no list that could judge it: the id names no provider, or
///   its provider is one this host is signed in to on that driver (a CLI's list can be narrower than
///   the account), or the driver only offers the short built-in stub. Left alone: clearing a pin on
///   no evidence is how a working bot loses its model.
/// * [`Tenancy::Foreign`] — the driver has told this host what it can run and this is not in it.
///   Report `null`, and clear it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tenancy {
    Offered,
    Unknown,
    Foreign,
}

impl Tenancy {
    /// Whether a stored model must not be reported for the driver that holds it.
    pub fn foreign(self) -> bool {
        self == Tenancy::Foreign
    }
}

/// [`Tenancy`] for one model on one driver, with that driver's catalogue already in hand.
fn tenancy_of(dune_home: &FsPath, driver: &str, catalogue: &Catalogue, model: &str) -> Tenancy {
    let model = model.trim();
    if model.is_empty() {
        return Tenancy::Unknown;
    }
    if catalogue.contains(model) {
        return Tenancy::Offered;
    }
    let (provider, _) = split_model(model);
    if provider.is_empty() {
        // A bare id names no provider, so no driver can be wrong about what it means.
        return Tenancy::Unknown;
    }
    if credentialed_providers(dune_home, driver)
        .unwrap_or_default()
        .iter()
        .any(|known| known == &provider)
    {
        // Accepted when it was written for the same reason: the panel's list can be narrower than
        // the account behind it. It is not provably another driver's model, so it is not foreign.
        return Tenancy::Unknown;
    }
    if !catalogue_exhaustive(driver, catalogue) {
        return Tenancy::Unknown;
    }
    Tenancy::Foreign
}

/// Whether a catalogue is the driver's whole answer about a model it would actually read.
///
/// Three cases, and the difference matters because the boot repair acts on `Foreign`:
///
/// * A list the driver answered (registry, `models` command, config) is complete: anything outside it
///   is not one this host can run.
/// * OpenCode's built-in stub is four entries of a list the CLI only prints when it is installed and
///   signed in, so a model outside those four is unproven — a fresh host must not clear a pin it has
///   simply not been told about yet.
/// * A driver that keeps its model in its own profile (`dsh`, `codex`) never reads this binding's
///   `model` at all, so no id belongs to it; the empty answer is the whole answer, and a foreign id is
///   exactly the stale label this rule exists to remove. `omp` is the exception that proves it: its
///   model travels as `--model`, so an empty list (no credential, or a CLI that missed its deadline)
///   says nothing about the pin, and a cold boot must not clear every `omp` bot's model.
fn catalogue_exhaustive(driver: &str, catalogue: &Catalogue) -> bool {
    if catalogue.source.authoritative() {
        return true;
    }
    matches!(
        drivers::find(driver).map(|entry| entry.model_config),
        Some(drivers::ModelConfig::None)
    )
}

/// How long a verdict is reused. A roster of eighteen bots must ask each driver's catalogue once,
/// not eighteen times; thirty seconds is one request pass, and short enough that a sign-in shows
/// while the owner is still looking at the sheet.
const TENANCY_TTL: Duration = Duration::from_secs(30);

type TenancyCache =
    std::sync::Mutex<std::collections::HashMap<(PathBuf, String, String), (Instant, Tenancy)>>;

fn tenancy_cache() -> &'static TenancyCache {
    static CACHE: std::sync::OnceLock<TenancyCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// [`Tenancy`] for one stored model on one driver, from this host's catalogues.
pub fn tenancy(dune_home: &FsPath, driver: &str, model: &str) -> Tenancy {
    let key = (
        dune_home.to_path_buf(),
        driver.to_string(),
        model.trim().to_string(),
    );
    if let Ok(cache) = tenancy_cache().lock() {
        if let Some((at, verdict)) = cache.get(&key) {
            if at.elapsed() < TENANCY_TTL {
                return *verdict;
            }
        }
    }
    let catalogue = catalogue(dune_home, driver);
    let verdict = tenancy_of(dune_home, driver, &catalogue, model);
    if let Ok(mut cache) = tenancy_cache().lock() {
        // Bounded: a long-lived host sees one key per (bot model, driver) it ever had, and a stale
        // verdict is worth nothing once it has expired.
        if cache.len() >= 256 {
            cache.retain(|_, (at, _)| at.elapsed() < TENANCY_TTL);
        }
        cache.insert(key, (Instant::now(), verdict));
    }
    verdict
}

/// The model a bot's driver will actually answer with, as far as this host can state it: the stored
/// pin when it belongs to that driver, else `None` — which every caller already draws as "the
/// driver's own default".
///
/// This is the one read rule for a binding's model: a foreign id is never echoed back, so no surface
/// can report a provider that is not going to answer.
pub fn reported_model(dune_home: &FsPath, driver: &str, stored: Option<&str>) -> Option<String> {
    match stored.map(str::trim).filter(|model| !model.is_empty()) {
        Some(model) if !tenancy(dune_home, driver, model).foreign() => Some(model.to_string()),
        _ => None,
    }
}

/// Validate a model a caller wants to pin, against the catalogue the bot's driver actually has.
///
/// `Ok` carries the trimmed model. Three things are refused, and only three: a name longer than
/// `MAX_MODEL_BYTES`, a name containing whitespace or a control character, and an explicit
/// `provider/model` whose provider this host knows neither from `auth.json` nor from the catalogue.
/// A model id from a *configured* provider is accepted even when the catalogue did not list it — the
/// owner may know a model the driver's own `models` command has not printed — and a bare id names no
/// provider, so the driver decides what it means.
///
/// Acceptance is [`tenancy`]: offered or unknown passes, foreign is judged. That is what keeps a
/// `dsh` bot from storing OpenCode's model: `dsh`'s catalogue is empty (its model is chosen in its
/// own profile), so `opencode-go/…` is foreign there and the refusal names the provider. OpenCode's
/// own built-in stub stays lenient — four entries are not a list to refuse by.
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
    match tenancy_of(dune_home, driver, &catalogue, model) {
        // The driver names it, or this host has no list that could judge it.
        Tenancy::Offered | Tenancy::Unknown => return Ok(Some(model.to_string())),
        Tenancy::Foreign => {}
    }
    let (provider, _) = split_model(model);
    // A provider this host is signed in to: the CLI's list can be stale or narrower than the
    // account, and the owner may know a model the driver's own `models` command has not printed
    // yet. The provider is the part we can check.
    let configured = credentialed_providers(dune_home, driver).unwrap_or_default();
    if configured.iter().any(|p| p == &provider) {
        return Ok(Some(model.to_string()));
    }
    // An explicit provider this host has neither a credential for nor in the catalogue is the one
    // refusal left: it cannot run, and the sentence names the provider, this model, and what the
    // host does know.
    let mut known: Vec<String> = configured.clone();
    known.extend(catalogue.models.iter().map(|m| m.provider.clone()));
    known.sort();
    known.dedup();
    let examples = catalogue
        .models
        .iter()
        .filter(|m| known.iter().any(|p| p == &m.provider))
        .take(3)
        .map(Model::id)
        .collect::<Vec<_>>();
    let known_sentence = if known.is_empty() {
        "no provider at all".to_string()
    } else {
        format!("`{}`", known.join("`, `"))
    };
    let example_sentence = if examples.is_empty() {
        String::new()
    } else {
        format!(" (e.g. {})", examples.join(", "))
    };
    Err(crate::bot_admin::BotError::refusal(
        StatusCode::UNPROCESSABLE_ENTITY,
        "unknown_provider",
        format!(
            "`{model}` names the provider `{provider}`, which `{driver}` does not have a credential \
             or a model entry for on this host — it knows {known_sentence}{example_sentence}. A \
             model from a configured provider is accepted even when the driver's list omits it; use \
             one of those, or sign `{provider}` in and reopen the model sheet."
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

    #[test]
    fn a_json_catalogue_carries_its_provider_and_ignores_what_it_cannot_read() {
        // Codex's own document: `slug`, provider defaulting to openai.
        let codex = parse_codex_catalog(
            r#"{"models":[{"slug":"gpt-6.2-sol"},{"slug":"gpt-5.4-codex","provider":"openai"}]}"#,
        );
        assert_eq!(codex.len(), 2);
        assert_eq!(codex[0].id(), "openai/gpt-6.2-sol");

        // omp's `models --json`: an entry that names its provider keeps it; one that does not gets
        // the driver's own word.
        let omp = parse_json_catalog(
            r#"{"models":[{"id":"claude-sonnet-4-5","provider":"anthropic"},{"model":"glm-5"}]}"#,
            "omp",
        );
        assert_eq!(omp[0].id(), "anthropic/claude-sonnet-4-5");
        assert_eq!(omp[1].id(), "omp/glm-5");

        // A banner, an error or a future format is an empty list, never a panic.
        assert!(parse_json_catalog("no models here", "omp").is_empty());
        assert!(parse_json_catalog("", "openai").is_empty());
    }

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
    fn the_free_window_reads_the_drivers_own_cached_answer() {
        // `omp models --json` states a window per model; the usage route must not need the CLI to
        // find it, or a composer paints a count with no denominator on every fresh open.
        let home = scratch("window");
        let dir = driver_dir(&home, "omp");
        write(
            &dir.join(CLI_CACHE_FILE),
            r#"{"fetched_at": 1, "auth_mtime": null, "models": [
                {"provider": "opencode-go", "label": "deepseek-v4.1-flash", "context": 1000000},
                {"provider": "opencode-go", "label": "glm-5.3"}
            ]}"#,
        );
        assert_eq!(context_window(&home, "omp", Some("opencode-go/deepseek-v4.1-flash")),
                   Some(1_000_000));
        assert_eq!(context_window(&home, "omp", Some("deepseek-v4.1-flash")), Some(1_000_000),
                   "a bare model name matches the model half of the id");
        assert_eq!(context_window(&home, "omp", Some("opencode-go/glm-5.3")), None,
                   "a model the driver stated no window for has no denominator");
        assert_eq!(context_window(&home, "omp", None), None);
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

    /// The document is the real answer from `omp models --json` (19.4.0), captured with two
    /// placeholder provider keys so the catalogue was populated: 69 chat models across `anthropic`
    /// and `google`. Replayed here so the parser is checked against bytes rather than a sketch.
    #[test]
    fn omp_models_json_is_parsed_from_the_recorded_answer() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../fixtures/omp-models.json"),
        )
        .expect("fixtures/omp-models.json");
        let (models, contexts) = parse_omp_models_json(&text);
        assert_eq!(models.len(), 69, "every chat model in the answer is one option");
        assert!(models.iter().all(|m| m.provider == "anthropic" || m.provider == "google"));
        assert!(
            models.iter().any(|m| m.id() == "anthropic/claude-haiku-4-5"),
            "a model named the way a binding stores it: {models:?}"
        );
        // The window the CLI stated, keyed by the same `provider/model` string.
        assert_eq!(contexts.get("anthropic/claude-haiku-4-5").copied(), Some(200_000));
        assert_eq!(contexts.get("anthropic/claude-fable-5").copied(), Some(1_000_000));
        // Nothing is invented for a model the document gave no window for.
        assert!(contexts.values().all(|window| *window > 0));
    }

    #[test]
    fn omp_models_json_keeps_chat_models_and_skips_the_rest() {
        let text = r#"{"models":[
            {"provider":"anthropic","kind":"chat","id":"claude-haiku-4-5","name":"Haiku","contextWindow":200000},
            {"provider":"local","kind":"tiny","id":"falcon-h1-90m","name":"Tiny","contextWindow":null},
            {"provider":"local","kind":"stt","id":"fluid-speech-pro","name":"Speech","contextWindow":null},
            {"provider":"openai","kind":"chat","id":"gpt-5","name":"GPT 5","contextWindow":null}
        ]}"#;
        let (models, contexts) = parse_omp_models_json(text);
        assert_eq!(
            models.iter().map(Model::id).collect::<Vec<_>>(),
            vec!["anthropic/claude-haiku-4-5", "openai/gpt-5"],
            "a tiny/stt model is not a chat model, and a null window is not a window"
        );
        assert_eq!(contexts.len(), 1);

        // Anything that is not that document falls back to the line parser, which is how a future
        // build's plain listing still fills the sheet.
        assert_eq!(parse_answer("omp", "a/b\nc/d").0.len(), 2);
        assert!(parse_answer("omp", "").0.is_empty());
    }

    #[test]
    fn an_omp_host_with_no_credential_offers_omp_own_refusal_not_opcodes_stub() {
        let home = scratch("omp-empty");
        std::fs::create_dir_all(driver_dir(&home, "omp")).unwrap();
        let catalogue = catalogue(&home, "omp");
        assert_eq!(catalogue.source, Source::Builtin);
        assert!(
            catalogue.models.is_empty(),
            "the OpenCode stub must not be offered for an omp bot: {:?}",
            catalogue.ids()
        );
        let body = catalogue.to_json(Some("ada"), None);
        let note = body["note"].as_str().unwrap_or_default();
        assert!(note.contains("omp listed no models"), "{note}");
        assert!(note.contains("omp login"), "the note names the real command: {note}");
        assert!(!note.contains("short built-in list"), "not the stub's sentence: {note}");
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
    fn an_authoritative_catalogue_refuses_an_unknown_provider_with_a_sentence() {
        let home = scratch("refuse");
        let dir = driver_dir(&home, "opencode");
        write(
            &dir.join(".cache/opencode/models.json"),
            r#"{"opencode-go": {"models": {"deepseek-v4.1-flash": {}}}}"#,
        );
        let error = check_model(&home, "opencode", Some("nobody/nothing"))
            .expect_err("a provider the host does not know");
        assert_eq!(error.code, "unknown_provider");
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(error.detail.contains("nobody/nothing"), "{}", error.detail);
        assert!(error.detail.contains("nobody"), "{}", error.detail);
        assert!(error.detail.contains("opencode"), "{}", error.detail);
        assert!(error.detail.contains("opencode-go"), "{}", error.detail);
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
    fn a_configured_providers_model_is_accepted_even_when_the_list_omits_it() {
        let home = scratch("configured-model");
        let dir = driver_dir(&home, "opencode");
        write(
            &dir.join(".cache/opencode/models.json"),
            r#"{"opencode-go": {"models": {"deepseek-v4.1-flash": {}}}}"#,
        );
        write(&dir.join("auth.json"), r#"{"opencode-go": {"type": "api", "key": "x"}}"#);
        // `opencode-go/kimi-k3` is not in `models.json`, but the provider is configured: the owner
        // may know a model the driver's own list has not printed. It is written, not refused.
        assert_eq!(
            check_model(&home, "opencode", Some("opencode-go/kimi-k3")).expect("configured"),
            Some("opencode-go/kimi-k3".to_string())
        );
        // A bare id names no provider, so shape is all the host can judge.
        assert_eq!(
            check_model(&home, "opencode", Some("something-new")).expect("bare id"),
            Some("something-new".to_string())
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_cli_parser_takes_one_whitespace_free_provider_slash_model_per_line() {
        let models = parse_cli_models(
            "opencode/beam-free\n\
             \n\
             opencode-go/kimi-k3\n\
             opencode-go/kimi-k3\n\
             openrouter/anthropic/claude\n\
             a log line with spaces\n\
             /leading\n\
             trailing/\n\
             *banner*\n",
        );
        assert_eq!(
            models.iter().map(Model::id).collect::<Vec<_>>(),
            vec![
                "opencode/beam-free",
                "opencode-go/kimi-k3",
                "openrouter/anthropic/claude"
            ]
        );
        assert_eq!(models[2].provider, "openrouter");
        assert_eq!(models[2].model, "anthropic/claude");
    }

    #[test]
    fn the_cli_answer_is_cached_private_and_a_second_call_does_not_run_the_command_again() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let home = scratch("cli-cache");
            let dir = driver_dir(&home, "opencode");
            std::fs::create_dir_all(&dir).unwrap();
            write(&dir.join("auth.json"), r#"{"opencode-go": {"type": "api", "key": "x"}}"#);
            let program = dir.join("fake-opencode");
            let install = |body: &str| {
                std::fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
                std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            };
            install("printf 'opencode/first\\n'");
            let first = discover_cli_with(&home, "opencode", &program, &["models"], Duration::from_secs(2))
                .expect("the fake driver answers");
            assert_eq!(first.iter().map(Model::id).collect::<Vec<_>>(), vec!["opencode/first"]);

            let cache = cache_path(&dir);
            let meta = std::fs::metadata(&cache).expect("cache written");
            assert_eq!(meta.permissions().mode() & 0o777, 0o600, "the cache is private");

            // A different answer from the command must not be seen while the cache is fresh.
            install("printf 'opencode/second\\n'");
            let again = discover_cli_with(&home, "opencode", &program, &["models"], Duration::from_secs(2))
                .expect("cached");
            assert_eq!(again.iter().map(Model::id).collect::<Vec<_>>(), vec!["opencode/first"]);
            let _ = std::fs::remove_dir_all(&home);
        }
    }

    #[test]
    fn an_expired_cli_cache_is_asked_again() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let home = scratch("cli-ttl");
            let dir = driver_dir(&home, "opencode");
            std::fs::create_dir_all(&dir).unwrap();
            let program = dir.join("fake-opencode");
            let install = |body: &str| {
                std::fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
                std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            };
            install("printf 'opencode/old\\n'");
            discover_cli_with(&home, "opencode", &program, &["models"], Duration::from_secs(2))
                .expect("first answer");

            // Age the cache past the TTL, keeping its other fields intact.
            let mut cache: CliCache =
                serde_json::from_str(&std::fs::read_to_string(cache_path(&dir)).unwrap()).unwrap();
            cache.fetched_at = 0;
            std::fs::write(cache_path(&dir), serde_json::to_vec(&cache).unwrap()).unwrap();

            install("printf 'opencode/new\\n'");
            let again = discover_cli_with(&home, "opencode", &program, &["models"], Duration::from_secs(2))
                .expect("fresh answer");
            assert_eq!(again.iter().map(Model::id).collect::<Vec<_>>(), vec!["opencode/new"]);
            let _ = std::fs::remove_dir_all(&home);
        }
    }

    #[test]
    fn a_new_auth_mtime_invalidates_the_cli_cache() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let home = scratch("cli-auth-mtime");
            let dir = driver_dir(&home, "opencode");
            std::fs::create_dir_all(&dir).unwrap();
            write(&dir.join("auth.json"), r#"{"opencode-go": {"type": "api", "key": "x"}}"#);
            let program = dir.join("fake-opencode");
            let install = |body: &str| {
                std::fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
                std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            };
            install("printf 'opencode/before-login\\n'");
            discover_cli_with(&home, "opencode", &program, &["models"], Duration::from_secs(2))
                .expect("before");

            // A login rewrite changes `auth.json`'s mtime; a cache carrying the old stamp is stale.
            let mut cache: CliCache =
                serde_json::from_str(&std::fs::read_to_string(cache_path(&dir)).unwrap()).unwrap();
            cache.auth_mtime = cache.auth_mtime.map(|stamp| stamp + 1);
            std::fs::write(cache_path(&dir), serde_json::to_vec(&cache).unwrap()).unwrap();

            install("printf 'opencode/after-login\\n'");
            let again = discover_cli_with(&home, "opencode", &program, &["models"], Duration::from_secs(2))
                .expect("after");
            assert_eq!(again.iter().map(Model::id).collect::<Vec<_>>(), vec!["opencode/after-login"]);
            let _ = std::fs::remove_dir_all(&home);
        }
    }

    #[test]
    fn a_configured_provider_the_cli_omits_is_added_from_the_pin_and_says_so() {
        let mut models = vec![Model {
            provider: "opencode".to_string(),
            model: "beam-free".to_string(),
        }];
        let note = include_configured_providers(
            &mut models,
            &["opencode-go".to_string()],
            Some("opencode-go/kimi-k3"),
            None,
        )
        .expect("opencode-go was added");
        assert_eq!(models.len(), 2);
        assert_eq!(models[1].id(), "opencode-go/kimi-k3");
        assert!(note.contains("opencode-go/kimi-k3"), "{note}");
        assert!(note.contains("pin"), "{note}");
        assert!(note.contains("opencode models"), "{note}");

        // No pin: the built-in default keeps the provider selectable and the note says where from.
        let mut models = vec![Model {
            provider: "opencode".to_string(),
            model: "beam-free".to_string(),
        }];
        let note = include_configured_providers(
            &mut models,
            &["opencode-go".to_string()],
            None,
            None,
        )
        .expect("built-in default");
        assert_eq!(models[1].id(), "opencode-go/deepseek-v4.1-flash");
        assert!(note.contains("built-in"), "{note}");
    }

    #[test]
    fn a_cli_that_misses_the_deadline_falls_through_instead_of_holding_the_route() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let home = scratch("cli-timeout");
            let dir = driver_dir(&home, "opencode");
            std::fs::create_dir_all(&dir).unwrap();
            let program = dir.join("slow-opencode");
            std::fs::write(&program, "#!/bin/sh\nsleep 5\nprintf 'opencode/late\\n'\n").unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            let started = Instant::now();
            let result = discover_cli_with(
                &home,
                "opencode",
                &program,
                &["models"],
                Duration::from_millis(200),
            );
            assert!(result.is_none());
            assert!(started.elapsed() < Duration::from_secs(2), "the child was cut off");
            let _ = std::fs::remove_dir_all(&home);
        }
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

    /// **The number the owner's gauge divides by.** A registry document states each model's context
    /// as `limit.context`; the catalogue carries it per option and once for the model that answers,
    /// so a composer can print `used/window` without walking the list.
    #[test]
    fn the_registry_states_each_models_context_and_the_body_carries_it() {
        let home = scratch("windows");
        let dir = driver_dir(&home, "opencode");
        write(
            &dir.join(".cache/opencode/models.json"),
            r#"{
                "opencode-go": {"id": "opencode-go", "models": {
                    "deepseek-v4.1-flash": {"limit": {"context": 1048576, "output": 65536}},
                    "no-limit": {"name": "No Limit"}}},
                "anthropic": {"id": "anthropic", "models": {
                    "claude-sonnet-4": {"limit": {"context": 200000}}}}
            }"#,
        );
        write(&dir.join("auth.json"), r#"{"opencode-go": {"type": "api", "key": "x"}}"#);

        let catalogue = catalogue_for(&home, "opencode", Some("opencode-go/deepseek-v4.1-flash"));
        assert_eq!(catalogue.context_window("opencode-go/deepseek-v4.1-flash"), Some(1048576));
        // A bare id resolves against the model half, which is how a pin written without a provider
        // still finds its window.
        assert_eq!(catalogue.context_window("deepseek-v4.1-flash"), Some(1048576));
        // A model the registry does not size answers `None`, never a guessed window.
        assert_eq!(catalogue.context_window("opencode-go/no-limit"), None);
        assert_eq!(catalogue.context_window("nothing/at-all"), None);

        let body = catalogue.to_json(Some("aria"), Some("opencode-go/deepseek-v4.1-flash"));
        assert_eq!(body["context_window"], 1048576, "the model that will answer");
        let option = body["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == "opencode-go/deepseek-v4.1-flash")
            .expect("the pinned model is an option");
        assert_eq!(option["context_window"], 1048576);
        let _ = std::fs::remove_dir_all(&home);
    }

    /// The registry the current `opencode` actually keeps: the models.dev document inside its own
    /// SQLite `kv` table, `{updatedAt, digest, body}` with the document in `body` as a string.
    /// Without this read a live host answers a catalogue with no limits at all.
    #[test]
    fn the_drivers_own_database_is_a_registry_source_too() {
        let home = scratch("kv");
        let dir = driver_dir(&home, "opencode");
        write(&dir.join("auth.json"), r#"{"opencode-go": {"type": "api", "key": "x"}}"#);
        let document = serde_json::json!({
            "opencode-go": {"id": "opencode-go", "models": {
                "deepseek-v4.1-flash": {"limit": {"context": 1048576}}
            }}
        })
        .to_string();
        let envelope = serde_json::json!({"updatedAt": 1, "digest": "d", "body": document}).to_string();
        let conn = rusqlite::Connection::open(dir.join(DRIVER_DB)).expect("db");
        conn.execute("CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT NOT NULL)", [])
            .expect("kv table");
        conn.execute(
            "INSERT INTO kv (key, value) VALUES (?1, ?2)",
            rusqlite::params![REGISTRY_KEY, envelope],
        )
        .expect("catalog row");
        drop(conn);

        assert_eq!(context_window(&home, "opencode", Some("opencode-go/deepseek-v4.1-flash")),
                   Some(1048576));
        // …and it is only a source of *limits*, not of the list: with no registry file and no CLI
        // answer, the catalogue is still whatever the config or the stub says.
        let catalogue = catalogue(&home, "opencode");
        assert_eq!(catalogue.context_window("opencode-go/deepseek-v4.1-flash"), Some(1048576));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A window is only ever what the driver stated: no registry, no number.
    #[test]
    fn a_host_with_no_registry_claims_no_window() {
        let home = scratch("no-window");
        std::fs::create_dir_all(driver_dir(&home, "opencode")).unwrap();
        assert_eq!(context_window(&home, "opencode", Some("opencode-go/anything")), None);
        let catalogue = catalogue_for(&home, "opencode", Some("opencode-go/anything"));
        assert_eq!(catalogue.context_window("opencode-go/anything"), None);
        let _ = std::fs::remove_dir_all(&home);
    }

    /// The cold start the owner measured: the CLI needs longer than four seconds the first time.
    /// Eight is the deadline now, and the boot warm means a sheet rarely reaches it at all.
    #[test]
    fn the_cold_deadline_is_eight_seconds_and_the_warm_path_never_spawns_a_child() {
        assert_eq!(CLI_TIMEOUT, Duration::from_secs(8));
        let home = scratch("warm");
        let dir = driver_dir(&home, "opencode");
        std::fs::create_dir_all(&dir).unwrap();
        // A fresh cache is enough: `discover_cli_with` answers from it without running the program,
        // which is what makes the first picker open instant after `warm`. Written through the same
        // `Discovered` the warm path writes, so the file on disk has one shape.
        write_cli_cache(
            &dir,
            None,
            now_secs(),
            &Discovered {
                models: vec![Model { provider: "opencode-go".into(), model: "deepseek-v4.1-flash".into() }],
                contexts: std::collections::HashMap::new(),
            },
        );
        let missing = FsPath::new("/nonexistent/opencode");
        let models = discover_cli_with(&home, "opencode", missing, &["models"], Duration::from_millis(1))
            .expect("a cached answer needs no child process");
        assert_eq!(models, vec![Model { provider: "opencode-go".into(),
                                        model: "deepseek-v4.1-flash".into() }]);
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A list belongs to the driver it describes. `dsh` has no list of its own — its model is chosen
    /// in its profile — so it offers nothing, and the sheet says why. Before this, `dsh` (and
    /// `codex`) fell through to OpenCode's four built-in models.
    #[test]
    fn a_driver_with_no_list_of_its_own_offers_nothing_rather_than_opencodes_models() {
        let home = scratch("no-list");
        let dsh = catalogue(&home, "dsh");
        assert_eq!(dsh.source, Source::Builtin);
        assert!(!dsh.source.authoritative());
        assert!(dsh.models.is_empty(), "`dsh` is offered {:?}", dsh.ids());
        assert!(dsh.default.is_none());

        let body = dsh.to_json(Some("jason"), None);
        let note = body["note"].as_str().unwrap_or_default();
        assert!(note.contains("dsh"), "the sentence names the driver: {note}");
        assert!(
            !note.contains("deepseek-v4.1-flash") && !note.contains("Pick one"),
            "not OpenCode's stub sentence: {note}"
        );

        // OpenCode itself still falls back to its own four entries.
        let opencode = catalogue(&home, "opencode");
        assert_eq!(opencode.models.len(), BUILTIN.len());
        let _ = std::fs::remove_dir_all(&home);
    }

    /// The judge the roster, the edit and the boot repair share: which driver does a stored model
    /// belong to? Three answers, because clearing a pin on no evidence is a bug too.
    #[test]
    fn tenancy_names_the_driver_a_model_belongs_to() {
        let home = scratch("tenancy");
        let dir = driver_dir(&home, "opencode");
        write(
            &dir.join(".cache/opencode/models.json"),
            r#"{"opencode-go": {"models": {"deepseek-v4.1-flash": {}}}}"#,
        );

        // The driver's own list.
        assert_eq!(
            tenancy(&home, "opencode", "opencode-go/deepseek-v4.1-flash"),
            Tenancy::Offered
        );
        // A provider neither the list nor `auth.json` knows: this is somebody else's model.
        assert_eq!(tenancy(&home, "opencode", "deepseek/deepseek-v4-flash"), Tenancy::Foreign);
        // A bare id names no provider, so nothing can be said about it.
        assert_eq!(tenancy(&home, "opencode", "deepseek-v4-flash"), Tenancy::Unknown);
        // `dsh` runs what its own profile pins; an OpenCode id is not its business.
        assert_eq!(tenancy(&home, "dsh", "opencode-go/deepseek-v4.1-flash"), Tenancy::Foreign);

        // A provider this host is signed in to may hold a model the list omits — the same exception
        // `check_model` makes, so the read and the write agree.
        write(&dir.join("auth.json"), r#"{"deepseek": {"type": "api", "key": "x"}}"#);
        assert_eq!(tenancy(&home, "opencode", "deepseek/deepseek-reasoner"), Tenancy::Unknown);

        // A reportable model is the stored one; a foreign id is never echoed back.
        assert_eq!(
            reported_model(&home, "opencode", Some("opencode-go/deepseek-v4.1-flash")).as_deref(),
            Some("opencode-go/deepseek-v4.1-flash")
        );
        assert_eq!(
            reported_model(&home, "dsh", Some("opencode-go/deepseek-v4.1-flash")),
            None
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}
