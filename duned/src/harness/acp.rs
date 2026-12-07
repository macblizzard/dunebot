//! A minimal ACP v1 client over a coding-agent child's stdio.
//!
//! The harness gateway's whole job is to hold one of these, so this module is deliberately the
//! smallest thing that can be *correct* rather than a client library:
//!
//!   * **Framing is newline-delimited JSON**, not LSP's `Content-Length`. ACP § transports says one
//!     JSON-RPC message per line on stdin/stdout; a reader that counts bytes would hang on the first
//!     frame an agent writes without a trailing newline, so every line is parsed and a blank line is
//!     skipped rather than treated as an empty message.
//!   * **Correlation is by id, and only by id.** `session/prompt` blocks for the length of a turn
//!     while `session/update` notifications arrive on the same pipe, so a reader that resolved the
//!     *next* reply lines to the *oldest* pending request would cross-wire two concurrent calls. Each
//!     reply is matched to the exact id its own `oneshot` was filed under.
//!   * **An inbound request is not a reply.** The agent calls *us* with `session/request_permission`
//!     (and `fs/*`, `terminal/*` — which we never advertise). Those carry both `id` and `method`;
//!     a parser that only looks for `id` answers them as if the agent had replied, and the agent then
//!     blocks forever waiting for a result that never comes.
//!   * **Unknown fields are ignored everywhere.** The schema is versioned and grows: `_meta`,
//!     `sessionCapabilities`, new `SessionUpdate` variants. A `deny_unknown_fields` on any of these
//!     structs turns a chatty agent into "protocol error" on the next minor schema release.
//!
//! Shutdown is SIGTERM, a grace period, then SIGKILL. The child is spawned `kill_on_drop` as well, so
//! even a panicking caller does not leave a coding agent re-parented and holding a model socket.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{broadcast, mpsc, oneshot};

/// ACP v1 is protocol version 1. A client asks for it and refuses to speak anything else: everything
/// below is written against these field names, and a mismatched major version is not a warning.
pub const PROTOCOL_VERSION: u32 = 1;

// Timeouts are passed in, never defaulted here: `initialize` and `session/new` get 30 s at the call
// site, and `session/prompt` gets **no clock at all** — the turn loop ends it on a silence window
// (600 s by default) or the whole-turn ceiling, so a turn that keeps talking is never cut off. A
// constant here would only be a second place to change the rule.
/// How long SIGTERM gets before SIGKILL.
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);
/// How long SIGKILL gets to be observed before the ladder stops waiting. A killed process is gone
/// as soon as the kernel schedules the signal; this only bounds a pathological reaping delay.
pub const SIGKILL_WAIT: Duration = Duration::from_secs(5);
/// How long a failed check waits for the child's stderr to be drained before quoting it. The pipe is
/// at EOF by then, so the wait is the reader's next scheduling slot; the bound only keeps a child
/// that is still alive from delaying the message it is not part of.
pub const STDERR_DRAIN: Duration = Duration::from_secs(2);

/// What one kill ladder did. `forced` is the fact that matters to a caller deciding whether it had
/// to escalate: `false` means the process group left on SIGTERM (or on its own), `true` means it
/// ignored the ask and was SIGKILLed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KillReport {
    /// A child pid existed and a signal was sent (or the tree was already gone).
    pub signalled: bool,
    /// SIGKILL was needed.
    pub forced: bool,
    /// The process group is observed gone (and the direct child reaped).
    pub exited: bool,
    /// The process-group leader's pid, when there was one.
    pub pid: Option<u32>,
}
/// How long already-queued frames get before the writer is cut. Short on purpose: the reader task
/// holds a sender of its own (it answers inbound requests), so waiting for the queue to *close*
/// would wait for the child to exit — which waits for the pipe we have not closed yet. Five seconds
/// of that on every turn is the kind of stall that reads as "the gateway is slow".
pub const WRITER_DRAIN: Duration = Duration::from_millis(500);

/// One open ACP connection: a child process (or, in tests, an in-memory duplex) plus the two tasks
/// that pump it. Cheap to share behind `Arc`; all methods take `&self`.
pub struct AcpClient {
    next_id: AtomicU64,
    /// Serialized frames queued for the writer task. Unbounded on purpose: a bounded channel would
    /// make `notify` awaitable, and a notification that blocks the event loop is how a cancel is
    /// missed.
    out: mpsc::UnboundedSender<String>,
    pending: Arc<StdMutex<HashMap<u64, oneshot::Sender<Reply>>>>,
    events: broadcast::Sender<Event>,
    closed: Arc<AtomicBool>,
    child: Arc<StdMutex<Option<Child>>>,
    /// Last few stderr lines, for an error message that names what the child said.
    stderr_tail: Arc<StdMutex<Vec<String>>>,
    /// The task holding the child's stderr pipe; awaited when an error message wants its last words.
    stderr_drain: StdMutex<Option<tokio::task::JoinHandle<()>>>,
    writer: tokio::task::JoinHandle<()>,
    reader: tokio::task::JoinHandle<()>,
}

/// A reply to one of our requests: the result, or the agent's JSON-RPC error kept whole.
pub type Reply = Result<Value, RpcError>;

/// What `session/prompt` answered: the stop reason the protocol requires, and the usage block when
/// the agent reported one (kept raw — `harness::usage_from_reply` owns the field-name rules).
#[derive(Debug, Clone, PartialEq)]
pub struct PromptReply {
    pub stop_reason: String,
    pub usage: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    #[serde(default)]
    pub code: i64,
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.message.is_empty() {
            write!(f, "JSON-RPC error {}", self.code)
        } else {
            write!(f, "{} (code {})", self.message, self.code)
        }
    }
}

#[derive(Debug)]
pub enum AcpError {
    Io(String),
    Timeout { method: String, after: Duration },
    Closed,
    Rpc { method: String, error: RpcError },
    Protocol(String),
}

impl std::fmt::Display for AcpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AcpError::Io(m) => write!(f, "acp io: {m}"),
            AcpError::Timeout { method, after } => {
                write!(f, "acp timeout: `{method}` did not answer within {}s", after.as_secs())
            }
            AcpError::Closed => write!(f, "acp: the agent closed its pipe"),
            AcpError::Rpc { method, error } => write!(f, "acp: `{method}` failed: {error}"),
            AcpError::Protocol(m) => write!(f, "acp protocol: {m}"),
        }
    }
}

impl std::error::Error for AcpError {}

/// An already-written `session/prompt` whose reply is awaited by whoever owns the turn.
///
/// The request is sent by [`AcpClient::session_prompt_start`], not on first poll: a correction has to
/// reach the agent while the prompt it interrupts is still in flight. Dropping a wait without
/// awaiting it removes its pending slot, so a reply for a prompt nobody wanted any more is discarded
/// by the reader instead of being mistaken for a notification.
pub struct PromptWait {
    id: u64,
    method: &'static str,
    rx: oneshot::Receiver<Reply>,
    pending: Arc<StdMutex<HashMap<u64, oneshot::Sender<Reply>>>>,
}

impl Future for PromptWait {
    type Output = Result<PromptReply, AcpError>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let this = self.get_mut();
        match std::pin::Pin::new(&mut this.rx).poll(cx) {
            std::task::Poll::Pending => std::task::Poll::Pending,
            std::task::Poll::Ready(Ok(Ok(value))) => std::task::Poll::Ready(Ok(PromptReply {
                stop_reason: value
                    .get("stopReason")
                    .and_then(Value::as_str)
                    .unwrap_or("end_turn")
                    .to_string(),
                usage: value.get("usage").cloned().filter(|u| u.is_object()),
            })),
            std::task::Poll::Ready(Ok(Err(error))) => std::task::Poll::Ready(Err(AcpError::Rpc {
                method: this.method.to_string(),
                error,
            })),
            std::task::Poll::Ready(Err(_)) => std::task::Poll::Ready(Err(AcpError::Closed)),
        }
    }
}

impl Drop for PromptWait {
    fn drop(&mut self) {
        self.pending.lock().unwrap().remove(&self.id);
    }
}

// ---------------------------------------------------------------------------------------------
// Wire types. Every struct is `default`-tolerant and ignores unknown fields (serde's default), so a
// newer schema — new capability flags, new update kinds — parses instead of failing.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct PromptCapabilities {
    pub image: bool,
    pub audio: bool,
    pub embedded_context: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct McpCapabilities {
    pub http: bool,
    pub sse: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentCapabilities {
    pub load_session: bool,
    pub prompt_capabilities: PromptCapabilities,
    pub mcp_capabilities: McpCapabilities,
    /// Kept as raw JSON: `sessionCapabilities` grew during v1 (`list`, `delete`, `resume`, `close`,
    /// `systemPrompt`), and pinning it to a struct here would only mean a second deserializer to keep
    /// in step. The gateway reads the flags it needs through the helpers below.
    #[serde(default)]
    pub session_capabilities: Value,
}

impl AgentCapabilities {
    /// Whether `session/new` accepts a `systemPrompt`. ACP forbids sending it otherwise, so this is a
    /// gate, not a preference: a persona sent to an agent that does not advertise it is ignored at
    /// best and a validation error at worst.
    pub fn accepts_system_prompt(&self) -> bool {
        self.session_capabilities
            .get("systemPrompt")
            .map(|v| !v.is_null())
            .unwrap_or(false)
    }

    pub fn supports_mcp_http(&self) -> bool {
        self.mcp_capabilities.http
    }
}

/// What `session/load` answered. `session_id` is the id later turns address; `modes` is the
/// agent's declaration of what the loaded session still supports.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionLoad {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub modes: Vec<String>,
    /// The session-scoped options the agent offers, including a reasoning/thinking level when it
    /// has one (`session/new` and `session/load` both carry this array). Kept so a turn can set
    /// the owner's Settings → Chat switch on a session that was opened before the switch moved.
    #[serde(default)]
    pub config_options: Vec<Value>,
}

