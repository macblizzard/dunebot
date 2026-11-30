//! The harness gateway: run a coding-agent CLI as a supervised child, speak ACP to it, and hand it the
//! host's tools over a loopback MCP server.
//!
//! This tree is additive. It sits *beside* the engine path (`duned` still talks to the engine over a
//! token for bots, sessions and transcripts); nothing here is reachable unless someone runs
//! `duned harness …`, and no existing route, listener or subcommand changed.
//!
//! Layout:
//!
//! * [`acp`] — the protocol client: spawn, newline-delimited JSON-RPC, id correlation, notifications,
//!   timeouts, SIGTERM→SIGKILL, typed `initialize`, streaming `session/update`, inbound
//!   `session/request_permission` as an answerable event.
//! * [`drivers`] — the driver table. One struct entry per harness; the table is data, and a test proves
//!   a new entry needs no other code change.
//! * [`mcp_host`] — the loopback MCP server with the per-turn token and the seven host tools.
//! * [`owner`] — the owner channel: `ask_owner`'s blocking wait, the app-visible request frame, the
//!   one-time secret grants and the timeout that withdraws a card nobody answered.
//! * [`images`] — the attachments a turn carries: the `@image:`/`@file:` references the apps already
//!   send (and `--attach` paths) becoming ACP image content blocks, or an honest text notice when
//!   the agent did not negotiate images.
//! * [`binding`] — which harness/model/persona a bot runs, and the per-bot home its turn runs in.
//! * [`credentials`] — the host-level provider login, one file per driver, written from the app and
//!   read by every bot on the host (never typed into a shell, a chat or a log).
//!
//! A turn is: binding → MCP host on `127.0.0.1:0` → spawn the driver with the bot's `HOME` → ACP
//! `initialize` → `session/load` when the caller offered a resume id and the agent advertised
//! `loadSession`, otherwise `session/new` carrying the MCP server, its token and (when it was asked
//! for) the persona → `session/prompt` with the turn's content blocks (text, plus images when the
//! agent negotiated them) while events stream out → revoke the token → SIGTERM the child. The
//! caller's [`TurnContext`] carries the injected context, the resume id, a cancel switch and a
//! ceiling over the whole turn; an [`Approver`], when attached, answers permission requests instead
//! of the default allow. Every step that can fail says what failed in one sentence, because the
//! operator's next action is almost always to read that sentence.

pub mod acp;
pub mod binding;
pub mod credentials;
pub mod drivers;
pub mod images;
pub mod mcp_host;
pub mod owner;

use crate::cli::HarnessCommand;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// How long a turn may run. `DUNE_HARNESS_TURN_TIMEOUT` (seconds) overrides it — a coding agent on a
/// big refactor legitimately runs longer than a chat reply, so this is a knob and not a constant.
pub const DEFAULT_TURN_TIMEOUT: Duration = Duration::from_secs(600);
pub const INIT_TIMEOUT: Duration = Duration::from_secs(30);
pub const SESSION_TIMEOUT: Duration = Duration::from_secs(30);
/// How long `probe` waits for `initialize` before calling the harness broken.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(45);
/// How long the agent has to settle its prompt after `session/cancel` before the kill ladder takes
/// over (`shutdown` is SIGTERM, 5 s, SIGKILL). A cancel must not be able to leave a bot wedged.
pub const CANCEL_GRACE: Duration = Duration::from_secs(5);
/// How often the turn loop looks at the cancel flag. Polling, because ACP v1 has no inbound
/// notification a client sends while a prompt is in flight.
pub const CANCEL_POLL: Duration = Duration::from_millis(200);
/// The context a fresh session is injected with: at most this many transcript rows.
pub const CONTEXT_MESSAGES: i64 = 20;

/// The cancel switch for one turn. `false` until something calls [`CancelFlag::trigger`]; the turn
/// polls it, so the cost is one atomic load per tick.
#[derive(Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn trigger(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

impl std::fmt::Debug for CancelFlag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CancelFlag(cancelled={})", self.cancelled())
    }
}

/// One correction the owner sends while a turn is running: `POST …/messages/{turn_id}/steer`.
///
/// ACP has no steering primitive — `session/prompt` is one request and its reply marks the end of the
/// turn — so a correction can only be delivered as a *second* `session/prompt` on the same session,
/// which a driver may queue. That is why this is offered only to a driver whose table entry claims
/// `session_steer`; for everyone else the route answers 501 rather than pretending. The `ack` is how
/// the route learns what happened: the turn writes the row first, then answers.
pub struct Steer {
    pub text: String,
    pub ack: tokio::sync::oneshot::Sender<SteerAck>,
}

/// What became of one steer. `Recorded` means it reached the driver's session *and* a user row for it
/// is in the transcript; anything else means the owner should be told, not left guessing.
#[derive(Debug, Clone)]
pub enum SteerAck {
    /// Forwarded to the running session and written to the transcript at that moment.
    Recorded { at: f64 },
    /// The driver's pipe refused it (it closed, or the agent rejected the frame).
    Failed(String),
}

/// The receiving end of a turn's steer channel. A `TurnContext` is cloned per turn, so the receiver is
/// behind an `Arc<Mutex<…>>`: the turn loop is its only reader, and `try_lock` is all it needs.
pub type SteerReceiver =
    Arc<tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<Steer>>>;

