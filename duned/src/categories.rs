//! The owner's categories: which groups of bots exist, in what order, and which bot sits in which.
//!
//! One file per host — `$DUNE_HOME/categories.json`, mode `0600`, written atomically — because a
//! category is a fact about the **host**, not about the device looking at it. The Mac assigns a bot
//! to `work` and the phone shows the same grouping on its next read; neither app keeps a truth of
//! its own, and a host swap cannot fork the owner's arrangement.
//!
//! ## The document
//!
//! ```json
//! { "categories": [ {"name": "work", "order": 0}, {"name": "lab", "order": 1} ],
//!   "bots":       { "cody": "work" } }
//! ```
//!
//! * `categories` — the groups, each with its position. `order` is the owner's arrangement and is
//!   rewritten whole (`PATCH /v1/categories` with the order), never swapped one slot at a time.
//! * `bots` — a bot's category by name. A bot with no entry is *Uncategorized*, which is a heading
//!   the apps draw, not a row this file invents. The name — not an opaque id — is the key on
//!   purpose: it is what `GET /v1/bots` reports as the bot's `category`, so the two answers cannot
//!   disagree about which group a bot is in.
//!
//! ## Where this sits beside the engine
//!
//! A host that **has** an engine keeps its categories on the engine's socket (`bots.categories`),
//! exactly as it always has, and every route here answers `501` with `code: "engine_only"` rather
//! than inventing a second, empty truth beside it. A host with no engine serves this file. The apps
//! ask this host first and fall back to the engine on `engine_only`/`404`; that precedence lives in
//! `Sources/DuneAppKit/BotCategoryRoutes.swift`.

use crate::routes::{require_device, AppState};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

/// The file's name inside the state directory (`DUNED_HOME` / `DUNE_HOME`).
pub const FILE: &str = "categories.json";

/// How long a category name may be. Long enough for "customer support · europe", short enough that
/// a sidebar heading still reads as a heading.
pub const MAX_NAME_CHARS: usize = 48;

/// What this host says when an engine owns the categories.
pub const ENGINE_ONLY_SENTENCE: &str = "Categories on this host belong to its engine, which keeps \
     them on its own socket (`bots.categories`); this host serves them from its own file only when \
     it has no engine.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub name: String,
    /// The owner's position for this group. Lower comes first.
    #[serde(default)]
    pub order: i64,
}

/// The whole document, in the shape `categories.json` stores it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Categories {
    #[serde(default)]
    pub categories: Vec<Category>,
    /// profile → category name. Absent means Uncategorized.
    #[serde(default)]
    pub bots: BTreeMap<String, String>,
}

impl Categories {
    /// The groups in the owner's arrangement, ties broken by name so two devices draw one list.
    pub fn arranged(&self) -> Vec<&Category> {
        let mut rows: Vec<&Category> = self.categories.iter().collect();
        rows.sort_by(|a, b| {
            a.order
                .cmp(&b.order)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        rows
    }

    /// The answer `GET /v1/categories` gives: the groups with their position, and the order by name.
    ///
    /// `order` repeats what `categories[].order` already says, because the apps' `BotCategoryState`
    /// has always carried the arrangement as a list of names (a move rewrites the list, and the
    /// list is what the other device reads). Sending both is what lets one decoder read this and
    /// the engine's document.
    pub fn document(&self) -> Value {
        let arranged = self.arranged();
        let names: Vec<&str> = arranged.iter().map(|c| c.name.as_str()).collect();
        json!({
            "categories": arranged
                .iter()
                .map(|c| json!({"name": c.name, "order": c.order}))
                .collect::<Vec<Value>>(),
            "order": names,
        })
    }

    pub fn category_of(&self, bot: &str) -> Option<&str> {
        self.bots.get(bot).map(|s| s.as_str())
    }

    pub fn has(&self, name: &str) -> bool {
        self.categories.iter().any(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// A category renamed, a bot's assignment rewritten with it: the two are one fact.
    fn rename_assignments(&mut self, from: &str, to: &str) {
        for value in self.bots.values_mut() {
            if value.eq_ignore_ascii_case(from) {
                *value = to.to_string();
            }
        }
    }

    /// Drop assignments that name a category this document does not have — a hand-edited file, or a
    /// delete whose write was interrupted, must not leave a bot pointing at nothing.
    fn prune(&mut self) {
        let names: Vec<String> = self.categories.iter().map(|c| c.name.clone()).collect();
        self.bots
            .retain(|_, value| names.iter().any(|n| n.eq_ignore_ascii_case(value)));
    }
}

// ---------------------------------------------------------------------------------------------
// Refusals: one sentence each, and the status a client can branch on
// ---------------------------------------------------------------------------------------------

/// A refusal a person can act on: what is wrong, in one sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub status: StatusCode,
    pub code: &'static str,
    pub detail: String,
}

impl Refusal {
    fn new(status: StatusCode, code: &'static str, detail: impl Into<String>) -> Self {
        Self { status, code, detail: detail.into() }
    }
}

fn unknown_bot(bot: &str) -> Refusal {
    Refusal::new(
        StatusCode::NOT_FOUND,
        "unknown_bot",
        format!("there is no bot called `{bot}` on this host"),
    )
}

fn unknown_category(name: &str) -> Refusal {
    Refusal::new(
        StatusCode::NOT_FOUND,
        "unknown_category",
        format!("there is no category called `{name}` on this host"),
    )
}

/// A name is trimmed, non-empty, bounded and unique (case-insensitively — "work" and "Work" are one
/// heading to the apps, so they must be one row here).
pub fn check_name(name: &str, categories: &[Category], renaming: Option<&str>) -> Result<String, Refusal> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Refusal::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "empty_name",
            "a category needs a name",
        ));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(Refusal::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "name_too_long",
            format!(
                "a category name is at most {MAX_NAME_CHARS} characters, and `{}` is {}",
                clip(name),
                name.chars().count()
            ),
        ));
    }
    let taken = categories.iter().any(|c| {
        c.name.eq_ignore_ascii_case(name)
            && !renaming.map(|old| old.eq_ignore_ascii_case(name)).unwrap_or(false)
    });
    if taken {
        return Err(Refusal::new(
            StatusCode::CONFLICT,
            "duplicate_name",
            format!("a category called `{name}` already exists on this host"),
        ));
    }
    Ok(name.to_string())
}

