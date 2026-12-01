//! The MCP servers a bot's turns are given, and the switch that takes one out of them.
//!
//! ```text
//! GET    /v1/bots/{bot}/mcp-servers        -> 200 {bot, servers: [{name, transport, enabled, …}], count}
//! POST   /v1/bots/{bot}/mcp-servers        {name, transport, command|url, args?, env?, headers?}
//!                                         -> 201 {bot, server: {…}}
//! PATCH  /v1/bots/{bot}/mcp-servers/{name}  {"enabled": bool}
//!                                         -> 200 {bot, server: {…}}
//! DELETE /v1/bots/{bot}/mcp-servers/{name} -> 200 {bot, deleted: name, count}
//! ```
//!
//! ## Secrets are write-only
//!
//! `env` (stdio) and `headers` (http) carry credentials, so they go **in** and never come back: no
//! answer, refusal, log line or error ever quotes one of their values. What an answer may say about
//! them is the **key names** (`env_keys`, `header_keys`), which is what a sheet needs to show "TOKEN
//! is set" without holding the token. The first check is that no handler ever puts a value into a
//! `json!`; the second is that every refusal below names a key, never a value.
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
use std::collections::BTreeMap;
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
/// A new entry's `env`/`headers` is a handful of credentials, not a configuration dump. Both caps
/// exist so a mis-paste is refused in a sentence instead of quietly blowing `MAX_FILE_BYTES`.
pub const MAX_VARS: usize = 32;
/// One credential value. Long enough for a JWT or a PEM, short enough that a pasted document is
/// refused rather than stored.
pub const MAX_VALUE_BYTES: usize = 8 * 1024;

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

/// The rule for a **new** name: lowercase letters, digits and single hyphens, starting and ending
/// with one of them. Stricter than [`valid_name`] because an entry the owner adds through a sheet is
/// a name an agent reads aloud and a key in this file — a name that cannot be mistyped into two
/// different spellings. An entry already in the file keeps the looser rule, so a hand-written server
/// can still be switched off or deleted.
pub fn valid_new_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Why a new name was refused, in the sentence the form shows. The same wording `bot_skills.rs`
/// uses for a skill, because it is the same kind of name.
fn new_name_refusal(name: &str) -> String {
    if name.is_empty() {
        return "an MCP server needs a name".to_string();
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return format!("an MCP server's name is at most {MAX_NAME_CHARS} characters");
    }
    format!(
        "`{name}` is not an MCP server name: use lowercase letters, digits and hyphens, starting \
         and ending with a letter or digit (for example `github`)"
    )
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
/// Deliberately no `env` and no headers **values**: those carry credentials, and a list never needs
/// them. What it does carry is the *key names* — `env_keys`, `header_keys` — so a row can say
/// "TOKEN is set" without the sheet holding the token. The sheet prints `transport` and `url`, which
/// is what identifies a server to its owner.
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
    // Key names only. `keys_of` reads the map's keys and drops the values, so nothing here can
    // carry a credential even by accident.
    if let Some(keys) = keys_of(server.get("env")) {
        row["env_keys"] = json!(keys);
    }
    if let Some(keys) = keys_of(server.get("headers")) {
        row["header_keys"] = json!(keys);
    }
    row
}

