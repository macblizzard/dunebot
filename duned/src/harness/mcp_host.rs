//! The loopback MCP server that gives a harness the host's tools.
//!
//! ## Why a network listener at all
//!
//! ACP's `session/new` takes an `mcpServers` array, so an HTTP MCP server is the contract the protocol
//! already offers — the alternative (a stdio MCP server the agent spawns) would hand the *agent* the
//! job of choosing our executable, and put our tool code inside the agent's process tree. Here the
//! socket belongs to the gateway, dies with the turn, and every request names its bot.
//!
//! ## The three rules
//!
//! 1. **`127.0.0.1`, ephemeral port.** Bound to `127.0.0.1:0`; the port is read back from the listener
//!    and only ever appears in the `session/new` params of the one child that should have it. Nothing
//!    else on the host can reach it by accident, and `0.0.0.0` is never accepted.
//! 2. **One turn, one token.** The bearer token is minted when a turn starts, carries that bot's
//!    identity and workspace, and is revoked when the turn ends (or dropped, or its hard lifetime
//!    passes). A token therefore cannot outlive the turn it was issued for, and a token for bot A
//!    resolves to bot A's workspace — there is no request field that can widen it.
//! 3. **Never in a log.** [`TurnToken`]'s `Debug` and `Display` are redacted, and nothing in this
//!    module writes a token to stderr. The only place it is written in full is the `session/new`
//!    frame, which is the point of it.
//!
//! ## Tools
//!
//! `host_time`, `fs_list`, `fs_read`, `shell_exec`, `bot_state`, `memory`, `ask_owner`, `use_secret`. The file
//! tools are confined to the bot's own `workspace/`: absolute paths, `..` components and symlinks (at
//! any depth) are refused — symlinks because a link named `notes.md` that points at
//! `~/.ssh/id_ed25519` is otherwise a complete
//! escape, and refusing to *follow* them is simpler to keep right than checking where they lead.
//! The one exception is exact: a token may also read the files listed in its `Grant.attachments` —
//! the attachment files the turn's prompt carried — through `fs_read` in `bytes`/`base64` mode, by
//! their absolute path and nothing else. `shell_exec` takes argv, never a command string: the gateway
//! builds no shell, so nothing in a model response can be interpolated into one.
//!
//! `ask_owner` is the tool that can stop: it blocks the call while the owner's device draws the same
//! card it draws for engine turns (`owner.rs`), and answers the call when the owner answers. For the
//! secret kinds the answer is a one-time handle, and `use_secret` is the only way to spend it — the
//! value itself is filed in the turn's grant table and never appears in a tool result.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use base64::Engine as _;
use rand::RngCore;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncReadExt;

use super::owner;
use super::owner::SERVER_REQUEST_METHODS;

pub const MCP_PATH: &str = "/mcp";
/// The MCP revision the server answers `initialize` with. Streamable HTTP + JSON-RPC; if a client asks
/// for a different revision we still answer with this one and let it decide.
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";
pub const SERVER_NAME: &str = "duned-host-tools";

/// A turn token never lives longer than this, even if the turn is wedged: a token is authority to run
/// argv on this host, and "the turn forgot to end" must not mean "the authority never expires".
pub const MAX_TOKEN_LIFETIME: Duration = Duration::from_secs(60 * 60);

pub const MAX_READ_BYTES: u64 = 1024 * 1024;
pub const DEFAULT_READ_BYTES: u64 = 64 * 1024;
/// How many bytes of one attachment `fs_read` may return in `bytes`/`base64` mode, per call. The
/// same ceiling as the image block path's per-image cap, so a file the gateway would have sent as
/// a block is also one an agent can pull whole; a bigger file says so instead of truncating into
/// an unreadable fragment.
pub const MAX_ATTACHMENT_READ_BYTES: u64 = 8 * 1024 * 1024;
pub const DEFAULT_ATTACHMENT_READ_BYTES: u64 = 1024 * 1024;
pub const MAX_LIST_ENTRIES: usize = 500;
pub const MAX_LIST_DEPTH: u8 = 3;
pub const MAX_SHELL_ARGV: usize = 64;
pub const MAX_SHELL_ARG_BYTES: usize = 4096;
pub const MAX_SHELL_OUTPUT: u64 = 64 * 1024;
pub const DEFAULT_SHELL_TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_SHELL_TIMEOUT: Duration = Duration::from_secs(120);

// ---------------------------------------------------------------------------------------------
// Tokens
// ---------------------------------------------------------------------------------------------

/// What a token authorises. Everything a tool needs to decide "may I do this, and for whom" is here;
/// nothing is read from the request.
#[derive(Debug, Clone)]
pub struct Grant {
    pub bot_id: String,
    pub driver_id: String,
    pub model: Option<String>,
    pub workspace: PathBuf,
    pub harness_home: PathBuf,
    pub issued: Instant,
    /// The attachment files this turn's prompt carries, as the gateway resolved them. These are
    /// the *only* paths outside `workspace/` this token may read, and only through `fs_read` in
    /// bytes/base64 mode: the owner attached them to this turn, so the agent may work with them,
    /// while everything else outside the workspace stays refused. Empty for a text-only turn.
    pub attachments: Vec<PathBuf>,
}

/// The live tokens, one per running turn.
#[derive(Debug, Default)]
pub struct TokenStore {
    grants: RwLock<HashMap<String, Grant>>,
}

impl TokenStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Mint a token for one turn. The caller keeps the returned [`TurnToken`]; dropping it revokes.
    pub fn issue(self: &Arc<Self>, grant: Grant) -> TurnToken {
        let token = mint_token();
        let bot_id = grant.bot_id.clone();
        // Insert first, then hand the value out: there is no window in which a caller holds a token
        // the store does not know about.
        self.grants
            .write()
            .unwrap()
            .insert(token.clone(), grant);
        TurnToken {
            value: token,
            store: Arc::clone(self),
            bot_id,
            ended: AtomicBool::new(false),
        }
    }

    /// Mint a token whose value the caller keeps — for a session that outlives one turn.
    ///
    /// A live ACP session carries its `mcpServers` (URL **and** bearer) from the `session/new` that
    /// created it, and ACP has no "update the tools" call. Reusing the session therefore means reusing
    /// the bearer: the same host, the same token, renewed per turn with that turn's grant
    /// ([`Self::renew`]). Nothing is revoked by dropping the string, so the revoke is explicit — at
    /// the end of the turn when the child is not being kept, or when the warm child goes away.
    pub fn issue_value(self: &Arc<Self>, grant: Grant) -> String {
        let token = mint_token();
        self.grants.write().unwrap().insert(token.clone(), grant);
        token
    }

    /// Replace a live token's grant, keeping the token string — the per-turn half of a long-lived
    /// session's authority: this turn's attachments, this turn's model, this turn's start time.
    ///
    /// `false` means the store no longer knows the token (revoked, or never issued here), and the
    /// caller must mint a new one — which in practice means a new session, because the running one
    /// still names the old bearer.
    pub fn renew(&self, token: &str, grant: Grant) -> bool {
        let mut grants = self.grants.write().unwrap();
        match grants.get_mut(token) {
            Some(slot) => {
                *slot = grant;
                true
            }
            None => false,
        }
    }

    /// Whether this store would still accept `token` — the question a caller asks before reusing a
    /// session it is about to prompt.
    pub fn knows(&self, token: &str) -> bool {
        self.lookup(token).is_some()
    }

    /// Resolve a token to its grant. `None` covers unknown, ended, and hard-expired alike — the
    /// answer to all three is 401 and the caller does not need to tell them apart.
    pub fn lookup(&self, token: &str) -> Option<Grant> {
        let grants = self.grants.read().unwrap();
        let grant = grants.get(token)?;
        if expired_at(grant, Instant::now()) {
            return None;
        }
        Some(grant.clone())
    }

    pub fn revoke(&self, token: &str) -> bool {
        self.grants.write().unwrap().remove(token).is_some()
    }

    /// How many turns currently hold a token. Used by tests and by an operator reading a log line; kept
    /// public because "how many turns are live" is exactly the question a stuck host raises.
    #[allow(dead_code)]
    pub fn active(&self) -> usize {
        self.grants.read().unwrap().len()
    }
}

/// Whether a grant's hard lifetime has passed. Written against an explicit `now` so the test can
/// prove the rule without sleeping for an hour (and without arithmetic that could underflow `Instant`
/// on a freshly booted machine).
fn expired_at(grant: &Grant, now: Instant) -> bool {
    now.saturating_duration_since(grant.issued) > MAX_TOKEN_LIFETIME
}

/// A turn's own bearer. Ends the turn's authority when dropped, which is why the turn layer can simply
/// go out of scope (including on an error path) and still leave nothing live.
pub struct TurnToken {
    value: String,
    store: Arc<TokenStore>,
    /// Set by the turn layer for diagnostics; never printed with the value.
    bot_id: String,
    ended: AtomicBool,
}

impl TurnToken {
    /// The raw value. Needed wherever a caller builds its own header (and by every test); the gateway
    /// itself uses [`TurnToken::authorization`] so the `Bearer ` prefix cannot drift.
    #[allow(dead_code)]
    pub fn value(&self) -> &str {
        &self.value
    }