/// What a turn carries beyond its prompt.
#[derive(Clone, Default)]
pub struct TurnContext {
    /// Transcript rows (already formatted) to inject when the session is new: the conversation the
    /// bot's previous sessions had. Empty when the agent `session/load`s instead.
    pub context: String,
    /// The ACP session id to reuse, when the previous turn's driver supports `loadSession`.
    pub resume: Option<String>,
    pub cancel: CancelFlag,
    /// Corrections the owner sends while the turn is running. `None` on every path that cannot be
    /// steered (the CLI, a compression's summarising turn), which is also what makes the turn loop's
    /// steer arm cost nothing.
    pub steer: Option<SteerReceiver>,
    /// A ceiling over the whole turn (not just the prompt): a wedged `initialize` or `session/new`
    /// must not hold the bot busy forever either.
    pub hard_deadline: Option<Duration>,
    /// The turn's owner channel. Nobody attached → `ask_owner` is refused immediately and a
    /// permission request keeps the caller's approver (or the narrowest allow). A UI layer attaches
    /// its sink to this hub before the turn starts; the same hub then routes the app's answer back to
    /// the waiting call — for `ask_owner`, and for `session/request_permission` when no other
    /// [`Approver`] was supplied.
    pub owner: Option<Arc<owner::OwnerHub>>,
}

#[derive(Debug, Clone)]
pub struct HarnessError {
    pub code: &'static str,
    pub message: String,
}

impl HarnessError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

impl std::fmt::Display for HarnessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for HarnessError {}

impl From<acp::AcpError> for HarnessError {
    fn from(error: acp::AcpError) -> Self {
        let code = match error {
            acp::AcpError::Timeout { .. } => "harness_timeout",
            acp::AcpError::Closed => "harness_closed",
            acp::AcpError::Protocol(_) => "harness_protocol",
            acp::AcpError::Rpc { .. } => "harness_refused",
            acp::AcpError::Io(_) => "harness_spawn",
        };
        Self::new(code, error.to_string())
    }
}

impl From<binding::BindingError> for HarnessError {
    fn from(error: binding::BindingError) -> Self {
        Self::new(error.code, error.message)
    }
}

/// What `probe` learned: the agent's own negotiation, printed next to what the table claims, so the
/// table can be corrected from evidence rather than from memory.
#[derive(Debug, Clone)]
pub struct ProbeReport {
    pub driver_id: &'static str,
    pub display_name: &'static str,
    pub argv: Vec<String>,
    pub protocol_version: u32,
    pub agent_name: String,
    pub agent_version: String,
    pub capabilities: acp::AgentCapabilities,
    pub auth_methods: Vec<String>,
    pub table: drivers::Capabilities,
    pub notes: &'static str,
}

impl ProbeReport {
    pub fn to_json(&self) -> Value {
        json!({
            "type": "probe",
            "driver": self.driver_id,
            "displayName": self.display_name,
            "argv": self.argv,
            "protocolVersion": self.protocol_version,
            "agent": {"name": self.agent_name, "version": self.agent_version},
            "capabilities": {
                "loadSession": self.capabilities.load_session,
                "prompt": {
                    "image": self.capabilities.prompt_capabilities.image,
                    "audio": self.capabilities.prompt_capabilities.audio,
                    "embeddedContext": self.capabilities.prompt_capabilities.embedded_context,
                },
                "mcp": {
                    "http": self.capabilities.mcp_capabilities.http,
                    "sse": self.capabilities.mcp_capabilities.sse,
                },
                "systemPrompt": self.capabilities.accepts_system_prompt(),
            },
            "authMethods": self.auth_methods,
            "tableClaims": {
                "permissionRequests": self.table.permission_requests,
                "sessionLoad": self.table.session_load,
                "systemPrompt": self.table.system_prompt,
                "sessionCancel": self.table.session_cancel,
            },
            "notes": self.notes,
        })
    }

    pub fn human(&self) -> String {
        let caps = &self.capabilities;
        let mut out = String::new();
        out.push_str(&format!("harness {} ({})\n", self.driver_id, self.display_name));
        out.push_str(&format!("  argv:          {}\n", self.argv.join(" ")));
        out.push_str(&format!("  protocol:      {}\n", self.protocol_version));
        if self.agent_name.is_empty() {
            out.push_str("  agent:         (unnamed)\n");
        } else {
            out.push_str(&format!("  agent:         {} {}\n", self.agent_name, self.agent_version));
        }
        out.push_str(&format!(
            "  capabilities:  loadSession={} prompt.image={} audio={} embeddedContext={}\n",
            caps.load_session,
            caps.prompt_capabilities.image,
            caps.prompt_capabilities.audio,
            caps.prompt_capabilities.embedded_context
        ));
        out.push_str(&format!(
            "                 mcp.http={} mcp.sse={} systemPrompt={}\n",
            caps.mcp_capabilities.http,
            caps.mcp_capabilities.sse,
            caps.accepts_system_prompt()
        ));
        out.push_str(&format!(
            "  auth:          {}\n",
            if self.auth_methods.is_empty() {
                "(none advertised)".to_string()
            } else {
                self.auth_methods.join(", ")
            }
        ));
        out.push_str(&format!(
            "  table claims:  permissionRequests={} sessionCancel={} systemPrompt={}\n",
            self.table.permission_requests, self.table.session_cancel, self.table.system_prompt
        ));
        out.push_str(&format!("  notes:         {}\n", self.notes));
        out
    }
}

