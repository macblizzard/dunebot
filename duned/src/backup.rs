//! Bot backup: `GET /v1/backup` → one JSON document; `POST /v1/backup/restore` → what was created.
//!
//! The document is the same shape the production bridge exports, so a file written on one host
//! restores on the other:
//!
//! ```json
//! {"version":1,"kind":"dune-bot-backup","exported_at":"…","host":"…",
//!  "bots":[{"profile":"aria","name":…,"description":…,"soul":…,
//!           "memory":{"memory":…,"user":…},"notes":…,"categories":[],"routines":[…]}]}
//! ```
//!
//! Restore is deliberately **additive**: it creates bots this host does not have, fills in files, and
//! never deletes or rewrites a conversation. Memory is only written when the target's file is empty —
//! a restore that clobbered a bot's accumulated memory would be worse than no restore at all.

use crate::engine_client::rpc;
use crate::harness::binding::{self, Binding};
use crate::routes::{require_device, AppState};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

const VERSION: i64 = 1;

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({"detail": msg.into()})))
}

fn valid_profile(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Whether this host runs its own bots: `bots/` is the roster it serves, rather than an engine's
/// `profiles/`. Named so the import's binding rule and [`profiles_root`] cannot disagree about which
/// directory this host's bots are in.
fn host_owns_bots(st: &AppState) -> bool {
    !crate::rooms_host::engine_host(st)
}

/// Where the bots of *this* host live. It used to be `<engine home>/profiles` unconditionally, which on
/// a direct host (every install from `dunebot.app/install`) meant an export came back with no bots and an
/// import "created" bots into a directory the roster never reads — the owner saw seventeen successes and
/// an unchanged bot list. The same two-layout rule the rest of the host follows applies here.
fn profiles_root(st: &AppState) -> PathBuf {
    if host_owns_bots(st) {
        st.home.join("bots")
    } else {
        st.engine_home.join("profiles")
    }
}

/// Make a bot the import just created a bot this host can serve.
///
/// The roster is `binding::bound_bots` — bots with `bots/<bot>/harness/binding.json` — and this used
/// to write config.yaml, soul, memory and notes but no binding. So every bot it "created" existed on
/// disk and in no list the owner could see: seventeen successes and an unchanged bot list. A binding
/// alone is not enough either: `bot_admin::create` also makes the home's directories and writes the
/// model into the driver's own config, so a bot with only a file would be listed and then fail its
/// first turn. The shared `bot_admin::write_binding_and_prepare` is that whole step, and the skills
/// a bot of this host gets are written beside it.
///
/// The driver is `bot_admin::default_harness`, the same choice a create makes when nothing names one:
/// the first driver installed, else the table's default, because an import must land its bots on a
/// host whose CLI is installed tomorrow. No model and no persona: the driver decides the model, and
/// the bot's instructions are the `SOUL.md` this import already wrote — a one-line description copied
/// into `persona` would be read to the bot as instructions.
///
/// Only a bot in this host's own `bots/` is set up. On an engine host the import writes the engine's
/// `profiles/`, and a harness binding there would list one bot twice and route its turns to a child
/// the engine does not own.
fn land_created_bot(st: &AppState, bot: &str) -> Result<(), String> {
    if !host_owns_bots(st) {
        return Ok(());
    }
    let file = Binding {
        harness: crate::bot_admin::default_harness(std::env::var_os("PATH").as_deref()).to_string(),
        model: None,
        persona: None,
        effort: None,
        aux_model: None,
    };
    crate::bot_admin::write_binding_and_prepare(&st.home, bot, &file)
        .map_err(|error| error.detail)?;
    // Best effort, like a create: a skill that cannot be written must not undo a bot that arrived
    // with all of its own words.
    let results = crate::skills::install_for_bot(
        &st.home,
        bot,
        crate::skills::host_os(),
        &crate::skills::Endpoints::from_process_env(&st.home),
    );
    for result in &results {
        if let crate::skills::Outcome::Failed(reason) = &result.outcome {
            eprintln!(
                "skills: {} could not be written for imported bot {bot}: {reason}",
                result.name
            );
        }
    }
    Ok(())
}

fn read_text(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_default()
}

/// `name:` / `description:` out of a profile's config.yaml without pulling in a YAML writer.
fn config_fields(dir: &Path) -> (Option<String>, Option<String>) {
    let text = read_text(dir, "config.yaml");
    let doc: serde_yaml_ng::Value = serde_yaml_ng::from_str(&text).unwrap_or(serde_yaml_ng::Value::Null);
    let get = |key: &str| {
        doc.get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    };
    let profile = doc.get("profile");
    (
        get("name").or_else(|| {
            profile.and_then(|p| p.get("name")).and_then(|v| v.as_str()).map(|s| s.to_string())
        }),
        get("description").or_else(|| {
            profile.and_then(|p| p.get("description")).and_then(|v| v.as_str()).map(|s| s.to_string())
        }),
    )
}

async fn routines_for(st: &AppState, profile: &str) -> Vec<Value> {
    let Ok(result) = rpc(
        &st.engine_ws,
        st.engine_token(),
        "cron.manage",
        json!({"action": "list", "profile": profile, "include_disabled": true}),
    )
    .await
    else {
        return vec![];
    };
    result
        .get("jobs")
        .and_then(|j| j.as_array())
        .map(|jobs| {
            jobs.iter()
                .map(|j| {
                    json!({
                        "name": j.get("name"),
                        "schedule": j.get("schedule"),
                        "prompt": j.get("prompt"),
                        "paused": j.get("state").and_then(|s| s.as_str()) == Some("paused")
                            || j.get("enabled").and_then(|e| e.as_bool()) == Some(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub async fn export(State(st): State<Arc<AppState>>, headers: HeaderMap) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    Ok(Json(document(&st).await))
}

/// The document itself, without the HTTP wrapper: `/v1/backup.zip` ships exactly this, so the two
/// routes can never drift into two different ideas of what a backup is.
pub(crate) async fn document(st: &AppState) -> Value {
    let root = profiles_root(st);
    let mut bots: Vec<Value> = Vec::new();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
        .unwrap_or_default();
    dirs.sort();

    for dir in dirs {
        let Some(profile) = dir.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
        if !valid_profile(&profile) || profile.starts_with('.') {
            continue;
        }
        let (name, description) = config_fields(&dir);
        bots.push(json!({
            "profile": profile,
            "name": name.unwrap_or_else(|| profile.clone()),
            "description": description,
            "soul": read_text(&dir, "SOUL.md"),
            "memory": {
                "memory": read_text(&dir, "memories/MEMORY.md"),
                "user": read_text(&dir, "memories/USER.md"),
            },
            "notes": read_text(&dir, "NOTES.md"),
            "categories": [],
            "routines": routines_for(st, &profile).await,
        }));
    }

    let host = std::process::Command::new("hostname")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "dune".to_string());

    json!({
        "version": VERSION,
        "kind": "dune-bot-backup",
        "exported_at": now_iso(),
        "host": host,
        "bots": bots,
        "categories": [],
    })
}

pub(crate) fn now_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    iso_at(secs)
}

/// Epoch seconds → `YYYY-MM-DDTHH:MM:SSZ`. Shared because the app decodes several timestamps with
/// `.iso8601`: an epoch float there fails the whole document, not just the field.
pub(crate) fn iso_at(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
}

fn write_if_missing(dir: &Path, relative: &str, text: &str, overwrite: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    let path = dir.join(relative);
    let existing = std::fs::read_to_string(&path).ok();
    match existing.as_deref() {
        // Identical content is not a write: restoring the document you just exported must report
        // "skipped", not rewrite every file and claim it changed something.
        Some(current) if current == text => return false,
        Some(current) if !overwrite && !current.trim().is_empty() => {
            return false; // never clobber accumulated content
        }
        _ => {}
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&path, text).is_ok()
}

/// The backup kinds this host reads. Checked by shape rather than by one product's name: the fork
/// this product grew from writes the identical document, and its owner should be able to move their
/// bots over without hand-editing a file. Everything else is refused by name — a guess at an unknown
/// layout is how a user ends up with a bot that looks imported and is empty.
const KIND_SUFFIX: &str = "-bot-backup";

fn accepted_kind(document: &Value) -> Option<&str> {
    let kind = document.get("kind").and_then(|k| k.as_str())?;
    let family = kind.strip_suffix(KIND_SUFFIX)?;
    let well_formed = !family.is_empty()
        && family
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    well_formed.then_some(kind)
}

pub async fn restore(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(document): Json<Value>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if accepted_kind(&document).is_none() {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "that is not a bot backup this host can read",
        ));
    }
    let Some(bots) = document.get("bots").and_then(|b| b.as_array()) else {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "the document has no bots"));
    };

    let root = profiles_root(&st);
    let mut created: Vec<Value> = Vec::new();
    let mut updated: Vec<Value> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    let mut routines_added = 0usize;

    for bot in bots {
        let profile = bot.get("profile").and_then(|p| p.as_str()).unwrap_or("").to_string();
        if !valid_profile(&profile) {
            skipped.push(json!({"profile": profile, "reason": "not a valid bot name"}));
            continue;
        }
        let dir = root.join(&profile);
        let is_new = !dir.join("config.yaml").exists();

        if is_new {
            if std::fs::create_dir_all(&dir).is_err() {
                skipped.push(json!({"profile": profile, "reason": "could not create the directory"}));
                continue;
            }
            // A bot the owner cannot see is not restored: the binding and the home a turn needs are
            // written before the documents, exactly as the file import does, and a failure here
            // takes the half-made directory with it.
            if let Err(reason) = land_created_bot(&st, &profile) {
                let _ = std::fs::remove_dir_all(&dir);
                skipped.push(json!({"profile": profile, "reason": reason}));
                continue;
            }
            let name = bot.get("name").and_then(|n| n.as_str()).unwrap_or(&profile).to_string();
            let mut cfg = Map::new();
            cfg.insert("name".into(), json!(name));
            if let Some(description) = bot.get("description").and_then(|d| d.as_str()) {
                if !description.trim().is_empty() {
                    cfg.insert("description".into(), json!(description));
                }
            }
            let rendered = serde_yaml_ng::to_string(&Value::Object(cfg)).unwrap_or_default();
            let _ = std::fs::write(dir.join("config.yaml"), rendered);
            write_if_missing(&dir, "SOUL.md", bot.get("soul").and_then(|s| s.as_str()).unwrap_or(""), true);
            created.push(json!({"profile": profile, "by": "backup"}));
        } else {
            let mut wrote: Vec<String> = Vec::new();
            if write_if_missing(&dir, "SOUL.md", bot.get("soul").and_then(|s| s.as_str()).unwrap_or(""), true) {
                wrote.push("SOUL.md".into());
            }
            if write_if_missing(&dir, "NOTES.md", bot.get("notes").and_then(|n| n.as_str()).unwrap_or(""), false) {
                wrote.push("NOTES.md".into());
            }
            let memory = bot.get("memory").cloned().unwrap_or(Value::Null);
            if write_if_missing(&dir, "memories/MEMORY.md",
                                memory.get("memory").and_then(|m| m.as_str()).unwrap_or(""), false) {
                wrote.push("memories/MEMORY.md".into());
            }
            if write_if_missing(&dir, "memories/USER.md",
                                memory.get("user").and_then(|m| m.as_str()).unwrap_or(""), false) {
                wrote.push("memories/USER.md".into());
            }
            if wrote.is_empty() {
                skipped.push(json!({"profile": profile, "reason": "already up to date"}));
            } else {
                updated.push(json!({"profile": profile, "wrote": wrote}));
            }
        }

        // Schedules: additive, and only for bots the document carries them for.
        if let Some(routines) = bot.get("routines").and_then(|r| r.as_array()) {
            for routine in routines {
                let schedule = routine.get("schedule").and_then(|s| s.as_str()).unwrap_or("");
                if schedule.is_empty() {
                    continue;
                }
                let params = json!({
                    "action": "add",
                    "name": routine.get("name").and_then(|n| n.as_str()).unwrap_or(schedule),
                    "schedule": schedule,
                    "prompt": routine.get("prompt").and_then(|p| p.as_str()).unwrap_or(""),
                    "profile": profile,
                });
                if let Ok(result) = rpc(&st.engine_ws, st.engine_token(), "cron.manage", params).await {
                    if result.get("success").and_then(|s| s.as_bool()) != Some(false) {
                        routines_added += 1;
                    }
                }
            }
        }
    }

    Ok(Json(json!({
        "created": created,
        "updated": updated,
        "skipped": skipped,
        "routines_added": routines_added,
        // The engine's scheduler reads routines at boot, so a freshly written job is real after a
        // restart. Saying so is better than implying it is already running.
        "restart_required": routines_added > 0,
    })))
}

// --------------------------------------------------------------------------------------------- //
// POST /v1/backup/import — the file itself (a .zip or a bare .json), not a JSON envelope.        //
//                                                                                                //
// Mirrors bot_backup.py::import_upload + load_backup + load_document + import_backup: mode=merge //
// by default, `dry_run` plans without writing, the import is additive, and the refusals are the  //
// bridge's own: 422 for an empty file or a file that is not a Dune backup, 413 past 8 MiB.     //
// --------------------------------------------------------------------------------------------- //

/// One file has to stay openable in a text editor (`MAX_BACKUP_BYTES` in bot_backup.py).
const MAX_BACKUP_BYTES: usize = 8 * 1024 * 1024;

/// The import format version this host reads (`BACKUP_VERSION` in bot_backup.py; also served by
/// `/v1/backup/import-prompt`, which is compiled from the same constant the bridge serves).
const IMPORT_VERSION: i64 = 2;

#[derive(Deserialize)]
pub struct ImportQuery {
    /// merge (default) | overwrite | copy — chosen by the owner, never guessed.
    #[serde(default)]
    pub mode: Option<String>,
    /// 0/1; anything but 0 plans the import without writing.
    #[serde(default)]
    pub dry_run: Option<i64>,
}

fn is_backup_version_ok(document: &Value) -> Result<(), Fail> {
    let version = document.get("version");
    let Some(version) = version else { return Ok(()) };
    let Some(version) = version.as_i64() else {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "backup version is not a number"));
    };
    if version > IMPORT_VERSION {
        return Err(bad(
            StatusCode::CONFLICT,
            format!("this backup is version {version}; this bridge reads {IMPORT_VERSION}"),
        ));
    }
    Ok(())
}