/// A long name in a sentence must not become a wall of text.
fn clip(name: &str) -> String {
    let clipped: String = name.chars().take(24).collect();
    if name.chars().count() > 24 { format!("{clipped}…") } else { clipped }
}

// ---------------------------------------------------------------------------------------------
// The file: read, write (atomic, 0600)
// ---------------------------------------------------------------------------------------------

pub fn path(home: &FsPath) -> PathBuf {
    home.join(FILE)
}

/// The document as stored, or an empty one when the host has never written it.
///
/// A file that exists but does not parse is an **error**, not an empty document: answering "no
/// categories" over a corrupt file would make the next write throw the owner's grouping away.
pub fn read(home: &FsPath) -> Result<Categories, String> {
    let path = path(home);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Categories::default()),
        Err(error) => return Err(format!("could not read {}: {error}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(Categories::default());
    }
    let parsed: Categories = serde_json::from_str(&text)
        .map_err(|error| format!("{} is not a categories document: {error}", path.display()))?;
    let mut parsed = parsed;
    parsed.prune();
    Ok(parsed)
}

/// Write the document atomically and privately: temp file in the same directory, `0600`, fsync,
/// rename. A reader sees the old document or the new one, never half of either.
pub fn write(home: &FsPath, categories: &Categories) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    std::fs::create_dir_all(home)
        .map_err(|e| format!("could not make {}: {e}", home.display()))?;
    let path = path(home);
    let temporary = path.with_extension("json.writing");
    let body = serde_json::to_string_pretty(categories)
        .map_err(|e| format!("could not encode categories: {e}"))?;
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)
            .map_err(|e| format!("could not write {FILE}: {e}"))?;
        file.write_all(body.as_bytes())
            .map_err(|e| format!("could not write {FILE}: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("could not write {FILE}: {e}"))?;
    }
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("could not set {FILE}'s mode: {e}"))?;
    std::fs::rename(&temporary, &path).map_err(|e| format!("could not replace {FILE}: {e}"))
}

// ---------------------------------------------------------------------------------------------
// The verbs. Pure file work, one function each, so every refusal is testable without a socket.
// ---------------------------------------------------------------------------------------------

pub fn create(home: &FsPath, name: &str) -> Result<Categories, Refusal> {
    let mut categories = read(home).map_err(storage)?;
    let name = check_name(name, &categories.categories, None)?;
    let next = categories
        .categories
        .iter()
        .map(|c| c.order)
        .max()
        .map(|max| max + 1)
        .unwrap_or(0);
    categories.categories.push(Category { name, order: next });
    write(home, &categories).map_err(storage)?;
    Ok(categories)
}

pub fn rename(home: &FsPath, from: &str, to: &str) -> Result<Categories, Refusal> {
    let mut categories = read(home).map_err(storage)?;
    let index = categories
        .categories
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(from))
        .ok_or_else(|| unknown_category(from))?;
    let old = categories.categories[index].name.clone();
    let name = check_name(to, &categories.categories, Some(&old))?;
    categories.categories[index].name = name.clone();
    categories.rename_assignments(&old, &name);
    write(home, &categories).map_err(storage)?;
    Ok(categories)
}