    /// The value of an `Authorization` header for this token.
    ///
    /// Kept for callers that hold a [`TurnToken`]; the turn pipeline itself now carries the bare
    /// value (`TokenStore::issue_value`), because a reused session's bearer has to outlive the turn
    /// that minted it.
    #[allow(dead_code)]
    pub fn authorization(&self) -> String {
        format!("Bearer {}", self.value)
    }

    pub fn bot_id(&self) -> &str {
        &self.bot_id
    }

    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// Revoke now. Idempotent, so a caller may end a turn explicitly and still let `Drop` run.
    pub fn end(&self) {
        if !self.ended.swap(true, Ordering::SeqCst) {
            self.store.revoke(&self.value);
        }
    }
}

impl Drop for TurnToken {
    fn drop(&mut self) {
        self.end();
    }
}

impl std::fmt::Debug for TurnToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnToken")
            .field("bot_id", &self.bot_id)
            .field("ended", &self.ended())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Display for TurnToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The redaction is the contract: `eprintln!("{token}")` is a no-op on the secret.
        write!(f, "<turn token for {} redacted>", if self.bot_id().is_empty() { "?" } else { self.bot_id() })
    }
}

/// 256 bits from the OS RNG, url-safe. Long enough that a guess is not a threat model, which is also
/// why a plain hash-map lookup is fine: there is no useful oracle in "your random value missed".
fn mint_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

// ---------------------------------------------------------------------------------------------
// The server
// ---------------------------------------------------------------------------------------------

pub struct McpHost {
    pub addr: SocketAddr,
    store: Arc<TokenStore>,
    /// The owner channel this host asks through. Shared with the router, so it can be re-pointed at
    /// the current turn's hub when a warm child's host outlives the turn that started it.
    owner: Arc<RwLock<Arc<owner::OwnerHub>>>,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
struct HostState {
    store: Arc<TokenStore>,
    /// The turn's owner channel. Every turn gets one, so `ask_owner` always has somewhere to file
    /// its answer; whether the answer can actually arrive depends on who attached a sink.
    ///
    /// Behind a lock because a host can outlive a turn: a warm child's host keeps serving for the
    /// session it created, and the next turn points it at *its* owner hub before prompting.
    owner: Arc<RwLock<Arc<owner::OwnerHub>>>,
}

impl McpHost {
    /// Bind `127.0.0.1:0` and serve until [`McpHost::shutdown`].
    pub async fn start() -> std::io::Result<Self> {
        Self::start_with_owner(TokenStore::new(), owner::OwnerHub::new()).await
    }

    pub async fn start_with(store: Arc<TokenStore>) -> std::io::Result<Self> {
        Self::start_with_owner(store, owner::OwnerHub::new()).await
    }

    /// Start with an owner hub the turn already built, so `ask_owner` and the permission bridge
    /// file their answers in the same place the UI layer answers.
    pub async fn start_with_owner(
        store: Arc<TokenStore>,
        owner: Arc<owner::OwnerHub>,
    ) -> std::io::Result<Self> {
        let owner = Arc::new(RwLock::new(owner));
        let app = Router::new()
            .route(MCP_PATH, post(handle))
            .with_state(HostState { store: Arc::clone(&store), owner: Arc::clone(&owner) });
        // Loopback, ephemeral. `0.0.0.0` is not a configuration option anywhere in this module.
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(Self { addr, store, owner, task })
    }

    pub fn url(&self) -> String {
        format!("http://{}{}", self.addr, MCP_PATH)
    }

    pub fn store(&self) -> &Arc<TokenStore> {
        &self.store
    }

    /// Point `ask_owner` (and the permission bridge) at this turn's owner channel. Called at the
    /// start of every turn: a warm host outlives the hub of the turn that created it, and a card
    /// raised for the *current* turn must be answerable by the app's *current* turn.
    pub fn set_owner(&self, owner: Arc<owner::OwnerHub>) {
        *self.owner.write().unwrap() = owner;
    }

    /// Stop serving. The token store is *not* cleared here — the turn layer ends its own token, and
    /// leaving that explicit means a bug in shutdown order shows up as a still-valid token rather than
    /// a silent one.
    pub async fn shutdown(self) {
        self.task.abort();
    }

    /// Stop serving without consuming the handle: what a warm child's host needs when the child is
    /// evicted while the turn that started it is long gone.
    pub fn stop(&self) {
        self.task.abort();
    }
}

/// One HTTP request. Auth is checked before the body is even parsed: an unauthenticated caller must not
/// be able to learn anything (including whether its JSON was well-formed).
async fn handle(State(state): State<HostState>, headers: HeaderMap, body: Bytes) -> Response {
    // Cloned out of the lock before any await: a warm host may be re-pointed between two turns
    // while a request is in flight, and that request belongs to the turn it arrived in.
    let owner = state.owner.read().unwrap().clone();
    let Some(token) = bearer(&headers) else {
        return unauthorized("missing bearer token (`Authorization: Bearer …`)");
    };
    let Some(grant) = state.store.lookup(&token) else {
        return unauthorized("this turn token is unknown, ended, or expired");
    };
    let payload: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(e) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({"jsonrpc": "2.0", "id": null,
                       "error": {"code": -32700, "message": format!("parse error: {e}")}}),
            )
        }
    };
    match payload {
        Value::Array(messages) => {
            let mut replies = Vec::new();
            for message in messages {
                if let Some(reply) = dispatch(&owner, &grant, message).await {
                    replies.push(reply);
                }
            }
            if replies.is_empty() {
                StatusCode::ACCEPTED.into_response()
            } else {
                json_response(StatusCode::OK, Value::Array(replies))
            }
        }
        message => match dispatch(&owner, &grant, message).await {
            Some(reply) => json_response(StatusCode::OK, reply),
            // A notification (`notifications/initialized`) has no reply; 202 is the Streamable HTTP
            // answer for "accepted, nothing to say".
            None => StatusCode::ACCEPTED.into_response(),
        },
    }
}

/// Route one JSON-RPC message. `None` means "notification or a response we do not need to answer".
async fn dispatch(owner: &Arc<owner::OwnerHub>, grant: &Grant, message: Value) -> Option<Value> {
    let id = message.get("id").cloned().filter(|v| !v.is_null())?;
    let method = message.get("method").and_then(Value::as_str)?.to_string();
    let params = message.get("params").cloned().unwrap_or(Value::Null);

    let result: Result<Value, (i64, String)> = match method.as_str() {
        "initialize" => Ok(json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": SERVER_NAME, "version": crate::VERSION},
            "instructions": "Host tools for this Dunebot turn. Paths are relative to the bot's \
                             workspace; shell_exec takes argv, not a command string."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tool_specs()})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            if name.is_empty() {
                return Some(error_envelope(id, -32602, "tools/call needs a `name`"));
            }
            let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            Ok(call_tool(owner, grant, name, &arguments).await)
        }
        other => return Some(error_envelope(id, -32601, &format!("unknown method `{other}`"))),
    };

    Some(match result {
        Ok(value) => json!({"jsonrpc": "2.0", "id": id, "result": value}),
        Err((code, message)) => error_envelope(id, code, &message),
    })
}

fn error_envelope(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn json_response(status: StatusCode, body: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

fn unauthorized(message: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::WWW_AUTHENTICATE, "Bearer realm=\"duned-harness\""),
        ],
        json!({"jsonrpc": "2.0", "id": null,
               "error": {"code": -32001, "message": message}})
        .to_string(),
    )
        .into_response()
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, value) = raw.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------------------------