/// The key names of an `env`/`headers` object, sorted, and **never** its values.
fn keys_of(vars: Option<&Value>) -> Option<Vec<String>> {
    let map = vars?.as_object()?;
    if map.is_empty() {
        return None;
    }
    Some(map.keys().cloned().collect())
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

/// A new server, as the sheet fills it in. Every field is optional in the body and validated here
/// rather than by `serde`, so a missing one is a sentence rather than a decoder error.
#[derive(Deserialize)]
pub struct ServerCreate {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub transport: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

/// `POST /v1/bots/{bot}/mcp-servers` — add a server to what this bot's next session is given.
///
/// Two transports, one shape each: `{"name":"x","transport":"stdio","command":"npx","args":[…],
/// "env":{…}}` or `{"name":"y","transport":"http","url":"https://…","headers":{…}}`. Exactly one of
/// `command`|`url`, and it must be the one its `transport` needs — a stdio entry with a url is a
/// shape this host would have to guess at, and guessing is how a session is handed a server it
/// cannot start.
///
/// The answer is the row the list draws (`row`), so `env`/`headers` **values** are never in it: the
/// form sent them, the file keeps them at 0600, and the only thing that comes back is the key names.
pub async fn create(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
    Json(body): Json<ServerCreate>,
) -> Result<(StatusCode, Json<Value>), Fail> {
    require_device(&st, &headers)?;
    require_bot(&st, &bot)?;

    let name = body.name.trim().to_string();
    if !valid_new_name(&name) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, new_name_refusal(&name)));
    }

    // An absent `transport` is read from the field that is present, so the two accepted bodies are
    // the two the sheet sends; anything else is a transport this host does not speak.
    let transport = match body.transport.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some("stdio") => "stdio",
        Some("http") => "http",
        Some(_) => {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                "a transport is `stdio` or `http`; this server named neither",
            ))
        }
        None if body.url.is_some() => "http",
        None => "stdio",
    };

    let command = body
        .command
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string);
    let url = body
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_string);
    let args: Vec<String> = body
        .args
        .iter()
        .map(|arg| arg.trim().to_string())
        .filter(|arg| !arg.is_empty())
        .collect();

    // Exactly one of command|url, and the one the transport needs. Nothing below echoes a value: a
    // refusal names the field, the key, or the rule — never what was typed into it.
    match transport {
        "stdio" => {
            if command.is_none() {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "a stdio server needs `command`: the program this host runs (for example `npx`)",
                ));
            }
            if url.is_some() {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "a stdio server runs a `command`; it cannot also have a `url` — pick one transport",
                ));
            }
            if !body.headers.is_empty() {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "`headers` are for an http server; a stdio server is given its credentials in `env`",
                ));
            }
        }
        _ => {
            // `as_deref` rather than a move: the address is checked here and written below, and a
            // binding that moved it would leave the entry with nothing to store.
            let Some(address) = url.as_deref() else {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "an http server needs `url`: the address this host calls (https://…)",
                ));
            };
            if command.is_some() {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "an http server is reached at a `url`; it cannot also have a `command` — pick one transport",
                ));
            }
            if !args.is_empty() {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "`args` belong to a stdio server's `command`; an http server has none",
                ));
            }
            if !body.env.is_empty() {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "`env` is for a stdio server; an http server is given its credentials in `headers`",
                ));
            }
            if !(address.starts_with("http://") || address.starts_with("https://")) {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "an http server's `url` starts with `http://` or `https://`",
                ));
            }
        }
    }

    let env = checked_vars("env", &body.env)?;
    let header_vars = checked_vars("headers", &body.headers)?;

    let home = binding::harness_home(&st.home, &bot);
    let mut servers = read_document(&home).map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    // A name is unique whatever its case: the sheet offers lowercase names, a hand-edited file may
    // not, and two entries differing only by case would be one name to the agent.
    if servers
        .iter()
        .any(|server| matches_name(server, &name))
    {
        return Err(bad(
            StatusCode::CONFLICT,
            format!("an MCP server called `{name}` already exists for {bot}"),
        ));
    }

    let mut entry = json!({ "name": name, "transport": transport, "enabled": true });
    if transport == "stdio" {
        entry["command"] = json!(command.unwrap_or_default());
        if !args.is_empty() {
            entry["args"] = json!(args);
        }
        if !env.is_empty() {
            entry["env"] = json!(env);
        }
    } else {
        entry["url"] = json!(url.unwrap_or_default());
        if !header_vars.is_empty() {
            entry["headers"] = json!(header_vars);
        }
    }
    servers.push(entry.clone());
    write_document(&home, &servers).map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok((StatusCode::CREATED, Json(json!({ "bot": bot, "server": row(&entry) }))))
}