/// The session-scoped options a `session/new` or `session/load` reply carries.
pub fn config_options(value: &Value) -> Vec<Value> {
    value
        .get("configOptions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The reasoning option to change, and the value that sets it, from a session's config options.
///
/// The category is the contract (`omp` calls it `thought_level`), with the id and name checked as
/// the fallback. `off` asks for an honest off — `off`/`none`/`disabled`/`false` — and returns
/// `None` when the agent offers none, rather than pretending `low` is off. Restoring asks for
/// `auto`/`default`, then the first non-off value.
///
/// One function, tested against the shapes omp and opencode actually answer, because the two
/// drivers name the same idea differently and a second parser would drift.
pub fn reasoning_setting(options: &[Value], off: bool) -> Option<(String, String)> {
    let is_off = |value: &str| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "off" | "none" | "disabled" | "false" | "no"
        )
    };
    let option = options.iter().find(|option| {
        let category = option.get("category").and_then(Value::as_str).unwrap_or("");
        let id = option.get("id").and_then(Value::as_str).unwrap_or("");
        let name = option.get("name").and_then(Value::as_str).unwrap_or("");
        if category.eq_ignore_ascii_case("thought_level") || category.eq_ignore_ascii_case("reasoning") {
            return true;
        }
        let words = format!("{id} {name}").to_ascii_lowercase();
        words.contains("thinking") || words.contains("reasoning")
    })?;
    let id = option.get("id").and_then(Value::as_str)?.to_string();
    let current = option.get("currentValue").and_then(Value::as_str).unwrap_or("");
    let choices: Vec<String> = option
        .get("options")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.get("value").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if off {
        if is_off(current) {
            return None;
        }
        return choices
            .iter()
            .find(|value| is_off(value))
            .map(|value| (id, value.clone()));
    }
    if !is_off(current) {
        return None;
    }
    let preferred = choices.iter().find(|value| {
        matches!(value.trim().to_ascii_lowercase().as_str(), "auto" | "default")
    });
    preferred
        .or_else(|| choices.iter().find(|value| !is_off(value)))
        .map(|value| (id, value.clone()))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct AuthMethod {
    pub id: String,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InitializeResult {
    pub protocol_version: u32,
    pub agent_capabilities: AgentCapabilities,
    pub auth_methods: Vec<AuthMethod>,
    pub agent_info: Option<AgentInfo>,
}

impl Default for InitializeResult {
    fn default() -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            agent_capabilities: AgentCapabilities::default(),
            auth_methods: Vec::new(),
            agent_info: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionUpdate {
    #[serde(rename = "sessionUpdate")]
    pub kind: String,
    #[serde(default)]
    pub content: Option<Value>,
    /// Everything, so a consumer can read fields we do not model (tool call status, plan entries)
    /// without this module knowing about them.
    #[serde(flatten)]
    pub raw: serde_json::Map<String, Value>,
}

impl SessionUpdate {
    /// The ACP `sessionUpdate` discriminator for the agent's own answer.
    pub const ASSISTANT_TEXT: &'static str = "agent_message_chunk";
    /// …and for its internal reasoning, which is a *separate* stream and never the answer.
    /// (`agent_thought` is the v2 whole-message upsert for the same channel; it is classified with
    /// the chunk so a driver that sends the full message cannot land in the reply either.)
    pub const THOUGHT: &'static str = "agent_thought_chunk";
    pub const THOUGHT_MESSAGE: &'static str = "agent_thought";
    pub const TOOL_CALL: &'static str = "tool_call";
    /// ACP has no separate `tool_result` variant: the result of a call — its status and output — is
    /// carried by the update that follows the call, so this is the tool-result channel.
    pub const TOOL_RESULT: &'static str = "tool_call_update";
    pub const PLAN: &'static str = "plan";
    /// The agent's own account of how full the context is for the request it just built: `used` of
    /// `size`. It is a measurement of the *request*, so it is neither the assistant's words nor the
    /// conversation's spend — a consumer that puts it in `text` has invented an answer.
    pub const USAGE: &'static str = "usage_update";

    /// The text of a `*_message_chunk` / `*_thought_chunk`, if this update is one.
    ///
    /// Both chunk kinds carry text, so this alone cannot tell the answer from the reasoning: pair
    /// it with [`SessionUpdate::class`], which is what every consumer does.
    pub fn text(&self) -> Option<&str> {
        self.content
            .as_ref()
            .filter(|c| c.get("type").and_then(Value::as_str) == Some("text"))
            .and_then(|c| c.get("text"))
            .and_then(Value::as_str)
    }

    /// The tool call this update belongs to, whichever spelling the driver used. `tool_call` and
    /// `tool_call_update` both carry it, and it is what lets the turn tell a running tool (work)
    /// from a wedged child (silence).
    pub fn tool_call_id(&self) -> Option<&str> {
        self.raw
            .get("toolCallId")
            .and_then(Value::as_str)
            .or_else(|| self.raw.get("tool_call_id").and_then(Value::as_str))
            .filter(|id| !id.is_empty())
    }

    /// Whether this update closes its tool call. ACP reports the end as `status`, so an unknown or
    /// missing status is treated as *still running*: a turn that guesses "finished" would cancel a
    /// live tool, and a turn that guesses "running" only waits for the ceiling.
    pub fn tool_call_finished(&self) -> bool {
        matches!(
            self.raw.get("status").and_then(Value::as_str),
            Some("completed") | Some("failed") | Some("cancelled")
        )
    }

    /// What this update *is*, from its own discriminator — never inferred from whether a `content`
    /// block happens to carry text. An unknown kind is [`UpdateClass::Other`], reported on the
    /// `update` event but never as the assistant's words.
    pub fn class(&self) -> UpdateClass {
        match self.kind.as_str() {
            Self::ASSISTANT_TEXT => UpdateClass::AssistantText,
            Self::THOUGHT | Self::THOUGHT_MESSAGE => UpdateClass::Thought,
            Self::TOOL_CALL => UpdateClass::ToolCall,
            Self::TOOL_RESULT => UpdateClass::ToolResult,
            Self::PLAN => UpdateClass::Plan,
            Self::USAGE => UpdateClass::Usage,
            _ => UpdateClass::Other,
        }
    }

    /// The context gauge a `usage_update` carries: `used` of `size`.
    ///
    /// ACP's `UsageUpdate` names the two fields `used` and `size`; the dialects that spell them
    /// `usedTokens` / `sizeTokens` are read too, so one helper covers both. `None` when this update
    /// is not a usage update, when it names no gauge, or when it names a `size` of zero — a window
    /// of nothing is not a denominator.
    pub fn usage(&self) -> Option<(u64, u64)> {
        if self.kind != Self::USAGE {
            return None;
        }
        let field = |keys: &[&str]| -> Option<u64> {
            keys.iter().find_map(|key| {
                let number = match self.raw.get(*key)? {
                    Value::Number(n) => n.as_f64(),
                    // Some agents send their numbers as strings.
                    Value::String(s) => s.trim().parse::<f64>().ok(),
                    _ => None,
                }?;
                (number.is_finite() && number >= 0.0).then(|| number.round() as u64)
            })
        };
        let used = field(&["used", "usedTokens", "used_tokens"])?;
        let size = field(&["size", "sizeTokens", "size_tokens"])?;
        (size > 0).then_some((used, size))
    }
}

/// The `session/update` kinds this gateway distinguishes, and where each one goes.
///
/// ACP has no `error` session update: a failed turn arrives as a JSON-RPC error reply or a closed
/// child, which [`crate::harness`] already reports as its own `error` event. Everything not named
/// here is `Other` — kept on the raw `update` object, never on the reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateClass {
    /// `agent_message_chunk` — the agent's answer, the only source of `message.delta`.
    AssistantText,
    /// `agent_thought_chunk` (and the v2 `agent_thought`) — internal reasoning, `message.thought`.
    Thought,
    /// `tool_call` — a call starting.
    ToolCall,
    /// `tool_call_update` — that call's progress and result.
    ToolResult,
    /// `plan` — the agent's own task list; no app draws it, so it stays on `update`.
    Plan,
    /// `usage_update` — the agent's own `used` of `size` for the request it just built. The
    /// composer's gauge, recorded on the turn and never published as an answer.
    Usage,
    /// A kind this build does not model (a later schema, an agent's own extension).
    Other,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolCallRef {
    pub tool_call_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PermissionOption {
    pub option_id: String,
    #[serde(default)]
    pub name: String,
    /// `allow_once` | `allow_always` | `reject_once` | `reject_always`, per schema. Kept as a string
    /// because a fifth kind in a later schema must not fail the parse.
    #[serde(default)]
    pub kind: String,
}

impl PermissionOption {
    pub fn allows(&self) -> bool {
        self.kind.starts_with("allow")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PermissionRequest {
    pub session_id: String,
    pub tool_call: ToolCallRef,
    pub options: Vec<PermissionOption>,
}

impl PermissionRequest {
    /// The option a headless gateway picks when nobody is watching: the narrowest allow, else cancel.
    /// `allow_once` is preferred over `allow_always` so an unattended turn does not widen a bot's
    /// permissions for every later turn.
    pub fn default_option(&self) -> Option<&PermissionOption> {
        self.options
            .iter()
            .find(|o| o.kind == "allow_once")
            .or_else(|| self.options.iter().find(|o| o.allows()))
    }

    /// The option to answer with when the owner has set the host to allow everything: the request's
    /// own `allow_always` first, then `allow_once`, then any allow it offered. Every id here came
    /// from the request itself — a harness that names its buttons `allow-always` or `approve` is
    /// answered with that name, never with a token this host guessed. `None` means the agent offered
    /// no allowance at all, and the caller must fall back to asking the owner rather than inventing
    /// consent.
    pub fn always_option(&self) -> Option<&PermissionOption> {
        self.options
            .iter()
            .find(|o| o.kind == "allow_always")
            .or_else(|| self.options.iter().find(|o| o.kind == "allow_once"))
            .or_else(|| self.options.iter().find(|o| o.allows()))
    }
}

/// What a client sees from the agent. `Permission` carries the request's own JSON-RPC id so a UI can
/// answer *that* request, and only that one.
#[derive(Debug, Clone)]
pub enum Event {
    Update { session_id: String, update: SessionUpdate },
    Permission { id: Value, request: PermissionRequest },
    Notification { method: String, params: Value },
    Closed { reason: String },
}

/// One parsed line, with no I/O — the unit tests for framing and correlation run on this.
#[derive(Debug, Clone)]
pub enum Routed {
    Reply { id: u64, result: Reply },
    Request { id: Value, method: String, params: Value },
    Notification { method: String, params: Value },
    /// A line that is not JSON-RPC we understand. Agents do print banners on stdout by mistake; a
    /// single junk line must not take the connection down.
    Ignored(String),
}

/// Route one line of the child's stdout.
pub fn route_line(line: &str) -> Routed {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Routed::Ignored(String::new());
    }
    let value: Value = match serde_json::from_str(trimmed) {
        Ok(value) => value,
        Err(_) => return Routed::Ignored(trimmed.to_string()),
    };
    let object = match value.as_object() {
        Some(object) => object,
        None => return Routed::Ignored(trimmed.to_string()),
    };
    let id = object.get("id").cloned().filter(|v| !v.is_null());
    let method = object.get("method").and_then(Value::as_str).map(str::to_string);
    let params = object.get("params").cloned().unwrap_or(Value::Null);

    match (id, method) {
        (Some(id), Some(method)) => Routed::Request { id, method, params },
        (Some(id), None) => {
            let id = match id.as_u64() {
                Some(id) => id,
                // An id we never issued (or a string id from a different client). There is nothing to
                // resolve; dropping it is the only safe answer.
                None => return Routed::Ignored(trimmed.to_string()),
            };
            let result = match object.get("error") {
                Some(error) if !error.is_null() => Err(serde_json::from_value(error.clone())
                    .unwrap_or_else(|_| RpcError { code: 0, message: error.to_string(), data: None })),
                _ => Ok(object.get("result").cloned().unwrap_or(Value::Null)),
            };
            Routed::Reply { id, result }
        }
        (None, Some(method)) => Routed::Notification { method, params },
        (None, None) => Routed::Ignored(trimmed.to_string()),
    }
}


/// `DUNE_ACP_TRACE=1` prints every line written to and read from a harness child, prefixed. It is a
/// debugging seam for a child that never answers, and silent by default.
pub(crate) fn trace(direction: &str, line: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("DUNE_ACP_TRACE").map(|v| v.trim() == "1").unwrap_or(false)) {
        return;
    }
    let clipped: String = line.chars().take(160).collect();
    eprintln!("acp {direction}: {clipped}");
}

impl AcpClient {
    /// Spawn `program args…` with `env` and `cwd`, and speak ACP over its stdio.
    pub fn spawn(
        program: &str,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
    ) -> Result<Self, AcpError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .envs(env.iter().map(|(k, v)| (k.clone(), v.clone())))
            .current_dir(cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            // Stderr is drained, not parsed: an agent's logs go to stderr, and a full pipe would
            // block the agent mid-turn. The tail is kept for error messages (`stderr_tail`).
            .kill_on_drop(true);
        // Its own process group. Harnesses spawn children (a shell, a language server, a tool
        // runner), and a Stop must reach the whole tree: signalling only the direct pid leaves a
        // grandchild holding the model socket. `process_group(0)` makes the child the leader of a
        // group whose id is its own pid, which is what `killpg` below uses.
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command
            .spawn()
            .map_err(|e| AcpError::Io(format!("spawn `{program}`: {e}")))?;
        trace("spawn", &format!("{program} {args:?} cwd={} pid={:?}", cwd.display(), child.id()));
        let stdin = child.stdin.take().ok_or(AcpError::Closed)?;
        let stdout = child.stdout.take().ok_or(AcpError::Closed)?;
        let stderr = child.stderr.take();
        let client = Self::from_parts(stdin, stdout);
        let tail = Arc::clone(&client.stderr_tail);
        let drain = stderr.map(|stderr| {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let mut tail = tail.lock().unwrap();
                    if tail.len() >= STDERR_TAIL {
                        tail.remove(0);
                    }
                    // Never the token, never the prompt: the harness binds no secret to the child's
                    // environment, and the MCP token reaches it only in the session/new params.
                    tail.push(line);
                }
            })
        });
        *client.stderr_drain.lock().unwrap() = drain;
        *client.child.lock().unwrap() = Some(child);
        Ok(client)
    }

    /// Build a client over any reader/writer pair — the in-memory duplex used by the unit tests, or a
    /// transport someone else opened.
    pub fn from_parts<W, R>(writer: W, reader: R) -> Self
    where
        W: AsyncWrite + Send + Unpin + 'static,
        R: AsyncRead + Send + Unpin + 'static,
    {
        let (out, mut out_rx) = mpsc::unbounded_channel::<String>();
        let (events, _) = broadcast::channel::<Event>(256);
        let pending: Arc<StdMutex<HashMap<u64, oneshot::Sender<Reply>>>> =
            Arc::new(StdMutex::new(HashMap::new()));
        let closed = Arc::new(AtomicBool::new(false));

        let writer_task = tokio::spawn(async move {
            let mut writer = writer;
            while let Some(line) = out_rx.recv().await {
                trace("->", &line);
                if writer.write_all(format!("{line}\n").as_bytes()).await.is_err() {
                    break;
                }
                if writer.flush().await.is_err() {
                    break;
                }
            }
            // Dropping `writer` closes the child's stdin, which is how a well-behaved CLI learns to
            // exit without needing the signal.
            let _ = writer.shutdown().await;
        });

        let reader_task = {
            let pending = Arc::clone(&pending);
            let events = events.clone();
            let closed = Arc::clone(&closed);
            // The reader needs its own way to answer an inbound request: a malformed permission
            // request, or a method we never advertised, must still get a JSON-RPC reply or the agent
            // waits forever. It borrows the same outbound queue the writer drains.
            let out = out.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(reader).lines();
                loop {
                    match lines.next_line().await {
                        Ok(Some(line)) => {
                            if line.trim().is_empty() {
                                continue;
                            }
                            trace("<-", &line);
                            match route_line(&line) {
                                Routed::Reply { id, result } => {
                                    if let Some(tx) = pending.lock().unwrap().remove(&id) {
                                        let _ = tx.send(result);
                                    }
                                }
                                Routed::Request { id, method, params } => {
                                    if method == "session/request_permission" {
                                        match serde_json::from_value::<PermissionRequest>(params) {
                                            Ok(request) => {
                                                let _ = events.send(Event::Permission { id, request });
                                            }
                                            Err(e) => {
                                                // Unanswerable: release the agent instead of leaving
                                                // it blocked on a result nobody will send.
                                                eprintln!(
                                                    "harness: malformed permission request ({e}); \
                                                     answering cancelled"
                                                );
                                                let frame = json!({"jsonrpc": "2.0", "id": id,
                                                    "result": {"outcome": {"outcome": "cancelled"}}});
                                                let _ = out.send(frame.to_string());
                                            }
                                        }
                                    } else {
                                        // We advertise no fs/terminal/elicitation capability, so the
                                        // only correct answer is "method not found" — immediately.
                                        eprintln!("harness: agent called unadvertised `{method}`");
                                        let frame = json!({"jsonrpc": "2.0", "id": id, "error": {
                                            "code": -32601, "message": format!("`{method}` is not supported by this client")
                                        }});
                                        let _ = out.send(frame.to_string());
                                    }
                                }
                                Routed::Notification { method, params } => {
                                    if method == "session/update" {
                                        let session_id = params
                                            .get("sessionId")
                                            .and_then(Value::as_str)
                                            .unwrap_or_default()
                                            .to_string();
                                        match params
                                            .get("update")
                                            .cloned()
                                            .map(serde_json::from_value::<SessionUpdate>)
                                        {
                                            Some(Ok(update)) => {
                                                let _ = events.send(Event::Update { session_id, update });
                                            }
                                            Some(Err(e)) => eprintln!(
                                                "harness: unparsable session/update (ignored): {e}"
                                            ),
                                            None => {}
                                        }
                                    } else if !method.starts_with("$/") {
                                        let _ = events.send(Event::Notification { method, params });
                                    }
                                }
                                Routed::Ignored(line) => {
                                    if !line.is_empty() {
                                        eprintln!("harness: non-protocol line from agent: {line}");
                                    }
                                }
                            }
                        }
                        Ok(None) => break,
                        Err(e) => {
                            eprintln!("harness: read error from agent: {e}");
                            break;
                        }
                    }
                }
                closed.store(true, Ordering::SeqCst);
                // Drop every waiter rather than let them hit their own timeouts: a closed pipe is a
                // fact, and saying so immediately is one fewer 60-second stall. Dropping the sender
                // (instead of answering with an invented error) makes `call` report `Closed`, which is
                // what happened — not a refusal from a method the agent never ran.
                drop(pending.lock().unwrap().drain().collect::<Vec<_>>());
                let _ = events.send(Event::Closed {
                    reason: "agent exited or closed stdout".to_string(),
                });
            })
        };

        Self {
            next_id: AtomicU64::new(1),
            out,
            pending,
            events,
            closed,
            child: Arc::new(StdMutex::new(None)),
            stderr_tail: Arc::new(StdMutex::new(Vec::new())),
            stderr_drain: StdMutex::new(None),
            writer: writer_task,
            reader: reader_task,
        }
    }

    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// The direct child's pid, while it has one. With [`Self::spawn`] it is also the process-group
    /// id of everything the harness started, which is what a Stop ladder signals.
    pub fn pid(&self) -> Option<u32> {
        self.child.lock().unwrap().as_ref().and_then(Child::id)
    }

    /// End the child **and everything it spawned**: SIGTERM to the process group, [`SHUTDOWN_GRACE`]
    /// to leave, then SIGKILL to the group when it does not. Idempotent and safe to race another
    /// caller — every signal is to a group id, and a dead group is a no-op.
    ///
    /// This is the ladder a Stop uses; `close`/`shutdown` use it too, so a cancelled turn and a
    /// finished one leave the same way.
    pub async fn kill_group(&self, grace: Duration) -> KillReport {
        kill_tree(&self.child, &self.closed, grace).await
    }

    /// Send SIGTERM to the process group without waiting. Used by [`Self::kill_group`] and available
    /// to a caller that wants to ask first and wait elsewhere.
    #[cfg(unix)]
    pub fn signal_tree(&self, signal: i32) {
        if let Some(pid) = self.pid() {
            unsafe {
                libc::killpg(pid as libc::pid_t, signal);
            }
        }
    }

    /// The last few stderr lines, for an error message that says what the child complained about.
    pub fn stderr_tail(&self) -> Vec<String> {
        self.stderr_tail.lock().unwrap().clone()
    }

    /// The last few stderr lines, after the drain task has finished.
    ///
    /// `stderr_tail` is a race by construction: the drain is a task of its own, and a child that
    /// exits closes stdout, which fails the handshake, before the stderr reader has necessarily been
    /// scheduled. A caller quoting the child in an error message awaits this instead, so the tail is
    /// not empty merely because the reader lost. `grace` bounds the wait for a child that is still
    /// alive and may complain later.
    pub async fn stderr_tail_drained(&self, grace: Duration) -> Vec<String> {
        let drain = self.stderr_drain.lock().unwrap().take();
        if let Some(drain) = drain {
            let _ = tokio::time::timeout(grace, drain).await;
        }
        self.stderr_tail()
    }

    fn send(&self, frame: Value) -> Result<(), AcpError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(AcpError::Closed);
        }
        self.out
            .send(frame.to_string())
            .map_err(|_| AcpError::Closed)
    }

    /// Send a request and wait for *its* reply. The id is allocated before the frame is written, so a
    /// reply that lands before the writer task has even flushed still finds its slot.
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AcpError> {
        self.call_maybe(method, params, Some(timeout)).await
    }

    /// The same request with **no clock of its own**: the caller ends the wait.
    ///
    /// This is what `session/prompt` uses. ACP has no server-side deadline, and the only honest
    /// measure of a long turn is whether the agent is still saying something — a number chosen for
    /// chat replies cancels real work (a build, a research pass) at ten minutes. The turn loop holds
    /// an idle window and a whole-turn ceiling and can cancel through `session/cancel`; a timeout
    /// buried in the request cannot tell "working" from "stuck".
    pub async fn call_unbounded(&self, method: &str, params: Value) -> Result<Value, AcpError> {
        self.call_maybe(method, params, None).await
    }

    async fn call_maybe(
        &self,
        method: &str,
        params: Value,
        timeout: Option<Duration>,
    ) -> Result<Value, AcpError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let reply = match timeout {
            Some(after) => match tokio::time::timeout(after, rx).await {
                Ok(reply) => reply,
                Err(_) => {
                    self.pending.lock().unwrap().remove(&id);
                    return Err(AcpError::Timeout { method: method.to_string(), after });
                }
            },
            None => rx.await,
        };
        match reply {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(AcpError::Rpc { method: method.to_string(), error }),
            // The sender was dropped: the reader task gave up on the whole connection.
            Err(_) => Err(AcpError::Closed),
        }
    }

    /// A JSON-RPC notification: no id, no reply, not even an error if the agent dislikes it.
    pub fn notify(&self, method: &str, params: Value) -> Result<(), AcpError> {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    pub fn initialize(&self, timeout: Duration) -> impl std::future::Future<Output = Result<InitializeResult, AcpError>> + '_ {
        let params = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "clientCapabilities": {
                // The gateway serves no fs/terminal to the agent: the agent has its own file tools,
                // and claiming these would oblige us to answer requests we do not implement.
                "fs": {"readTextFile": false, "writeTextFile": false},
                "terminal": false
            },
            "clientInfo": {"name": "duned", "version": crate::VERSION}
        });
        async move {
            let value = self.call("initialize", params, timeout).await?;
            let parsed: InitializeResult = serde_json::from_value(value)
                .map_err(|e| AcpError::Protocol(format!("initialize result: {e}")))?;
            // ACP § initialize ends the handshake with the client's `notifications/initialized`.
            // It is a notification (no id, no reply) and the LSP-style frame carries no params.
            // `codex-acp` refuses `session/new` until it has seen it — opencode and omp tolerate
            // its absence, which is why the omission went unnoticed — so it is sent here, after a
            // successful result and never after a failed one: a refused `initialize` has no
            // handshake to confirm.
            self.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
            Ok(parsed)
        }
    }

    /// `session/new`. `mcp_servers` is the ACP `McpServer` array — for us exactly one HTTP entry
    /// carrying the turn's bearer token.
    pub async fn session_new(
        &self,
        cwd: &Path,
        mcp_servers: Value,
        system_prompt: Option<&str>,
        timeout: Duration,
    ) -> Result<String, AcpError> {
        self.session_new_info(cwd, mcp_servers, system_prompt, timeout)
            .await
            .map(|(session, _)| session)
    }

    /// `session/new`, keeping the session-scoped config options it reports.
    ///
    /// The options matter to the owner's reasoning switch: a harness that advertises
    /// `thinking`/`effort` (omp calls its category `thought_level`) is switched off through
    /// `session/set_config_option`, and the array is the only honest list of what it accepts.
    pub async fn session_new_info(
        &self,
        cwd: &Path,
        mcp_servers: Value,
        system_prompt: Option<&str>,
        timeout: Duration,
    ) -> Result<(String, Vec<Value>), AcpError> {
        let mut params = json!({
            "cwd": cwd.to_string_lossy(),
            "mcpServers": mcp_servers,
        });
        if let Some(prompt) = system_prompt.filter(|p| !p.trim().is_empty()) {
            // ACP's `session/new` `systemPrompt` is `{mode, content}` where `content` is a
            // **content-block array**, not a bare string: codex-acp validates it with a schema and
            // answers a string with `Invalid params (-32602)`. `mode` is `append` because that is
            // the only mode the adapter accepts today (its own error for `replace` says so).
            params["systemPrompt"] = json!({
                "mode": "append",
                "content": [{"type": "text", "text": prompt}],
            });
        }
        let value = self.call("session/new", params, timeout).await?;
        let session = value
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| AcpError::Protocol("session/new returned no sessionId".to_string()))?;
        Ok((session, config_options(&value)))
    }

    /// `session/set_config_option` — one session-scoped setting, e.g. its thinking level.
    ///
    /// ACP's shape is `{sessionId, configId, value}`; the reply is the updated option array, which
    /// this discards. A caller that asks for an option the agent never advertised gets its own
    /// `-32602`, and `harness::apply_reasoning` treats that as "this harness has no such switch".
    pub async fn set_config_option(
        &self,
        session_id: &str,
        config_id: &str,
        value: &str,
        timeout: Duration,
    ) -> Result<Value, AcpError> {
        self.call(
            "session/set_config_option",
            json!({"sessionId": session_id, "configId": config_id, "value": value}),
            timeout,
        )
        .await
    }

    /// `session/load` — reopen a session id a *previous* child created. Only sent when
    /// `initialize` advertised `loadSession`; the reply's own `sessionId` is what later turns
    /// address, and `modes` records what the agent said it still offers for it.
    pub async fn session_load(
        &self,
        cwd: &Path,
        mcp_servers: Value,
        session_id: &str,
        timeout: Duration,
    ) -> Result<SessionLoad, AcpError> {
        let value = self
            .call(
                "session/load",
                json!({
                    "cwd": cwd.to_string_lossy(),
                    "mcpServers": mcp_servers,
                    "sessionId": session_id,
                }),
                timeout,
            )
            .await?;
        let parsed: SessionLoad = serde_json::from_value(value)
            .map_err(|e| AcpError::Protocol(format!("session/load result: {e}")))?;
        if parsed.session_id.is_empty() {
            return Err(AcpError::Protocol("session/load returned no sessionId".to_string()));
        }
        Ok(parsed)
    }

    /// One turn. Resolves with the agent's `stopReason`; updates arrive on [`AcpClient::events`]
    /// while this is pending.
    ///
    /// `prompt` is the content-block array itself — one text block, plus image blocks when the
    /// agent negotiated them (`harness::images` builds it). It is sent as given: what the caller
    /// assembled is what the session receives, with no re-shaping here that could drop a block.
    pub async fn session_prompt(
        &self,
        session_id: &str,
        prompt: &[Value],
        timeout: Duration,
    ) -> Result<String, AcpError> {
        self.session_prompt_with_usage(session_id, prompt, Some(timeout))
            .await
            .map(|reply| reply.stop_reason)
    }

    /// The same turn, keeping the `usage` the agent reported beside the stop reason.
    ///
    /// ACP's `PromptResponse` is `{ stopReason, usage? }`. The usage block is optional and its field
    /// names have moved between agents (`inputTokens` / `input_tokens` / `promptTokens`), so it is
    /// handed back as the raw object and normalised once in `harness::usage_from_reply`, where the
    /// rules live in one place. `None` means the agent said nothing about cost — never zero.
    ///
    /// `timeout: None` waits until the turn settles: the caller owns the clock (see
    /// [`Self::call_unbounded`]), which is what a turn loop with an idle window needs.
    pub async fn session_prompt_with_usage(
        &self,
        session_id: &str,
        prompt: &[Value],
        timeout: Option<Duration>,
    ) -> Result<PromptReply, AcpError> {
        let params = json!({
            "sessionId": session_id,
            "prompt": prompt,
        });
        let value = match timeout {
            Some(after) => self.call("session/prompt", params, after).await?,
            None => self.call_unbounded("session/prompt", params).await?,
        };
        Ok(PromptReply {
            stop_reason: value
                .get("stopReason")
                .and_then(Value::as_str)
                .unwrap_or("end_turn")
                .to_string(),
            usage: value.get("usage").cloned().filter(|u| u.is_object()),
        })
    }

    /// `session/cancel` is a notification in ACP v1 — there is no reply to wait for. The agent must
    /// answer the in-flight `session/prompt` with `stopReason: "cancelled"`.
    pub fn session_cancel(&self, session_id: &str) -> Result<(), AcpError> {
        self.notify("session/cancel", json!({"sessionId": session_id}))
    }

    /// Write a `session/prompt` **now** and hand its reply to the caller as a future:
    /// `POST …/messages/{turn_id}/steer` uses this for the correction's own prompt.
    ///
    /// ACP v1 has no steering notification. A correction is a *second* prompt on the same session,
    /// and the frame has to leave immediately: `omp` only ends the interrupted prompt (answering it
    /// `cancelled`) once the second prompt arrives. Waiting for the first reply before writing the
    /// second would therefore deadlock the turn it is meant to correct.
    ///
    /// The reply is kept rather than dropped because it is the rest of the turn on a driver that
    /// replaces the in-flight prompt, and the continuation on one that queues it. [`PromptWait`]
    /// owns the slot, so a caller that never awaits it removes its pending entry on drop.
    pub fn session_prompt_start(
        &self,
        session_id: &str,
        prompt: &[Value],
    ) -> Result<PromptWait, AcpError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "session/prompt",
            "params": {"sessionId": session_id, "prompt": prompt},
        });
        if let Err(error) = self.send(frame) {
            self.pending.lock().unwrap().remove(&id);
            return Err(error);
        }
        Ok(PromptWait {
            id,
            method: "session/prompt",
            rx,
            pending: Arc::clone(&self.pending),
        })
    }

    /// Answer one inbound permission request. `option_id: None` means "cancelled", which ACP also
    /// requires for every pending request that a cancel overtakes.
    pub fn answer_permission(&self, id: &Value, option_id: Option<&str>) -> Result<(), AcpError> {
        let outcome = match option_id {
            Some(option) => json!({"outcome": "selected", "optionId": option}),
            None => json!({"outcome": "cancelled"}),
        };
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}))
    }

    /// Close the connection **without consuming the handle**, so an owner that holds it behind an
    /// `Arc` can still end it: a warm child returned to the pool, or one evicted when its idle
    /// window runs out.
    ///
    /// Same exit line as [`Self::shutdown`] — the child's stdin is closed, then SIGTERM, 5 s,
    /// SIGKILL — except that the queue cannot be dropped from `&self`, so the writer is aborted
    /// (aborting drops the pipe) instead of being given [`WRITER_DRAIN`]. That is the right trade
    /// for a child nobody is waiting on any more. Idempotent, and safe on the in-memory transport
    /// the unit tests use, where there is no child to signal.
    pub async fn close(&self) -> Result<(), AcpError> {
        self.closed.store(true, Ordering::SeqCst);
        self.writer.abort();
        // The whole tree, not the direct pid: a harness that forked a tool runner must not leave it
        // holding the socket after its parent is gone.
        let _ = self.kill_group(SHUTDOWN_GRACE).await;
        // Reap anything `try_wait` could not: the ladder normally reaps the leader, and this is the
        // belt to that brace for a child that exited between the last poll and this line.
        let remaining = { self.child.lock().unwrap().take() };
        if let Some(mut child) = remaining {
            let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
        }
        // The reader is reading a pipe that is now closed (or a duplex whose far end is gone); it
        // ends on EOF by itself, and aborting it here is the belt to that braces.
        self.reader.abort();
        Ok(())
    }

    /// SIGTERM, grace, SIGKILL. Closing stdin first is what makes the graceful path actually
    /// graceful: most CLIs exit on EOF without needing the signal at all.
    pub async fn shutdown(self) -> Result<(), AcpError> {
        // Dropping the queue is how the writer task learns to finish; when it finishes it drops the
        // child's stdin, which is the EOF a well-behaved CLI exits on. The rest of `self` (pending
        // waiters, event channel) is dropped with the `..`.
        let AcpClient { out, child, closed, mut writer, reader, .. } = self;
        drop(out);
        if tokio::time::timeout(WRITER_DRAIN, &mut writer).await.is_err() {
            // Aborting drops the child's stdin, which is the EOF that lets it exit — see
            // `WRITER_DRAIN` for why waiting any longer is wrong rather than merely slow.
            writer.abort();
        }

        let report = kill_tree(&child, &closed, SHUTDOWN_GRACE).await;
        if report.pid.is_some() {
            // The ladder polls `try_wait`, which reaps; this is only for a child that raced it.
            let remaining = { child.lock().unwrap().take() };
            if let Some(mut child) = remaining {
                let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
            }
            let _ = tokio::time::timeout(Duration::from_secs(1), reader).await;
        } else {
            // In-memory transport: nothing to signal, just let the tasks finish.
            reader.abort();
        }
        Ok(())
    }
}