/// The advertised schema. This is also the contract docs/HARNESS.md describes.
pub fn tool_specs() -> Vec<Value> {
    vec![
        json!({
            "name": "host_time",
            "description": "The host's current time. Use it instead of guessing a date.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
        }),
        json!({
            "name": "fs_list",
            "description": "List files under the bot's workspace. Paths are relative to the workspace root.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Directory relative to the workspace (default `.`)"},
                    "depth": {"type": "integer", "minimum": 1, "maximum": MAX_LIST_DEPTH, "description": "How many levels to walk (default 1)"}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "fs_read",
            "description": "Read one file from the bot's workspace (relative path), or one of this turn's attached files (absolute path). mode: \"text\" (default) decodes as UTF-8, \"bytes\"/\"base64\" return binary content for attachments and other non-UTF-8 files.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "mode": {"type": "string", "enum": ["text", "bytes", "base64"], "description": "How the content is returned (default text)"},
                    "max_bytes": {"type": "integer", "minimum": 1, "maximum": MAX_ATTACHMENT_READ_BYTES, "description": "Cap on bytes returned (default 64 KiB for text, 1 MiB for bytes/base64)"}
                },
                "required": ["path"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "shell_exec",
            "description": "Run one program. argv only — there is no shell, no globbing and no piping. Runs in the workspace root.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "argv": {
                        "type": "array", "items": {"type": "string"}, "minItems": 1,
                        "maxItems": MAX_SHELL_ARGV,
                        "description": "Program and arguments, e.g. [\"git\", \"status\", \"--short\"]"
                    },
                    "timeout_ms": {"type": "integer", "minimum": 1, "maximum": MAX_SHELL_TIMEOUT.as_millis() as u64}
                },
                "required": ["argv"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "bot_state",
            "description": "This turn's binding: which bot, harness, model and workspace. Read-only.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
        }),
        json!({
            "name": "memory",
            "description": "Your own memory — the note replayed at the start of every future turn \
                            (`memory.md`). `list` reads it back; `add` appends one entry; `replace` \
                            rewrites the entry `match` identifies; `remove` drops it. Keep it a short \
                            list of durable facts and decisions: replace or remove a stale entry \
                            instead of appending a contradiction. A write takes effect on your NEXT \
                            turn, not this one.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list", "add", "replace", "remove"]},
                    "text": {"type": "string", "description": "The entry's text (`add`, `replace`)"},
                    "match": {"type": "string", "description": "A substring of the one entry to change (`replace`, `remove`); it must match exactly one entry"}
                },
                "required": ["action"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ask_owner",
            "description": "Ask the owner a question and wait for the answer. Use it when the next step \
                            needs a human: an approval, a choice, or information only the owner has. \
                            The request appears on the owner's device; this call returns when they \
                            answer, or fails if nobody answers in time. Do not use it for anything \
                            you can decide yourself.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": {
                        "type": "string",
                        "enum": SERVER_REQUEST_METHODS,
                        "description": "Which card the owner's app draws: `approval` (may I do this), \
                                        `clarify` (a question), `sudo`/`secret`/`vault.code` (a secret \
                                        entry), `terminal.read` (read the screen)"
                    },
                    "prompt": {"type": "string", "description": "The question, in one sentence"},
                    "options": {
                        "type": "array", "items": {"type": "string"}, "maxItems": owner::MAX_OPTIONS,
                        "description": "Answer choices, when the question is a choice. Omitted for \
                                        approval, which offers allow-once/deny"
                    },
                    "detail": {"type": "string", "description": "The context the owner needs to answer"}
                },
                "required": ["kind", "prompt"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "use_secret",
            "description": "Spend the one-time handle ask_owner returned for a secret request. The \
                            owner's value is never returned as text: it is placed in the environment \
                            of one command you run (`DUNE_OWNER_SECRET`), or, for an approval-shaped \
                            grant, the owner's choice is reported. A handle works once.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "handle": {"type": "string", "description": "The handle `ask_owner` returned"},
                    "argv": {
                        "type": "array", "items": {"type": "string"}, "minItems": 1,
                        "maxItems": MAX_SHELL_ARGV,
                        "description": "One command to run with the value in its environment, e.g. \
                                        [\"sh\", \"-c\", \"kubectl apply -f ...\"] — write it so it \
                                        reads the value from the environment, not from argv"
                    }
                },
                "required": ["handle"],
                "additionalProperties": false
            }
        }),
    ]
}

/// A tool result, in MCP's shape. Tool failures are `isError: true` *results*, not protocol errors —
/// a model can read the sentence and retry, which a JSON-RPC error would not let it do.
fn text_result(text: &str, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

async fn call_tool(owner: &Arc<owner::OwnerHub>, grant: &Grant, name: &str, arguments: &Value) -> Value {
    let outcome: Result<Value, String> = match name {
        "host_time" => Ok(host_time()),
        "fs_list" => list_tool(grant, arguments),
        "fs_read" => read_tool(grant, arguments),
        "shell_exec" => shell_tool(grant, arguments).await,
        "bot_state" => Ok(bot_state(grant)),
        "memory" => memory_tool(grant, arguments),
        "ask_owner" => ask_owner_tool(owner, arguments).await,
        "use_secret" => use_secret_tool(owner, grant, arguments).await,
        other => return text_result(&format!("unknown tool `{other}`"), true),
    };
    match outcome {
        Ok(value) => text_result(&serde_json::to_string_pretty(&value).unwrap_or_default(), false),
        Err(message) => text_result(&message, true),
    }
}

fn host_time() -> Value {
    let now = SystemTime::now();
    let unix = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let (iso, offset_minutes) = local_iso8601(unix as i64);
    json!({
        "now_unix": unix,
        "now_iso8601": iso,
        "utc_offset_minutes": offset_minutes,
        "host": hostname(),
    })
}

/// `YYYY-MM-DDTHH:MM:SS±HH:MM` in the host's zone, through `libc::localtime_r` — the same call
/// `cli.rs` already uses for the pairing ticket, rather than a new date crate for one string.
fn local_iso8601(unix: i64) -> (String, i32) {
    let secs = unix as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&secs, &mut tm).is_null() };
    if !ok {
        return (format!("{unix} (epoch seconds)"), 0);
    }
    let offset = tm.tm_gmtoff as i32;
    let sign = if offset < 0 { '-' } else { '+' };
    let offset_abs = offset.abs();
    (
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec,
            offset_abs / 3600,
            (offset_abs % 3600) / 60
        ),
        offset / 60,
    )
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "unknown".to_string())
}

fn bot_state(grant: &Grant) -> Value {
    json!({
        "bot": grant.bot_id,
        "driver": grant.driver_id,
        "model": grant.model,
        "workspace": grant.workspace.to_string_lossy(),
        "harness_home": grant.harness_home.to_string_lossy(),
        "turn_active": true,
    })
}

// --- memory -----------------------------------------------------------------------------------

/// One entry's preview in a refusal, so the model can name the entry it meant.
const MEMORY_PREVIEW_CHARS: usize = 90;

/// `memory`: the bot's own document, read and edited in place.
///
/// The entries are the `§`-separated blocks the pane and every other memory surface already use
/// (`crate::bot_docs::ENTRY_DELIMITER`), so the tool speaks the format the owner sees. Matching is a
/// case-insensitive substring, and it must name exactly one entry: a tool that silently picked the
/// first of two matches would rewrite the wrong fact.
fn memory_tool(grant: &Grant, arguments: &Value) -> Result<Value, String> {
    let action = arguments
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let raw = crate::instructions::read_memory_document(&grant.harness_home)?;
    let mut entries = memory_entries(&raw);

    match action {
        "list" => Ok(json!({
            "document": "memory.md",
            "entries": entries,
            "count": entries.len(),
            "bytes": raw.len(),
            "limit_bytes": crate::instructions::MAX_DOCUMENT_BYTES,
        })),
        "add" => {
            let entry = memory_arg(arguments, "text")?;
            if entries.iter().any(|known| known == &entry) {
                return Ok(json!({
                    "action": "add",
                    "changed": false,
                    "reason": "that entry is already in your memory",
                    "count": entries.len(),
                    "bytes": raw.len(),
                }));
            }
            entries.push(entry.clone());
            let saved = memory_save(grant, &entries)?;
            Ok(json!({
                "action": "add",
                "changed": true,
                "entry": entry,
                "count": entries.len(),
                "bytes": saved,
                "limit_bytes": crate::instructions::MAX_DOCUMENT_BYTES,
                "note": "This rides your next turn's context; the rules you are following now are unchanged.",
            }))
        }
        "replace" => {
            let needle = memory_arg(arguments, "match")?;
            let entry = memory_arg(arguments, "text")?;
            let hits = matching_entries(&entries, &needle);
            let index = one_match(&entries, &hits, "replace", &needle)?;
            let replaced = std::mem::replace(&mut entries[index], entry.clone());
            let saved = memory_save(grant, &entries)?;
            Ok(json!({
                "action": "replace",
                "changed": true,
                "replaced": replaced,
                "entry": entry,
                "count": entries.len(),
                "bytes": saved,
                "limit_bytes": crate::instructions::MAX_DOCUMENT_BYTES,
            }))
        }
        "remove" => {
            let needle = memory_arg(arguments, "match")?;
            let hits = matching_entries(&entries, &needle);
            let index = one_match(&entries, &hits, "remove", &needle)?;
            let removed = entries.remove(index);
            let saved = memory_save(grant, &entries)?;
            Ok(json!({
                "action": "remove",
                "changed": true,
                "removed": removed,
                "count": entries.len(),
                "bytes": saved,
                "limit_bytes": crate::instructions::MAX_DOCUMENT_BYTES,
            }))
        }
        other => Err(format!(
            "`action` must be one of list, add, replace, remove; `{other}` is not"
        )),
    }
}

/// The document's entries: one per `§`-separated block, trimmed, empties dropped.
fn memory_entries(text: &str) -> Vec<String> {
    text.split(crate::bot_docs::ENTRY_DELIMITER)
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect()
}

/// The file's text for a set of entries: the same delimiter the pane uses, and the trailing newline
/// every memory document already ends with.
fn memory_text(entries: &[String]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut out = entries.join(crate::bot_docs::ENTRY_DELIMITER);
    out.push('\n');
    out
}

fn memory_arg(arguments: &Value, key: &str) -> Result<String, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("`{key}` is required for this action, and cannot be empty"))
}

fn matching_entries(entries: &[String], needle: &str) -> Vec<usize> {
    let needle = needle.to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.to_lowercase().contains(&needle))
        .map(|(index, _)| index)
        .collect()
}