/// Replace the arrangement with `order`, whole.
///
/// A name this host does not have is ignored rather than refused: the list is what a device *drew*,
/// and another device deleting a group a moment earlier must not make the reorder fail. A category
/// the list omits keeps its place at the end, in its current order, so nothing is lost.
pub fn reorder(home: &FsPath, order: &[String]) -> Result<Categories, Refusal> {
    let mut categories = read(home).map_err(storage)?;
    let mut next: Vec<Category> = Vec::with_capacity(categories.categories.len());
    for (position, name) in order.iter().enumerate() {
        if let Some(index) = categories
            .categories
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))
        {
            let mut row = categories.categories.remove(index);
            row.order = position as i64;
            next.push(row);
        }
    }
    let mut rest = categories.categories;
    rest.sort_by(|a, b| a.order.cmp(&b.order));
    let base = next.len() as i64;
    for (offset, mut row) in rest.into_iter().enumerate() {
        row.order = base + offset as i64;
        next.push(row);
    }
    categories.categories = next;
    write(home, &categories).map_err(storage)?;
    Ok(categories)
}

/// Delete a group. Its bots are **not** deleted and not hidden: they fall back to Uncategorized,
/// which is what the answer says and what both apps draw.
pub fn delete(home: &FsPath, name: &str) -> Result<Categories, Refusal> {
    let mut categories = read(home).map_err(storage)?;
    let before = categories.categories.len();
    categories
        .categories
        .retain(|c| !c.name.eq_ignore_ascii_case(name));
    if categories.categories.len() == before {
        return Err(unknown_category(name));
    }
    let orphans: Vec<String> = categories
        .bots
        .iter()
        .filter(|(_, value)| value.eq_ignore_ascii_case(name))
        .map(|(bot, _)| bot.clone())
        .collect();
    for bot in orphans {
        categories.bots.remove(&bot);
    }
    categories.prune();
    write(home, &categories).map_err(storage)?;
    Ok(categories)
}

/// Whether an assignment *would* be accepted, without writing it.
///
/// `PATCH /v1/bots/{bot}` validates before it touches the binding: a category the host does not
/// have must refuse the whole edit, not leave half of it applied.
pub fn check_target(home: &FsPath, bot: &str, category: Option<&str>) -> Result<(), Refusal> {
    if !crate::harness::binding::has_binding_file(home, bot) {
        return Err(unknown_bot(bot));
    }
    let Some(name) = category.map(str::trim).filter(|name| !name.is_empty()) else {
        return Ok(());
    };
    let categories = read(home).map_err(storage)?;
    if categories.categories.iter().any(|c| c.name.eq_ignore_ascii_case(name)) {
        return Ok(());
    }
    Err(unknown_category(name))
}

/// Put a bot in a group (`Some`), or take it out (`None` → Uncategorized).
pub fn assign(home: &FsPath, bot: &str, category: Option<&str>) -> Result<Categories, Refusal> {
    let mut categories = read(home).map_err(storage)?;
    // The bot must exist before the grouping changes: a PATCH for a mistyped bot must not invent a
    // row for it and then look like it worked.
    if !crate::harness::binding::has_binding_file(home, bot) {
        return Err(unknown_bot(bot));
    }
    match category.map(str::trim).filter(|name| !name.is_empty()) {
        None => {
            categories.bots.remove(bot);
        }
        Some(name) => {
            let stored = categories
                .categories
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(name))
                .map(|c| c.name.clone())
                .ok_or_else(|| unknown_category(name))?;
            categories.bots.insert(bot.to_string(), stored);
        }
    }
    write(home, &categories).map_err(storage)?;
    Ok(categories)
}

/// A deleted bot leaves no assignment behind: a bot re-created under the same name must start
/// Uncategorized, not inherit the old one's group.
pub fn forget_bot(home: &FsPath, bot: &str) {
    let Ok(mut categories) = read(home) else { return };
    if categories.bots.remove(bot).is_some() {
        let _ = write(home, &categories);
    }
}