/// Epoch seconds, for a transcript row's `at`. The same clock `harness_turn` and `store` use.
pub fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn turn_timeout() -> Duration {
    std::env::var("DUNE_HARNESS_TURN_TIMEOUT")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|s| *s > 0)
        .map(Duration::from_secs)
        .unwrap_or(DEFAULT_TURN_TIMEOUT)
}

/// Spawn a driver, `initialize`, print what it negotiated, exit. Short-lived on purpose: it is the
/// check an operator runs before trusting `run`, and it creates no session and sends no prompt.
pub async fn probe(driver_id: &str, dune_home: &Path) -> Result<ProbeReport, HarnessError> {
    let driver = drivers::find(driver_id).ok_or_else(|| {
        HarnessError::new(
            "unknown_driver",
            format!(
                "`{driver_id}` is not in the driver table (known: {})",
                drivers::ids().join(", ")
            ),
        )
    })?;
    drivers::validate(driver).map_err(|e| HarnessError::new("invalid_driver", e))?;

    // A probe gets its own home, so it can never touch (or be confused with) a bot's login.
    let home = dune_home.join("harness-probe").join(driver.id);
    let workspace = home.join("workspace");
    std::fs::create_dir_all(&workspace).map_err(|e| {
        HarnessError::new("probe_home", format!("{}: {e}", workspace.display()))
    })?;

    let (program, args) = driver.spawn_argv();
    let client = acp::AcpClient::spawn(&program, &args, &driver.home_env(&home), &workspace)
        .map_err(|e| {
            HarnessError::new(
                "harness_spawn",
                format!("{e} — is `{}` installed and on PATH for this user?", driver.program),
            )
        })?;
    let mut argv = vec![program];
    argv.extend(args);

    let initialized = client.initialize(PROBE_TIMEOUT).await;
    let stderr = client.stderr_tail();
    let _ = client.shutdown().await;

    let initialized = initialized.map_err(|e| {
        let tail = if stderr.is_empty() {
            String::new()
        } else {
            format!("; last stderr: {}", stderr.join(" | "))
        };
        HarnessError::new("probe_failed", format!("{e}{tail}"))
    })?;
    if initialized.protocol_version != acp::PROTOCOL_VERSION {
        return Err(HarnessError::new(
            "protocol_version",
            format!(
                "`{driver_id}` negotiated ACP protocolVersion {} — this gateway speaks {}",
                initialized.protocol_version,
                acp::PROTOCOL_VERSION
            ),
        ));
    }

    Ok(ProbeReport {
        driver_id: driver.id,
        display_name: driver.display_name,
        argv,
        protocol_version: initialized.protocol_version,
        agent_name: initialized.agent_info.as_ref().map(|i| i.name.clone()).unwrap_or_default(),
        agent_version: initialized
            .agent_info
            .as_ref()
            .map(|i| i.version.clone())
            .unwrap_or_default(),
        capabilities: initialized.agent_capabilities,
        auth_methods: initialized.auth_methods.iter().map(|m| m.id.clone()).collect(),
        table: driver.capabilities,
        notes: driver.notes,
    })
}

/// What one finished turn did.
#[derive(Debug, Clone)]
pub struct TurnOutcome {
    pub session_id: String,
    pub stop_reason: String,
    pub updates: u64,
    pub permission_requests: u64,
}

/// One `session/update` as an `update` event: its classification (`kind`), its text **only when it
/// is the assistant's own words**, its `thought` only when it is the agent's reasoning, and the raw
/// object for everything else.
///
/// This is the single place the answer and the reasoning are told apart, and it is told apart by the
/// discriminator (see [`acp::SessionUpdate::class`]) — never by "the frame happened to carry text".
/// A caller that reads `text` gets the reply; a caller that wants the reasoning reads `thought`, and
/// nothing in the turn ever accumulates that into the answer.
pub fn update_event(session_id: &str, update: &acp::SessionUpdate) -> Value {
    let mut event = json!({
        "type": "update",
        "sessionId": session_id,
        "kind": update.kind,
        "update": update.raw,
    });
    match update.class() {
        acp::UpdateClass::AssistantText => {
            if let Some(text) = update.text() {
                event["text"] = json!(text);
            }
        }
        acp::UpdateClass::Thought => {
            if let Some(text) = update.text() {
                event["thought"] = json!(text);
            }
        }
        // A tool call, its result, a plan and anything this build does not model carry no `text`:
        // the caller reads them from `kind` and the raw `update`, and none of them is a reply.
        acp::UpdateClass::ToolCall
        | acp::UpdateClass::ToolResult
        | acp::UpdateClass::Plan
        | acp::UpdateClass::Other => {}
    }
    event
}

/// Somebody who can answer a permission request while a turn is in flight.
///
/// The CLI has nobody watching, so `run_turn` answers with the narrowest allow the agent offered. A
/// UI does have somebody watching — the web app renders the request as a form — so the same turn
/// loop asks this instead. `decide` returns the `optionId` to answer with, and `None` means
/// "cancelled": the agent gets a real answer either way, which is the property that keeps a turn
/// from stalling on a question nobody saw.
///
/// It is a boxed future rather than an async trait so the trait object stays object-safe without
/// another dependency (`dyn Approver` is what the turn loop holds).
pub trait Approver: Send + Sync {
    fn decide(
        &self,
        request: acp::PermissionRequest,
    ) -> futures_util::future::BoxFuture<'static, Option<String>>;
}