/// The single entry a `replace`/`remove` names, or the sentence saying why it does not name one.
fn one_match(entries: &[String], hits: &[usize], action: &str, needle: &str) -> Result<usize, String> {
    match hits {
        [] => Err(format!(
            "no entry in your memory contains `{needle}`, so nothing was {action}d. Use `list` to see them."
        )),
        [one] => Ok(*one),
        _ => {
            let previews: Vec<String> = hits
                .iter()
                .map(|index| format!("{}. {}", index + 1, preview(&entries[*index])))
                .collect();
            Err(format!(
                "`{needle}` matches {} entries, so nothing was {action}d — say which one with a longer `match`: {}",
                hits.len(),
                previews.join(" · ")
            ))
        }
    }
}

fn preview(entry: &str) -> String {
    let flat = entry.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MEMORY_PREVIEW_CHARS {
        return flat;
    }
    let mut cut: String = flat.chars().take(MEMORY_PREVIEW_CHARS).collect();
    cut.push('…');
    cut
}

/// Write the entries back and report the document's size, or the refusal that kept it as it was.
fn memory_save(grant: &Grant, entries: &[String]) -> Result<usize, String> {
    let text = memory_text(entries);
    let limit = crate::instructions::MAX_DOCUMENT_BYTES;
    if text.len() > limit {
        return Err(format!(
            "that would make your memory {} bytes of a {limit}-byte ceiling ({} over). Remove or shorten an entry first — `list` shows them.",
            text.len(),
            text.len() - limit
        ));
    }
    crate::instructions::write_memory_document(&grant.harness_home, &text)
        .map_err(|why| format!("{why}; your memory is unchanged"))?;
    Ok(text.len())
}

// --- path confinement -------------------------------------------------------------------------

/// Resolve `rel` inside `root`, or say exactly why not.
///
/// The order matters: syntax first (`..`, absolute, NUL) so a traversal is refused without touching the
/// filesystem, then a component-by-component symlink check, then `canonicalize` + a `starts_with` as
/// the last word. Any one of the three would catch the obvious cases; all three mean a case that slips
/// past one is still caught by another.
fn confined(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel = rel.trim();
    if rel.is_empty() {
        return Err("`path` is empty".to_string());
    }
    if rel.contains('\0') {
        return Err("`path` contains a NUL byte".to_string());
    }
    let requested = Path::new(rel);
    if requested.is_absolute() {
        return Err(format!(
            "`{rel}` is absolute; paths are relative to the bot's workspace"
        ));
    }
    for component in requested.components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            _ => {
                return Err(format!(
                    "`{rel}` contains `..` or a root component; only paths inside the workspace are allowed"
                ))
            }
        }
    }
    let root_real = root.canonicalize().map_err(|e| {
        format!("the bot workspace {} is not readable: {e}", root.display())
    })?;

    let mut relative = PathBuf::new();
    let mut cursor = root_real.clone();
    for component in requested.components() {
        if let Component::Normal(part) = component {
            cursor.push(part);
            relative.push(part);
            match std::fs::symlink_metadata(&cursor) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(format!(
                        "`{}` is a symlink; symlinks are never followed",
                        relative.display()
                    ))
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(format!("no such file: {}", relative.display()))
                }
                Err(e) => return Err(format!("{}: {e}", relative.display())),
            }
        }
    }
    let real = relative_canonical(&root_real, &relative)?;
    if !real.starts_with(&root_real) {
        return Err(format!("`{rel}` resolves outside the bot's workspace"));
    }
    Ok(real)
}

/// `canonicalize` without requiring the path to exist as a whole — but here it must exist, because the
/// symlink walk above already refused a missing component.
fn relative_canonical(root_real: &Path, relative: &Path) -> Result<PathBuf, String> {
    if relative.as_os_str().is_empty() {
        return Ok(root_real.to_path_buf());
    }
    root_real
        .join(relative)
        .canonicalize()
        .map_err(|e| format!("{}: {e}", relative.display()))
}

fn relative_to(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|p| {
            p.components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}

// --- fs_list ----------------------------------------------------------------------------------

fn list_tool(grant: &Grant, arguments: &Value) -> Result<Value, String> {
    let requested = arguments.get("path").and_then(Value::as_str).unwrap_or(".");
    let depth = arguments
        .get("depth")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .clamp(1, MAX_LIST_DEPTH as u64) as u8;
    let root = grant.workspace.canonicalize().map_err(|e| {
        format!("the bot workspace {} is not readable: {e}", grant.workspace.display())
    })?;
    let dir = confined(&root, requested)?;
    let meta = std::fs::metadata(&dir).map_err(|e| format!("{requested}: {e}"))?;
    if !meta.is_dir() {
        return Err(format!("`{requested}` is not a directory"));
    }

    let mut entries = Vec::new();
    let mut truncated = false;
    walk(&root, &dir, depth, &mut entries, &mut truncated);
    Ok(json!({
        "path": relative_to(&root, &dir),
        "entries": entries,
        "truncated": truncated,
    }))
}

fn walk(root: &Path, dir: &Path, depth: u8, entries: &mut Vec<Value>, truncated: &mut bool) {
    if depth == 0 || *truncated {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut names: Vec<PathBuf> = read.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    names.sort();
    for path in names {
        if entries.len() >= MAX_LIST_ENTRIES {
            *truncated = true;
            return;
        }
        // `symlink_metadata` (not `metadata`): a symlink is listed as what it is and never descended.
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        let file_type = meta.file_type();
        let kind = if file_type.is_symlink() {
            "symlink"
        } else if file_type.is_dir() {
            "dir"
        } else {
            "file"
        };
        entries.push(json!({
            "name": path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            "path": relative_to(root, &path),
            "kind": kind,
            "size": if file_type.is_file() { meta.len() } else { 0 },
        }));
        if file_type.is_dir() {
            walk(root, &path, depth - 1, entries, truncated);
        }
    }
}

// --- fs_read ----------------------------------------------------------------------------------

fn read_tool(grant: &Grant, arguments: &Value) -> Result<Value, String> {
    let requested = arguments
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| "`path` is required".to_string())?;
    let mode = arguments
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("text");
    if !matches!(mode, "text" | "bytes" | "base64") {
        return Err(format!(
            "`mode` must be one of \"text\", \"bytes\", \"base64\" (got `{mode}`)"
        ));
    }
    // `text` keeps its old default and ceiling; binary modes default to one mebibyte, because a
    // picture at the per-image cap is exactly one call.
    let default_bytes = if mode == "text" { DEFAULT_READ_BYTES } else { DEFAULT_ATTACHMENT_READ_BYTES };
    let max_allowed = if mode == "text" { MAX_READ_BYTES } else { MAX_ATTACHMENT_READ_BYTES };
    let max_bytes = arguments
        .get("max_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(default_bytes)
        .clamp(1, max_allowed);

    // Two homes a path can live in, decided by its shape and never by guessing:
    //   * a relative path is workspace-confined, exactly as it always was;
    //   * an absolute path is only ever served when it is one of *this turn's* granted
    //     attachment files — the files the owner attached and the prompt named. Anything else
    //     absolute is refused with the rule, so an absolute path cannot widen the token's reach.
    let (path, granted) = if requested.starts_with('/') {
        (granted_attachment(grant, requested)?, true)
    } else {
        let root = grant.workspace.canonicalize().map_err(|e| {
            format!("the bot workspace {} is not readable: {e}", grant.workspace.display())
        })?;
        (confined(&root, requested)?, false)
    };

    let meta = std::fs::metadata(&path).map_err(|e| format!("{requested}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("`{requested}` is not a regular file"));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("{requested}: {e}"))?;
    let root = if granted { None } else { grant.workspace.canonicalize().ok() };
    let shown = match (&root, granted) {
        (Some(r), _) => relative_to(r, &path),
        _ => requested.to_string(),
    };
    let truncated = bytes.len() as u64 > max_bytes;
    let slice = &bytes[..std::cmp::min(bytes.len(), max_bytes as usize)];
    let is_binary = std::str::from_utf8(slice).is_err();
    if truncated && mode != "text" {
        // Binary modes refuse instead of truncating: half a picture is not a picture, and the
        // caller is told how to get the rest (or the whole) instead of receiving a fragment.
        return Err(format!(
            "`{requested}` is {} bytes; raise `max_bytes` (up to {max_allowed}) or read it in a second call",
            bytes.len()
        ));
    }
    let mut result = json!({
        "path": shown,
        "size": meta.len(),
        "bytes_read": slice.len(),
        "truncated": truncated,
        "is_binary": is_binary,
    });
    if mode == "text" {
        result["text"] = json!(String::from_utf8_lossy(slice));
    } else if mode == "bytes" {
        result["bytes"] = json!(slice);
    } else {
        result["base64"] = json!(base64::engine::general_purpose::STANDARD.encode(slice));
    }
    Ok(result)
}

/// Resolve an absolute path against the turn's granted attachment files. Exact match on the
/// canonical form, symlink refusal, regular file — the same three checks `confined` applies, so a
/// granted path cannot become a wider read than the one file it names.
fn granted_attachment(grant: &Grant, requested: &str) -> Result<PathBuf, String> {
    if grant.attachments.is_empty() {
        return Err(format!(
            "`{requested}` is absolute; paths are relative to the bot's workspace"
        ));
    }
    let path = Path::new(requested);
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(format!("`{requested}` is a symlink; symlinks are never followed"));
        }
    }
    let real = path.canonicalize().map_err(|e| {
        format!(
            "`{requested}` is not one of this turn's attached files and cannot be read: {e}"
        )
    })?;
    for granted in &grant.attachments {
        if let Ok(g) = granted.canonicalize() {
            if g == real {
                return Ok(real);
            }
        }
    }
    Err(format!(
        "`{requested}` is absolute and not one of this turn's attached files; paths are relative to the bot's workspace"
    ))
}

// --- shell_exec -------------------------------------------------------------------------------

async fn shell_tool(grant: &Grant, arguments: &Value) -> Result<Value, String> {
    let (argv, timeout) = validated_argv(arguments)?;
    let cwd = grant
        .workspace
        .canonicalize()
        .map_err(|e| format!("the bot workspace {} is not readable: {e}", grant.workspace.display()))?;
    run_argv(&cwd, &argv, timeout, None).await
}

/// Validate a use_secret argv exactly as `shell_exec`'s is validated, so a model cannot smuggle a
/// longer argv, a NUL, or an empty program through the secret path.
fn validated_argv(arguments: &Value) -> Result<(Vec<String>, Duration), String> {
    let argv: Vec<String> = arguments
        .get("argv")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            "`argv` must be an array of strings (argv only — there is no shell, so no command string)"
                .to_string()
        })?
        .iter()
        .map(|v| {
            v.as_str().map(str::to_string).ok_or_else(|| {
                "`argv` must contain only strings".to_string()
            })
        })
        .collect::<Result<_, _>>()?;
    if argv.is_empty() {
        return Err("`argv` is empty".to_string());
    }
    if argv.len() > MAX_SHELL_ARGV {
        return Err(format!("`argv` has more than {MAX_SHELL_ARGV} entries"));
    }
    for arg in &argv {
        if arg.len() > MAX_SHELL_ARG_BYTES {
            return Err(format!("one argv entry is longer than {MAX_SHELL_ARG_BYTES} bytes"));
        }
        if arg.contains('\0') {
            return Err("an argv entry contains a NUL byte".to_string());
        }
    }
    if argv[0].trim().is_empty() {
        return Err("`argv[0]` (the program) is empty".to_string());
    }
    let timeout = arguments
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .map(Duration::from_millis)
        .unwrap_or(DEFAULT_SHELL_TIMEOUT)
        .min(MAX_SHELL_TIMEOUT);
    Ok((argv, timeout))
}

