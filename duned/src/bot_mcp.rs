//! The MCP servers a bot's turns are given, and the switch that takes one out of them.
//!
//! ```text
//! GET   /v1/bots/{bot}/mcp-servers        -> 200 {bot, servers: [{name, transport, enabled, …}], count}
//! PATCH /v1/bots/{bot}/mcp-servers/{name}  {"enabled": bool}
//!                                         -> 200 {bot, server: {…}}
//! ```
//!
//! ## Where the list lives, and why here
//!
//! ACP hands a session its MCP servers on `session/new` — an array of `McpServer` entries — and that
//! array is the **only** thing a harness child is guaranteed to read. Each driver also has a config
//! file of its own where a person can declare an MCP server by hand (`opencode.json`, `.claude.json`),
//! but the shapes differ per driver, none of them documents an `enabled` flag, and writing a guessed
//! key into a CLI's config is how a bot stops starting. So the host keeps the record it actually
//! uses, in the bot's own home:
//!
//! ```text
//! $DUNE_HOME/bots/{bot}/harness/mcp-servers.json          (0600)
//! {"servers": [
//!   {"name": "github", "transport": "http", "url": "https://…", "enabled": true},
//!   {"name": "shell",  "transport": "stdio", "command": "npx", "args": ["-y", "…"],
//!    "env": {"TOKEN": "…"}, "enabled": false}
//! ]}
//! ```
//!
//! No driver reads that filename, which is the point: it is this host's store, beside the binding,
//! and the answer to "what does this bot have" cannot disagree with what its next session is given.
//! [`session_entries`] is that same file, projected into the ACP array — one reader, so a server
//! switched off here is off in the session the next turn opens, and not merely greyed out in a pane.
//!
//! ## What "off" reaches
//!
//! ACP cannot change a live session's tools, so a switch takes effect when the bot's next session is
//! opened: immediately if nothing is warm, and on the next fresh session otherwise. That is stated in
//! the sheet and in `docs/APPS.md` rather than papered over — a toggle that claimed to reach a
//! running turn would be a lie about the protocol.

use crate::harness::binding;
use crate::routes::{require_device, AppState};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

/// The file, beside `binding.json` in the bot's harness home. Deliberately not a name any driver
/// looks for: `opencode.json` and `.claude.json` are theirs, and this one is ours.
pub const SERVERS_FILE: &str = "mcp-servers.json";
/// A server name is a key in this file and the `name` the agent sees, never a path segment on disk.
pub const MAX_NAME_CHARS: usize = 64;
/// One entry is a connection description, not a document.
pub const MAX_FILE_BYTES: u64 = 512 * 1024;

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({ "detail": msg.into() })))
}

fn servers_path(harness_home: &FsPath) -> PathBuf {
    harness_home.join(SERVERS_FILE)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The whole document, or an empty one. A missing file is not an error: a bot that has never had an
/// MCP server is `[]`, which is what the sheet's empty state is for.
fn read_document(harness_home: &FsPath) -> Result<Vec<Value>, String> {
    let path = servers_path(harness_home);
    // A ceiling before the read, not after: this file is written by the host and edited by hand, and
    // a mis-paste should be refused rather than parsed into memory.
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > MAX_FILE_BYTES {
            return Err(format!(
                "{SERVERS_FILE} is {} bytes; it is one entry per server, never a document",
                meta.len()
            ));
        }
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{SERVERS_FILE} could not be read: {e}")),
    };
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|e| format!("{SERVERS_FILE} is not JSON: {e}"))?;
    let servers = parsed.get("servers").and_then(Value::as_array).cloned();
    match servers {
        Some(servers) => Ok(servers),
        // A file this host cannot read is reported, not silently emptied: the sheet would otherwise
        // say "no MCP servers" over a file that has them.
        None => Err(format!("{SERVERS_FILE} has no `servers` array")),
    }
}

/// Write the document back atomically and privately: a half-written file would lose every entry.
fn write_document(harness_home: &FsPath, servers: &[Value]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    std::fs::create_dir_all(harness_home).map_err(|e| format!("could not make the bot's home: {e}"))?;
    let path = servers_path(harness_home);
    let temporary = path.with_extension("json.writing");
    let body = json!({ "servers": servers }).to_string();
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)
            .map_err(|e| format!("could not write {SERVERS_FILE}: {e}"))?;
        file.write_all(body.as_bytes())
            .map_err(|e| format!("could not write {SERVERS_FILE}: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("could not write {SERVERS_FILE}: {e}"))?;
    }
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("could not set {SERVERS_FILE}'s mode: {e}"))?;
    std::fs::rename(&temporary, &path).map_err(|e| format!("could not replace {SERVERS_FILE}: {e}"))
}