/// Run one turn end to end with the CLI's defaults: no injected context, no session to resume, no
/// cancel switch, no ceiling beyond the prompt clock, and no approver — the CLI has nobody watching,
/// so permission requests get the narrowest allow the agent offered. `emit` is called with each JSON
/// event as it happens.
///
/// Cleanup is guaranteed on every path: the token is ended after `drive` returns (success or not), the
/// child gets SIGTERM→SIGKILL, and the listener is closed.
pub async fn run_turn(
    bot: &binding::BoundBot,
    prompt: &str,
    attached: &[String],
    engine_home: &Path,
    // `Send`: the route layer runs a turn as its own task, so the emitter crosses await points.
    emit: &mut (dyn FnMut(Value) + Send),
) -> Result<TurnOutcome, HarnessError> {
    run_turn_with(
        bot,
        prompt,
        attached,
        engine_home,
        &TurnContext::default(),
        emit,
        None,
    )
    .await
}

/// One turn with every knob a caller can turn: the [`TurnContext`] (injected context, a session to
/// resume, a cancel switch, a hard ceiling), the attachments the prompt names plus the caller's own
/// `--attach` paths, the engine home the attachment planner reads profiles from, and an [`Approver`]
/// when a human (or a UI standing in for one) is watching. `run_turn` is this with none of them —
/// the CLI's shape, unchanged.
pub async fn run_turn_with(
    bot: &binding::BoundBot,
    prompt: &str,
    attached: &[String],
    engine_home: &Path,
    ctx: &TurnContext,
    // `Send`: the route layer runs a turn as its own task, so the emitter crosses await points.
    emit: &mut (dyn FnMut(Value) + Send),
    approver: Option<&dyn Approver>,
) -> Result<TurnOutcome, HarnessError> {
    bot.prepare()
        .map_err(|e| HarnessError::new("workspace", format!("{}: {e}", bot.workspace.display())))?;
    match bot.apply_model() {
        Ok(Some(path)) => emit(json!({"type": "model_config", "path": path.to_string_lossy()})),
        Ok(None) => {}
        // The binding asked for a model and the driver's config could not carry it. Running anyway
        // would silently use a different model than the binding says.
        Err(e) => return Err(e.into()),
    }

    // The owner channel is the turn's, whether or not anyone attached a sink: `ask_owner` files its
    // answer here, and a caller with no approver of its own gets permission requests bridged into
    // this same store (OwnerApprover). A hub with no sink refuses `ask_owner` immediately instead of
    // surfacing a card nobody can answer.
    let owner = ctx.owner.clone().unwrap_or_else(owner::OwnerHub::new);
    // Only when the caller did not bring its own approver (the browser app does): an attached owner
    // answers `session/request_permission` through the same app-visible card, and an unattached one
    // leaves the CLI's narrowest-allow behaviour untouched.
    let owner_approver = owner
        .is_attached()
        .then(|| owner::OwnerApprover(Arc::clone(&owner)));
    let approver = match approver {
        Some(approver) => Some(approver),
        None => owner_approver.as_ref().map(|a| a as &dyn Approver),
    };

    let host = mcp_host::McpHost::start_with_owner(mcp_host::TokenStore::new(), Arc::clone(&owner))
        .await
        .map_err(|e| HarnessError::new("mcp_bind", format!("could not bind 127.0.0.1:0: {e}")))?;

    let (program, args) = bot.driver.spawn_argv();
    let client = match acp::AcpClient::spawn(
        &program,
        &args,
        &bot.driver.home_env(&bot.harness_home),
        &bot.workspace,
    ) {
        Ok(client) => client,
        Err(e) => {
            host.shutdown().await;
            return Err(HarnessError::new(
                "harness_spawn",
                format!("{e} — is `{}` installed and on PATH for this user?", bot.driver.program),
            ));
        }
    };

    let result = drive(
        &client,
        bot,
        prompt,
        attached,
        engine_home,
        ctx,
        &host,
        emit,
        approver,
    )
    .await;

    // Order matters: `drive` drops the turn token on every exit path (including its own errors), then
    // the listener closes, then the child gets its signal. A retry arriving mid-shutdown therefore finds
    // a dead token rather than a live one.
    host.shutdown().await;
    // The kill ladder, on every exit path: SIGTERM, 5 s, SIGKILL (`acp::AcpClient::shutdown`). A
    // cancelled or timed-out turn reaches it through the same line as a finished one, so a wedged
    // child cannot outlive the turn.
    let _ = client.shutdown().await;
    result
}