/// One boot-time move: before this file existed, the groups were a SQLite document
/// (`bot_categories`, `{categories:[{id,name}], assignments:{profile:id}, order:[id]}`) written by
/// `bridge_routes.rs`. A host that upgrades must not appear to have lost its grouping, so the
/// document is translated once — ids become names, which is the identity this file keeps — and only
/// when there is no file yet. A later boot finds the file and does nothing.
pub fn migrate_legacy(home: &FsPath, store: &crate::store::Store) {
    if path(home).exists() {
        return;
    }
    let doc = store.doc_or(
        "bot_categories",
        json!({"categories": [], "assignments": {}, "order": []}),
    );
    let rows = doc.get("categories").and_then(Value::as_array).cloned().unwrap_or_default();
    if rows.is_empty() {
        return;
    }
    let order: Vec<String> = doc
        .get("order")
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let position = |id: &str| order.iter().position(|known| known == id).map(|p| p as i64);

    let mut categories = Categories::default();
    let mut id_to_name: std::collections::HashMap<String, String> = Default::default();
    for (index, row) in rows.iter().enumerate() {
        let name = row.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if name.is_empty() || categories.has(&name) {
            continue;
        }
        let id = row.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let order = position(&id).unwrap_or((order.len() + index) as i64);
        categories.categories.push(Category { name: name.clone(), order });
        if !id.is_empty() {
            id_to_name.insert(id, name);
        }
    }
    if let Some(map) = doc.get("assignments").and_then(Value::as_object) {
        for (bot, value) in map {
            let Some(name) = value.as_str().and_then(|id| id_to_name.get(id)) else { continue };
            if crate::harness::binding::has_binding_file(home, bot) {
                categories.bots.insert(bot.clone(), name.clone());
            }
        }
    }
    if write(home, &categories).is_ok() {
        eprintln!(
            "categories: moved {} group(s) from the service's documents into {FILE}",
            categories.categories.len()
        );
    }
}

/// Whether an engine holds this host's fleet — and therefore its categories.
///
/// The engine's home carries `profiles/`, one directory per bot it serves. At least one profile
/// means an engine exists here and categories are its own; a host whose engine home is empty (or
/// absent) is the harness-only shape, and this file is the truth. Tested both ways.
pub fn engine_owns(engine_home: &FsPath) -> bool {
    let Ok(entries) = std::fs::read_dir(engine_home.join("profiles")) else { return false };
    entries.flatten().any(|entry| entry.path().is_dir())
}

fn storage(error: String) -> Refusal {
    Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, "storage_unavailable", error)
}

// ---------------------------------------------------------------------------------------------
// The routes
// ---------------------------------------------------------------------------------------------

type Fail = (StatusCode, Json<Value>);

/// The refusal as the wire sees it: `{"detail": one sentence, "code": a stable word}`.
fn fail(refusal: Refusal) -> Fail {
    (
        refusal.status,
        Json(json!({ "detail": refusal.detail, "code": refusal.code })),
    )
}

fn engine_only() -> Fail {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(json!({ "detail": ENGINE_ONLY_SENTENCE, "code": "engine_only" })),
    )
}

/// Every route below begins here: an engine-owned host answers `engine_only` and touches nothing.
fn host_serves(st: &AppState) -> Result<(), Fail> {
    if engine_owns(&st.engine_home) {
        return Err(engine_only());
    }
    Ok(())
}

/// `GET /v1/categories` → `{"categories":[{"name","order"}], "order":[name…]}`.
pub async fn list(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    host_serves(&st)?;
    let categories = read(&st.home).map_err(storage).map_err(fail)?;
    Ok(Json(categories.document()))
}

/// `POST /v1/categories` `{"name":"work"}` — create one group, and answer with the whole document.
pub async fn create_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), Fail> {
    require_device(&st, &headers)?;
    host_serves(&st)?;
    let name = body.get("name").and_then(Value::as_str).unwrap_or("");
    let categories = create(&st.home, name).map_err(fail)?;
    Ok((StatusCode::CREATED, Json(categories.document())))
}

/// `PATCH /v1/categories` — the whole arrangement (`{"order":[…]}`), or one rename
/// (`{"name":"work","rename":"Werk"}`). Both answer with the whole document.
pub async fn patch_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    host_serves(&st)?;
    if let Some(order) = body.get("order").and_then(Value::as_array) {
        let names: Vec<String> = order
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        return Ok(Json(reorder(&st.home, &names).map_err(fail)?.document()));
    }
    if let Some(to) = body.get("rename").and_then(Value::as_str) {
        let from = body.get("name").and_then(Value::as_str).unwrap_or("");
        return Ok(Json(rename(&st.home, from, to).map_err(fail)?.document()));
    }
    Err((
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({
            "detail": "a category change is either an `order` list or a `name` with its `rename`",
            "code": "malformed_request",
        })),
    ))
}

/// `DELETE /v1/categories/{name}` — drop one group; its bots become Uncategorized.
pub async fn delete_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    host_serves(&st)?;
    Ok(Json(delete(&st.home, &name).map_err(fail)?.document()))
}

/// `PATCH /v1/bots/{bot}` with `{"category":"work"}` (or `null`) — the bot's own assignment.
///
/// Called by `bot_admin::edit`, which owns the route: a bot's category is a field of the bot, and
/// the edit route is where every other field of a bot is written.
pub fn assign_from_edit(home: &FsPath, bot: &str, category: Option<&str>) -> Result<(), Refusal> {
    assign(home, bot, category).map(|_| ())
}