/// The one child runner every argv goes through. `extra_env` is how `use_secret` puts the owner's
/// value into exactly one process — nowhere else, and never into the result.
async fn run_argv(
    cwd: &Path,
    argv: &[String],
    timeout: Duration,
    extra_env: Option<(&str, &str)>,
) -> Result<Value, String> {
    let program = argv[0].trim();
    let started = Instant::now();
    let mut command = tokio::process::Command::new(program);
    command
        .args(&argv[1..])
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if let Some((name, value)) = extra_env {
        command.env(name, value);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not run `{program}`: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    // The read+wait work is in its own scope so its borrow of `child` ends before the timeout arm
    // needs `&mut child` to kill it.
    let outcome = {
        let work = async {
            let (out, err, status) = tokio::join!(
                read_capped(stdout),
                read_capped(stderr),
                child.wait(),
            );
            (out, err, status)
        };
        tokio::time::timeout(timeout, work).await
    };

    match outcome {
        Ok((stdout, stderr, status)) => {
            let status = status.map_err(|e| format!("waiting for `{program}`: {e}"))?;
            Ok(json!({
                "exit_code": status.code(),
                "stdout": stdout.0,
                "stderr": stderr.0,
                "truncated": {"stdout": stdout.1, "stderr": stderr.1},
                "timed_out": false,
                "duration_ms": started.elapsed().as_millis() as u64,
            }))
        }
        Err(_) => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            Ok(json!({
                "exit_code": null,
                "stdout": "",
                "stderr": "",
                "truncated": {"stdout": false, "stderr": false},
                "timed_out": true,
                "timed_out_after_ms": timeout.as_millis() as u64,
                "duration_ms": started.elapsed().as_millis() as u64,
            }))
        }
    }
}

// --- ask_owner / use_secret -------------------------------------------------------------------

/// `ask_owner`: stop the harness until the owner answers. The blocking, the timeout, the queueing
/// and the secret rule all live in `owner.rs`; this is the tool's argument validation and nothing
/// else, so the contract cannot drift between the tool surface and the app bridge.
async fn ask_owner_tool(owner: &Arc<owner::OwnerHub>, arguments: &Value) -> Result<Value, String> {
    let kind = arguments
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| "`kind` is required (one of the cards the owner's app draws)".to_string())?;
    if !owner::is_known_kind(kind) {
        return Err(format!(
            "`kind` must be one of {} — anything else is a card no app can render",
            SERVER_REQUEST_METHODS.join(", ")
        ));
    }
    let prompt = arguments
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let options = arguments.get("options").cloned().filter(|v| !v.is_null());
    let detail = arguments.get("detail").and_then(Value::as_str);
    // `?` here is intentional: an unknown kind or an oversized prompt is a *tool argument* error,
    // not a "the owner did not answer" outcome, and the two must not read the same to a model.
    owner.ask(kind, prompt, options, detail).await
}

/// `use_secret`: spend one handle. The grant never leaves the hub except into one child's
/// environment — never into a tool result, never into a log.
async fn use_secret_tool(
    owner: &Arc<owner::OwnerHub>,
    grant: &Grant,
    arguments: &Value,
) -> Result<Value, String> {
    let handle = arguments
        .get("handle")
        .and_then(Value::as_str)
        .ok_or_else(|| "`handle` is required — the one `ask_owner` returned".to_string())?;
    let owner_grant = owner
        .take_grant(handle)
        .ok_or_else(|| "unknown or already-spent handle; ask the owner again".to_string())?;

    // An approval-shaped grant (a `choice`, no value): spending it reports the owner's decision.
    // Nothing is run, and nothing was handed over — the choice *was* the grant.
    if owner_grant.values.is_empty() {
        return Ok(json!({
            "ok": true,
            "kind": owner_grant.kind,
            "choice": owner_grant.choice,
        }));
    }

    let value = owner_grant
        .selected_value()
        .ok_or_else(|| "the grant holds no usable value".to_string())?;
    // `argv` is required to *use* a value: a secret that cannot be placed anywhere the harness can
    // read it back is the only use that keeps the non-disclosure rule. `validated_argv` re-applies
    // every cap `shell_exec` applies, so the secret path cannot be the loose one.
    let (argv, timeout) = validated_argv(arguments)?;
    let cwd = grant
        .workspace
        .canonicalize()
        .map_err(|e| format!("the bot workspace {} is not readable: {e}", grant.workspace.display()))?;
    let mut result = run_argv(&cwd, &argv, timeout, Some((owner::SECRET_ENV, value.as_str()))).await?;
    // The child may print the value back (a careless `printenv`). Our rule is ours to enforce: the
    // value is redacted from the output we hand back, and the fact it had to be redacted is stated
    // instead of the value itself.
    for field in ["stdout", "stderr"] {
        if let Some(text) = result[field].as_str() {
            if text.contains(value.as_str()) {
                result[field] = json!(text.replace(value.as_str(), "«owner secret»"));
                result["value_redacted"] = json!(true);
            }
        }
    }
    Ok(result)
}