/// The turn proper. Kept separate so `run_turn_with` can clean up whatever happens here.
async fn drive(
    client: &acp::AcpClient,
    bot: &binding::BoundBot,
    prompt: &str,
    attached: &[String],
    engine_home: &Path,
    ctx: &TurnContext,
    host: &mcp_host::McpHost,
    emit: &mut (dyn FnMut(Value) + Send),
    approver: Option<&dyn Approver>,
) -> Result<TurnOutcome, HarnessError> {
    // Subscribe before `session/new`: an agent may emit an update the moment a session exists, and a
    // late subscriber loses it.
    let mut events = client.events();

    let initialized = client.initialize(INIT_TIMEOUT).await?;
    if initialized.protocol_version != acp::PROTOCOL_VERSION {
        return Err(HarnessError::new(
            "protocol_version",
            format!(
                "`{}` negotiated ACP protocolVersion {} — this gateway speaks {}",
                bot.driver.id,
                initialized.protocol_version,
                acp::PROTOCOL_VERSION
            ),
        ));
    }
    emit(json!({
        "type": "initialized",
        "driver": bot.driver.id,
        "protocolVersion": initialized.protocol_version,
        "agent": {
            "name": initialized.agent_info.as_ref().map(|i| i.name.clone()).unwrap_or_default(),
            "version": initialized.agent_info.as_ref().map(|i| i.version.clone()).unwrap_or_default(),
        },
        "capabilities": {
            "loadSession": initialized.agent_capabilities.load_session,
            "mcp": {"http": initialized.agent_capabilities.supports_mcp_http()},
            "systemPrompt": initialized.agent_capabilities.accepts_system_prompt(),
        }
    }));

    emit(json!({
        "type": "binding",
        "bot": bot.bot_id,
        "harness": bot.driver.id,
        "model": bot.binding.model,
        "config": bot.config_path.to_string_lossy(),
        "fromDefault": bot.from_default,
        "workspace": bot.workspace.to_string_lossy(),
    }));

    // The attachments this turn carries: the references the stored message already names, plus the
    // explicit `--attach` paths the caller added. Reference lines are host bookkeeping the model
    // should not read twice, so they come out of the text that is sent.
    let (cleaned, references) = images::parse_references(prompt);
    let mut attachments = references;
    attachments.extend(attached.iter().map(|path| images::Attachment::from_path(path)));
    let route = images::ImageRoute::decide(
        bot.driver.capabilities.images,
        initialized.agent_capabilities.prompt_capabilities.image,
    );
    let plan = images::plan(
        &attachments,
        &route,
        &engine_home.join("profiles"),
        &bot.bot_id,
    );
    if !attachments.is_empty() {
        // Which route was taken, and why — recorded on the event, never hidden in a comment.
        emit(json!({
            "type": "attachments",
            "route": plan.route_name,
            "reason": plan.route_reason,
            "negotiatedImage": route.negotiated,
            "tableImages": route.claimed,
            "items": plan.items,
        }));
    }

    // One token, one bot, one turn. It is minted here — after the child exists, immediately before the
    // frame that carries it — and dropped on every exit path below.
    let grant = mcp_host::Grant {
        bot_id: bot.bot_id.clone(),
        driver_id: bot.driver.id.to_string(),
        model: bot.binding.model.clone(),
        workspace: bot.workspace.clone(),
        harness_home: bot.harness_home.clone(),
        issued: std::time::Instant::now(),
        // Whatever resolved to a real file is readable through fs_read this turn, in base64 mode,
        // whichever route the images took.
        attachments: plan.granted_paths.clone(),
    };
    let token = host.store().issue(grant);
    let mcp_servers = json!([{
        "type": "http",
        "name": mcp_host::SERVER_NAME,
        "url": host.url(),
        "headers": [{"name": "Authorization", "value": token.authorization()}],
    }]);

    // The persona goes where the agent will actually read it: ACP only allows `systemPrompt` when the
    // agent advertises `sessionCapabilities.systemPrompt`, and neither driver in the table does today,
    // so the common path is instructions prepended to the turn's own text.
    let persona = bot.binding.persona.as_deref().filter(|p| !p.trim().is_empty());
    let send_system_prompt = persona.is_some()
        && (initialized.agent_capabilities.accepts_system_prompt() || bot.driver.capabilities.system_prompt);
    let system_prompt = if send_system_prompt { persona } else { None };
    // Session continuity. `ctx.resume` is only honoured when the agent actually advertised
    // `loadSession` (or the driver table claims it): an ACP agent that never advertised the
    // capability answers `session/load` with a validation error, and a turn lost to that is worse
    // than a conversation that starts fresh. When there is no id to reuse — every turn of the first
    // slice — the session is new, and the caller's context rows are prepended so the bot can still
    // answer "where were we".
    let loadable = initialized.agent_capabilities.load_session || bot.driver.capabilities.session_load;
    let resumed = match ctx.resume.as_deref() {
        Some(id) if loadable && !id.is_empty() => match client
            .session_load(&bot.workspace, mcp_servers.clone(), id, SESSION_TIMEOUT)
            .await
        {
            Ok(loaded) => Some(loaded.session_id),
            Err(_) => None, // fall through to a fresh session, with context
        },
        _ => None,
    };

    // What the agent reads, in one order: the persona (when it cannot be a system prompt), the
    // carried-over conversation (only into a NEW session — a loaded session holds its own history,
    // and re-sending it would double the context), then this turn's own words. Persona and context
    // are instructions in the prompt; the transcript the caller stores records only what the user
    // actually said and what the bot actually answered.
    //
    // This turn's own words are `cleaned`: the `@image:`/`@file:` reference lines are host
    // bookkeeping, and the attachments they name already travel as image blocks or as the fallback
    // notice, so the model must not be handed them a second time in the text.
    let context = if resumed.is_none() { ctx.context.as_str() } else { "" };
    let mut prompt_text = String::new();
    if let (Some(persona), false) = (persona, send_system_prompt) {
        prompt_text.push_str(persona);
        prompt_text.push_str("\n\n---\n\n");
    }
    if !context.is_empty() {
        prompt_text.push_str(context);
        prompt_text.push_str("\n\n---\n\n");
    }
    prompt_text.push_str(&cleaned);

    // The turn's content blocks: the request text first, then the image blocks the agent
    // negotiated, then one text block per refusal. The text fallback prepends its notice, so the
    // agent reads the attachments it may fetch through fs_read before the request that needs them.
    let mut blocks: Vec<Value> = Vec::new();
    if let Some(notice) = &plan.notice {
        blocks.push(json!({"type": "text", "text": notice}));
    }
    blocks.push(json!({"type": "text", "text": prompt_text}));
    blocks.extend(plan.image_blocks.iter().cloned());
    if !plan.refusals.is_empty() {
        blocks.push(json!({"type": "text", "text": plan.refusals.join("\n")}));
    }

    if client.is_closed() {
        return Err(HarnessError::new(
            "harness_closed",
            format!("`{}` closed its pipe during initialization", bot.driver.id),
        ));
    }

    let session_id = match resumed {
        Some(ref id) => id.clone(),
        None => client
            .session_new(&bot.workspace, mcp_servers, system_prompt, SESSION_TIMEOUT)
            .await?,
    };
    // One `session` event per turn: `resumed` says which path produced the id, and `contextChars`
    // is present only when transcript rows were injected into a fresh session.
    let mut session_event = json!({
        "type": "session",
        "sessionId": session_id,
        "bot": bot.bot_id,
        "resumed": resumed.is_some(),
    });
    if !context.is_empty() {
        session_event["contextChars"] = json!(context.len());
    }
    emit(session_event);

    let mut updates = 0u64;
    let mut permission_requests = 0u64;
    let timeout = turn_timeout();
    // The prompt future borrows the session id for the life of the turn; the clone is so the id can
    // still be moved into the outcome afterwards.
    let prompt_session = session_id.clone();
    let mut prompt_future = Box::pin(client.session_prompt(&prompt_session, &blocks, timeout));
    // Cancel handling, one flag and two stages: the first tick the caller's switch is seen fires
    // `session/cancel` (the ACP way, a notification — the agent answers the in-flight prompt with
    // `stopReason: "cancelled"`), and the deadline is the arm that ends the wait without the agent's
    // cooperation. `shutdown` (SIGTERM → 5 s → SIGKILL) is the same exit line every other failure
    // takes, so a stuck child cannot outlive a cancelled turn.
    let mut cancelled = false;
    let mut cancel_deadline: Option<tokio::time::Instant> = None;
    // The hard ceiling over the whole turn, covering `initialize` and `session/new` too. `None` is
    // the CLI's shape: the prompt timeout above is the only clock.
    let hard_deadline = ctx
        .hard_deadline
        .map(|d| tokio::time::Instant::now() + d);
    // The loop ends with either the agent's stop reason or the first error. Both paths fall through
    // to the same drain below: a child that says something and then dies (or is cancelled) has
    // already put those words on the event queue, and dropping them would lose the partial answer
    // the transcript is supposed to keep.
    let stopped: Result<String, HarnessError> = loop {
        tokio::select! {
            reply = &mut prompt_future => match reply {
                Ok(reason) => break Ok(reason),
                Err(acp::AcpError::Timeout { .. }) => {
                    // The clock ran out here; say so at the agent too, so it is not left mid-turn with a
                    // live model socket until the child is killed.
                    let _ = client.session_cancel(&session_id);
                    break Err(HarnessError::new(
                        "harness_timeout",
                        format!(
                            "the turn did not finish within {}s; sent `session/cancel`",
                            timeout.as_secs()
                        ),
                    ));
                }
                Err(other) => break Err(other.into()),
            },
            _ = tokio::time::sleep(CANCEL_POLL) => {
                if let Some(deadline) = cancel_deadline {
                    if tokio::time::Instant::now() >= deadline {
                        break Err(HarnessError::new(
                            "harness_cancelled",
                            format!(
                                "the agent did not end the turn within {}s of `session/cancel`",
                                CANCEL_GRACE.as_secs()
                            ),
                        ));
                    }
                    continue;
                }
                if !cancelled && ctx.cancel.cancelled() {
                    cancelled = true;
                    let _ = client.session_cancel(&session_id);
                    emit(json!({"type": "cancel", "sessionId": session_id, "reason": "requested"}));
                    cancel_deadline = Some(tokio::time::Instant::now() + CANCEL_GRACE);
                }
                // A correction the owner sent while this turn is running. It is forwarded to the
                // *same* session as a second `session/prompt` — the only mid-turn channel ACP leaves
                // — and only for a driver whose table entry claims it can queue one (the route
                // answers 501 otherwise, before anything reaches here). The transcript row is written
                // by the caller's `emit` before the ack goes back, so a 200 means "said and recorded",
                // never "maybe later".
                if let Some(steer) = ctx.steer.as_ref() {
                    if let Ok(mut pending) = steer.try_lock() {
                        while let Ok(Steer { text, ack }) = pending.try_recv() {
                            let blocks = [json!({"type": "text", "text": text})];
                            match client.session_prompt_queued(&session_id, &blocks) {
                                Ok(()) => {
                                    emit(json!({"type": "steer", "text": text, "sessionId": session_id}));
                                    let _ = ack.send(SteerAck::Recorded { at: unix_now() });
                                }
                                Err(error) => {
                                    let _ = ack.send(SteerAck::Failed(error.to_string()));
                                }
                            }
                        }
                    }
                }
            },
            _ = async {
                match hard_deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                break Err(HarnessError::new(
                    "harness_timeout",
                    format!(
                        "the turn did not finish within {}s (whole-turn ceiling)",
                        ctx.hard_deadline.map(|d| d.as_secs()).unwrap_or(0)
                    ),
                ));
            },
            event = events.recv() => match event {
                Ok(acp::Event::Update { session_id, update }) => {
                    updates += 1;
                    emit(update_event(&session_id, &update));
                }
                Ok(acp::Event::Permission { id, request }) => {
                    permission_requests += 1;
                    // With a UI attached the request is the UI's to answer: it is emitted in full
                    // (options included) and the turn waits for that answer. Without one nobody is
                    // watching, so the gateway answers with the narrowest allow the agent offered.
                    let (choice, decided_by) = match approver {
                        Some(approver) => {
                            let options: Vec<Value> = request
                                .options
                                .iter()
                                .map(|o| {
                                    json!({"optionId": o.option_id, "name": o.name, "kind": o.kind})
                                })
                                .collect();
                            emit(json!({
                                "type": "approval_request",
                                "sessionId": request.session_id,
                                "toolCallId": request.tool_call.tool_call_id,
                                "title": request.tool_call.title,
                                "kind": request.tool_call.kind,
                                "options": options,
                            }));
                            (approver.decide(request.clone()).await, "owner")
                        }
                        None => (
                            request.default_option().map(|o| o.option_id.clone()),
                            "default",
                        ),
                    };
                    client.answer_permission(&id, choice.as_deref())?;
                    emit(json!({
                        "type": "permission",
                        "sessionId": request.session_id,
                        "toolCallId": request.tool_call.tool_call_id,
                        "title": request.tool_call.title,
                        "kind": request.tool_call.kind,
                        "decision": choice,
                        "decidedBy": decided_by,
                    }));
                }
                Ok(acp::Event::Notification { method, params }) => {
                    emit(json!({"type": "notification", "method": method, "params": params}));
                }
                Ok(acp::Event::Closed { reason }) => {
                    // The prompt future resolves with `Closed` on the next poll, so nothing is lost by
                    // continuing; saying so once is better than a silent stall.
                    emit(json!({"type": "agent_closed", "reason": reason}));
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    emit(json!({"type": "lagged", "skipped": skipped}));
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    break Err(acp::AcpError::Closed.into())
                }
            },
        }
    };

    token.end();
    // The agent's reply can be parsed in the same poll as its last `session/update` frames, and
    // `select!` is free to take the reply first — leaving those updates queued and unread. A CLI that
    // prints as it goes loses them silently; a UI that stops at `turn_done` would reload into a
    // conversation whose last sentence is missing. So whatever is already queued is emitted here,
    // in order, before the turn is declared finished — or, when the loop ended in an error, before
    // that error is returned (a child that died mid-sentence still said that sentence).
    while let Ok(event) = events.try_recv() {
        match event {
            acp::Event::Update { session_id, update } => {
                updates += 1;
                emit(update_event(&session_id, &update));
            }
            acp::Event::Permission { id, request } => {
                // The prompt is already answered, so nothing is waiting on this one. Answering with
                // the narrowest allow keeps the child from blocking on a request nobody can see.
                permission_requests += 1;
                let choice = request.default_option().map(|o| o.option_id.clone());
                client.answer_permission(&id, choice.as_deref())?;
                emit(json!({
                    "type": "permission",
                    "sessionId": request.session_id,
                    "toolCallId": request.tool_call.tool_call_id,
                    "title": request.tool_call.title,
                    "kind": request.tool_call.kind,
                    "decision": choice,
                    "decidedBy": "default",
                }));
            }
            acp::Event::Notification { method, params } => {
                emit(json!({"type": "notification", "method": method, "params": params}))
            }
            acp::Event::Closed { reason } => emit(json!({"type": "agent_closed", "reason": reason})),
        }
    }
    // Only a finished turn has a stop reason to report; an errored one has already had its queued
    // words emitted above, and the caller turns the error into its own event.
    let stop_reason = stopped?;
    emit(json!({
        "type": "turn_done",
        "sessionId": session_id,
        "stopReason": stop_reason,
        "updates": updates,
        "permissionRequests": permission_requests,
    }));
    Ok(TurnOutcome {
        session_id,
        stop_reason,
        updates,
        permission_requests,
    })
}