/// Whether a process group still has a live member. `EPERM` means "it exists, but not ours", which
/// is still alive; `ESRCH` is the only dead answer.
fn group_alive(pgid: i32) -> bool {
    #[cfg(unix)]
    {
        let result = unsafe { libc::killpg(pgid as libc::pid_t, 0) };
        result == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = pgid;
        false
    }
}

/// Poll until the direct child is reaped **and** nothing is left in its process group, or `limit`
/// runs out. Reaping matters: until the child is waited on, `killpg(pgid, 0)` keeps answering
/// "alive" for the zombie leader.
async fn wait_tree(
    child: &StdMutex<Option<Child>>,
    pgid: i32,
    limit: Duration,
) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        let leader_done = {
            let mut guard = child.lock().unwrap();
            match guard.as_mut() {
                Some(child) => matches!(child.try_wait(), Ok(Some(_)) | Err(_)),
                None => true,
            }
        };
        if leader_done && !group_alive(pgid) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// The ladder itself: SIGTERM the whole process group, [`SHUTDOWN_GRACE`] (or the caller's grace),
/// then SIGKILL the group. Returns what actually happened rather than claiming a kill it did not do.
async fn kill_tree(
    child: &StdMutex<Option<Child>>,
    closed: &AtomicBool,
    grace: Duration,
) -> KillReport {
    closed.store(true, Ordering::SeqCst);
    let pid = child.lock().unwrap().as_ref().and_then(Child::id);
    let Some(pid) = pid else {
        return KillReport::default();
    };
    #[cfg(unix)]
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGTERM);
    }
    if wait_tree(child, pid as i32, grace).await {
        return KillReport { signalled: true, forced: false, exited: true, pid: Some(pid) };
    }
    #[cfg(unix)]
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGKILL);
    }
    let exited = wait_tree(child, pid as i32, SIGKILL_WAIT).await;
    KillReport { signalled: true, forced: true, exited, pid: Some(pid) }
}