// ---------------------------------------------------------------------------------------------
// The pre-file contract, still spoken
// ---------------------------------------------------------------------------------------------
//
// Before categories were one file, the apps read `GET /v1/bot-categories`, a document keyed by
// **host-local ids** (`{categories:[{id,name}], assignments:{bot:id}, order:[id]}`), with `PUT
// /v1/bot-categories/order`, `PATCH|DELETE /v1/bot-categories/{id}` and
// `PUT /v1/bots/{bot}/category`. Those routes are still answered — they are what the apps fall back
// to when a host says `engine_only`, and an app older than the name-keyed route speaks nothing else.
// They are a **view of the same file**: the id is the name, so there is still exactly one truth.
//
// Deliberately not behind `host_serves`: on a host with an engine these are the fallback the apps
// are sent to, and refusing them there would leave such a host with no categories at all.

fn legacy_document(categories: &Categories) -> Value {
    let arranged = categories.arranged();
    json!({
        "categories": arranged
            .iter()
            .map(|c| json!({"id": c.name, "name": c.name}))
            .collect::<Vec<Value>>(),
        "assignments": categories.bots,
        "order": arranged.iter().map(|c| c.name.as_str()).collect::<Vec<&str>>(),
    })
}

/// `GET /v1/bot-categories`.
pub async fn legacy_get(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    Ok(Json(legacy_document(&read(&st.home).map_err(storage).map_err(fail)?)))
}

/// `POST /v1/bot-categories` — `{"name": …}` for one group, or a whole document to replace.
pub async fn legacy_post(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if let Some(name) = body.get("name").and_then(Value::as_str) {
        return Ok(Json(legacy_document(&create(&st.home, name).map_err(fail)?)));
    }
    if let Some(rows) = body.get("categories").and_then(Value::as_array) {
        let mut current = read(&st.home).map_err(storage).map_err(fail)?;
        for row in rows {
            let Some(name) = row.get("name").and_then(Value::as_str) else { continue };
            if name.trim().is_empty() || current.has(name) {
                continue;
            }
            let position = current.categories.len() as i64;
            current.categories.push(Category { name: name.trim().to_string(), order: position });
        }
        if let Some(assignments) = body.get("assignments").and_then(Value::as_object) {
            for (bot, value) in assignments {
                let Some(name) = value.as_str() else { continue };
                if current.has(name) {
                    current.bots.insert(bot.clone(), name.to_string());
                }
            }
        }
        write(&st.home, &current).map_err(storage).map_err(fail)?;
        return Ok(Json(legacy_document(&current)));
    }
    Err((
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({
            "detail": "a new category is `{\"name\": …}` or a whole `categories` document",
            "code": "malformed_request",
        })),
    ))
}

/// `PATCH /v1/bot-categories/{id}` — rename (`{"name": …}`) or reassign (`{"profile", "category"}`).
pub async fn legacy_patch(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let mut current = read(&st.home).map_err(storage).map_err(fail)?;
    if let Some(name) = body.get("name").and_then(Value::as_str) {
        current = rename(&st.home, &id, name).map_err(fail)?;
    }
    if let Some(profile) = body.get("profile").and_then(Value::as_str) {
        let target = body.get("category").and_then(Value::as_str).unwrap_or("");
        // The legacy route assigns without checking the bot exists: it is a document edit, and an
        // app may file a bot the roster has not listed yet.
        let target = target.trim();
        if target.is_empty() {
            current.bots.remove(profile);
        } else if let Some(stored) = current
            .categories
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(target))
            .map(|c| c.name.clone())
        {
            current.bots.insert(profile.to_string(), stored);
        }
        write(&st.home, &current).map_err(storage).map_err(fail)?;
    }
    Ok(Json(legacy_document(&current)))
}

/// `DELETE /v1/bot-categories/{id}` — its bots fall to Uncategorized.
pub async fn legacy_delete(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    Ok(Json(legacy_document(&delete(&st.home, &id).map_err(fail)?)))
}