/// `duned harness …`. Returns the process exit code, so `main` stays a one-liner and the CLI's error
/// contract (non-zero on failure) lives in one place.
pub async fn run_cli(dune_home: &Path, engine_home: &Path, command: HarnessCommand) -> i32 {
    match command {
        HarnessCommand::Probe { driver, json: as_json } => match probe(&driver, dune_home).await {
            Ok(report) => {
                if as_json {
                    println!("{}", report.to_json());
                } else {
                    print!("{}", report.human());
                }
                0
            }
            Err(error) => {
                eprintln!("duned harness probe: {error}");
                if as_json {
                    println!("{}", json!({"type": "error", "code": error.code, "message": error.message}));
                }
                1
            }
        },
        HarnessCommand::Run { bot_id, prompt, attachments, driver } => {
            let mut bot = match binding::load(dune_home, &bot_id) {
                Ok(bot) => bot,
                Err(error) => {
                    eprintln!("duned harness run: {error}");
                    println!("{}", json!({"type": "error", "code": error.code, "message": error.message}));
                    return 1;
                }
            };
            if let Some(id) = driver {
                match drivers::find(&id) {
                    Some(selected) => {
                        if let Err(message) = drivers::validate(selected) {
                            eprintln!("duned harness run: {message}");
                            return 1;
                        }
                        bot.driver = selected;
                        bot.binding.harness = selected.id.to_string();
                    }
                    None => {
                        eprintln!(
                            "duned harness run: `{id}` is not in the driver table (known: {})",
                            drivers::ids().join(", ")
                        );
                        return 1;
                    }
                }
            }
            if bot.from_default {
                eprintln!(
                    "duned harness run: {} has no {}, so it ran the default harness `{}`",
                    bot.bot_id,
                    binding::BINDING_FILE,
                    bot.binding.harness
                );
            }
            let mut emit = |event: Value| {
                println!("{event}");
            };
            match run_turn(&bot, &prompt, &attachments, engine_home, &mut emit).await {
                Ok(outcome) => {
                    eprintln!(
                        "duned harness run: {} finished ({}, {} updates, {} permission requests, session {})",
                        bot.bot_id,
                        outcome.stop_reason,
                        outcome.updates,
                        outcome.permission_requests,
                        outcome.session_id
                    );
                    0
                }
                Err(error) => {
                    eprintln!("duned harness run: {error}");
                    println!("{}", json!({"type": "error", "code": error.code, "message": error.message}));
                    1
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-harness-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    #[test]
    fn an_unknown_driver_is_named_not_guessed() {
        let home = scratch("unknown-driver");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let error = runtime
            .block_on(probe("nope", &home))
            .expect_err("unknown driver");
        assert_eq!(error.code, "unknown_driver");
        assert!(error.message.contains("opencode"), "{}", error.message);
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_probe_report_round_trips_to_json_and_text() {
        let report = ProbeReport {
            driver_id: "opencode",
            display_name: "OpenCode",
            argv: vec!["opencode".into(), "acp".into()],
            protocol_version: 1,
            agent_name: "opencode".into(),
            agent_version: "2.4.2".into(),
            capabilities: acp::AgentCapabilities {
                load_session: false,
                prompt_capabilities: acp::PromptCapabilities { image: false, ..Default::default() },
                mcp_capabilities: acp::McpCapabilities { http: true, sse: false },
                session_capabilities: json!({}),
            },
            auth_methods: vec![],
            table: drivers::OPENCODE.capabilities,
            notes: "test",
        };
        let json = report.to_json();
        assert_eq!(json["type"], "probe");
        assert_eq!(json["capabilities"]["mcp"]["http"], true);
        assert_eq!(json["tableClaims"]["permissionRequests"], true);
        let human = report.human();
        assert!(human.contains("opencode acp"));
        assert!(human.contains("protocol:      1"));
    }

    #[test]
    fn the_turn_timeout_is_configurable_and_sane() {
        // Read through the same function the turn uses, without mutating the process environment for
        // other tests: a bogus value must fall back to the default rather than 0 seconds.
        assert_eq!(turn_timeout(), DEFAULT_TURN_TIMEOUT.max(turn_timeout()));
        assert!(turn_timeout() >= Duration::from_secs(1));
    }

    fn update(kind: &str, text: &str) -> acp::SessionUpdate {
        serde_json::from_value(json!({
            "sessionUpdate": kind,
            "content": {"type": "text", "text": text},
        }))
        .expect("an update")
    }

    #[test]
    fn only_the_answer_chunk_carries_text_on_the_update_event() {
        // The reasoning chunk is text too — that is exactly the trap. It goes to `thought`, and
        // `text` stays absent, so a consumer that publishes `text` cannot publish reasoning.
        let event = update_event("s", &update(acp::SessionUpdate::THOUGHT, "thinking…"));
        assert_eq!(event["kind"], "agent_thought_chunk");
        assert_eq!(event["thought"], "thinking…");
        assert!(event.get("text").is_none(), "reasoning landed in `text`: {event}");

        let event = update_event("s", &update(acp::SessionUpdate::ASSISTANT_TEXT, "1, 2, 3"));
        assert_eq!(event["text"], "1, 2, 3");
        assert!(event.get("thought").is_none(), "{event}");

        // A tool call, a plan and an unknown kind: no text, no thought, still an `update`.
        for kind in [
            acp::SessionUpdate::TOOL_CALL,
            acp::SessionUpdate::TOOL_RESULT,
            acp::SessionUpdate::PLAN,
            "some_future_update",
        ] {
            let event = update_event("s", &update(kind, "not the answer"));
            assert_eq!(event["kind"], kind);
            assert!(event.get("text").is_none(), "{kind} carried text: {event}");
            assert!(event.get("thought").is_none(), "{kind} carried thought: {event}");
        }
    }
}