/// Read a child's stream, but only up to the cap — plus one byte to know it was cut. A process that
/// prints a gigabyte must not be able to fill this host's memory through a tool call.
async fn read_capped<R>(stream: Option<R>) -> (String, bool)
where
    R: tokio::io::AsyncRead + Unpin,
{
    let Some(stream) = stream else {
        return (String::new(), false);
    };
    let mut buffer = Vec::new();
    let mut limited = stream.take(MAX_SHELL_OUTPUT + 1);
    if limited.read_to_end(&mut buffer).await.is_err() {
        return (String::new(), false);
    }
    let truncated = buffer.len() as u64 > MAX_SHELL_OUTPUT;
    buffer.truncate(MAX_SHELL_OUTPUT as usize);
    (String::from_utf8_lossy(&buffer).to_string(), truncated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-mcp-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn grant_for(root: &Path, bot: &str) -> Grant {
        let workspace = root.join(bot).join("workspace");
        fs::create_dir_all(&workspace).expect("workspace");
        Grant {
            bot_id: bot.to_string(),
            driver_id: "opencode".to_string(),
            model: Some("test/model".to_string()),
            workspace,
            harness_home: root.join(bot).join("harness"),
            issued: Instant::now(),
            attachments: Vec::new(),
        }
    }

    /// The non-disclosure rule, end to end through the tool itself: a secret the owner typed is
    /// spent by `use_secret`, the child prints it on purpose, and neither the tool result nor the
    /// grant's `Debug` ever carries it — the result says it was redacted instead.
    #[tokio::test]
    async fn a_secret_never_appears_in_the_tool_result() {
        std::env::set_var("DUNE_HARNESS_ASK_TIMEOUT", "5");
        let root = scratch("secret");
        let grant = grant_for(&root, "aria");

        let owner = owner::OwnerHub::new();
        let sink_hub = Arc::clone(&owner);
        owner.attach(Arc::new(move |event| {
            if let owner::OwnerEvent::Request { id, .. } = event {
                sink_hub.answer(id, json!({"answers": {"password": concat!("hunter", "2-ONLY-OWNER")}}));
            }
        }));

        let asked = owner
            .ask("secret", "the vault wants the deploy password", None, None)
            .await
            .expect("the owner answered");
        let handle = asked["handle"].as_str().expect("a one-time handle").to_string();
        assert!(!asked.to_string().contains(concat!("hunter", "2-ONLY-OWNER")), "{asked}");

        // The child echoes the value on both streams; the tool must hand back the redaction, not
        // the value, and say that it had to redact.
        let result = call_tool(
            &owner,
            &grant,
            "use_secret",
            &json!({
                "handle": handle,
                "argv": ["sh", "-c", "echo out:[$DUNE_OWNER_SECRET]; echo err:[$DUNE_OWNER_SECRET] >&2"],
            }),
        )
        .await;
        assert_eq!(result["isError"], false, "{result}");
        let text = result.to_string();
        assert!(!text.contains(concat!("hunter", "2-ONLY-OWNER")), "the secret reached the tool result: {text}");
        let payload = result["content"][0]["text"].as_str().expect("text payload");
        assert!(payload.contains("«owner secret»"), "{payload}");
        assert!(payload.contains("\"value_redacted\": true"), "{payload}");
        assert_eq!(owner.unspent_grants(), 0, "the handle was spent by using it");

        fs::remove_dir_all(&root).ok();
    }

    /// Small HTTP helper: POST one JSON-RPC body with (or without) a bearer, return (status, json).
    async fn post(url: &str, token: Option<&str>, body: Value) -> (u16, Value) {
        let client = reqwest::Client::new();
        let mut request = client.post(url).json(&body);
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let response = request.send().await.expect("http");
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        let json = serde_json::from_str(&text).unwrap_or(Value::Null);
        (status, json)
    }

    /// Call a tool over real HTTP and return (is_error, the text the model would read).
    async fn tool(url: &str, token: &str, name: &str, arguments: Value) -> (bool, String) {
        let (status, reply) = post(
            url,
            Some(token),
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": name, "arguments": arguments}}),
        )
        .await;
        assert_eq!(status, 200, "transport status: {reply}");
        let result = &reply["result"];
        (
            result["isError"].as_bool().unwrap_or(false),
            result["content"][0]["text"].as_str().unwrap_or_default().to_string(),
        )
    }

    #[test]
    fn the_advertised_tools_are_the_ones_the_gateway_implements() {
        let names: Vec<String> = tool_specs()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            names,
            vec!["host_time", "fs_list", "fs_read", "shell_exec", "bot_state", "memory", "ask_owner", "use_secret"]
        );
        for spec in tool_specs() {
            assert_eq!(spec["inputSchema"]["type"], "object", "{spec}");
        }
        // The kinds a model may ask for are exactly the methods the apps answer — spelled out here
        // so a new relay method cannot sneak into the tool's enum unreviewed.
        let kinds: Vec<String> = tool_specs()
            .iter()
            .find(|t| t["name"] == "ask_owner")
            .map(|t| t["inputSchema"]["properties"]["kind"]["enum"].as_array().unwrap().iter().map(|k| k.as_str().unwrap().to_string()).collect())
            .unwrap();
        assert_eq!(kinds, SERVER_REQUEST_METHODS);
    }

    #[test]
    fn a_token_resolves_to_its_own_bot_and_no_other() {
        let root = scratch("tokens");
        let store = TokenStore::new();
        let a = store.issue(grant_for(&root, "aria"));
        let b = store.issue(grant_for(&root, "bruno"));
        assert_eq!(store.lookup(a.value()).map(|g| g.bot_id), Some("aria".to_string()));
        assert_eq!(store.lookup(b.value()).map(|g| g.bot_id), Some("bruno".to_string()));
        assert_eq!(store.active(), 2);

        // Ending A leaves B alone.
        a.end();
        assert!(store.lookup(a.value()).is_none());
        assert!(store.lookup(b.value()).is_some());
        assert_eq!(store.active(), 1);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn dropping_a_token_ends_it() {
        let root = scratch("drop");
        let store = TokenStore::new();
        let value = {
            let token = store.issue(grant_for(&root, "aria"));
            token.value().to_string()
        };
        assert!(store.lookup(&value).is_none(), "a dropped token still worked");
        assert_eq!(store.active(), 0);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_token_has_a_hard_lifetime_independent_of_the_turn() {
        let root = scratch("ttl");
        let store = TokenStore::new();
        let token = store.issue(grant_for(&root, "aria"));
        let issued = Instant::now();
        let grant = Grant { issued, ..store.lookup(token.value()).expect("live") };
        // Fresh: valid. Past the ceiling: not — regardless of the turn still being "open".
        assert!(!expired_at(&grant, issued));
        assert!(!expired_at(&grant, issued + MAX_TOKEN_LIFETIME));
        assert!(expired_at(
            &grant,
            issued + MAX_TOKEN_LIFETIME + Duration::from_secs(1)
        ));
        // And the store itself refuses a grant past the ceiling. `checked_sub` because a machine that
        // booted a minute ago has no `Instant` an hour in the past, and a test must not panic there.
        if let Some(old) = Instant::now().checked_sub(MAX_TOKEN_LIFETIME + Duration::from_secs(1)) {
            store.grants.write().unwrap().get_mut(token.value()).unwrap().issued = old;
            assert!(
                store.lookup(token.value()).is_none(),
                "the store served a grant past its hard lifetime"
            );
        }
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_token_never_prints_itself() {
        let root = scratch("redact");
        let store = TokenStore::new();
        let token = store.issue(grant_for(&root, "aria"));
        let debug = format!("{token:?}");
        let display = format!("{token}");
        assert!(!debug.contains(token.value()), "Debug leaked the token: {debug}");
        assert!(!display.contains(token.value()), "Display leaked the token: {display}");
        assert!(display.contains("redacted"));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_traversal_is_refused_before_the_filesystem_is_touched() {
        let root = scratch("traversal");
        let workspace = root.join("aria/workspace");
        fs::create_dir_all(&workspace).unwrap();
        fs::write(workspace.join("ok.txt"), "fine").unwrap();
        let real = workspace.canonicalize().unwrap();

        assert!(confined(&real, "ok.txt").is_ok());
        assert!(confined(&real, "./ok.txt").is_ok());
        for bad in [
            "../bruno/workspace/secret.txt",
            "..",
            "a/../../b",
            "/etc/passwd",
            "//etc/passwd",
            "",
            "a\0b",
        ] {
            let error = confined(&real, bad).expect_err(&format!("{bad:?} was allowed"));
            assert!(!error.is_empty());
        }
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_symlink_out_of_the_workspace_is_refused_even_when_it_points_inside() {
        let root = scratch("symlink");
        let workspace = root.join("aria/workspace");
        fs::create_dir_all(&workspace).unwrap();
        fs::write(workspace.join("inside.txt"), "inside").unwrap();
        let outside = root.join("bruno/workspace");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "bruno's secret").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("secret.txt"), workspace.join("escape.txt"))
                .unwrap();
            std::os::unix::fs::symlink(workspace.join("inside.txt"), workspace.join("harmless.txt"))
                .unwrap();
            std::os::unix::fs::symlink(&outside, workspace.join("escapecd")).unwrap();
        }
        let real = workspace.canonicalize().unwrap();
        if cfg!(unix) {
            let error = confined(&real, "escape.txt").expect_err("a symlink out must be refused");
            assert!(error.contains("symlink"), "{error}");
            // Refusing to follow symlinks at all is the rule: a link that stays inside is still a
            // link, and "check where it points" is a rule with more ways to be wrong.
            assert!(confined(&real, "harmless.txt").is_err());
            assert!(confined(&real, "escapecd/secret.txt").is_err());
        }
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn fs_read_modes_and_granted_attachments() {
        let root = scratch("fs-read-modes");
        let host = McpHost::start().await.expect("host");
        let url = host.url();

        let mut grant = grant_for(&root, "aria");
        // The picture a prompt attached, outside the workspace: granted for this turn only.
        let attachment_dir = root.join("attachments");
        fs::create_dir_all(&attachment_dir).unwrap();
        let png = attachment_dir.join("upload_a.png");
        fs::write(&png, b"\x89PNG\r\n\x1a\nrest").unwrap();
        // And a file in the workspace, for the relative-path modes.
        fs::write(grant.workspace.join("note.txt"), "hello").unwrap();
        grant.attachments = vec![png.clone()];
        let token = host.store().issue(grant);

        // Text mode, unchanged shape.
        let (is_error, text) = tool(&url, token.value(), "fs_read", json!({"path": "note.txt"})).await;
        assert!(!is_error, "{text}");
        let result: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(result["text"], "hello");
        assert!(result.get("base64").is_none(), "text mode did not grow a base64 field");

        // base64 mode on a granted attachment, by its absolute path.
        let (is_error, text) = tool(
            &url,
            token.value(),
            "fs_read",
            json!({"path": png.to_string_lossy(), "mode": "base64"}),
        )
        .await;
        assert!(!is_error, "{text}");
        let result: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            result["base64"],
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nrest")
        );
        assert_eq!(result["truncated"], false);

        // bytes mode carries the raw bytes.
        let (is_error, text) = tool(
            &url,
            token.value(),
            "fs_read",
            json!({"path": png.to_string_lossy(), "mode": "bytes"}),
        )
        .await;
        assert!(!is_error, "{text}");
        let result: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(result["bytes"], json!(b"\x89PNG\r\n\x1a\nrest"));

        // Binary content in text mode is reported, not mangled silently.
        let (is_error, text) = tool(
            &url,
            token.value(),
            "fs_read",
            json!({"path": png.to_string_lossy(), "mode": "text"}),
        )
        .await;
        assert!(!is_error, "{text}");
        let result: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(result["is_binary"], true);

        // An absolute path that is *not* granted stays refused — the grant is per file, not a pass.
        for path in [
            root.join("attachments").join("other.png").to_string_lossy().to_string(),
            "/etc/hostname".to_string(),
        ] {
            let (is_error, text) = tool(&url, token.value(), "fs_read", json!({"path": path, "mode": "base64"})).await;
            assert!(is_error, "an ungranted absolute path was served: {text}");
        }

        // A bogus mode is a named error, not a silent text fallback.
        let (is_error, text) = tool(&url, token.value(), "fs_read", json!({"path": "note.txt", "mode": "binary"})).await;
        assert!(is_error, "{text}");
        assert!(text.contains("mode"), "{text}");

        host.shutdown().await;
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn the_http_surface_requires_a_live_token_for_everything() {
        let root = scratch("http-auth");
        let host = McpHost::start().await.expect("host");
        let url = host.url();
        assert!(url.starts_with("http://127.0.0.1:"), "not loopback: {url}");

        // No token, unknown token: 401, and the body never echoes what was sent.
        let (status, reply) = post(&url, None, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
        assert_eq!(status, 401);
        assert_eq!(reply["error"]["code"], -32001);
        let (status, _) = post(&url, Some("not-a-token"), json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
        assert_eq!(status, 401);

        let grant = grant_for(&root, "aria");
        let token = host.store().issue(grant);
        let (status, reply) = post(&url, Some(token.value()), json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}})).await;
        assert_eq!(status, 200, "{reply}");
        assert_eq!(reply["result"]["serverInfo"]["name"], SERVER_NAME);
        assert_eq!(reply["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);

        let (status, reply) = post(&url, Some(token.value()), json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).await;
        assert_eq!(status, 200);
        // The advertised list, whatever its length: a literal here breaks on every added tool and
        // says nothing the list itself does not.
        assert_eq!(reply["result"]["tools"].as_array().unwrap().len(), tool_specs().len());

        // Once the turn ends, the same token is dead — the whole point of a per-turn token.
        token.end();
        let (status, _) = post(&url, Some(token.value()), json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"})).await;
        assert_eq!(status, 401, "a token outlived its turn");
        host.shutdown().await;
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn a_token_for_one_bot_cannot_read_another_bots_workspace() {
        let root = scratch("scope");
        let host = McpHost::start().await.expect("host");
        let url = host.url();
        let aria_grant = grant_for(&root, "aria");
        let bruno_grant = grant_for(&root, "bruno");
        let bruno_secret = bruno_grant.workspace.join("secret.txt");
        fs::write(aria_grant.workspace.join("mine.txt"), "aria's file").unwrap();
        fs::write(&bruno_secret, "bruno's secret").unwrap();
        let aria = host.store().issue(aria_grant);
        let bruno = host.store().issue(bruno_grant);

        // A's own file is readable, through A's token.
        let (is_error, text) = tool(&url, aria.value(), "fs_read", json!({"path": "mine.txt"})).await;
        assert!(!is_error, "{text}");
        assert!(text.contains("aria's file"), "{text}");

        // Every way of reaching B's file from A is refused — relative traversal, and the absolute path
        // spelled out, which is the shape a model would try after the first refusal.
        for path in [
            "../bruno/workspace/secret.txt".to_string(),
            "../../bruno/workspace/secret.txt".to_string(),
            bruno_secret.to_string_lossy().to_string(),
        ] {
            let (is_error, text) = tool(&url, aria.value(), "fs_read", json!({"path": path})).await;
            assert!(is_error, "A read B's file via {path}: {text}");
            assert!(!text.contains("bruno's secret"), "the secret leaked: {text}");
        }

        // And the identity a tool reports comes from the token, not the request.
        let (is_error, text) = tool(&url, aria.value(), "bot_state", json!({})).await;
        assert!(!is_error, "{text}");
        let state: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(state["bot"], "aria");
        assert_eq!(state["driver"], "opencode");
        let (_, text) = tool(&url, bruno.value(), "bot_state", json!({})).await;
        let state: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(state["bot"], "bruno");

        // When A's turn ends, A's token stops working entirely — including for tools it used a moment
        // ago. B's is untouched.
        let aria_value = aria.value().to_string();
        aria.end();
        let (status, _) = post(
            &url,
            Some(&aria_value),
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": "host_time", "arguments": {}}}),
        )
        .await;
        assert_eq!(status, 401, "A's token still called tools after its turn ended");
        let (is_error, _) = tool(&url, bruno.value(), "host_time", json!({})).await;
        assert!(!is_error, "ending A's turn ended B's too");
        host.shutdown().await;
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn fs_list_stays_inside_and_does_not_descend_symlinks() {
        let root = scratch("list");
        let host = McpHost::start().await.expect("host");
        let url = host.url();
        let grant = grant_for(&root, "aria");
        fs::create_dir_all(grant.workspace.join("sub")).unwrap();
        fs::write(grant.workspace.join("a.txt"), "a").unwrap();
        fs::write(grant.workspace.join("sub/b.txt"), "b").unwrap();
        let outside = root.join("bruno/workspace");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "secret").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, grant.workspace.join("link")).unwrap();
        let token = host.store().issue(grant);

        let (is_error, text) = tool(&url, token.value(), "fs_list", json!({"depth": 2})).await;
        assert!(!is_error, "{text}");
        let listing: Value = serde_json::from_str(&text).unwrap();
        let paths: Vec<&str> = listing["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["path"].as_str().unwrap())
            .collect();
        assert!(paths.contains(&"a.txt"), "{paths:?}");
        assert!(paths.contains(&"sub/b.txt"), "{paths:?}");
        assert!(!paths.iter().any(|p| p.contains("secret")), "escaped: {paths:?}");
        if cfg!(unix) {
            let link = listing["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["path"] == "link")
                .expect("the symlink is listed as itself");
            assert_eq!(link["kind"], "symlink");
        }

        let (is_error, _) = tool(&url, token.value(), "fs_list", json!({"path": ".."})).await;
        assert!(is_error, "fs_list followed `..` out of the workspace");
        host.shutdown().await;
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn shell_exec_runs_argv_and_refuses_a_command_string() {
        let root = scratch("shell");
        let host = McpHost::start().await.expect("host");
        let url = host.url();
        let token = host.store().issue(grant_for(&root, "aria"));

        // A string instead of an array is the injection-shaped input, and it is refused by shape.
        let (is_error, text) = tool(&url, token.value(), "shell_exec", json!({"argv": "echo hi; rm -rf /"})).await;
        assert!(is_error, "{text}");
        assert!(text.contains("array"), "{text}");

        let (is_error, text) = tool(&url, token.value(), "shell_exec", json!({"argv": ["echo", "hello", "world"]})).await;
        assert!(!is_error, "{text}");
        let result: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(result["exit_code"], 0);
        assert_eq!(result["stdout"], "hello world\n");
        assert_eq!(result["timed_out"], false);

        // No shell means a metacharacter is a literal argument, not a command.
        let (_, text) = tool(&url, token.value(), "shell_exec", json!({"argv": ["printf", "%s", "$HOME;rm -rf /"]})).await;
        let result: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(result["stdout"], "$HOME;rm -rf /");

        // A non-zero exit is a result, not a transport failure.
        let (is_error, text) = tool(&url, token.value(), "shell_exec", json!({"argv": ["false"]})).await;
        assert!(!is_error, "{text}");
        let result: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(result["exit_code"], 1);
        host.shutdown().await;
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn a_hanging_command_is_killed_and_reported_as_timed_out() {
        let root = scratch("timeout");
        let host = McpHost::start().await.expect("host");
        let url = host.url();
        let token = host.store().issue(grant_for(&root, "aria"));
        let started = Instant::now();
        let (is_error, text) = tool(
            &url,
            token.value(),
            "shell_exec",
            json!({"argv": ["sleep", "30"], "timeout_ms": 150}),
        )
        .await;
        assert!(!is_error, "{text}");
        let result: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(result["timed_out"], true, "{text}");
        assert!(started.elapsed() < Duration::from_secs(10), "the timeout did not fire");
        host.shutdown().await;
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn output_is_capped_and_marked_truncated() {
        let root = scratch("cap");
        let host = McpHost::start().await.expect("host");
        let url = host.url();
        let token = host.store().issue(grant_for(&root, "aria"));
        let (_, text) = tool(
            &url,
            token.value(),
            "shell_exec",
            json!({"argv": ["head", "-c", "200000", "/dev/zero"]}),
        )
        .await;
        let result: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(result["truncated"]["stdout"], true, "output was not capped");
        assert!(result["stdout"].as_str().unwrap().len() as u64 <= MAX_SHELL_OUTPUT);
        host.shutdown().await;
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn host_time_and_bot_state_answer_without_arguments() {
        let root = scratch("time");
        let host = McpHost::start().await.expect("host");
        let url = host.url();
        let token = host.store().issue(grant_for(&root, "aria"));
        let (is_error, text) = tool(&url, token.value(), "host_time", json!({})).await;
        assert!(!is_error, "{text}");
        let now: Value = serde_json::from_str(&text).unwrap();
        assert!(now["now_unix"].as_u64().unwrap() > 1_700_000_000);
        assert!(now["now_iso8601"].as_str().unwrap().contains('T'));
        host.shutdown().await;
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn notifications_get_202_and_unknown_methods_get_an_error() {
        let root = scratch("notify");
        let host = McpHost::start().await.expect("host");
        let url = host.url();
        let token = host.store().issue(grant_for(&root, "aria"));
        let (status, _) = post(&url, Some(token.value()), json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
        assert_eq!(status, 202);
        let (status, reply) = post(&url, Some(token.value()), json!({"jsonrpc": "2.0", "id": 9, "method": "resources/list"})).await;
        assert_eq!(status, 200);
        assert_eq!(reply["error"]["code"], -32601);
        host.shutdown().await;
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn a_batch_is_answered_in_one_body() {
        let root = scratch("batch");
        let host = McpHost::start().await.expect("host");
        let url = host.url();
        let token = host.store().issue(grant_for(&root, "aria"));
        let (status, reply) = post(
            &url,
            Some(token.value()),
            json!([
                {"jsonrpc": "2.0", "id": 1, "method": "ping"},
                {"jsonrpc": "2.0", "method": "notifications/initialized"},
                {"jsonrpc": "2.0", "id": 2, "method": "tools/list"}
            ]),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(reply.as_array().unwrap().len(), 2, "{reply}");
        host.shutdown().await;
        fs::remove_dir_all(&root).ok();
    }

    /// The tool list is what an agent sees, so a tool that exists but is unlisted is invisible. Check
    /// every advertised name is dispatchable rather than "unknown tool".
    #[tokio::test]
    async fn every_advertised_tool_dispatches() {
        let root = scratch("discover");
        let host = McpHost::start().await.expect("host");
        let url = host.url();
        let token = host.store().issue(grant_for(&root, "aria"));
        for spec in tool_specs() {
            let name = spec["name"].as_str().unwrap();
            let arguments = match name {
                "fs_read" => json!({"path": "missing.txt"}),
                "shell_exec" => json!({"argv": ["true"]}),
                _ => json!({}),
            };
            let (_, text) = tool(&url, token.value(), name, arguments).await;
            assert!(!text.contains("unknown tool"), "{name}: {text}");
        }
        host.shutdown().await;
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_grant_is_debuggable_without_its_token() {
        // Grants hold no token; this is a regression guard on that property.
        let root = scratch("grantdebug");
        let grant = grant_for(&root, "aria");
        let debug = format!("{grant:?}");
        assert!(debug.contains("aria"));
        assert!(!debug.to_lowercase().contains("bearer"));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_read_cap_is_honoured() {
        let root = scratch("readcap");
        let workspace = root.join("aria/workspace");
        fs::create_dir_all(&workspace).unwrap();
        let mut file = fs::File::create(workspace.join("big.txt")).unwrap();
        file.write_all(&vec![b'x'; 10_000]).unwrap();
        drop(file);
        let grant = grant_for(&root, "aria");
        let value = read_tool(&grant, &json!({"path": "big.txt", "max_bytes": 100})).unwrap();
        assert_eq!(value["bytes_read"], 100);
        assert_eq!(value["truncated"], true);
        assert_eq!(value["size"], 10_000);
        fs::remove_dir_all(&root).ok();
    }

    // --- the memory tool ---------------------------------------------------------------------

    /// The file the turn's context is built from — the one a bot's `memory` writes must land in.
    fn memory_file(root: &Path, bot: &str) -> PathBuf {
        root.join(bot).join("harness").join("instructions").join("memory.md")
    }

    fn result_json(value: &Value) -> Value {
        let text = value["content"][0]["text"].as_str().unwrap_or_default();
        serde_json::from_str(text).unwrap_or_else(|e| panic!("tool result is not JSON ({e}): {text}"))
    }

    #[tokio::test]
    async fn the_memory_tool_edits_the_document_the_turn_reads() {
        let root = scratch("memory-tool");
        let grant = grant_for(&root, "aria");
        let hub = owner::OwnerHub::new();

        let added = call_tool(&hub, &grant, "memory",
                              &json!({"action": "add", "text": "the build box is hermes"})).await;
        assert!(!added["isError"].as_bool().unwrap_or(false), "{added}");
        // The write lands in the instruction document, not a second memory store.
        assert_eq!(fs::read_to_string(memory_file(&root, "aria")).unwrap(),
                   "the build box is hermes\n");

        // One fact, one entry: the same text twice is not a second line.
        let again = call_tool(&hub, &grant, "memory",
                              &json!({"action": "add", "text": "the build box is hermes"})).await;
        assert_eq!(result_json(&again)["changed"], false, "{again}");
        assert_eq!(result_json(&again)["count"], 1, "{again}");

        call_tool(&hub, &grant, "memory",
                  &json!({"action": "add", "text": "the owner's zone is Europe/Berlin"})).await;
        let replaced = call_tool(&hub, &grant, "memory",
                                 &json!({"action": "replace", "match": "hermes",
                                         "text": "the build box is cloudhome"})).await;
        assert_eq!(result_json(&replaced)["replaced"], "the build box is hermes", "{replaced}");
        call_tool(&hub, &grant, "memory",
                  &json!({"action": "remove", "match": "europe/berlin"})).await;

        let listed = call_tool(&hub, &grant, "memory", &json!({"action": "list"})).await;
        let value = result_json(&listed);
        assert_eq!(value["entries"], json!(["the build box is cloudhome"]), "{listed}");
        assert_eq!(value["count"], 1);
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn an_ambiguous_match_changes_nothing() {
        let root = scratch("memory-ambiguous");
        let grant = grant_for(&root, "aria");
        let hub = owner::OwnerHub::new();
        call_tool(&hub, &grant, "memory", &json!({"action": "add", "text": "ssh refuses on the Mac"})).await;
        call_tool(&hub, &grant, "memory", &json!({"action": "add", "text": "ssh works through the bridge"})).await;
        let before = fs::read_to_string(memory_file(&root, "aria")).unwrap();

        let refused = call_tool(&hub, &grant, "memory",
                                &json!({"action": "remove", "match": "ssh"})).await;
        assert_eq!(refused["isError"], true, "{refused}");
        let why = refused["content"][0]["text"].as_str().unwrap();
        assert!(why.contains("matches 2 entries"), "{why}");
        assert!(why.contains("1. ") && why.contains("2. "), "the matches are listed: {why}");
        // Nothing was removed, and nothing else in the document moved.
        assert_eq!(fs::read_to_string(memory_file(&root, "aria")).unwrap(), before);
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn an_over_budget_write_is_refused_before_the_file_changes() {
        let root = scratch("memory-budget");
        let grant = grant_for(&root, "aria");
        let hub = owner::OwnerHub::new();
        call_tool(&hub, &grant, "memory", &json!({"action": "add", "text": "kept"})).await;
        let before = fs::read_to_string(memory_file(&root, "aria")).unwrap();

        let huge = "x".repeat(crate::instructions::MAX_DOCUMENT_BYTES + 10);
        let refused = call_tool(&hub, &grant, "memory", &json!({"action": "add", "text": huge})).await;
        assert_eq!(refused["isError"], true, "an over-budget entry is refused");
        let why = refused["content"][0]["text"].as_str().unwrap();
        assert!(why.contains("ceiling"), "{why}");
        assert_eq!(fs::read_to_string(memory_file(&root, "aria")).unwrap(), before,
                   "a refused write leaves the previous memory in place");
        fs::remove_dir_all(&root).ok();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_symlinked_memory_document_is_neither_read_nor_written_through() {
        let root = scratch("memory-symlink");
        let grant = grant_for(&root, "aria");
        let hub = owner::OwnerHub::new();
        let instructions = root.join("aria/harness/instructions");
        fs::create_dir_all(&instructions).unwrap();
        let secret = root.join("host-file.txt");
        fs::write(&secret, "do not hand this to a model\n").unwrap();
        std::os::unix::fs::symlink(&secret, memory_file(&root, "aria")).unwrap();

        let listed = call_tool(&hub, &grant, "memory", &json!({"action": "list"})).await;
        assert_eq!(listed["isError"], true, "{listed}");
        let refused = call_tool(&hub, &grant, "memory", &json!({"action": "add", "text": "x"})).await;
        assert_eq!(refused["isError"], true, "{refused}");
        assert_eq!(fs::read_to_string(&secret).unwrap(), "do not hand this to a model\n");
        fs::remove_dir_all(&root).ok();
    }
}