/// `PUT /v1/bot-categories/order` — `{"ids": […]}`, or the older `{"order": […]}`.
pub async fn legacy_order(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let names: Vec<String> = body
        .get("ids")
        .or_else(|| body.get("order"))
        .and_then(Value::as_array)
        .map(|rows| rows.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    Ok(Json(legacy_document(&reorder(&st.home, &names).map_err(fail)?)))
}

/// `PUT /v1/bots/{bot}/category` — `{"category_id": …|null}`.
pub async fn legacy_put_bot_category(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let target = body.get("category_id").and_then(Value::as_str).unwrap_or("");
    let mut current = read(&st.home).map_err(storage).map_err(fail)?;
    let target = target.trim();
    if target.is_empty() {
        current.bots.remove(&bot);
    } else if let Some(stored) = current
        .categories
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(target))
        .map(|c| c.name.clone())
    {
        current.bots.insert(bot, stored);
    }
    write(&st.home, &current).map_err(storage).map_err(fail)?;
    Ok(Json(legacy_document(&current)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn home(tag: &str) -> PathBuf {
        let dir = crate::test_support::scratch(tag);
        std::fs::create_dir_all(dir.join("bots")).unwrap();
        dir
    }

    fn bot(home: &FsPath, name: &str) {
        let dir = home.join("bots").join(name).join("harness");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("binding.json"),
            json!({"harness": "opencode", "model": null}).to_string(),
        )
        .unwrap();
    }

    fn mode(path: &FsPath) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_category_is_written_read_and_owned_by_the_user() {
        let home = home("categories-round-trip");
        create(&home, "work").expect("created");
        create(&home, "lab").expect("created");

        let read_back = read(&home).expect("read");
        assert_eq!(
            read_back.arranged().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            vec!["work", "lab"]
        );
        // 0600: the owner's grouping is the owner's.
        assert_eq!(mode(&path(&home)), 0o600, "categories.json must be 0600");
        // …and nothing half-written is left beside it.
        assert!(!path(&home).with_extension("json.writing").exists());
    }

    #[test]
    fn the_document_carries_the_order_twice_because_the_apps_read_both() {
        let home = home("categories-document");
        create(&home, "lab").unwrap();
        create(&home, "work").unwrap();
        reorder(&home, &["work".to_string(), "lab".to_string()]).unwrap();
        let document = read(&home).unwrap().document();
        assert_eq!(document["order"], json!(["work", "lab"]));
        assert_eq!(document["categories"], json!([
            {"name": "work", "order": 0},
            {"name": "lab", "order": 1},
        ]));
    }

    #[test]
    fn a_rename_moves_the_bots_with_it() {
        let home = home("categories-rename");
        bot(&home, "cody");
        create(&home, "work").unwrap();
        assign(&home, "cody", Some("work")).unwrap();

        rename(&home, "work", "Werk").expect("renamed");
        let after = read(&home).unwrap();
        assert_eq!(after.category_of("cody"), Some("Werk"));
        assert!(after.has("Werk"));
        assert!(!after.has("work"));
    }

    #[test]
    fn reordering_is_the_whole_list_and_keeps_every_group() {
        let home = home("categories-reorder");
        for name in ["a", "b", "c"] {
            create(&home, name).unwrap();
        }
        // One group named twice in the list, one omitted: the omitted one keeps its place at the
        // end rather than disappearing.
        reorder(&home, &["c".to_string(), "a".to_string(), "a".to_string()]).unwrap();
        let arranged: Vec<String> = read(&home)
            .unwrap()
            .arranged()
            .iter()
            .map(|c| c.name.clone())
            .collect();
        assert_eq!(arranged, vec!["c", "a", "b"]);
    }

    #[test]
    fn deleting_a_group_leaves_its_bots_uncategorized() {
        let home = home("categories-delete");
        bot(&home, "cody");
        bot(&home, "aria");
        create(&home, "work").unwrap();
        assign(&home, "cody", Some("work")).unwrap();
        assign(&home, "aria", Some("work")).unwrap();

        let after = delete(&home, "work").expect("deleted");
        assert!(after.categories.is_empty());
        // The bots are still bots: they are just not in a group any more.
        assert!(crate::harness::binding::has_binding_file(&home, "cody"));
        assert_eq!(after.category_of("cody"), None);
        assert_eq!(after.category_of("aria"), None);
        assert_eq!(read(&home).unwrap().bots.len(), 0);
    }

    #[test]
    fn every_refusal_is_one_sentence() {
        let home = home("categories-refusals");
        bot(&home, "cody");
        create(&home, "work").unwrap();

        let empty = create(&home, "   ").expect_err("empty");
        assert_eq!(empty.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(empty.detail, "a category needs a name");

        let long = "x".repeat(MAX_NAME_CHARS + 1);
        let too_long = create(&home, &long).expect_err("too long");
        assert_eq!(too_long.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(too_long.detail.starts_with("a category name is at most 48 characters"), "{}", too_long.detail);

        let duplicate = create(&home, "Work").expect_err("duplicate");
        assert_eq!(duplicate.status, StatusCode::CONFLICT);
        assert_eq!(duplicate.detail, "a category called `Work` already exists on this host");

        let no_bot = assign(&home, "ghost", Some("work")).expect_err("unknown bot");
        assert_eq!(no_bot.status, StatusCode::NOT_FOUND);
        assert_eq!(no_bot.detail, "there is no bot called `ghost` on this host");

        let no_category = assign(&home, "cody", Some("nope")).expect_err("unknown category");
        assert_eq!(no_category.detail, "there is no category called `nope` on this host");

        let gone = delete(&home, "nope").expect_err("unknown category on delete");
        assert_eq!(gone.status, StatusCode::NOT_FOUND);
        assert_eq!(gone.detail, "there is no category called `nope` on this host");
    }

    #[test]
    fn a_corrupt_file_is_an_error_not_an_empty_document() {
        let home = home("categories-corrupt");
        std::fs::write(path(&home), "{not json").unwrap();
        let error = read(&home).expect_err("a corrupt file must not read as empty");
        assert!(error.contains("is not a categories document"), "{error}");
    }

    #[test]
    fn a_stale_assignment_is_dropped_on_read() {
        let home = home("categories-stale");
        std::fs::write(
            path(&home),
            json!({"categories": [], "bots": {"cody": "gone"}}).to_string(),
        )
        .unwrap();
        assert_eq!(read(&home).unwrap().category_of("cody"), None);
    }

    #[test]
    fn the_old_document_is_moved_into_the_file_once() {
        let home = home("categories-migrate");
        bot(&home, "cody");
        let store = crate::store::Store::open(&home.join("bridge.db")).unwrap();
        store.set_doc(
            "bot_categories",
            &json!({
                "categories": [{"id": "abc", "name": "Lab"}, {"id": "def", "name": "Work"}],
                "assignments": {"cody": "abc", "ghost": "abc"},
                "order": ["def", "abc"],
            }),
        );

        migrate_legacy(&home, &store);
        let moved = read(&home).expect("migrated");
        assert_eq!(
            moved.arranged().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            vec!["Work", "Lab"]
        );
        // The bot that exists keeps its group; the one that does not is not invented.
        assert_eq!(moved.category_of("cody"), Some("Lab"));
        assert_eq!(moved.category_of("ghost"), None);

        // A second boot does not overwrite what the owner has done since.
        create(&home, "Personal").unwrap();
        migrate_legacy(&home, &store);
        assert_eq!(read(&home).unwrap().categories.len(), 3);
    }

    // ---- the routes, through the real handlers -------------------------------------------

    use axum::extract::Path as AxumPath;
    use axum::http::header::AUTHORIZATION;

    const LOCAL: &str = "test-local-token";

    fn auth() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, format!("Bearer {LOCAL}").parse().unwrap());
        headers
    }

    #[tokio::test]
    async fn the_routes_answer_with_the_whole_document() {
        let dir = crate::test_support::scratch("categories-routes");
        let st = Arc::new(crate::test_support::state(&dir));
        bot(&dir, "cody");

        let (status, created) = create_route(
            State(Arc::clone(&st)),
            auth(),
            Json(json!({"name": "work"})),
        )
        .await
        .expect("created");
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(created.0["categories"], json!([{"name": "work", "order": 0}]));
        assert_eq!(created.0["order"], json!(["work"]));

        let _ = create_route(State(Arc::clone(&st)), auth(), Json(json!({"name": "lab"})))
            .await
            .expect("created");

        // The arrangement, whole.
        let patched = patch_route(
            State(Arc::clone(&st)),
            auth(),
            Json(json!({"order": ["lab", "work"]})),
        )
        .await
        .expect("reordered");
        assert_eq!(patched.0["order"], json!(["lab", "work"]));

        // A rename answers with the document too.
        let renamed = patch_route(
            State(Arc::clone(&st)),
            auth(),
            Json(json!({"name": "lab", "rename": "Lab work"})),
        )
        .await
        .expect("renamed");
        assert_eq!(renamed.0["order"], json!(["Lab work", "work"]));

        // …and the bot's own field is the same fact.
        assign(&dir, "cody", Some("Lab work")).expect("assigned");
        let document = list(State(Arc::clone(&st)), auth()).await.expect("listed").0;
        assert_eq!(document["order"], json!(["Lab work", "work"]));

        let deleted = delete_route(State(Arc::clone(&st)), auth(), AxumPath("Lab work".into()))
            .await
            .expect("deleted");
        assert_eq!(deleted.0["order"], json!(["work"]));
        // The bot is not deleted and not hidden: it is Uncategorized.
        assert_eq!(read(&dir).unwrap().category_of("cody"), None);
        assert!(crate::harness::binding::has_binding_file(&dir, "cody"));
    }

    #[tokio::test]
    async fn a_bot_edit_writes_the_category_and_both_answers_show_it() {
        let dir = crate::test_support::scratch("categories-bot-edit");
        let st = crate::test_support::state(&dir);
        bot(&dir, "cody");
        create(&dir, "work").unwrap();

        let edited = crate::bot_admin::edit(
            &dir,
            "cody",
            &crate::bot_admin::BotEdit {
                category: Some(Some("work".to_string())),
                ..Default::default()
            },
        )
        .expect("the category is a field of the bot");
        assert_eq!(edited["category"], json!("work"));

        // The roster carries it too — that is what the phone reads, so it draws the same heading.
        let roster = crate::bots_index::row(
            &dir,
            &st.store,
            "cody",
            &Default::default(),
            &read(&dir).unwrap(),
        );
        assert_eq!(roster["category"], json!("work"));

        // `null` takes it back out (Uncategorized).
        let cleared = crate::bot_admin::edit(
            &dir,
            "cody",
            &crate::bot_admin::BotEdit { category: Some(None), ..Default::default() },
        )
        .expect("cleared");
        assert_eq!(cleared["category"], Value::Null);
    }

    #[tokio::test]
    async fn a_refused_edit_leaves_the_binding_alone() {
        let dir = crate::test_support::scratch("categories-bot-edit-refusal");
        bot(&dir, "cody");
        let before = std::fs::read(dir.join("bots/cody/harness/binding.json")).unwrap();

        let refused = crate::bot_admin::edit(
            &dir,
            "cody",
            &crate::bot_admin::BotEdit {
                persona: Some(Some("changed".to_string())),
                category: Some(Some("nope".to_string())),
                ..Default::default()
            },
        )
        .expect_err("a group this host does not have must refuse the edit");
        assert_eq!(refused.status, StatusCode::NOT_FOUND);
        assert_eq!(refused.detail, "there is no category called `nope` on this host");
        assert_eq!(
            std::fs::read(dir.join("bots/cody/harness/binding.json")).unwrap(),
            before,
            "the persona must not have been written by an edit that was refused"
        );
    }

    #[tokio::test]
    async fn an_engine_owned_host_answers_engine_only_and_writes_nothing() {
        let dir = crate::test_support::scratch("categories-engine-only");
        let st = Arc::new(crate::test_support::state(&dir));
        // An engine holds at least one profile: categories are its own.
        std::fs::create_dir_all(dir.join("engine/profiles/cody")).unwrap();
        bot(&dir, "cody");

        let (status, body) = list(State(Arc::clone(&st)), auth())
            .await
            .expect_err("an engine-owned host does not serve categories");
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(body.0["code"], json!("engine_only"));
        assert!(body.0["detail"].as_str().unwrap_or("").contains("engine"));

        let (status, _) = create_route(State(Arc::clone(&st)), auth(), Json(json!({"name": "work"})))
            .await
            .expect_err("nor does it create one");
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
        // The precedence's whole point: a fallback must find nothing written here to disagree with.
        assert!(!path(&dir).exists(), "an engine-owned host must not write categories.json");
    }

    #[tokio::test]
    async fn the_old_contract_is_a_view_of_the_same_file() {
        let dir = crate::test_support::scratch("categories-legacy-view");
        let st = Arc::new(crate::test_support::state(&dir));
        bot(&dir, "cody");
        create(&dir, "work").unwrap();
        assign(&dir, "cody", Some("work")).unwrap();

        // The id is the name: one truth, two shapes.
        let document = legacy_get(State(Arc::clone(&st)), auth()).await.expect("legacy read").0;
        assert_eq!(document["categories"], json!([{"id": "work", "name": "work"}]));
        assert_eq!(document["assignments"]["cody"], json!("work"));
        assert_eq!(document["order"], json!(["work"]));

        // A rename through the old route moves the bot with it.
        let renamed = legacy_patch(
            State(Arc::clone(&st)),
            auth(),
            AxumPath("work".into()),
            Json(json!({"name": "Werk"})),
        )
        .await
        .expect("legacy rename");
        assert_eq!(renamed.0["assignments"]["cody"], json!("Werk"));

        // …and the new route agrees.
        let host = list(State(Arc::clone(&st)), auth()).await.expect("host read").0;
        assert_eq!(host["order"], json!(["Werk"]));
    }

    #[tokio::test]
    async fn the_old_contract_still_answers_where_the_engine_owns_categories() {
        let dir = crate::test_support::scratch("categories-legacy-engine");
        let st = Arc::new(crate::test_support::state(&dir));
        std::fs::create_dir_all(dir.join("engine/profiles/cody")).unwrap();

        // The fallback the apps are sent to must answer here; only the name-keyed route says 501.
        let document = legacy_get(State(Arc::clone(&st)), auth())
            .await
            .expect("the old contract is the fallback")
            .0;
        assert_eq!(document["categories"], json!([]));
    }

    #[tokio::test]
    async fn every_category_route_needs_a_device() {
        let dir = crate::test_support::scratch("categories-auth");
        let st = Arc::new(crate::test_support::state(&dir));
        let refused = list(State(Arc::clone(&st)), HeaderMap::new()).await.expect_err("no bearer");
        assert_eq!(refused.0, StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn a_host_whose_engine_home_has_profiles_says_the_engine_owns_categories() {
        let home = home("categories-engine-owns");
        assert!(!engine_owns(&home.join("engine")));
        std::fs::create_dir_all(home.join("engine").join("profiles").join("cody")).unwrap();
        assert!(engine_owns(&home.join("engine")));
    }
}