/// The envelope check every path goes through before a single file is touched. Guessing at another
/// product's export is how a user ends up with a bot that looks imported and is empty.
fn check_envelope(document: Value) -> Result<Value, Fail> {
    if !document.is_object() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "a backup is a JSON object"));
    }
    if accepted_kind(&document).is_none() {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "this is not a bot backup (kind must end in '-bot-backup'); an unknown layout is \
             refused rather than guessed at, because a guess would leave you with empty bots",
        ));
    }
    is_backup_version_ok(&document)?;
    Ok(document)
}

/// A backup from bytes: a .zip we (or Python) wrote, or the bare .json written before zips existed.
fn load_backup(data: &[u8]) -> Result<(Value, std::collections::HashMap<String, Vec<u8>>), Fail> {
    let mut icons = std::collections::HashMap::new();
    if data.starts_with(b"PK") {
        let entries = crate::parity_gaps::read_zip(data)
            .map_err(|e| bad(StatusCode::UNPROCESSABLE_ENTITY, e))?;
        let mut document_raw: Option<Vec<u8>> = None;
        for (name, bytes) in entries {
            if name == "backup.json" {
                document_raw = Some(bytes);
            } else if let Some(stem) = crate::parity_gaps::icon_key(&name) {
                icons.insert(stem, bytes);
            }
        }
        let Some(raw) = document_raw else {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                "this zip has no backup.json — it is not a Dunebot bot backup",
            ));
        };
        let document: Value = serde_json::from_slice(&raw)
            .map_err(|_| bad(StatusCode::UNPROCESSABLE_ENTITY, "backup.json inside the zip is not JSON"))?;
        Ok((check_envelope(document)?, icons))
    } else {
        let document: Value = serde_json::from_slice(data)
            .map_err(|_| bad(StatusCode::UNPROCESSABLE_ENTITY, "that file is not JSON"))?;
        Ok((check_envelope(document)?, icons))
    }
}

