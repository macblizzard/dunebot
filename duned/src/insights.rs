//! Host insights for the More hub: status, tasks, and the artifacts bots produced.
//!
//! All three are small documents/reads on the host's own state, so a phone and a Mac see the same
//! lists. Tasks are a `documents` JSON document; artifacts are a shallow scan of each bot's
//! workspace; status is the daemon's version, bot/routine counts and the newest audit records.

use crate::routes::{require_device, AppState};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

type Fail = (StatusCode, Json<Value>);

fn bad(code: StatusCode, message: &str) -> Fail {
    (code, Json(json!({"detail": message})))
}

const TASKS_KEY: &str = "tasks";

fn tasks(st: &AppState) -> Vec<Value> {
    st.store
        .doc_or(TASKS_KEY, json!({ "tasks": [] }))
        .get("tasks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn save_tasks(st: &AppState, list: Vec<Value>) {
    st.store.set_doc(TASKS_KEY, &json!({ "tasks": list }));
}

/// `GET /v1/tasks` — the shared to-do list.
pub async fn tasks_list(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    Ok(Json(json!({ "tasks": tasks(&st) })))
}

/// `POST /v1/tasks` — `{ "title": "…", "bot": "optional" }`.
pub async fn task_add(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let value: Value = serde_json::from_slice(&body).map_err(|_| bad(StatusCode::UNPROCESSABLE_ENTITY, "body must be a JSON object"))?;
    let title = value.get("title").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if title.is_empty() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "title is required"));
    }
    let mut list = tasks(&st);
    let id = format!("task-{}", crate::auth::random_token(10));
    let now = UNIX_EPOCH.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    let task = json!({
        "id": id,
        "title": title.chars().take(240).collect::<String>(),
        "done": false,
        "bot": value.get("bot").and_then(Value::as_str).filter(|b| !b.is_empty()),
        "created_at": now,
    });
    list.push(task.clone());
    save_tasks(&st, list);
    Ok(Json(json!({ "task": task })))
}

/// `PATCH /v1/tasks/{id}` — flip `done`, or rename.
pub async fn task_update(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let value: Value = serde_json::from_slice(&body).map_err(|_| bad(StatusCode::UNPROCESSABLE_ENTITY, "body must be a JSON object"))?;
    let mut list = tasks(&st);
    let Some(task) = list.iter_mut().find(|t| t.get("id").and_then(Value::as_str) == Some(id.as_str())) else {
        return Err(bad(StatusCode::NOT_FOUND, "no such task"));
    };
    if let Some(done) = value.get("done").and_then(Value::as_bool) {
        task["done"] = json!(done);
    }
    if let Some(title) = value.get("title").and_then(Value::as_str) {
        let title = title.trim();
        if !title.is_empty() {
            task["title"] = json!(title.chars().take(240).collect::<String>());
        }
    }
    let updated = task.clone();
    save_tasks(&st, list);
    Ok(Json(json!({ "task": updated })))
}

/// `DELETE /v1/tasks/{id}`.
pub async fn task_delete(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let mut list = tasks(&st);
    let before = list.len();
    list.retain(|t| t.get("id").and_then(Value::as_str) != Some(id.as_str()));
    if list.len() == before {
        return Err(bad(StatusCode::NOT_FOUND, "no such task"));
    }
    save_tasks(&st, list.clone());
    Ok(Json(json!({ "tasks": list })))
}

fn walk(dir: &FsPath, base: &FsPath, bot: &str, depth: usize, out: &mut Vec<Value>) {
    if depth > 3 || out.len() >= 150 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if out.len() >= 150 {
            return;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target" | "dist" | "build") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            walk(&path, base, bot, depth + 1, out);
            continue;
        }
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let kind = match ext.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "svg" => "image",
            "md" | "txt" | "json" | "html" | "css" | "js" | "swift" | "rs" | "py" | "csv" => "text",
            "pdf" => "pdf",
            _ => "file",
        };
        let rel = path.strip_prefix(base).unwrap_or(&path).to_string_lossy().to_string();
        let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        out.push(json!({
            "bot": bot,
            "name": name,
            "path": rel,
            "size": meta.len(),
            "modified": modified,
            "kind": kind,
        }));
    }
}

/// `GET /v1/artifacts` — files each bot's workspace holds, newest first (at most 150).
pub async fn artifacts_list(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let bots_dir = st.home.join("bots");
    let mut out: Vec<Value> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&bots_dir) {
        for entry in entries.flatten() {
            if out.len() >= 150 {
                break;
            }
            let bot_dir = entry.path();
            if !bot_dir.is_dir() {
                continue;
            }
            let bot = entry.file_name().to_string_lossy().to_string();
            for workspace in [bot_dir.join("harness/workspace"), bot_dir.join("workspace")] {
                if workspace.is_dir() {
                    walk(&workspace, &workspace, &bot, 0, &mut out);
                }
            }
        }
    }
    out.sort_by(|a, b| b["modified"].as_u64().cmp(&a["modified"].as_u64()).then_with(|| a["name"].as_str().cmp(&b["name"].as_str())));
    out.truncate(150);
    Ok(Json(json!({ "artifacts": out })))
}

/// `GET /v1/status/report` — the host's own version, roster/routine counts, and the newest audit
/// records, for the Status page. Authenticated: it names the host's activity, never a credential.
pub async fn status_report(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let bots = std::fs::read_dir(st.home.join("bots"))
        .map(|entries| entries.flatten().filter(|e| e.path().is_dir()).count())
        .unwrap_or(0);
    let routines = st.store
        .doc_or("routines", json!({ "routines": [] }))
        .get("routines")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let tasks_open = tasks(&st)
        .iter()
        .filter(|t| !t.get("done").and_then(Value::as_bool).unwrap_or(false))
        .count();
    let logs: Vec<Value> = st.audit.records().into_iter().rev().take(40).collect();
    Ok(Json(json!({
        "status": "ok",
        "protocol_version": crate::routes::PROTOCOL_VERSION,
        "version": env!("CARGO_PKG_VERSION"),
        "bots": bots,
        "routines": routines,
        "tasks_open": tasks_open,
        "logs": logs,
    })))
}