/// One row for the app: the name, how it connects, whether it is on, and where it points.
///
/// Deliberately no `env` and no headers: those carry credentials, and a list never needs them. The
/// sheet prints `transport` and `url`, which is what identifies a server to its owner.
fn row(server: &Value) -> Value {
    let transport = server
        .get("transport")
        .and_then(Value::as_str)
        .unwrap_or("stdio");
    let mut row = json!({
        "name": server.get("name").and_then(Value::as_str).unwrap_or(""),
        "transport": transport,
        "enabled": server.get("enabled").and_then(Value::as_bool).unwrap_or(true),
    });
    if let Some(url) = server.get("url").and_then(Value::as_str) {
        row["url"] = json!(url);
    }
    if let Some(command) = server.get("command").and_then(Value::as_str) {
        row["command"] = json!(command);
    }
    row
}

/// `GET /v1/bots/{bot}/mcp-servers` — every server this bot's next session is given, on or off.
///
/// A host-served bot's MCP servers are this host's record (see the module note); an engine bot's are
/// its profile's config, and `profiles.describe` is that bot's route. A bot with no binding is 404,
/// exactly as `/skills` answers: the two panes ask about the same bot.
pub async fn list(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_bot(&st, &bot)?;
    let home = binding::harness_home(&st.home, &bot);
    let servers = read_document(&home)
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .iter()
        .map(row)
        .collect::<Vec<Value>>();
    let count = servers.len();
    Ok(Json(json!({ "bot": bot, "servers": servers, "count": count })))
}

#[derive(Deserialize)]
pub struct ServerEnabled {
    pub enabled: bool,
}

/// `PATCH /v1/bots/{bot}/mcp-servers/{name}` — take one server out of the bot's sessions, or put it
/// back. Idempotent, and the row it answers is the one it wrote, read back from the file.
pub async fn set_enabled(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((bot, name)): Path<(String, String)>,
    Json(body): Json<ServerEnabled>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_bot(&st, &bot)?;
    if !valid_name(&name) {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("`{name}` is not an MCP server name"),
        ));
    }
    let home = binding::harness_home(&st.home, &bot);
    let mut servers = read_document(&home).map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let Some(index) = servers
        .iter()
        .position(|server| server.get("name").and_then(Value::as_str) == Some(name.as_str()))
    else {
        return Err(bad(
            StatusCode::NOT_FOUND,
            format!("there is no MCP server called `{name}` for {bot}"),
        ));
    };
    servers[index]["enabled"] = json!(body.enabled);
    let written = servers[index].clone();
    write_document(&home, &servers).map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({ "bot": bot, "server": row(&written) })))
}

/// The servers a **session** is given: only the ones that are on, in the ACP `McpServer` shape.
///
/// This is the one reader the turn path uses (`harness/mod.rs`, `harness/prewarm.rs`), so "off" in the
/// sheet and "off" in the session cannot drift apart. An entry that cannot be expressed — no name, an
/// http server with no url, a stdio server with no command — is skipped rather than sent as a broken
/// entry: a session that fails to open over one malformed row would take the bot down with it.
pub fn session_entries(harness_home: &FsPath) -> Vec<Value> {
    let Ok(servers) = read_document(harness_home) else {
        // An unreadable store must not stop a turn: the bot runs with the host's own tools, and the
        // sheet's route is where the problem is reported.
        return Vec::new();
    };
    servers.iter().filter_map(session_entry).collect()
}

fn session_entry(server: &Value) -> Option<Value> {
    if server.get("enabled").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let name = server.get("name").and_then(Value::as_str).filter(|n| !n.is_empty())?;
    let transport = server
        .get("transport")
        .and_then(Value::as_str)
        .unwrap_or("stdio");
    match transport {
        "http" | "sse" => {
            let url = server.get("url").and_then(Value::as_str).filter(|u| !u.is_empty())?;
            let mut entry = json!({ "type": "http", "name": name, "url": url });
            if let Some(headers) = server.get("headers").and_then(Value::as_object) {
                let list: Vec<Value> = headers
                    .iter()
                    .filter_map(|(key, value)| {
                        value.as_str().map(|value| json!({ "name": key, "value": value }))
                    })
                    .collect();
                if !list.is_empty() {
                    entry["headers"] = json!(list);
                }
            }
            Some(entry)
        }
        _ => {
            let command = server
                .get("command")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty())?;
            let mut entry = json!({ "type": "stdio", "name": name, "command": command });
            if let Some(args) = server.get("args").and_then(Value::as_array) {
                entry["args"] = json!(args
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<&str>>());
            }
            if let Some(env) = server.get("env").and_then(Value::as_object) {
                let list: Vec<Value> = env
                    .iter()
                    .filter_map(|(key, value)| {
                        value.as_str().map(|value| json!({ "name": key, "value": value }))
                    })
                    .collect();
                if !list.is_empty() {
                    entry["env"] = json!(list);
                }
            }
            Some(entry)
        }
    }
}