/// Publish one document in a single step: a reader never sees half a soul. Temp file 0600, rename.
fn atomic_write(dir: &Path, relative: &str, text: &str) {
    let path = dir.join(relative);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = dir.join(format!(
        ".{}.{}.tmp",
        crate::auth::random_token(6),
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
    ));
    if std::fs::write(&tmp, text).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// One document as the agent reads it — but a symlink is refused, not followed: the agent can write
/// inside its own profile, so a link named `SOUL.md` must not hand the import a host file.
fn read_existing(dir: &Path, relative: &str) -> String {
    let path = dir.join(relative);
    let Ok(meta) = std::fs::symlink_metadata(&path) else { return String::new() };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return String::new();
    }
    std::fs::read_to_string(&path).unwrap_or_default()
}

/// A description is one line of prose, never YAML structure: it is interpolated into config.yaml,
/// so a newline must not be able to open new keys.
fn one_line(value: Option<&str>, limit: usize) -> String {
    let text = value.unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    text.chars().take(limit).collect()
}

/// The (name, schedule) pairs this profile's scheduler already holds — the import's de-duplicate
/// set, standing in for the backup ids the engine does not keep.
async fn known_jobs(st: &AppState, profile: &str) -> std::collections::HashSet<(String, String)> {
    let Ok(result) = rpc(
        &st.engine_ws,
        st.engine_token(),
        "cron.manage",
        json!({"action": "list", "profile": profile, "include_disabled": true}),
    )
    .await
    else {
        return Default::default();
    };
    let Some(jobs) = result.get("jobs").and_then(|j| j.as_array()) else {
        return Default::default();
    };
    jobs.iter()
        .map(|job| {
            let schedule = match job.get("schedule") {
                Some(Value::String(s)) => s.clone(),
                Some(other) => serde_json::to_string(other).unwrap_or_default(),
                None => String::new(),
            };
            (
                job.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string(),
                schedule,
            )
        })
        .collect()
}