/// `DELETE /v1/bots/{bot}/mcp-servers/{name}` — take a server out of this bot's record entirely.
///
/// The switch (`PATCH`) is what "off" means; this is for an entry that should not be there at all.
/// Idempotence is deliberately not offered: asking to delete what is not there is a `404` with a
/// sentence, because a sheet that deleted the wrong name must not be told it succeeded.
pub async fn delete(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((bot, name)): Path<(String, String)>,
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
    let before = servers.len();
    servers.retain(|server| !matches_name(server, &name));
    if servers.len() == before {
        return Err(bad(
            StatusCode::NOT_FOUND,
            format!("there is no MCP server called `{name}` for {bot}"),
        ));
    }
    write_document(&home, &servers).map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let count = servers.len();
    Ok(Json(json!({ "bot": bot, "deleted": name, "count": count })))
}

/// Whether this entry is called `name`, ignoring case.
fn matches_name(server: &Value, name: &str) -> bool {
    server
        .get("name")
        .and_then(Value::as_str)
        .map(|stored| stored.eq_ignore_ascii_case(name))
        .unwrap_or(false)
}

/// An `env`/`headers` map that is small enough to be credentials and named in a way this host can
/// hand to a child process. A refusal names the **key**, never the value: the key is not a secret,
/// and the value never leaves the request.
fn checked_vars(what: &str, vars: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, Fail> {
    if vars.len() > MAX_VARS {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("`{what}` holds at most {MAX_VARS} entries; this one has {}", vars.len()),
        ));
    }
    let mut checked = BTreeMap::new();
    for (key, value) in vars {
        if key.trim().is_empty() {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("an `{what}` entry has no name: a key is a word, not an empty row"),
            ));
        }
        let named = if what == "headers" {
            key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        } else {
            let mut chars = key.chars();
            chars
                .next()
                .map(|first| first.is_ascii_alphabetic() || first == '_')
                .unwrap_or(false)
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        };
        if !named {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!(
                    "`{key}` is not an `{what}` key: {}",
                    if what == "headers" {
                        "use letters, digits, `-` and `_`"
                    } else {
                        "use letters, digits and `_`, starting with a letter or `_`"
                    }
                ),
            ));
        }
        if value.len() > MAX_VALUE_BYTES {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("`{key}` is longer than {MAX_VALUE_BYTES} bytes; one value is a credential"),
            ));
        }
        if what == "headers" && value.chars().any(|c| c == '\r' || c == '\n') {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("`{key}` has a line break in its value; a header is one line"),
            ));
        }
        if value.contains('\0') {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("`{key}` has a NUL in its value"),
            ));
        }
        checked.insert(key.clone(), value.clone());
    }
    Ok(checked)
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

    // MARK: Creating one

    fn stdio(name: &str, command: &str, args: &[&str], env: &[(&str, &str)]) -> ServerCreate {
        ServerCreate {
            name: name.to_string(),
            transport: Some("stdio".to_string()),
            command: Some(command.to_string()),
            args: args.iter().map(|a| a.to_string()).collect(),
            url: None,
            env: env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            headers: BTreeMap::new(),
        }
    }

    fn http(name: &str, url: &str, headers: &[(&str, &str)]) -> ServerCreate {
        ServerCreate {
            name: name.to_string(),
            transport: Some("http".to_string()),
            command: None,
            args: Vec::new(),
            url: Some(url.to_string()),
            env: BTreeMap::new(),
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[tokio::test]
    async fn a_stdio_server_is_created_on_and_the_next_session_is_given_it() {
        let dir = scratch("bot-mcp-create-stdio");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");

        let (status, answer) = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(stdio("files", "npx", &["-y", "server-filesystem"],
                       &[("ROOT_DIR", "/srv"), ("TOKEN", "sk-secret")])),
        )
        .await
        .expect("the create answers");
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(answer.0["server"]["name"], "files");
        assert_eq!(answer.0["server"]["transport"], "stdio");
        assert_eq!(answer.0["server"]["command"], "npx");
        // On, because a server just added is one the owner asked for.
        assert_eq!(answer.0["server"]["enabled"], true);
        // The keys are reported; the values are not.
        assert_eq!(answer.0["server"]["env_keys"], json!(["ROOT_DIR", "TOKEN"]));
        let whole = answer.0.to_string();
        assert!(!whole.contains("sk-secret"), "a create answer carried a credential: {whole}");
        assert!(!whole.contains("/srv"), "a create answer carried a value: {whole}");

        // What is on disk is what the session is given — the value included, because the child
        // process has to have it. Write-only is about answers, not about the file.
        let entries = session_entries(&binding::harness_home(&st.home, "aria"));
        assert_eq!(entries.len(), 1, "the next session was not given the new server");
        assert_eq!(entries[0]["type"], "stdio");
        assert_eq!(entries[0]["name"], "files");
        assert_eq!(entries[0]["command"], "npx");
        assert_eq!(entries[0]["args"], json!(["-y", "server-filesystem"]));
        assert_eq!(entries[0]["env"], json!([
            {"name": "ROOT_DIR", "value": "/srv"},
            {"name": "TOKEN", "value": "sk-secret"}
        ]));

        // The list agrees with the create, and carries no value either.
        let listed = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("the list answers");
        assert_eq!(listed.0["count"], 1);
        assert_eq!(listed.0["servers"][0]["name"], "files");
        assert_eq!(listed.0["servers"][0]["env_keys"], json!(["ROOT_DIR", "TOKEN"]));
        assert!(!listed.0.to_string().contains("sk-secret"));

        // And the switch reaches the session: off is off for the next one.
        let _ = set_enabled(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "files".to_string())),
            Json(ServerEnabled { enabled: false }),
        )
        .await
        .expect("the switch answers");
        assert!(session_entries(&binding::harness_home(&st.home, "aria")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_http_server_is_created_from_a_url_and_its_headers() {
        let dir = scratch("bot-mcp-create-http");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");

        let (status, answer) = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(http("github", "https://mcp.example/mcp",
                      &[("Authorization", "Bearer sk-secret")])),
        )
        .await
        .expect("the create answers");
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(answer.0["server"]["transport"], "http");
        assert_eq!(answer.0["server"]["url"], "https://mcp.example/mcp");
        assert_eq!(answer.0["server"]["header_keys"], json!(["Authorization"]));
        assert!(!answer.0.to_string().contains("sk-secret"));

        let entries = session_entries(&binding::harness_home(&st.home, "aria"));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["type"], "http");
        assert_eq!(entries[0]["url"], "https://mcp.example/mcp");
        assert_eq!(entries[0]["headers"], json!([
            {"name": "Authorization", "value": "Bearer sk-secret"}
        ]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_transport_is_read_from_the_field_that_is_there_when_it_is_not_said() {
        let dir = scratch("bot-mcp-create-infer");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        let mut body = http("remote", "https://mcp.example/mcp", &[]);
        body.transport = None;
        let (_, answer) = create(State(Arc::clone(&st)), auth(), Path("aria".to_string()), Json(body))
            .await
            .expect("a url with no transport is an http server");
        assert_eq!(answer.0["server"]["transport"], "http");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_second_server_of_the_same_name_is_refused() {
        let dir = scratch("bot-mcp-create-dup");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        let _ = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(stdio("github", "npx", &["-y", "github"], &[])),
        )
        .await
        .expect("the first create answers");

        let refused = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(http("github", "https://mcp.example/mcp", &[])),
        )
        .await;
        let (status, body) = refused.expect_err("a duplicate is not a create");
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body.0["detail"], "an MCP server called `github` already exists for aria");
        // The server that was there is untouched, and there is still one of it.
        let servers = read_document(&binding::harness_home(&st.home, "aria")).unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0]["transport"], "stdio");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_name_the_host_will_not_take_is_refused_in_a_sentence() {
        let dir = scratch("bot-mcp-create-name");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        for (name, because) in [
            ("GitHub Server", "an uppercase name with a space"),
            ("github_mcp", "an underscore"),
            ("-leading", "a leading hyphen"),
            ("two--hyphens", "a doubled hyphen"),
            ("", "no name at all"),
        ] {
            let refused = create(
                State(Arc::clone(&st)),
                auth(),
                Path("aria".to_string()),
                Json(stdio(name, "npx", &[], &[])),
            )
            .await;
            let (status, body) = refused.unwrap_err();
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{because}");
            let detail = body.0["detail"].as_str().unwrap();
            assert!(detail.len() > 12, "{because}: {detail}");
            assert!(
                detail.contains("lowercase") || detail.contains("needs a name"),
                "{because}: {detail}"
            );
        }
        // Nothing was written for a refused name.
        assert!(read_document(&binding::harness_home(&st.home, "aria")).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_shape_that_is_not_one_transport_is_refused_field_by_field() {
        let dir = scratch("bot-mcp-create-shape");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");

        let mut no_command = stdio("a", "npx", &[], &[]);
        no_command.command = None;
        let mut both = stdio("b", "npx", &[], &[]);
        both.url = Some("https://mcp.example/mcp".to_string());
        let mut stdio_headers = stdio("c", "npx", &[], &[]);
        stdio_headers.headers.insert("Authorization".to_string(), "Bearer x".to_string());
        let mut no_url = http("d", "https://mcp.example/mcp", &[]);
        no_url.url = None;
        let mut http_command = http("e", "https://mcp.example/mcp", &[]);
        http_command.command = Some("npx".to_string());
        let mut http_args = http("f", "https://mcp.example/mcp", &[]);
        http_args.args = vec!["-y".to_string()];
        let mut http_env = http("g", "https://mcp.example/mcp", &[]);
        http_env.env.insert("TOKEN".to_string(), "sk-secret".to_string());
        let bad_url = http("h", "mcp.example/mcp", &[]);
        let mut bad_transport = http("i", "https://mcp.example/mcp", &[]);
        bad_transport.transport = Some("websocket".to_string());

        for (body, expected, because) in [
            (no_command, "`command`", "a stdio server with no command"),
            (both, "`url`", "a stdio server with both"),
            (stdio_headers, "`headers`", "a stdio server given headers"),
            (no_url, "`url`", "an http server with no url"),
            (http_command, "`command`", "an http server with a command"),
            (http_args, "`args`", "an http server with args"),
            (http_env, "`env`", "an http server given env"),
            (bad_url, "https://", "an http server whose url is not an address"),
            (bad_transport, "transport", "a transport this host does not speak"),
        ] {
            let refused = create(State(Arc::clone(&st)), auth(), Path("aria".to_string()), Json(body))
                .await;
            let (status, answer) = refused.unwrap_err();
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{because}");
            let detail = answer.0["detail"].as_str().unwrap();
            assert!(detail.contains(expected), "{because}: {detail}");
            // A shape refusal names the field, never the credential that came with it.
            assert!(!detail.contains("sk-secret"), "{because}: {detail}");
            assert!(!detail.contains("Bearer"), "{because}: {detail}");
            assert!(!detail.contains("websocket"), "{because} (an echoed transport is a parsed one)");
        }
        assert!(read_document(&binding::harness_home(&st.home, "aria")).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_created_value_is_stored_privately_and_never_answered() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("bot-mcp-create-secret");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");

        let (status, made) = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(stdio("ok", "npx", &[], &[("TOKEN", "sk-marker")])),
        )
        .await
        .expect("the create answers");
        assert_eq!(status, StatusCode::CREATED);

        // The value was stored, privately, and the answer said the key and not the value.
        let path = servers_path(&binding::harness_home(&st.home, "aria"));
        let stored = std::fs::read_to_string(&path).unwrap();
        assert!(stored.contains("sk-marker"), "the value never reached the file: {stored}");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the MCP file is {mode:o}");
        assert_eq!(made.0["server"]["env_keys"], json!(["TOKEN"]));
        assert!(!made.0.to_string().contains("sk-marker"),
                "the create answer carried a value: {}", made.0);

        // And no other answer carries it either: not the list, not the switch.
        let listed = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("the list answers");
        let switched = set_enabled(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "ok".to_string())),
            Json(ServerEnabled { enabled: true }),
        )
        .await
        .expect("the switch answers");
        for (what, value) in [("list", listed.0.to_string()), ("switch", switched.0.to_string())] {
            assert!(!value.contains("sk-marker"), "the {what} answer carried a value: {value}");
        }

        // The session is the one place the value does appear: the child process has to have it.
        let entries = session_entries(&binding::harness_home(&st.home, "aria"));
        assert_eq!(entries[0]["env"], json!([{"name": "TOKEN", "value": "sk-marker"}]));

        // The delete answers with the name alone, and the file is left with no entry at all.
        let deleted = delete(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "ok".to_string())),
        )
        .await
        .expect("the delete answers");
        assert!(!deleted.0.to_string().contains("sk-marker"));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            json!({ "servers": [] }).to_string()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_refused_create_leaves_the_record_byte_for_byte_as_it_was() {
        let dir = scratch("bot-mcp-create-refused");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        let _ = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(stdio("files", "npx", &["-y", "server-filesystem"], &[])),
        )
        .await
        .expect("the first create answers");
        let path = servers_path(&binding::harness_home(&st.home, "aria"));
        let before = std::fs::read(&path).unwrap();

        let mut no_command = stdio("other", "npx", &[], &[]);
        no_command.command = None;
        let mut http_command = http("third", "https://mcp.example/mcp", &[]);
        http_command.command = Some("npx".to_string());
        let mut odd_key = stdio("fourth", "npx", &[], &[]);
        odd_key.env.insert("Not A Key".to_string(), "sk-marker".to_string());

        for (body, expected, because) in [
            (stdio("Bad Name", "npx", &[], &[]), StatusCode::UNPROCESSABLE_ENTITY,
             "a name the host will not take"),
            (no_command, StatusCode::UNPROCESSABLE_ENTITY, "a shape that is not one transport"),
            (http_command, StatusCode::UNPROCESSABLE_ENTITY, "a shape that is not one transport"),
            (odd_key, StatusCode::UNPROCESSABLE_ENTITY, "a key the host will not take"),
            (stdio("files", "npx", &[], &[]), StatusCode::CONFLICT, "a duplicate name"),
        ] {
            let refused = create(State(Arc::clone(&st)), auth(), Path("aria".to_string()), Json(body))
                .await;
            let (status, answer) = refused.expect_err(because);
            assert_eq!(status, expected, "{because}");
            // A refusal is about the act: it names a field or a key, never a value.
            assert!(!answer.0.to_string().contains("sk-marker"), "{because}: {}", answer.0);
            // And a refused create wrote nothing — not an entry, not a rewritten file.
            assert_eq!(std::fs::read(&path).unwrap(), before, "{because} rewrote the file");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_created_file_is_private_to_its_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("bot-mcp-create-perms");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        let _ = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(stdio("files", "npx", &[], &[("TOKEN", "sk-secret")])),
        )
        .await
        .expect("the create answers");
        let path = servers_path(&binding::harness_home(&st.home, "aria"));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the MCP file is {mode:o}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_server_is_deleted_and_the_others_stay() {
        let dir = scratch("bot-mcp-delete");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        servers_for(
            &st.home,
            "aria",
            json!([
                {"name": "github", "transport": "http", "url": "https://mcp.example/mcp",
                 "enabled": true},
                {"name": "files", "transport": "stdio", "command": "npx", "enabled": true}
            ]),
        );

        let answer = delete(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "github".to_string())),
        )
        .await
        .expect("the delete answers");
        assert_eq!(answer.0["deleted"], "github");
        assert_eq!(answer.0["count"], 1);

        let listed = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("the list answers");
        assert_eq!(listed.0["count"], 1);
        assert_eq!(listed.0["servers"][0]["name"], "files");
        let entries = session_entries(&binding::harness_home(&st.home, "aria"));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["name"], "files");

        // Asking again is a sentence, not a second success.
        let again = delete(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "github".to_string())),
        )
        .await;
        let (status, body) = again.expect_err("a delete that deleted nothing is not a delete");
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body.0["detail"], "there is no MCP server called `github` for aria");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_bot_this_host_cannot_serve_is_refused_by_both_new_verbs() {
        let dir = scratch("bot-mcp-create-nobot");
        let st = state_on(&dir);
        let refused = create(
            State(Arc::clone(&st)),
            auth(),
            Path("ghost".to_string()),
            Json(stdio("files", "npx", &[], &[])),
        )
        .await;
        assert_eq!(refused.unwrap_err().0, StatusCode::NOT_FOUND);
        let refused = delete(
            State(Arc::clone(&st)),
            auth(),
            Path(("ghost".to_string(), "files".to_string())),
        )
        .await;
        assert_eq!(refused.unwrap_err().0, StatusCode::NOT_FOUND);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