/// How many stderr lines are kept for diagnostics. Bounded because an agent can log for a long time.
const STDERR_TAIL: usize = 40;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_is_matched_to_its_own_id_not_arrival_order() {
        // The failure this forbids: two calls in flight, replies arriving in the other order, and a
        // reader that hands the first reply to the first waiter. Bot A would read bot B's answer.
        let first = route_line(r#"{"jsonrpc":"2.0","id":7,"result":{"sessionId":"s-7"}}"#);
        let second = route_line(r#"{"jsonrpc":"2.0","id":3,"result":{"sessionId":"s-3"}}"#);
        match first {
            Routed::Reply { id, result } => {
                assert_eq!(id, 7);
                assert_eq!(result.unwrap()["sessionId"], "s-7");
            }
            other => panic!("{other:?}"),
        }
        match second {
            Routed::Reply { id, .. } => assert_eq!(id, 3),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_inbound_request_is_not_a_reply() {
        let routed = route_line(
            r#"{"jsonrpc":"2.0","id":11,"method":"session/request_permission","params":{"sessionId":"s","toolCall":{"toolCallId":"t"},"options":[]}}"#,
        );
        match routed {
            Routed::Request { id, method, .. } => {
                assert_eq!(id, json!(11));
                assert_eq!(method, "session/request_permission");
            }
            other => panic!("permission request was read as {other:?}"),
        }
    }

    #[test]
    fn notifications_route_without_an_id() {
        match route_line(
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hi"}}}}"#,
        ) {
            Routed::Notification { method, params } => {
                assert_eq!(method, "session/update");
                let update: SessionUpdate =
                    serde_json::from_value(params["update"].clone()).expect("update");
                assert_eq!(update.kind, "agent_message_chunk");
                assert_eq!(update.text(), Some("hi"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_junk_line_does_not_take_the_connection_down() {
        assert!(matches!(route_line("opencode v2.4.2 starting"), Routed::Ignored(_)));
        assert!(matches!(route_line(""), Routed::Ignored(_)));
        assert!(matches!(route_line("[1,2,3]"), Routed::Ignored(_)));
        assert!(matches!(route_line("null"), Routed::Ignored(_)));
        // A numeric id this client never issued is shaped like a reply (the router does not know which
        // ids are live); the reader finds no waiter for it and drops it. A string id is not ours at
        // all, so it never becomes a reply.
        assert!(matches!(
            route_line(r#"{"jsonrpc":"2.0","id":9999,"result":{}}"#),
            Routed::Reply { id: 9999, .. }
        ));
        assert!(matches!(
            route_line(r#"{"jsonrpc":"2.0","id":"abc","result":{}}"#),
            Routed::Ignored(_)
        ));
    }

    #[test]
    fn an_error_reply_keeps_the_agents_code() {
        match route_line(r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"nope"}}"#) {
            Routed::Reply { id, result } => {
                assert_eq!(id, 2);
                let error = result.expect_err("an error reply is an Err");
                assert_eq!(error.code, -32601);
                assert_eq!(error.message, "nope");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn initialize_parses_with_unknown_fields_and_missing_optionals() {
        // Written as a *newer* agent would: a capability we do not model, a `_meta`, a session
        // capability tree, no `authMethods`.
        let raw = json!({
            "protocolVersion": 1,
            "agentCapabilities": {
                "loadSession": true,
                "promptCapabilities": {"image": true, "audio": false, "embeddedContext": false},
                "mcpCapabilities": {"http": true, "sse": false},
                "sessionCapabilities": {"list": {}, "systemPrompt": {"override": {}}},
                "auth": {"logout": {}},
                "somethingNew": {"nested": true}
            },
            "agentInfo": {"name": "opencode", "version": "2.4.2", "buildId": "x"},
            "_meta": {"vendor": "x"}
        });
        let parsed: InitializeResult = serde_json::from_value(raw).expect("tolerant parse");
        assert_eq!(parsed.protocol_version, 1);
        assert!(parsed.agent_capabilities.load_session);
        assert!(parsed.agent_capabilities.prompt_capabilities.image);
        assert!(parsed.agent_capabilities.supports_mcp_http());
        assert!(parsed.agent_capabilities.accepts_system_prompt());
        assert_eq!(parsed.agent_info.map(|i| i.name), Some("opencode".to_string()));
        assert!(parsed.auth_methods.is_empty());
    }

    #[test]
    fn an_empty_initialize_result_is_still_an_initialize_result() {
        let parsed: InitializeResult = serde_json::from_value(json!({})).expect("defaults");
        assert_eq!(parsed.protocol_version, PROTOCOL_VERSION);
        assert!(!parsed.agent_capabilities.load_session);
        assert!(!parsed.agent_capabilities.accepts_system_prompt());
    }

    #[test]
    fn an_unmodelled_session_update_variant_still_parses() {
        let update: SessionUpdate = serde_json::from_value(json!({
            "sessionUpdate": "some_future_update",
            "whatever": [1, 2, 3]
        }))
        .expect("unknown variant");
        assert_eq!(update.kind, "some_future_update");
        assert!(update.text().is_none());
        assert_eq!(update.class(), UpdateClass::Other);
    }

    #[test]
    fn every_kind_the_driver_sends_is_classified_by_its_discriminator() {
        let parse = |kind: &str| {
            serde_json::from_value::<SessionUpdate>(json!({
                "sessionUpdate": kind,
                "content": {"type": "text", "text": "same words either way"},
            }))
            .expect("an update")
        };
        // The two chunk kinds are indistinguishable by their content — only the discriminator
        // separates the answer from the reasoning.
        assert_eq!(parse("agent_message_chunk").class(), UpdateClass::AssistantText);
        assert_eq!(parse("agent_thought_chunk").class(), UpdateClass::Thought);
        assert_eq!(parse("agent_thought").class(), UpdateClass::Thought);
        assert_eq!(parse("tool_call").class(), UpdateClass::ToolCall);
        assert_eq!(parse("tool_call_update").class(), UpdateClass::ToolResult);
        assert_eq!(parse("plan").class(), UpdateClass::Plan);
        assert_eq!(parse("user_message_chunk").class(), UpdateClass::Other);
        assert_eq!(parse("").class(), UpdateClass::Other);
    }

    #[test]
    fn the_headless_permission_choice_is_the_narrowest_allow() {
        let request = PermissionRequest {
            options: vec![
                PermissionOption { option_id: "always".into(), name: "Always".into(), kind: "allow_always".into() },
                PermissionOption { option_id: "once".into(), name: "Once".into(), kind: "allow_once".into() },
            ],
            ..Default::default()
        };
        assert_eq!(request.default_option().map(|o| o.option_id.as_str()), Some("once"));
        let deny_only = PermissionRequest {
            options: vec![PermissionOption {
                option_id: "no".into(),
                name: "No".into(),
                kind: "reject_once".into(),
            }],
            ..Default::default()
        };
        assert!(deny_only.default_option().is_none());
    }

    #[test]
    fn the_always_answer_is_the_option_the_request_itself_advertised() {
        // omp's dialect: its own ids, its own order. The allow-always button is what the host's
        // "Allow always" answers with, and it is answered *by its name*, not by a host token.
        let omp = PermissionRequest {
            options: vec![
                PermissionOption { option_id: "allow-once".into(), name: "Allow once".into(), kind: "allow_once".into() },
                PermissionOption { option_id: "allow-always".into(), name: "Always allow".into(), kind: "allow_always".into() },
                PermissionOption { option_id: "deny".into(), name: "Reject".into(), kind: "reject_once".into() },
            ],
            ..Default::default()
        };
        assert_eq!(omp.always_option().map(|o| o.option_id.as_str()), Some("allow-always"));
        // dsh's dialect: the same rule.
        let dsh = PermissionRequest {
            options: vec![
                PermissionOption { option_id: "approve".into(), name: "Approve".into(), kind: "allow_once".into() },
                PermissionOption { option_id: "approve-always".into(), name: "Always approve".into(), kind: "allow_always".into() },
                PermissionOption { option_id: "reject".into(), name: "Reject".into(), kind: "reject_once".into() },
            ],
            ..Default::default()
        };
        assert_eq!(dsh.always_option().map(|o| o.option_id.as_str()), Some("approve-always"));
        // A dialect that offers only `allow_once`: the once button is the honest answer.
        let once = PermissionRequest {
            options: vec![
                PermissionOption { option_id: "once".into(), name: "Once".into(), kind: "allow_once".into() },
                PermissionOption { option_id: "no".into(), name: "No".into(), kind: "reject_once".into() },
            ],
            ..Default::default()
        };
        assert_eq!(once.always_option().map(|o| o.option_id.as_str()), Some("once"));
        // Nothing to allow: `None`, so the caller asks the owner instead of inventing consent.
        let deny_only = PermissionRequest {
            options: vec![PermissionOption {
                option_id: "deny".into(),
                name: "Reject".into(),
                kind: "reject_once".into(),
            }],
            ..Default::default()
        };
        assert!(deny_only.always_option().is_none());
    }

    /// The real pipe: two requests in flight, replies in reverse order, each waiter gets its own.
    #[tokio::test]
    async fn two_calls_in_flight_get_their_own_replies_over_a_real_pipe() {
        let (client_side, agent_side) = tokio::io::duplex(64 * 1024);
        let (cr, cw) = tokio::io::split(client_side);
        let client = Arc::new(AcpClient::from_parts(cw, cr));

        let (ar, aw) = tokio::io::split(agent_side);
        let agent = tokio::spawn(async move {
            let mut lines = BufReader::new(ar).lines();
            let mut seen = Vec::new();
            for _ in 0..2 {
                let line = lines.next_line().await.expect("read").expect("a frame");
                let value: Value = serde_json::from_str(&line).expect("json");
                seen.push(value["id"].as_u64().expect("numeric id"));
            }
            // Reverse order on purpose.
            let mut writer = aw;
            for id in seen.iter().rev() {
                let frame = json!({"jsonrpc": "2.0", "id": id, "result": {"echo": id}});
                writer
                    .write_all(format!("{frame}\n").as_bytes())
                    .await
                    .expect("write");
            }
            writer.flush().await.expect("flush");
        });

        let a = client.call("session/new", json!({}), Duration::from_secs(5));
        let b = client.call("session/prompt", json!({}), Duration::from_secs(5));
        let (first, second) = tokio::join!(a, b);
        assert_eq!(first.expect("first")["echo"], 1);
        assert_eq!(second.expect("second")["echo"], 2);
        agent.await.expect("agent task");
    }

    #[tokio::test]
    async fn a_silent_agent_produces_a_timeout_and_not_a_hang() {
        let (client_side, _agent_side) = tokio::io::duplex(4096);
        let (cr, cw) = tokio::io::split(client_side);
        let client = AcpClient::from_parts(cw, cr);
        // Hold the agent side open so this is a timeout, not an EOF.
        let started = std::time::Instant::now();
        let result = client
            .call("initialize", json!({}), Duration::from_millis(120))
            .await;
        match result {
            Err(AcpError::Timeout { method, .. }) => assert_eq!(method, "initialize"),
            other => panic!("expected a timeout, got {other:?}"),
        }
        assert!(started.elapsed() < Duration::from_secs(2));
        // And the slot is gone: nothing leaks into a later reply's correlation.
        assert!(client.pending.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_closed_pipe_fails_waiters_immediately() {
        let (client_side, agent_side) = tokio::io::duplex(4096);
        let (cr, cw) = tokio::io::split(client_side);
        let client = AcpClient::from_parts(cw, cr);
        drop(agent_side);
        let result = client
            .call("session/new", json!({}), Duration::from_secs(30))
            .await;
        assert!(matches!(result, Err(AcpError::Closed)), "got {result:?}");
        assert!(client.is_closed());
    }

    #[tokio::test]
    async fn a_permission_request_reaches_a_subscriber_with_its_id() {
        let (client_side, agent_side) = tokio::io::duplex(64 * 1024);
        let (cr, cw) = tokio::io::split(client_side);
        let client = AcpClient::from_parts(cw, cr);
        let mut events = client.events();

        let (ar, mut aw) = tokio::io::split(agent_side);
        let frame = json!({
            "jsonrpc": "2.0", "id": 42, "method": "session/request_permission",
            "params": {"sessionId": "s1", "toolCall": {"toolCallId": "t1", "title": "write"},
                       "options": [{"optionId": "ok", "name": "Allow", "kind": "allow_once"}]}
        });
        aw.write_all(format!("{frame}\n").as_bytes()).await.expect("write");
        aw.flush().await.expect("flush");

        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("an event")
            .expect("recv");
        match event {
            Event::Permission { id, request } => {
                assert_eq!(id, json!(42));
                assert_eq!(request.tool_call.tool_call_id, "t1");
                assert_eq!(request.default_option().map(|o| o.option_id.as_str()), Some("ok"));
            }
            other => panic!("{other:?}"),
        }
        drop(ar);
    }

    #[tokio::test]
    async fn answering_a_permission_writes_the_schema_shape() {
        let (client_side, agent_side) = tokio::io::duplex(64 * 1024);
        let (cr, cw) = tokio::io::split(client_side);
        let client = AcpClient::from_parts(cw, cr);
        let (ar, _aw) = tokio::io::split(agent_side);
        client.answer_permission(&json!(42), Some("ok")).expect("send");
        client.answer_permission(&json!(43), None).expect("send");
        let mut lines = BufReader::new(ar).lines();
        let first: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(first["id"], 42);
        assert_eq!(first["result"]["outcome"]["outcome"], "selected");
        assert_eq!(first["result"]["outcome"]["optionId"], "ok");
        let second: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(second["result"]["outcome"]["outcome"], "cancelled");
    }

    #[tokio::test]
    async fn the_prompt_blocks_travel_verbatim_to_session_prompt() {
        // The block array is the caller's assembled turn: text first, then an image block. A
        // re-shaping here is how a picture is silently dropped, so the frame is asserted whole.
        let (client_side, agent_side) = tokio::io::duplex(64 * 1024);
        let (cr, cw) = tokio::io::split(client_side);
        let client = AcpClient::from_parts(cw, cr);
        let (ar, mut aw) = tokio::io::split(agent_side);
        let seen = Arc::new(StdMutex::new(None::<Value>));
        let captured = Arc::clone(&seen);
        let agent = tokio::spawn(async move {
            let line = BufReader::new(ar).lines().next_line().await.unwrap().unwrap();
            let frame: Value = serde_json::from_str(&line).unwrap();
            *captured.lock().unwrap() = Some(frame.clone());
            let id = frame["id"].as_u64().unwrap();
            let reply = json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn"}});
            aw.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
            aw.flush().await.unwrap();
        });
        let blocks = vec![
            json!({"type": "text", "text": "what is in this chart?"}),
            json!({"type": "image", "data": "aWNvbg==", "mimeType": "image/png"}),
        ];
        let reason = client
            .session_prompt("s1", &blocks, Duration::from_secs(5))
            .await
            .expect("prompt");
        assert_eq!(reason, "end_turn");
        agent.await.unwrap();
        let frame = seen.lock().unwrap().clone().expect("frame");
        assert_eq!(frame["method"], "session/prompt");
        assert_eq!(frame["params"]["sessionId"], "s1");
        assert_eq!(
            frame["params"]["prompt"],
            json!([
                {"type": "text", "text": "what is in this chart?"},
                {"type": "image", "data": "aWNvbg==", "mimeType": "image/png"}
            ])
        );
    }

    #[tokio::test]
    async fn session_new_sends_the_system_prompt_only_when_asked() {
        let (client_side, agent_side) = tokio::io::duplex(64 * 1024);
        let (cr, cw) = tokio::io::split(client_side);
        let client = AcpClient::from_parts(cw, cr);
        let (ar, aw) = tokio::io::split(agent_side);
        let seen = Arc::new(StdMutex::new(Vec::<Value>::new()));
        let captured = Arc::clone(&seen);
        let agent = tokio::spawn(async move {
            let mut lines = BufReader::new(ar).lines();
            let mut writer = aw;
            // Answer each frame as it arrives. Collecting both first would deadlock: both calls are
            // made sequentially below, so the second frame does not exist until the first is answered.
            for _ in 0..2 {
                let line = lines.next_line().await.unwrap().unwrap();
                let frame: Value = serde_json::from_str(&line).unwrap();
                captured.lock().unwrap().push(frame.clone());
                let id = frame["id"].as_u64().expect("numeric id");
                let reply = json!({"jsonrpc":"2.0","id":id,"result":{"sessionId":format!("s{id}")}});
                writer.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
                writer.flush().await.unwrap();
            }
        });
        let plain = client
            .session_new(Path::new("/tmp"), json!([]), None, Duration::from_secs(5))
            .await
            .expect("session");
        assert_eq!(plain, "s1");
        let prompted = client
            .session_new(Path::new("/tmp"), json!([]), Some("be terse"), Duration::from_secs(5))
            .await
            .expect("session");
        assert_eq!(prompted, "s2");
        agent.await.unwrap();
        let frames = seen.lock().unwrap();
        assert!(frames[0]["params"].get("systemPrompt").is_none());
        // ACP's systemPrompt content is a content-block array (a bare string is `Invalid params`
        // to codex-acp), append mode, one text block carrying the persona.
        assert_eq!(frames[1]["params"]["systemPrompt"]["mode"], "append");
        assert_eq!(
            frames[1]["params"]["systemPrompt"]["content"],
            json!([{"type": "text", "text": "be terse"}])
        );
        assert_eq!(frames[1]["params"]["cwd"], "/tmp");
    }

    /// The handshake is `initialize`, a reply, then the client's `notifications/initialized`.
    /// `codex-acp` refuses `session/new` until it has seen that notification, and a client that
    /// never sends it fails every Codex turn.
    #[tokio::test]
    async fn initialize_confirms_the_handshake_exactly_once_after_a_result() {
        let (client_side, agent_side) = tokio::io::duplex(64 * 1024);
        let (cr, cw) = tokio::io::split(client_side);
        let client = Arc::new(AcpClient::from_parts(cw, cr));
        let (ar, mut aw) = tokio::io::split(agent_side);
        let mut lines = BufReader::new(ar).lines();

        let call = {
            let client = Arc::clone(&client);
            tokio::spawn(async move { client.initialize(Duration::from_secs(5)).await })
        };
        let request: Value =
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(request["method"], "initialize");
        let reply = json!({
            "jsonrpc": "2.0", "id": request["id"],
            "result": {"protocolVersion": PROTOCOL_VERSION, "agentCapabilities": {}}
        });
        aw.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
        aw.flush().await.unwrap();

        call.await.unwrap().expect("a successful initialize");

        let note: Value = serde_json::from_str(
            &tokio::time::timeout(Duration::from_secs(5), lines.next_line())
                .await
                .expect("the confirmation frame")
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(note["method"], "notifications/initialized", "{note}");
        assert!(note.get("id").is_none(), "a notification carries no id: {note}");
        assert!(note.get("params").is_none(), "the LSP-style frame has no params: {note}");
        // Exactly once: no second copy behind it.
        assert!(
            tokio::time::timeout(Duration::from_millis(300), lines.next_line())
                .await
                .is_err(),
            "initialize confirmed the handshake more than once"
        );
    }

    /// A refused `initialize` is not a handshake: confirming it would tell the agent a connection
    /// exists that it just rejected.
    #[tokio::test]
    async fn initialize_does_not_confirm_a_failed_handshake() {
        let (client_side, agent_side) = tokio::io::duplex(64 * 1024);
        let (cr, cw) = tokio::io::split(client_side);
        let client = Arc::new(AcpClient::from_parts(cw, cr));
        let (ar, mut aw) = tokio::io::split(agent_side);
        let mut lines = BufReader::new(ar).lines();

        let call = {
            let client = Arc::clone(&client);
            tokio::spawn(async move { client.initialize(Duration::from_secs(5)).await })
        };
        let request: Value =
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        let reply = json!({
            "jsonrpc": "2.0", "id": request["id"],
            "error": {"code": -32600, "message": "Invalid request"}
        });
        aw.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
        aw.flush().await.unwrap();

        let result = call.await.unwrap();
        assert!(matches!(result, Err(AcpError::Rpc { .. })), "got {result:?}");
        assert!(
            tokio::time::timeout(Duration::from_millis(300), lines.next_line())
                .await
                .is_err(),
            "a failed initialize must not send notifications/initialized"
        );
    }

    /// A steer is a *second* `session/prompt` written while one is already in flight, and its frame
    /// must leave at once: `omp` only ends the interrupted prompt once the correction arrives. The
    /// correction's own reply is kept, because on that driver it is the rest of the turn.
    #[tokio::test]
    async fn a_second_prompt_is_written_at_once_and_its_reply_is_kept() {
        let (client_side, agent_side) = tokio::io::duplex(64 * 1024);
        let (cr, cw) = tokio::io::split(client_side);
        let client = Arc::new(AcpClient::from_parts(cw, cr));
        // The first turn's prompt: left in flight until the correction's timeout path is exercised.
        let first = {
            let client = Arc::clone(&client);
            tokio::spawn(async move {
                client
                    .session_prompt(
                        "s1",
                        &[json!({"type": "text", "text": "rewrite the parser"})],
                        Duration::from_secs(30),
                    )
                    .await
            })
        };
        let (ar, mut aw) = tokio::io::split(agent_side);
        let mut lines = tokio::io::BufReader::new(ar).lines();

        let first_frame: Value =
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        let correction = client
            .session_prompt_start(
                "s1",
                &[json!({"type": "text", "text": "no, keep the old signature"})],
            )
            .expect("the frame is written");
        assert_eq!(
            client.pending.lock().unwrap().len(),
            2,
            "both prompts are waiting for their own reply"
        );

        let second_frame: Value =
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(first_frame["method"], "session/prompt", "{first_frame}");
        assert_eq!(second_frame["method"], "session/prompt", "{second_frame}");
        assert_eq!(
            second_frame["params"]["prompt"][0]["text"], "no, keep the old signature",
            "the correction is the second prompt on the same session"
        );

        // The driver's `omp` behaviour: the interrupted prompt is answered `cancelled` first...
        aw.write_all(
            format!(
                "{}\n",
                json!({"jsonrpc": "2.0", "id": first_frame["id"], "result": {"stopReason": "cancelled"}})
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        aw.flush().await.unwrap();
        assert_eq!(first.await.unwrap().unwrap(), "cancelled");

        // ...and the correction's own reply is the one the turn continues on, not a dropped frame.
        aw.write_all(
            format!(
                "{}\n",
                json!({"jsonrpc": "2.0", "id": second_frame["id"], "result": {"stopReason": "end_turn"}})
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        aw.flush().await.unwrap();
        let reply = tokio::time::timeout(Duration::from_secs(2), correction)
            .await
            .expect("the correction's reply arrives")
            .expect("a prompt reply");
        assert_eq!(reply.stop_reason, "end_turn");
        assert!(client.pending.lock().unwrap().is_empty(), "no slot outlives its reply");
    }
    #[test]
    fn a_thinking_option_is_turned_off_and_restored() {
        let options = vec![json!({
            "id": "thinking",
            "name": "Thinking",
            "category": "thought_level",
            "type": "select",
            "currentValue": "auto",
            "options": [
                {"value": "off", "name": "Off"},
                {"value": "auto", "name": "Auto"}
            ]
        })];
        assert_eq!(
            reasoning_setting(&options, true),
            Some(("thinking".to_string(), "off".to_string()))
        );
        assert_eq!(
            reasoning_setting(&options, false),
            None,
            "a session that already thinks keeps the agent's own default"
        );

        let off = vec![json!({
            "id": "thinking",
            "category": "thought_level",
            "currentValue": "off",
            "options": [{"value": "off"}, {"value": "auto"}]
        })];
        assert_eq!(
            reasoning_setting(&off, false),
            Some(("thinking".to_string(), "auto".to_string())),
            "turning the switch back on restores a real level"
        );
        assert_eq!(reasoning_setting(&off, true), None, "already off is not a write");
    }

    #[test]
    fn a_harness_with_no_off_level_is_not_pretended_off() {
        // opencode's `effort` option for a reasoning model: low/high/max/default, no off.
        let options = vec![json!({
            "id": "effort",
            "name": "Effort",
            "category": "thought_level",
            "currentValue": "default",
            "options": [{"value": "low"}, {"value": "high"}, {"value": "max"},
                        {"value": "default"}]
        })];
        assert_eq!(reasoning_setting(&options, true), None);
    }

    #[test]
    fn config_options_reads_the_session_reply_and_tolerates_absence() {
        let value = json!({
            "sessionId": "s-1",
            "configOptions": [{"id": "thinking", "category": "thought_level"}]
        });
        assert_eq!(config_options(&value).len(), 1);
        assert!(config_options(&json!({"sessionId": "s-1"})).is_empty());
    }

}