/// A category by name, created when this host does not have it.
///
/// The name is the identity now (`categories.rs`): the old document's ids were host-local, and a
/// backup's ids mean nothing on the host restoring it, while a name is what a person recognises.
fn ensure_category(st: &AppState, name: &str) -> String {
    let cleaned: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned: String = cleaned.chars().take(crate::categories::MAX_NAME_CHARS).collect();
    if cleaned.is_empty() {
        return String::new();
    }
    // `create` answers the whole document; the stored spelling wins so "Work" and "work" stay one
    // group even if this host already had it under another case.
    match crate::categories::create(&st.home, &cleaned) {
        Ok(document) => document
            .categories
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(&cleaned))
            .map(|c| c.name.clone())
            .unwrap_or(cleaned),
        Err(refusal) if refusal.code == "duplicate_name" => crate::categories::read(&st.home)
            .ok()
            .and_then(|doc| {
                doc.categories
                    .iter()
                    .find(|c| c.name.eq_ignore_ascii_case(&cleaned))
                    .map(|c| c.name.clone())
            })
            .unwrap_or(cleaned),
        Err(_) => String::new(),
    }
}

/// Bring a backup's bots onto this host — `import_backup` in bot_backup.py, minus the parts this
/// stack does differently (routines go through the engine's `cron.manage`, not a jobs.json file).
pub(crate) async fn import_backup(
    st: &AppState,
    document: Value,
    icons: std::collections::HashMap<String, Vec<u8>>,
    mode: &str,
    dry_run: bool,
) -> Result<Value, Fail> {
    if !matches!(mode, "merge" | "overwrite" | "copy") {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, format!("unknown mode '{mode}'")));
    }
    is_backup_version_ok(&document)?;
    let bots = document
        .get("bots")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let Some(bots) = bots.as_array() else {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "bots must be a list"));
    };

    let root = profiles_root(st);
    let mut created: Vec<Value> = Vec::new();
    let mut updated: Vec<Value> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    let mut written_docs: Vec<String> = Vec::new();
    let mut routines_added = 0usize;
    let mut icons_written: Vec<String> = Vec::new();
    let mut restart_required = false;

    // Groups first, so a bot's category id has somewhere to point. Ids are matched by name.
    let mut local_by_id: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    if let Some(categories) = document.get("categories").and_then(|c| c.as_array()) {
        for category in categories {
            if !category.is_object() {
                continue;
            }
            let name = category.get("name").and_then(|n| n.as_str()).unwrap_or("").trim();
            if name.is_empty() {
                continue;
            }
            let local = if dry_run { String::new() } else { ensure_category(st, name) };
            if !local.is_empty() {
                let backup_id = category.get("id").and_then(|i| i.as_str()).unwrap_or("").to_string();
                local_by_id.insert(backup_id, local);
            }
        }
    }

    for entry in bots {
        if !entry.is_object() {
            skipped.push(json!({"profile": null, "reason": "not an object"}));
            continue;
        }
        let wanted = entry.get("profile").and_then(|p| p.as_str()).unwrap_or("").trim().to_string();
        if !valid_profile(&wanted) {
            skipped.push(json!({"profile": wanted, "reason": "invalid profile name"}));
            continue;
        }
        let existing = root.join(&wanted).is_dir();
        let target = if existing && mode == "copy" {
            // Never touch an existing bot: it lands beside it as `name-2`.
            let mut candidate = String::new();
            for index in 2..100 {
                let name = format!("{wanted}-{index}");
                if !root.join(&name).exists() {
                    candidate = name;
                    break;
                }
            }
            if candidate.is_empty() {
                skipped.push(json!({"profile": wanted, "reason": format!("too many copies of {wanted}")}));
                continue;
            }
            candidate
        } else {
            wanted.clone()
        };
        let directory = root.join(&target);
        let creating = !directory.is_dir();

        if !dry_run && creating {
            // Make a bot that is not on this host yet. `land_created_bot` writes what makes it a bot
            // the roster lists and a turn can run — the binding, the home's directories, the model,
            // the skills — before the documents, so a bot that cannot be made takes its half-made
            // directory with it rather than leaving a name the next import would call "existing".
            if let Err(reason) = land_created_bot(st, &target) {
                let _ = std::fs::remove_dir_all(&directory);
                skipped.push(json!({"profile": target, "reason": reason}));
                continue;
            }
            let name = entry.get("name").and_then(|n| n.as_str()).unwrap_or(&target);
            let mut cfg = serde_json::Map::new();
            cfg.insert("name".into(), json!(name));
            let description = one_line(entry.get("description").and_then(|d| d.as_str()), 200);
            if !description.is_empty() {
                cfg.insert("description".into(), json!(description));
            }
            let rendered = serde_yaml_ng::to_string(&Value::Object(cfg)).unwrap_or_default();
            atomic_write(&directory, "config.yaml", &rendered);
            let soul = entry.get("soul").and_then(|s| s.as_str()).unwrap_or("");
            if !soul.is_empty() {
                atomic_write(&directory, "SOUL.md", soul);
            }
        }
        if creating {
            let mut row = json!({"profile": target, "by": "files"});
            if target != wanted {
                row["from"] = json!(wanted);
            }
            created.push(row);
        }

        let mut wrote: Vec<String> = Vec::new();
        let memory = entry.get("memory").cloned().unwrap_or(Value::Null);
        let candidates = [
            ("SOUL.md", entry.get("soul").and_then(|s| s.as_str())),
            ("memories/MEMORY.md", memory.get("memory").and_then(|m| m.as_str())),
            ("memories/USER.md", memory.get("user").and_then(|m| m.as_str())),
            ("NOTES.md", entry.get("notes").and_then(|n| n.as_str())),
        ];
        for (relative, text) in candidates {
            let Some(text) = text else { continue };
            if text.trim().is_empty() {
                continue; // an empty string is "unknown", never an instruction to erase
            }
            let here = if creating || dry_run { String::new() } else { read_existing(&directory, relative) };
            if !here.trim().is_empty() && mode != "overwrite" {
                continue;
            }
            if !dry_run {
                atomic_write(&directory, relative, text);
            }
            wrote.push(relative.to_string());
        }
        if !wrote.is_empty() {
            written_docs.extend(wrote.iter().map(|name| format!("{target}/{name}")));
            if !creating {
                updated.push(json!({"profile": target, "wrote": wrote}));
            }
        }

        // Schedules: additive, and only for bots the document carries them for. The bridge writes
        // cron/jobs.json keyed by the backup's own id, so an import twice is not a duplicate; the
        // engine mints its own ids, so the closest safe rule is name + schedule.
        let mut added = 0usize;
        let routines = entry.get("routines").cloned().unwrap_or_else(|| json!([]));
        if let Some(routines) = routines.as_array() {
            // Routines are the engine's `cron.manage`. A direct host has no engine to add one to
            // (its own `routines.json` is a different store this import does not write), so the
            // preview must not promise a job — and a restart for it — that the real import cannot
            // land, and the real import must not report one either.
            let engine = !host_owns_bots(st);
            if dry_run {
                if engine {
                    // Asked what the engine already knows, so a re-import previews as "nothing
                    // new", which is what the real import then does.
                    let known = known_jobs(st, &target).await;
                    added = routines
                        .iter()
                        .filter(|routine| {
                            let schedule = routine.get("schedule").and_then(|s| s.as_str()).unwrap_or("");
                            let name = routine.get("name").and_then(|n| n.as_str()).unwrap_or(schedule);
                            !schedule.is_empty()
                                && !known.contains(&(name.to_string(), schedule.to_string()))
                        })
                        .count();
                }
            } else if engine {
                let known = known_jobs(st, &target).await;
                for routine in routines {
                    let schedule = routine.get("schedule").and_then(|s| s.as_str()).unwrap_or("");
                    if schedule.is_empty() {
                        continue;
                    }
                    let name = routine.get("name").and_then(|n| n.as_str()).unwrap_or(schedule);
                    if known.contains(&(name.to_string(), schedule.to_string())) {
                        continue;
                    }
                    let params = json!({
                        "action": "add",
                        "name": name,
                        "schedule": schedule,
                        "prompt": routine.get("prompt").and_then(|p| p.as_str()).unwrap_or(""),
                        "profile": target,
                    });
                    if let Ok(result) = crate::engine_client::rpc(
                        &st.engine_ws,
                        st.engine_token(),
                        "cron.manage",
                        params,
                    )
                    .await
                    {
                        if result.get("success").and_then(|s| s.as_bool()) != Some(false) {
                            added += 1;
                        }
                    }
                }
            }
        }
        if added > 0 {
            routines_added += added;
            restart_required = true;
        }

        let icon = icons.get(&wanted).or_else(|| icons.get(&target)).cloned();
        if let Some(bytes) = icon {
            if !dry_run {
                let dir = crate::parity_gaps::icon_dir(st);
                let path = dir.join(format!("{target}.png"));
                if crate::parity_gaps::write_private_atomic(&dir, &path, &bytes).is_err() {
                    skipped.push(json!({"profile": target, "reason": "icon could not be written"}));
                }
            }
            icons_written.push(target.clone());
        }

        let enabled = entry.get("enabled");
        if enabled.and_then(|e| e.as_bool()) == Some(false) && !dry_run {
            let mut doc = st.store.doc_or("bots_disabled", json!({"disabled": []}));
            if let Some(arr) = doc["disabled"].as_array_mut() {
                if !arr.iter().any(|v| v.as_str() == Some(target.as_str())) {
                    arr.push(json!(target));
                }
            }
            st.store.set_doc("bots_disabled", &doc);
        }

        let wanted_categories: Vec<String> = entry
            .get("categories")
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| c.as_str())
                    .filter(|c| !c.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(first) = wanted_categories.first() {
            if dry_run {
                continue;
            }
            let Some(local) = local_by_id.get(first) else {
                skipped.push(json!({
                    "profile": target,
                    "reason": "the backup names a category it does not carry",
                }));
                continue;
            };
            // `local` is the category's name on this host; a failure here is reported rather than
            // swallowed, because a bot restored into no group looks like the grouping was lost.
            if let Err(refusal) = crate::categories::assign(&st.home, &target, Some(local.as_str())) {
                skipped.push(json!({"profile": target, "reason": refusal.detail}));
            }
        }
    }

    Ok(json!({
        "mode": mode,
        "dry_run": dry_run,
        "created": created,
        "updated": updated,
        "skipped": skipped,
        "documents": written_docs,
        "icons": icons_written,
        "routines_added": routines_added,
        "restart_required": restart_required,
        "restored_at": now_iso(),
    }))
}