/// A bot with no binding is not this route's to serve: its MCP servers live in the engine's profile,
/// and `profiles.describe` is that bot's route.
fn require_bot(st: &AppState, bot: &str) -> Result<(), Fail> {
    if !binding::valid_bot_id(bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if !binding::has_binding_file(&st.home, bot) {
        return Err(bad(
            StatusCode::NOT_FOUND,
            format!("there is no bot called `{bot}` on this host"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::scratch;

    fn state_on(dir: &FsPath) -> Arc<AppState> {
        Arc::new(crate::test_support::state(dir))
    }

    fn auth() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer test-local-token".parse().unwrap(),
        );
        headers
    }

    fn binding_for(home: &FsPath, bot: &str) {
        let dir = binding::harness_home(home, bot);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(binding::BINDING_FILE), r#"{"harness":"opencode"}"#).unwrap();
    }

    fn servers_for(home: &FsPath, bot: &str, servers: Value) {
        let dir = binding::harness_home(home, bot);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(SERVERS_FILE), json!({ "servers": servers }).to_string()).unwrap();
    }

    #[tokio::test]
    async fn a_bot_with_no_file_lists_nothing_and_is_not_an_error() {
        let dir = scratch("bot-mcp-empty");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        let answer = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("an empty list answers");
        assert_eq!(answer.0["count"], 0);
        assert_eq!(answer.0["servers"].as_array().map(Vec::len), Some(0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_list_is_read_from_the_file_and_never_carries_a_secret() {
        let dir = scratch("bot-mcp-list");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        servers_for(
            &st.home,
            "aria",
            json!([
                {"name": "github", "transport": "http", "url": "https://mcp.example/mcp",
                 "headers": {"Authorization": "Bearer sk-secret"}, "enabled": true},
                {"name": "shell", "transport": "stdio", "command": "npx",
                 "env": {"TOKEN": "sk-secret"}, "enabled": false}
            ]),
        );
        let answer = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("the list answers");
        let rows = answer.0["servers"].as_array().expect("servers");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["name"], "github");
        assert_eq!(rows[0]["transport"], "http");
        assert_eq!(rows[0]["enabled"], true);
        assert_eq!(rows[1]["name"], "shell");
        assert_eq!(rows[1]["enabled"], false);
        let whole = answer.0.to_string();
        assert!(!whole.contains("sk-secret"), "a listing carried a credential: {whole}");
    }

    #[tokio::test]
    async fn a_server_is_switched_off_and_back_on_round_trip() {
        let dir = scratch("bot-mcp-toggle");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        servers_for(
            &st.home,
            "aria",
            json!([{"name": "github", "transport": "http", "url": "https://mcp.example/mcp",
                    "enabled": true}]),
        );

        let off = set_enabled(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "github".to_string())),
            Json(ServerEnabled { enabled: false }),
        )
        .await
        .expect("the switch answers");
        assert_eq!(off.0["server"]["enabled"], false);
        assert_eq!(off.0["server"]["url"], "https://mcp.example/mcp");

        // Off is on disk, and the session is not given it.
        let text = read_document(&binding::harness_home(&st.home, "aria")).unwrap();
        assert_eq!(text[0]["enabled"], false);
        assert!(session_entries(&binding::harness_home(&st.home, "aria")).is_empty());

        // Idempotent, then back on.
        let _ = set_enabled(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "github".to_string())),
            Json(ServerEnabled { enabled: false }),
        )
        .await
        .expect("asking twice answers");
        let on = set_enabled(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "github".to_string())),
            Json(ServerEnabled { enabled: true }),
        )
        .await
        .expect("the switch answers");
        assert_eq!(on.0["server"]["enabled"], true);
        let entries = session_entries(&binding::harness_home(&st.home, "aria"));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["name"], "github");
        assert_eq!(entries[0]["type"], "http");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_file_stays_private_to_its_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("bot-mcp-perms");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        servers_for(
            &st.home,
            "aria",
            json!([{"name": "github", "transport": "http", "url": "https://mcp.example/mcp",
                    "enabled": true}]),
        );
        let _ = set_enabled(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "github".to_string())),
            Json(ServerEnabled { enabled: false }),
        )
        .await
        .expect("the switch answers");
        let path = servers_path(&binding::harness_home(&st.home, "aria"));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the MCP file is {mode:o}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_server_that_is_not_there_says_so() {
        let dir = scratch("bot-mcp-missing");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        let refused = set_enabled(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "ghost".to_string())),
            Json(ServerEnabled { enabled: false }),
        )
        .await;
        let (status, body) = refused.expect_err("no such server is not a switch");
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body.0["detail"], "there is no MCP server called `ghost` for aria");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_bot_the_host_does_not_have_is_404() {
        let dir = scratch("bot-mcp-nobot");
        let st = state_on(&dir);
        let refused = list(State(Arc::clone(&st)), auth(), Path("ghost".to_string())).await;
        assert_eq!(refused.map(|_| ()).unwrap_err().0, StatusCode::NOT_FOUND);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_malformed_file_is_reported_rather_than_shown_as_empty() {
        let dir = scratch("bot-mcp-broken");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        std::fs::write(
            binding::harness_home(&st.home, "aria").join(SERVERS_FILE),
            "{not json",
        )
        .unwrap();
        let refused = list(State(Arc::clone(&st)), auth(), Path("aria".to_string())).await;
        let (status, body) = refused.expect_err("a broken file is not an empty list");
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(body.0["detail"].as_str().unwrap().contains(SERVERS_FILE));
        // And a turn still opens: a broken store is not a broken bot.
        assert!(session_entries(&binding::harness_home(&st.home, "aria")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