/// `POST /v1/backup/import` — take a .zip (or the older bare .json) and bring its bots onto this
/// host. The body is the file itself, not a JSON envelope around it: the app hands over exactly
/// what it saved, and a 12 MB zip does not get base64-inflated on the way.
pub async fn import(
    State(st): State<Arc<AppState>>,
    axum::extract::Query(query): axum::extract::Query<ImportQuery>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if body.is_empty() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "an empty file is not a backup"));
    }
    if body.len() > MAX_BACKUP_BYTES {
        return Err(bad(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("this file is {} bytes; the limit is {MAX_BACKUP_BYTES}", body.len()),
        ));
    }
    let (document, icons) = load_backup(&body)?;
    let mode = query.mode.as_deref().unwrap_or("merge");
    let dry_run = query.dry_run.unwrap_or(0) != 0;
    Ok(Json(import_backup(&st, document, icons, mode, dry_run).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Query, State};
    use axum::http::HeaderMap;

    /// The local bearer `test_support::state`'s token accepts — the same one other module tests use.
    fn headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer test-local-token".parse().expect("bearer"),
        );
        headers
    }

    /// An export from another product of the same shape is the same document; both kinds land the same way.
    fn backup(bots: Value) -> Value {
        json!({"version": IMPORT_VERSION, "kind": "dune-bot-backup", "bots": bots})
    }

    /// The roster as the apps read it — `GET /v1/bots`, not a directory listing.
    async fn roster(st: &Arc<AppState>) -> Vec<String> {
        let answer = crate::bots_index::list_bots(
            State(Arc::clone(st)),
            headers(),
            Query(crate::bots_index::BotsQuery { since: None }),
        )
        .await
        .expect("the roster answers");
        answer.0["bots"]
            .as_array()
            .expect("bots array")
            .iter()
            .map(|row| row["bot"].as_str().unwrap_or("").to_string())
            .collect()
    }

    /// The fault this test exists for: the import answered "created" for every bot and wrote their
    /// files, but the roster is `binding::bound_bots` — bots with a binding file — so it listed
    /// none of them. The assertion is the route's answer, not the files the import wrote.
    #[tokio::test]
    async fn an_imported_bot_is_in_the_roster_and_can_start_a_turn() {
        let dir = crate::test_support::scratch("import-roster");
        let st = Arc::new(crate::test_support::state(&dir));
        let document = backup(json!([{
            "profile": "imported-one",
            "name": "Imported One",
            "description": "the first bot off the old host",
            "soul": "You are Imported One. Be brief.",
            "memory": {"memory": "remembered", "user": "the owner"},
            "notes": "a note",
        }]));

        let preview = import_backup(&st, document.clone(), Default::default(), "merge", true)
            .await
            .expect("a preview answers");
        let created = preview["created"].as_array().expect("created array");
        assert_eq!(created.len(), 1, "the preview lists the bot it would create: {preview}");
        assert_eq!(created[0]["profile"], "imported-one");
        assert_eq!(
            preview["restart_required"],
            json!(false),
            "a bot the roster reads from disk needs no restart: {preview}"
        );
        assert!(roster(&st).await.is_empty(), "a preview writes nothing");

        let answer = import_backup(&st, document, Default::default(), "merge", false)
            .await
            .expect("the import answers");
        assert_eq!(answer["created"].as_array().expect("created").len(), 1, "{answer}");
        assert_eq!(
            answer["restart_required"],
            json!(false),
            "no engine landed a schedule, so nothing needs a restart: {answer}"
        );

        // The assertion that failed on the direct host.
        assert_eq!(
            roster(&st).await,
            vec!["imported-one".to_string()],
            "a bot reported created must be a bot `GET /v1/bots` lists"
        );

        // Listed is not enough: a turn must be able to start, which is what `prepare` makes and
        // what `bot_admin::create` would have done for a bot made by hand.
        let bound = binding::load(&st.home, "imported-one").expect("the imported bot is bound");
        assert!(
            crate::harness::drivers::find(&bound.binding.harness).is_some(),
            "the binding names a driver this host knows: {}",
            bound.binding.harness
        );
        assert!(bound.workspace.is_dir(), "the workspace a turn needs exists");
        bound.prepare().expect("a turn could start");
        assert_eq!(
            std::fs::read_to_string(st.home.join("bots/imported-one/SOUL.md")).unwrap_or_default(),
            "You are Imported One. Be brief.",
            "the imported soul is the bot's own, not this host's default"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A bot that already exists keeps its own binding in every mode: the import may add documents,
    /// but the harness, model and persona the owner chose are not its to replace.
    #[tokio::test]
    async fn a_merge_import_leaves_an_existing_bots_binding_alone() {
        let dir = crate::test_support::scratch("import-merge");
        let st = Arc::new(crate::test_support::state(&dir));
        let harness = dir.join("bots/aria/harness");
        std::fs::create_dir_all(&harness).expect("the existing bot's home");
        let original = "{\n  \"harness\": \"omp\",\n  \"persona\": \"the words the owner gave this bot\"\n}\n";
        std::fs::write(harness.join(binding::BINDING_FILE), original).expect("binding");

        let document = backup(json!([{"profile": "aria", "soul": "a soul from the file"}]));
        let answer = import_backup(&st, document, Default::default(), "merge", false)
            .await
            .expect("merge answers");
        assert!(
            answer["created"].as_array().expect("created").is_empty(),
            "a bot that exists is not created again: {answer}"
        );
        assert_eq!(answer["updated"][0]["profile"], "aria", "{answer}");

        assert_eq!(
            std::fs::read_to_string(harness.join(binding::BINDING_FILE)).expect("binding"),
            original,
            "a merge import rewrote the binding of a bot that already existed"
        );
        assert_eq!(roster(&st).await, vec!["aria".to_string()]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
