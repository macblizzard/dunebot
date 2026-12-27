//! The harness gateway: run a coding-agent CLI as a supervised child, speak ACP to it, and hand it the
//! host's tools over a loopback MCP server.
//!
//! This tree is the only way a bot runs. A bot is a binding plus a harness home, every turn is an
//! ACP session, and the transcript lives in this daemon's own store; there is no second transport
//! and no engine process beside it. The `duned harness …` CLI is the same path without the HTTP
//! surface, for probing one driver.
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
//! * [`warm`] — the warm child **and its live session**: one ACP process per bot, kept for an idle
//!   window after a turn, so the next message to that bot starts at `session/prompt` instead of at
//!   `spawn` — no process, no `initialize`, no `session/new`, and no re-sent context.
//! * [`prewarm`] — the same opening, done *before* the owner types: the apps' conversation open and
//!   the roster's first read ask this host to park a child and a session for one bot, so the first
//!   message of a conversation does not pay for `spawn` + `initialize` + `session/new` either.
//!
//! A turn is: binding → MCP host on `127.0.0.1:0` → a warm child or a fresh spawn → ACP
//! `initialize` (fresh only) → `session/load` when the caller offered a resume id and the agent
//! advertised `loadSession`, otherwise `session/new` carrying the MCP server, its token and (when it
//! was asked for) the persona → `session/prompt` with the turn's content blocks (text, plus images
//! when the agent negotiated them) while events stream out → revoke the token → SIGTERM the child,
//! or park it in the pool for the next turn. One line per turn reports where the time went
//! (`spawn_ms`, `initialize_ms`, `session_new_ms`, `first_text_ms`, `total_ms`). The caller's
//! [`TurnContext`] carries the injected context, the resume id, a cancel switch and a ceiling over
//! the whole turn; an [`Approver`], when attached, answers permission requests instead of the default
//! allow. Every step that can fail says what failed in one sentence, because the operator's next
//! action is almost always to read that sentence.

pub mod acp;
pub mod binding;
pub mod credentials;
pub mod drivers;
pub mod images;
pub mod login;
pub mod mcp_host;
pub mod owner;
pub mod prewarm;
pub mod update;
pub mod warm;

use crate::cli::HarnessCommand;
use serde_json::{json, Value};
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

/// How long a turn may be **silent** before the host gives up on it.
///
/// This measures a stall, not the length of the work: every `session/update` the agent sends restarts
/// the window, so a turn that keeps saying something (a plan, a tool call, a thought, a word) runs
/// for as long as it needs. Ten minutes of *nothing at all* is a wedged child or a dead socket, and
/// that is what this cancels. `DUNE_HARNESS_TURN_TIMEOUT` (seconds) overrides it.
pub const DEFAULT_TURN_TIMEOUT: Duration = Duration::from_secs(600);
/// The backstop over a whole turn, however busy it is: a turn that never stops talking must still
/// end, or one bot holds its slot forever. Six hours is past any real build, release pass or
/// research job; one hour was not, and a release cut off mid-flight twice on 2026-12-06 (fix, build,
/// CI, publish and verify is a longer pass than a single build). The silence window above is still
/// what ends a wedged turn, in ten minutes, so a child that is working is never mistaken for a
/// runaway. `DUNE_HARNESS_TURN_CEILING` (seconds) overrides it. This clock measures wall time from
/// the turn's start and is never restarted by activity, so `wait`/job-widget traffic cannot keep a
/// turn alive past it the way it restarts the silence window.
pub const DEFAULT_TURN_CEILING: Duration = Duration::from_secs(6 * 60 * 60);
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

/// What a Stop actually did. Every field is a fact observed here, never a promise: a route that
/// could not kill anything says `was_running: false` rather than claiming success.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StopReport {
    /// A turn held this bot's slot when Stop arrived. `false` is not an error — it means the turn
    /// had already ended (answered, failed, or another Stop won the race).
    pub was_running: bool,
    /// A live child existed and the ladder signalled it.
    pub signalled: bool,
    /// SIGKILL was needed because the process ignored SIGTERM.
    pub forced: bool,
    /// The process group was observed gone before this report was built.
    pub exited: bool,
    /// The process-group leader's pid, when one was held.
    pub pid: Option<u32>,
}

/// A handle on the live child behind one turn, so **Stop does not have to wait for the turn loop**.
///
/// The turn loop polls [`CancelFlag`], and a cooperative harness ends on that poll. A wedged one
/// does not — it can be mid-tool-call, ignoring `session/cancel`, or the daemon may be answering a
/// request nobody can see. This handle is filled the moment the child exists (its pid and the ACP
/// session) and lets a Stop route, on another task, signal the whole process group itself. Cloned
/// into the hub's running entry and into [`TurnContext`], so both the route and the turn see one
/// value; detached before a child is parked, so an idle warm child is never a Stop target.
#[derive(Clone, Default)]
pub struct TurnHandle {
    live: Arc<StdMutex<Option<LiveChild>>>,
}

#[derive(Clone)]
struct LiveChild {
    pid: u32,
    client: Arc<acp::AcpClient>,
    /// The ACP session to send `session/cancel` to. Empty while the child is still opening
    /// (spawn/initialize/session-new): there is nothing to cancel yet, but the process can still be
    /// killed — which is exactly the window a wedged boot used to survive.
    session: String,
}

impl TurnHandle {
    /// The child now exists. Called as soon as it is spawned, then again once its session id is
    /// known, so a Stop during a cold boot still has a pid to shoot.
    pub fn attach(&self, client: Arc<acp::AcpClient>, session: &str) {
        let Some(pid) = client.pid() else { return };
        *self.live.lock().unwrap() = Some(LiveChild {
            pid,
            client,
            session: session.to_string(),
        });
    }

    /// The turn is over; a parked child is no longer this turn's to kill.
    pub fn detach(&self) {
        *self.live.lock().unwrap() = None;
    }

    /// Whether a child is currently attached (a Stop has something to signal).
    pub fn attached(&self) -> bool {
        self.live.lock().unwrap().is_some()
    }

    /// The pid Stop would signal, for a caller that wants to name it.
    pub fn pid(&self) -> Option<u32> {
        self.live.lock().unwrap().as_ref().map(|live| live.pid)
    }

    /// End the turn for real: `session/cancel` (when a session exists), then SIGTERM the process
    /// group, [`CANCEL_GRACE`], SIGKILL. Takes the live entry so two Stops cannot both climb; the
    /// turn loop's own cleanup still closes the same client, which is idempotent.
    pub async fn stop(&self, grace: Duration) -> StopReport {
        let live = self.live.lock().unwrap().take();
        let Some(live) = live else {
            return StopReport::default();
        };
        if !live.session.is_empty() {
            let _ = live.client.session_cancel(&live.session);
        }
        let kill = live.client.kill_group(grace).await;
        StopReport {
            was_running: true,
            signalled: kill.signalled,
            forced: kill.forced,
            exited: kill.exited,
            pid: Some(live.pid),
        }
    }
}

/// One correction the owner sends while a turn is running: `POST …/messages/{turn_id}/steer`.
///
/// ACP has no steering primitive — `session/prompt` is one request and its reply marks the end of the
/// turn — so a correction can only be delivered as a *second* `session/prompt` on the same session.
/// A driver may queue that second prompt behind the first (`opencode`'s model) or, as `omp` does,
/// end the in-flight prompt with `cancelled` and answer the correction as the real continuation;
/// either way its reply is the rest of the turn, not a frame to drop. That is why this is offered only
/// to a driver whose table entry claims `session_steer`; for everyone else the route answers 501
/// rather than pretending. The `ack` is how the route learns what happened: the turn writes the row
/// first, then answers.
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
    /// The owner's **standing** instructions (the named documents under the bot's harness home).
    ///
    /// Unlike [`Self::context`] these are not history: they say who the bot is and how it should
    /// behave *now*. They are delivered to a session **once** — with its first prompt, and again only
    /// when the text changed or the re-anchor fell due (`prompt_delivery`) — because a copy per turn
    /// is history the provider re-reads: an edited document still reaches a live session, and the
    /// block is not repeated into one that already holds it.
    pub instructions: String,
    /// The ACP session id to reuse, when the previous turn's driver supports `loadSession`.
    pub resume: Option<String>,
    /// The conversation the turn writes into (`harness-<bot>`, or `conversation-<token>` after a
    /// reset). It is what decides whether a warm session belongs to this turn: a session opened in
    /// another conversation is not prompted, and the transcript's own id is the same string the apps
    /// see as `session_id`.
    pub conversation: String,
    pub cancel: CancelFlag,
    /// The live child behind this turn, for a Stop that must not rely on the turn loop's poll.
    /// Filled by the runner the moment the child exists; detached before a child is parked.
    pub handle: TurnHandle,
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
    /// The host's saved approval policy: `true` when the owner chose "Allow always" (`off`).
    /// A permission request is then answered by the host with an option the agent itself
    /// advertised, before any card is emitted, so one host-wide setting is obeyed by every
    /// driver. `false` — the default, and what `manual`, `smart` and an unset host mean — keeps
    /// the historical behaviour and asks the owner through the turn's approver.
    pub auto_approve: bool,
    /// The owner's Settings → Chat switch: run every harness with its own thinking turned off.
    ///
    /// Applied per turn because a warm session outlives the setting: the driver's `--thinking off`
    /// is passed when a child is spawned, and the session's `thought_level` config option is set
    /// off after `session/new`/`session/load` and on every reused session — so flipping the switch
    /// reaches a bot that was already warm, and flipping it back restores the agent's own default.
    pub reasoning_off: bool,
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

/// The persona a session should be **born** with, if this driver reads one at `session/new`.
///
/// Two callers depend on this agreeing: a turn (which prepends the persona to the prompt when the
/// agent will not take a system prompt) and a pre-warm (which opens the session the first turn will
/// reuse). A reused session is never handed a persona afterwards, so a pre-warm that skipped this
/// would make the bot answer its first message as somebody else.
pub fn persona_for_session<'a>(
    bot: &'a binding::BoundBot,
    initialized: &acp::InitializeResult,
) -> Option<&'a str> {
    let persona = bot.binding.persona.as_deref().filter(|p| !p.trim().is_empty())?;
    (initialized.agent_capabilities.accepts_system_prompt() || bot.driver.capabilities.system_prompt)
        .then_some(persona)
}

/// How long a turn may be **silent** — the idle window, reused as the window it always was.
pub fn turn_timeout() -> Duration {
    std::env::var("DUNE_HARNESS_TURN_TIMEOUT")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|s| *s > 0)
        .map(Duration::from_secs)
        .unwrap_or(DEFAULT_TURN_TIMEOUT)
}

/// The whole-turn backstop, from `DUNE_HARNESS_TURN_CEILING`. Read through one function so the turn
/// loop and the callers that pass a `hard_deadline` cannot disagree about the number.
pub fn turn_ceiling() -> Duration {
    std::env::var("DUNE_HARNESS_TURN_CEILING")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|s| *s > 0)
        .map(Duration::from_secs)
        .unwrap_or(DEFAULT_TURN_CEILING)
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
                format!("{e} — is `{program}` installed and on PATH for this user?"),
            )
        })?;
    let mut argv = vec![program];
    argv.extend(args);

    let initialized = client.initialize(PROBE_TIMEOUT).await;
    // On failure the tail is what explains it, so wait for the drain rather than race it.
    let stderr = match &initialized {
        Ok(_) => Vec::new(),
        Err(_) => client.stderr_tail_drained(acp::STDERR_DRAIN).await,
    };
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
    /// What the model cost, when the driver said. `None` is "it reported nothing", never zero: a
    /// counter that shows `0` for a turn nobody measured is a number the owner would trust.
    pub usage: Option<TurnUsage>,
    /// The engine's own context gauge from the **last** `usage_update` it sent this turn: `used` of
    /// `size`, with a running total already differenced down to this turn's request (see
    /// [`GaugeWatch`]). `None` when it sent none — or sent only figures that cannot describe a
    /// request — and the caller then falls back to the prompt's own size.
    ///
    /// This is the number the composer's row prints, and it is deliberately not `usage`: `usage` is
    /// what the turn *spent* (prompt plus generation, and on a cached prompt a re-read of the whole
    /// conversation), while this is how full the window is for the request in flight. They are
    /// different questions and on a real turn they differ by tens of thousands of tokens.
    pub context: Option<(u64, u64)>,
}

/// The composer's gauge for one turn: how full the window is for the request in flight.
///
/// The preference order is the whole of this function, and it is about *what the number means*:
///
/// 1. **The engine's own measurement**, when it sent a `usage_update`: its `used` of its `size`.
///    The agent built the request, so its count is the one that answers "how full is the window".
/// 2. **Otherwise the prompt's size** — `usage.input_tokens` alone. That is the context the engine
///    was handed. It is never `input + output`: the output is the generation, not the context, and
///    adding it is what made the row read `263k` where the request was `149k`.
/// 3. **The window** is the engine's `size` when it sent one, else the model's context window from
///    the driver's registry. `None` means the driver states no window, and the row then prints the
///    count with no denominator rather than a made-up one.
///
/// Never the session total: that is the spend, and it lives in `session_total_tokens`.
pub fn context_gauge(
    usage: Option<&TurnUsage>,
    engine: Option<(u64, u64)>,
    window: Option<u64>,
) -> (u64, Option<u64>) {
    match engine {
        Some((used, size)) => (used, Some(size)),
        None => (usage.map(|u| u.input_tokens).unwrap_or(0), window),
    }
}

/// The occupancy of the newest request in **one session**, from the figures a driver reports.
///
/// ACP says a `usage_update` carries `used` of `size`: the occupancy of the request the agent just
/// built. Not every driver means that. opencode's adapter sums every token counter of the message it
/// just finished — input, output, reasoning, cache read, cache write — and the cache counters grow
/// with the conversation, so a live host drew `9.5M/1M`: a lifetime figure over the model's window.
///
/// A figure **larger than the window it names cannot be an occupancy**, so it is read as a running
/// total and the newest request is the difference from the previous figure the session reported.
/// With no earlier figure there is nothing honest to subtract, and the caller falls back to the
/// prompt's own size rather than printing a number it cannot defend.
#[derive(Debug, Default, Clone, Copy)]
pub struct GaugeWatch {
    /// The last figure this session reported, when its reports are running totals.
    running: Option<u64>,
}

impl GaugeWatch {
    /// One report → the gauge, or `None` when the report cannot describe a request.
    pub fn observe(&mut self, (used, size): (u64, u64)) -> Option<(u64, u64)> {
        if used <= size {
            // It fits the window it names: the driver is measuring the request, not the session, so
            // it is taken as given and any running total seen earlier is forgotten.
            self.running = None;
            return Some((used, size));
        }
        // Larger than the window: a session total. What this turn added is the difference from the
        // last figure, and the first report of a session has none to subtract from.
        let delta = self
            .running
            .and_then(|previous| used.checked_sub(previous))
            .filter(|added| *added > 0);
        self.running = Some(used);
        delta.map(|added| (added, size))
    }
}

/// One `GaugeWatch` per session, so the difference across two turns can be taken: a turn starts with a
/// fresh [`TurnContext`] but the session — and the driver's running total on it — survives.
fn gauge_ledger() -> &'static StdMutex<std::collections::HashMap<String, GaugeWatch>> {
    static LEDGER: std::sync::OnceLock<StdMutex<std::collections::HashMap<String, GaugeWatch>>> =
        std::sync::OnceLock::new();
    LEDGER.get_or_init(|| StdMutex::new(std::collections::HashMap::new()))
}

/// Record one `usage_update` for a session and answer the gauge it describes.
fn observe_gauge(session_id: &str, report: (u64, u64)) -> Option<(u64, u64)> {
    let mut ledger = gauge_ledger().lock().unwrap();
    // A host opens a session per conversation over its whole life; the ledger only needs the live
    // ones, and a clear is cheaper than tracking when a session dies.
    if ledger.len() > 1024 {
        ledger.clear();
    }
    ledger
        .entry(session_id.to_string())
        .or_default()
        .observe(report)
}

/// One turn's tokens and money, normalised from whatever the driver called its fields.
///
/// ACP's `PromptResponse.usage` is optional and its key names have moved (`inputTokens` in the v1
/// schema, `input_tokens` in the snake_case dialects, `promptTokens` in the OpenAI-shaped ones), so
/// [`usage_from_reply`] accepts all of them and this struct is what the rest of the daemon sees.
/// Tokens are the driver's own numbers; nothing here estimates a token from a character count.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurnUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: Option<f64>,
}

impl TurnUsage {
    /// `false` when the block named nothing at all — an empty `{}` is not a measurement of zero.
    pub fn is_empty(&self) -> bool {
        self.input_tokens == 0 && self.output_tokens == 0 && self.total_tokens == 0 && self.cost_usd.is_none()
    }
}

/// A number from a JSON value: a real number, or a string one (some agents send `"1234"`).
fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// The first of `keys` the block carries as a number.
fn numbered(block: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|key| number(block.get(*key)))
}

/// One usage block, in the shape ACP v1 and its dialects send it.
///
/// A block that names a total but no halves keeps the total and reports the halves as zero (the
/// driver did not say); a block with halves and no total gets their sum. A cost is only ever what
/// the driver stated — no price table lives here, because a made-up price is exactly the number
/// nobody can check.
pub fn usage_from_reply(usage: &Value) -> Option<TurnUsage> {
    let input = numbered(usage, &["inputTokens", "input_tokens", "promptTokens", "prompt_tokens"])
        .unwrap_or(0.0);
    let output = numbered(usage, &["outputTokens", "output_tokens", "completionTokens", "completion_tokens"])
        .unwrap_or(0.0);
    let total = numbered(usage, &["totalTokens", "total_tokens"]).unwrap_or(input + output);
    let cost = numbered(usage, &["cost", "totalCost", "total_cost", "costUsd", "cost_usd"]);
    let tokens = |value: f64| value.max(0.0).round() as u64;
    let parsed = TurnUsage {
        input_tokens: tokens(input),
        output_tokens: tokens(output),
        total_tokens: tokens(total.max(input + output)),
        cost_usd: cost.filter(|c| c.is_finite() && *c >= 0.0),
    };
    (!parsed.is_empty()).then_some(parsed)
}

/// Where one turn's time went, measured from the moment [`run_turn_with`] was called.
///
/// The numbers are the whole point of the pool: `spawn` and `initialize` are the fixed cost paid
/// before the model is asked anything, and a warm turn pays neither. `first_text` is the mark that
/// matters to a person — it is the first frame the app can draw words from — and `total` is what
/// they actually waited for.
#[derive(Debug, Clone)]
pub struct TurnTiming {
    started: Instant,
    /// Spawning the driver's process. Zero on a warm turn.
    pub spawn: Duration,
    /// ACP `initialize`. Zero on a warm turn, because the parked child already answered it.
    pub initialize: Duration,
    /// `session/load` or `session/new`.
    pub session_new: Duration,
    /// From the turn's start to the moment the prompt frame was written to the agent: everything the
    /// host itself costs, and nothing of the model's. On a warm turn this is a millisecond — the
    /// number that says "the turn started at the prompt".
    pub to_prompt: Option<Duration>,
    /// Whether this turn prompted a session that was already open — no `session/new`, no re-sent
    /// context, and the provider's prompt cache still warm.
    pub session_reuse: bool,
    /// The bytes of prompt actually sent: the persona, the injected context and the owner's words,
    /// after the `@image:`/`@file:` bookkeeping lines were taken out. This is the number that says
    /// why a fresh session is slower — a reuse sends only this turn's words.
    pub prompt_bytes: usize,
    /// From the turn's start to the first token of any kind (reasoning or answer): what the model
    /// began saying. The owner watching a turn sees this before any words.
    pub first_token: Option<Duration>,
    /// From the turn's start to the first assistant text the agent streamed. `None` for a turn that
    /// said nothing (a thought-only turn, or one that failed before the model answered).
    pub first_text: Option<Duration>,
    pub session: String,
    /// Whether a parked child answered this turn instead of a fresh spawn.
    pub warm: bool,
}

impl Default for TurnTiming {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            spawn: Duration::ZERO,
            initialize: Duration::ZERO,
            session_new: Duration::ZERO,
            to_prompt: None,
            session_reuse: false,
            prompt_bytes: 0,
            first_token: None,
            first_text: None,
            session: String::new(),
            warm: false,
        }
    }
}

impl TurnTiming {
    /// The first token this turn streamed — reasoning or answer, whichever came first. Recorded once.
    fn note_token(&mut self) {
        if self.first_token.is_none() {
            self.first_token = Some(self.started.elapsed());
        }
    }

    /// The first assistant text this turn streamed — recorded once, by whichever frame arrives
    /// first (the loop's own updates, or the final drain of what was queued).
    fn note_text(&mut self) {
        if self.first_text.is_none() {
            self.first_text = Some(self.started.elapsed());
        }
    }

    /// One line per turn, on the daemon's log: the stage numbers, the child that answered, and the
    /// stop reason. Deliberately a single line with `key=value` fields — it is read by a person with
    /// `grep turn` and by a test with a regex, and neither should have to parse prose.
    ///
    /// `first_token_ms` and `first_text_ms` share a clock (the turn's start), so
    /// `first_text_ms - (spawn_ms + initialize_ms + session_new_ms)` is the model's own thinking
    /// time, and `session_new_ms = 0` on a reused session is the saving, stated as a zero rather
    /// than as a claim.
    fn log(&self, bot: &binding::BoundBot, outcome: Option<&TurnOutcome>) {
        let session = if self.session.is_empty() { "-" } else { self.session.as_str() };
        let millis = |at: Option<Duration>| {
            match at {
                Some(at) => at.as_millis().to_string(),
                // No token: not a zero, which would read as "the model answered instantly".
                None => "-".to_string(),
            }
        };
        eprintln!(
            "duned turn bot={} driver={} child={} session_reuse={} spawn_ms={} initialize_ms={} \
             session_new_ms={} to_prompt_ms={} prompt_bytes={} first_token_ms={} first_text_ms={} \
             total_ms={} stop={} session={session}",
            bot.bot_id,
            bot.driver.id,
            if self.warm { "warm" } else { "cold" },
            self.session_reuse,
            self.spawn.as_millis(),
            self.initialize.as_millis(),
            self.session_new.as_millis(),
            millis(self.to_prompt),
            self.prompt_bytes,
            millis(self.first_token),
            millis(self.first_text),
            self.started.elapsed().as_millis(),
            outcome.map(|o| o.stop_reason.as_str()).unwrap_or("failed"),
        );
    }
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
        // A tool call, its result, a plan, a usage gauge and anything this build does not model
        // carry no `text`: the caller reads them from `kind` and the raw `update`, and none of them
        // is a reply. A `usage_update` is a measurement of the request, so putting it in `text`
        // would show the owner a token count as if the bot had said it.
        acp::UpdateClass::ToolCall
        | acp::UpdateClass::ToolResult
        | acp::UpdateClass::Plan
        | acp::UpdateClass::Usage
        | acp::UpdateClass::Other => {}
    }
    event
}

/// Mark the turn's first streamed token and its first assistant text, once each.
///
/// A thought chunk is the model reasoning, not a reply: it marks `first_token` (the model has begun
/// talking) but never `first_text` (there are words to draw). Timing the answer by a thought would
/// report a number the person never saw words for.
fn note_first_text(timing: &mut TurnTiming, update: &acp::SessionUpdate) {
    let has_text = update
        .text()
        .map(|text| !text.trim().is_empty())
        .unwrap_or(false);
    if !has_text {
        return;
    }
    match update.class() {
        acp::UpdateClass::AssistantText => {
            timing.note_token();
            timing.note_text();
        }
        acp::UpdateClass::Thought => timing.note_token(),
        _ => {}
    }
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
    data_home: &Path,
    // `Send`: the route layer runs a turn as its own task, so the emitter crosses await points.
    emit: &mut (dyn FnMut(Value) + Send),
) -> Result<TurnOutcome, HarnessError> {
    run_turn_with(
        bot,
        prompt,
        attached,
        data_home,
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
///
/// ## A warm session that is gone does not fail the send
///
/// The pool hands back a child **and the session it holds**, but the session lives at the provider,
/// and a provider can drop it (an idle reclaim, a restarted agent server, a session that outlived
/// its own model context). The owner must never see that: a send that failed because a *pre-warmed*
/// session had expired would make the optimization a liability. So a turn that prompted a parked
/// session, was refused before saying a word, and was not cancelled is retried **once, cold** — a
/// fresh child, a fresh session, the caller's context injected as it would have been on any first
/// message. The retry is announced on the daemon's log and nowhere else; the app sees one turn.
pub async fn run_turn_with(
    bot: &binding::BoundBot,
    prompt: &str,
    attached: &[String],
    data_home: &Path,
    ctx: &TurnContext,
    // `Send`: the route layer runs a turn as its own task, so the emitter crosses await points.
    emit: &mut (dyn FnMut(Value) + Send),
    approver: Option<&dyn Approver>,
) -> Result<TurnOutcome, HarnessError> {
    let (outcome, timing) =
        run_turn_attempt(bot, prompt, attached, data_home, ctx, emit, approver, true).await;
    let Err(error) = outcome else {
        return outcome;
    };
    // Only a *reused* session can be stale, and only a turn that said nothing can be replayed
    // without the app drawing the answer twice. A cancelled turn is the owner's decision, never a
    // stale session, and a failure after the first delta is the answer's own problem.
    let stale = timing.session_reuse
        && timing.first_text.is_none()
        && !ctx.cancel.cancelled()
        && matches!(
            error.code,
            "harness_refused" | "harness_closed" | "harness_protocol"
        );
    if !stale {
        return Err(error);
    }
    eprintln!(
        "duned harness: bot={} driver={} warm session={} was refused ({}: {}); \
         starting a cold one instead",
        bot.bot_id, bot.driver.id, timing.session, error.code, error.message
    );
    // Cold on purpose: the pool entry was already claimed (and closed) by the attempt above, so
    // this cannot take a second stale one, even if another pre-warm lands while it runs.
    let (retried, _) =
        run_turn_attempt(bot, prompt, attached, data_home, ctx, emit, approver, false).await;
    retried
}

/// One attempt at a turn: [`run_turn_with`]'s whole body, with the decision "may this turn use a
/// parked child?" made by the caller so a stale session can be retried without one.
///
/// The timing comes back with the result — it is what decides whether a failure is worth retrying
/// (`session_reuse` and `first_text`), and it is the line the turn logs either way.
#[allow(clippy::too_many_arguments)]
async fn run_turn_attempt(
    bot: &binding::BoundBot,
    prompt: &str,
    attached: &[String],
    data_home: &Path,
    ctx: &TurnContext,
    emit: &mut (dyn FnMut(Value) + Send),
    approver: Option<&dyn Approver>,
    use_warm: bool,
) -> (Result<TurnOutcome, HarnessError>, TurnTiming) {
    let mut timing = TurnTiming::default();
    let outcome = run_turn_body(
        bot,
        prompt,
        attached,
        data_home,
        ctx,
        emit,
        approver,
        use_warm,
        &mut timing,
    )
    .await;
    timing.log(bot, outcome.as_ref().ok());
    (outcome, timing)
}

/// How long a turn waits for a pre-warm that is opening **this bot's** child.
///
/// The apps dial `GET …/events` and then send, so the pre-warm that dial started can still be
/// opening the very child and session the turn needs. Waiting for it costs the same wall-clock time
/// as spawning a second one and one process instead of two — so the cap is a whole cold opening
/// (measured 11–15 s, and `initialize` + `session/new` are most of it), not a token few seconds: a
/// half-wait that gives up and spawns anyway is the worst of both. A pre-warm that fails costs the
/// turn this much and nothing more, which is what `prewarm::ceiling` bounds anyway.
const PREWARM_WAIT: Duration = Duration::from_secs(12);

/// Take this bot's parked child, or wait (briefly) for a pre-warm that is opening one.
///
/// Three outcomes, and all of them are honest: the parked child, a child a pre-warm was already
/// opening, or `None` — "spawn it now", which is what every cold first turn has always done.
async fn claim_warm(bot: &binding::BoundBot) -> Option<warm::Warm> {
    let pool = warm::Pool::shared();
    if let Some(warm) = pool.take(&bot.bot_id, bot.driver.id) {
        return Some(warm);
    }
    if !prewarm::in_flight(&bot.bot_id) {
        return None;
    }
    let started = Instant::now();
    let deadline = started + PREWARM_WAIT;
    loop {
        tokio::time::sleep(Duration::from_millis(25)).await;
        if let Some(warm) = pool.take(&bot.bot_id, bot.driver.id) {
            return Some(warm);
        }
        // The pre-warm ended without parking anything (it failed, or the child died on the way) —
        // or it has taken longer than a turn is willing to wait. Spawn.
        if !prewarm::in_flight(&bot.bot_id) || Instant::now() >= deadline {
            return None;
        }
    }
}

/// The attempt proper. Every `?` in it means "this attempt failed", which is exactly what the
/// wrapper above turns into the tuple [`run_turn_with`] decides on.
#[allow(clippy::too_many_arguments)]
async fn run_turn_body(
    bot: &binding::BoundBot,
    prompt: &str,
    attached: &[String],
    data_home: &Path,
    ctx: &TurnContext,
    emit: &mut (dyn FnMut(Value) + Send),
    approver: Option<&dyn Approver>,
    use_warm: bool,
    timing: &mut TurnTiming,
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

    let host = Arc::new(
        mcp_host::McpHost::start_with_owner(mcp_host::TokenStore::new(), Arc::clone(&owner))
            .await
            .map_err(|e| HarnessError::new("mcp_bind", format!("could not bind 127.0.0.1:0: {e}")))?,
    );

    // This turn's owner channel: a warm host may have been pointed at the previous turn's, so it is
    // re-pointed before anything can ask.
    host.set_owner(Arc::clone(&owner));

    // What the app is told first, *before* any wait: whether a parked child is about to answer this
    // turn, a pre-warm is opening one, or the host has to spawn. A cold turn used to be ~13 s of
    // silence here, which is indistinguishable from a broken app.
    //
    // The label is a hint taken a moment before the claim (a peek, not a take), so it never disturbs
    // the turn that is about to claim the entry.
    let mut child = "cold";
    if use_warm {
        if warm::Pool::shared()
            .parked_session(&bot.bot_id, bot.driver.id)
            .is_some()
        {
            child = "warm";
        } else if prewarm::in_flight(&bot.bot_id) {
            child = "opening";
        }
    }
    emit(json!({"type": "stage", "stage": "queued", "child": child}));
    // A child — and its session — kept warm from this bot's last turn. The pool is keyed by bot and
    // checked against the driver, so one bot's process can never answer another bot's turn; a child
    // that died, or whose idle window passed, is refused here and respawned below. A retry of a turn
    // whose warm session was refused passes `use_warm: false` so it cannot claim a stale one.
    //
    // A pre-warm that is *still opening* this bot is waited for rather than raced: the apps dial the
    // events stream and then send, so this is common, and two children for one bot would be worse
    // than either.
    let warm = if use_warm {
        claim_warm(bot).await
    } else {
        None
    };
    // The session this turn may prompt directly. A warm child whose session belongs to another
    // conversation (a reset happened) offers none: the turn opens a new session in the same child.
    let offered = warm
        .as_ref()
        .and_then(|warm| warm.link.as_ref())
        .filter(|link| ctx.conversation.is_empty() || link.conversation == ctx.conversation)
        .map(|link| {
            (link.session.clone(),
             link.token.clone(),
             link.config_options.clone())
        });
    // A warm child whose session belonged to another conversation is prompted on a new session; the
    // bearer the old session named is retired with it, not left live for an hour.
    let replaced_token = warm
        .as_ref()
        .and_then(|warm| warm.link.as_ref())
        .filter(|link| !ctx.conversation.is_empty() && link.conversation != ctx.conversation)
        .map(|link| link.token.clone());
    let (client, initialized, mcp_host) = match warm {
        Some(warm) => {
            // The expensive two steps did not happen this turn: that is the saving, and it is
            // reported as zero rather than as an immeasurably small number.
            timing.warm = true;
            // The host the session was born with is the only one its tools can reach, so it comes
            // back with the child; a warm child that never got a session still needs one.
            let host = match warm.link.as_ref() {
                Some(link) => Arc::clone(&link.host),
                None => Arc::clone(&host),
            };
            (warm.client, warm.initialized, host)
        }
        None => {
            // The bot's pin rides the argv for a driver that takes one there (`omp acp --model`).
            let (program, args) = bot
                .driver
                .spawn_argv_for_turn(bot.binding.model.as_deref(), ctx.reasoning_off);
            let started = Instant::now();
            let client = match acp::AcpClient::spawn(
                &program,
                &args,
                &bot.driver.home_env(&bot.harness_home),
                &bot.workspace,
            ) {
                Ok(client) => Arc::new(client),
                Err(e) => {
                    host.stop();
                    return Err(HarnessError::new(
                        "harness_spawn",
                        format!("{e} — is `{program}` installed and on PATH for this user?"),
                    ));
                }
            };
            timing.spawn = started.elapsed();
            let started = Instant::now();
            match client.initialize(INIT_TIMEOUT).await {
                Ok(initialized) => {
                    timing.initialize = started.elapsed();
                    (client, initialized, Arc::clone(&host))
                }
                Err(e) => {
                    host.stop();
                    let _ = client.close().await;
                    return Err(e.into());
                }
            }
        }
    };
    // The host this turn's tools answer on — the fresh one unless the warm child brought its own.
    let host = mcp_host;
    host.set_owner(Arc::clone(&owner));

    // The child exists now, so a Stop has a process to end even while `initialize`/`session/new`
    // are still running. The session id is attached a moment later, inside `drive`, but the pid is
    // enough to kill a wedged boot.
    ctx.handle.attach(Arc::clone(&client), "");

    // Subscribe before `session/new`: an agent may emit an update the moment a session exists, and a
    // late subscriber loses it. Whatever a warm child left queued belongs to the turn that ended, so
    // it is drained first — a trailing frame must not be attributed to this turn.
    let mut events = client.events();
    while events.try_recv().is_ok() {}

    if let Some(token) = replaced_token {
        host.store().revoke(&token);
    }
    let mut used = LinkUsed::default();
    let result = drive(
        &client,
        &initialized,
        &mut events,
        bot,
        prompt,
        attached,
        data_home,
        ctx,
        &host,
        offered
            .as_ref()
            .map(|(session, token, options)| (session.as_str(), token.as_str(), options.as_slice())),
        &mut used,
        emit,
        approver,
        timing,
    )
    .await;

    // A child — and the session it holds — is only worth keeping if the turn left it in a state the
    // next turn can use. A cancelled, timed-out or failed turn may have it wedged mid-prompt or
    // dead, and "the next send respawns" is the promise.
    // Stop's handle goes with the turn: once the child is parked it is nobody's to kill, and a Stop
    // after this point must answer `was_running: false` rather than SIGTERM every later turn.
    ctx.handle.detach();
    let reusable = result.is_ok() && !ctx.cancel.cancelled() && !client.is_closed() && !used.session.is_empty();
    let link = warm::SessionLink {
        host: Arc::clone(&host),
        token: used.token.clone(),
        session: used.session.clone(),
        config_options: used.config_options.clone(),
        conversation: ctx.conversation.clone(),
    };
    let parked = reusable
        && warm::Pool::shared().put(
            warm::Warm::new(
                bot.bot_id.clone(),
                bot.driver.id,
                Arc::clone(&client),
                initialized.clone(),
            )
            .holding(link),
        );
    if !parked {
        // Nothing is kept, so nothing keeps a claim on the host or the bearer: the token is revoked,
        // the listener closes, and the child takes the kill ladder (SIGTERM, 5 s, SIGKILL). A
        // cancelled or timed-out turn reaches it through the same line as a finished one.
        host.store().revoke(&used.token);
        host.stop();
        let _ = client.close().await;
    }

    result
}

/// What one turn's session step ended up using: the id it prompted and the bearer that session's MCP
/// entry names.
#[derive(Default)]
struct LinkUsed {
    session: String,
    token: String,
    /// The session's config options, so parking it keeps the `thinking`/`effort` option a later
    /// turn must set — the pool hands back a link, not the `session/new` reply.
    config_options: Vec<Value>,
}

/// Set the session's reasoning option to the owner's switch, when the agent advertises one.
///
/// `reasoning_off` is true when Settings → Chat says "no reasoning": the first off value the
/// harness offers (`off`, `none`, `disabled`) is chosen. When the switch is off it restores the
/// agent's own default, which matters for a warm session that was told `off` by an earlier turn.
/// Failure is not a turn failure: a harness without the option (opencode's `effort` lists no off)
/// keeps working, and the switch simply cannot reach it.
async fn apply_reasoning(
    client: &acp::AcpClient,
    session: &str,
    options: &[Value],
    reasoning_off: bool,
) {
    let Some((config_id, value)) = acp::reasoning_setting(options, reasoning_off) else {
        return;
    };
    if let Err(error) = client
        .set_config_option(session, &config_id, &value, SESSION_TIMEOUT)
        .await
    {
        if reasoning_off {
            eprintln!(
                "duned harness: could not turn reasoning off on session {session} \
                 ({config_id}={value}): {error}"
            );
        }
    }
}

/// The turn proper. Kept separate so `run_turn_with` can clean up whatever happens here.
#[allow(clippy::too_many_arguments)]
async fn drive(
    client: &Arc<acp::AcpClient>,
    initialized: &acp::InitializeResult,
    events: &mut tokio::sync::broadcast::Receiver<acp::Event>,
    bot: &binding::BoundBot,
    prompt: &str,
    attached: &[String],
    data_home: &Path,
    ctx: &TurnContext,
    host: &mcp_host::McpHost,
    // The live session this turn may prompt, the bearer its MCP entry names, and the config
    // options it advertised: `(session, token, options)`.
    offered: Option<(&str, &str, &[Value])>,
    used: &mut LinkUsed,
    emit: &mut (dyn FnMut(Value) + Send),
    approver: Option<&dyn Approver>,
    timing: &mut TurnTiming,
) -> Result<TurnOutcome, HarnessError> {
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
        &data_home.join("profiles"),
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
    // The bearer this turn's tools answer with.
    //
    // A **reused** session can only talk to the host and bearer it was born with — ACP has no
    // "update the tools" call — so its token is renewed in place, and the grant it carries becomes
    // *this* turn's (model, workspace, attachments, issue time). A **new** session gets a fresh one.
    let (token_value, live) = match offered {
        Some((session, token, _)) if host.store().renew(token, grant.clone()) => {
            (token.to_string(), Some(session.to_string()))
        }
        _ => (host.store().issue_value(grant.clone()), None),
    };
    // Recorded immediately: a failure before `session/new` still leaves a live bearer behind, and
    // the caller revokes whatever `used.token` names.
    used.token = token_value.clone();
    let mut mcp_servers = vec![json!({
        "type": "http",
        "name": mcp_host::SERVER_NAME,
        "url": host.url(),
        "headers": [{"name": "Authorization", "value": format!("Bearer {token_value}")}],
    })];
    // Then the servers this bot's owner configured and left on (`bot_mcp.rs`). ACP hands a session its
    // MCP servers **once**, on `session/new`, so this array is the only place a switch can reach: an
    // entry switched off in the sheet is not in it, and a reused session keeps what it was born with.
    mcp_servers.extend(crate::bot_mcp::session_entries(&bot.harness_home));
    let mcp_servers = json!(mcp_servers);

    // The persona goes where the agent will actually read it: ACP only allows `systemPrompt` when the
    // agent advertises `sessionCapabilities.systemPrompt`, and neither driver in the table does today,
    // so the common path is instructions prepended to the turn's own text.
    let persona = bot.binding.persona.as_deref().filter(|p| !p.trim().is_empty());
    let system_prompt = persona_for_session(bot, initialized);
    let send_system_prompt = system_prompt.is_some();
    // Session continuity. `ctx.resume` is only honoured when the agent actually advertised
    // `loadSession` (or the driver table claims it): an ACP agent that never advertised the
    // capability answers `session/load` with a validation error, and a turn lost to that is worse
    // than a conversation that starts fresh. When there is no id to reuse — every turn of the first
    // slice — the session is new, and the caller's context rows are prepended so the bot can still
    // answer "where were we".
    let loadable = initialized.agent_capabilities.load_session || bot.driver.capabilities.session_load;
    // A session that is **already live in this child** is prompted as it is: no `session/new`, no
    // `session/load`, and no re-sent context — the provider keeps its prompt cache and only this
    // turn's own words travel. That is the saving; everything else about the session step is
    // unchanged.
    //
    // The session step is timed as a whole: `session/load` and `session/new` are the same cost to the
    // person waiting, and a resume that is refused pays it twice.
    let session_started = Instant::now();
    // The session's own config options (`thinking` on omp, `effort` on opencode): carried forward
    // so a reasoning switch can be applied to a reused session as well as a new one.
    let mut session_options: Vec<Value> = Vec::new();
    let resumed = match live.as_deref() {
        Some(id) => {
            timing.session_reuse = true;
            session_options = offered
                .map(|(_, _, options)| options.to_vec())
                .unwrap_or_default();
            Some(id.to_string())
        }
        // A fresh child: the caller's resume id is honoured only when the agent advertised
        // `loadSession` (or the table claims it). An ACP agent that never did answers
        // `session/load` with a validation error, and a turn lost to that is worse than a
        // conversation that starts fresh.
        None => match ctx.resume.as_deref() {
            Some(id) if loadable && !id.is_empty() => match client
                .session_load(&bot.workspace, mcp_servers.clone(), id, SESSION_TIMEOUT)
                .await
            {
                Ok(loaded) => {
                    session_options = loaded.config_options.clone();
                    Some(loaded.session_id)
                }
                Err(_) => None, // fall through to a fresh session, with context
            },
            _ => None,
        },
    };
    // `session/load` replays the **whole conversation** as `session/update` notifications and only
    // then answers (ACP session-setup: "When all the conversation entries have been streamed to the
    // Client, the Agent MUST respond to the original `session/load` request"). Those frames are
    // history the transcript already holds — not this turn's words. Left queued, the loop below
    // reads them as the answer, so a resumed conversation's new reply begins with an old message and
    // the app paints it as a fresh delta. Rows are written by the turn and never by a load, so
    // dropping what the replay left here loses nothing; the prompt is written after this line, so
    // nothing this turn produces can be in the buffer yet. A replay longer than the channel's ring
    // reports `Lagged` and then keeps yielding what it kept, so that is not the end of the drain.
    loop {
        match events.try_recv() {
            Ok(_) | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => break,
        }
    }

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
    // The owner's standing instructions apply whatever the session is: a live session holds the
    // conversation, not the bot's current documents. But they are delivered **once per session**
    // unless the documents changed since the copy it holds — re-sending the block every turn put a
    // fresh 10–15k-character copy into the history the provider re-reads, which is what made one
    // conversation reach 300k input tokens a turn, and it changed the prompt prefix so the cache
    // never hit (`prompt_delivery`). A reused session already holds the block, so nothing travels;
    // an edited memory or soul is a different hash and rides the next turn, as the PUT promises.
    let standing = match resumed.as_deref() {
        Some(id) if crate::prompt_delivery::stale(&bot.harness_home, id, &ctx.instructions) => {
            ctx.instructions.as_str()
        }
        _ => "",
    };
    let block_delivered = !ctx.instructions.trim().is_empty()
        && (!standing.is_empty() || context.contains(ctx.instructions.trim()));
    let mut prompt_text = String::new();
    if let (Some(persona), false) = (persona, send_system_prompt) {
        prompt_text.push_str(persona);
        prompt_text.push_str("\n\n---\n\n");
    }
    if !standing.trim().is_empty() {
        prompt_text.push_str(standing.trim());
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

    let session_id = match &resumed {
        Some(id) => id.clone(),
        None => {
            let (id, options) = client
                .session_new_info(&bot.workspace, mcp_servers, system_prompt, SESSION_TIMEOUT)
                .await?;
            session_options = options;
            id
        }
    };
    // A reused live session performs no session/new or session/load: report zero so the metric
    // reflects the actual provider work instead of the tiny bookkeeping/drain loop around it.
    timing.session_new = if timing.session_reuse { std::time::Duration::ZERO } else { session_started.elapsed() };
    timing.session = session_id.clone();
    // What the model is handed as text: the persona, the injected context and the owner's words.
    // `prompt_bytes` is the number that explains a cold session's cost — a reuse sends only the last
    // of those.
    timing.prompt_bytes = blocks
        .iter()
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .map(|text| text.len())
        .sum();
    used.session = session_id.clone();
    used.config_options = session_options.clone();
    // The owner's Settings → Chat switch, on the session that will answer this turn. Applied here
    // rather than only at spawn because a warm session was opened before the switch moved, and a
    // fresh one is opened by the agent with its own default. A harness with no off value keeps its
    // own thinking: `reasoning_setting` returns `None` rather than pretending a level is off.
    apply_reasoning(client, &session_id, &session_options, ctx.reasoning_off).await;
    // From here the turn can be stopped by ACP (`session/cancel`) as well as by signal; give the
    // handle both.
    ctx.handle.attach(Arc::clone(client), &session_id);
    // A Stop that arrived while the child was opening set the flag before there was a session to
    // cancel. Honour it now, without sending a prompt: the turn is already over as far as the owner
    // is concerned, and prompting a killed child would only produce a misleading error.
    if ctx.cancel.cancelled() {
        let _ = client.session_cancel(&session_id);
        return Err(HarnessError::new(
            "harness_cancelled",
            "the turn was stopped before its prompt was sent".to_string(),
        ));
    }

    // One `session` event per turn: `resumed` says which path produced the id, and `contextChars`
    // is present only when transcript rows were injected into a fresh session.
    // `instructionsChars` is present only when the standing block travelled this turn — a session
    // that already holds it (see `prompt_delivery`) reports nothing, which is what makes the
    // once-per-session delivery visible in a turn log instead of an assumption.
    let mut session_event = json!({
        "type": "session",
        "sessionId": session_id,
        "bot": bot.bot_id,
        "resumed": resumed.is_some(),
    });
    if !context.is_empty() {
        session_event["contextChars"] = json!(context.len());
    }
    if !standing.is_empty() {
        session_event["instructionsChars"] = json!(standing.len());
    }
    emit(session_event);

    let mut updates = 0u64;
    let mut permission_requests = 0u64;
    // The engine's own context gauge, from the last `usage_update` it sends this turn. Held here
    // rather than read off every frame at the end: an agent may send several as the request it is
    // building grows, and the one that matters is the one that describes the request that was sent.
    // `observe_gauge` strips a driver's running session total down to the newest request.
    let mut context: Option<(u64, u64)> = None;
    // How long this turn may be **silent**. Not a limit on the work: every update below restarts it,
    // so a turn that keeps producing words, thoughts or tool calls runs as long as it needs. A turn
    // that says nothing for this long is stuck, and that is the one thing worth cancelling.
    let idle_window = turn_timeout();
    // The prompt is about to be written. This is the boundary the app cares about: everything before
    // it was the host (a cold `spawn` + `initialize` + `session/new`), everything after it is the
    // model. `to_prompt` is that boundary as a number, and `sent` is it as an event, so a composer
    // can say "waiting for the model" instead of showing nothing.
    timing.to_prompt = Some(timing.started.elapsed());
    emit(json!({"type": "stage", "stage": "sent", "sessionId": session_id}));
    // The prompt future borrows the session id for the life of the turn; the clone is so the id can
    // still be moved into the outcome afterwards. **No clock of its own**: `session/prompt` is sent
    // unbounded and this loop is what ends the wait — on silence, on the ceiling, or on Stop. A
    // timeout buried in the request cannot tell a build that is working from a child that is wedged,
    // and it threw away real work at ten minutes.
    let prompt_session = session_id.clone();
    // The prompt in flight. It is started (not merely constructed) so a correction written from the
    // control arm below reaches the agent while this one is still there to interrupt.
    type PromptFuture = std::pin::Pin<
        Box<dyn Future<Output = Result<acp::PromptReply, acp::AcpError>> + Send>,
    >;
    let mut prompt_future: PromptFuture = {
        let started_prompt = client.session_prompt_start(&prompt_session, &blocks)?;
        // The session holds the block now (as `context` on its first prompt, or as `standing` on a
        // later one) — recorded so the next turn does not send it again, and so the re-anchor counts
        // the turns that go by without one.
        crate::prompt_delivery::record(
            &bot.harness_home,
            &prompt_session,
            &ctx.instructions,
            block_delivered,
        );
        Box::pin(started_prompt)
    };
    // Corrections already written, whose own replies continue this turn. A driver that replaces the
    // in-flight prompt (omp answers it `cancelled`) has already put the correction's words on the
    // stream; ending the turn on that cancellation would lose the rest of the work and show the owner
    // a "Cancelled" they never asked for. More than one can be in flight when steers arrive faster
    // than the agent answers them, so they are a queue, not a slot.
    let mut pending_steers: std::collections::VecDeque<PromptFuture> =
        std::collections::VecDeque::new();
    // The usage of each prompt this turn replaced; merged with the final reply below.
    let mut steered_usage: Option<TurnUsage> = None;
    // Cancel handling, one flag and two stages: the first tick the caller's switch is seen fires
    // `session/cancel` (the ACP way, a notification — the agent answers the in-flight prompt with
    // `stopReason: "cancelled"`), and the deadline is the arm that ends the wait without the agent's
    // cooperation. `shutdown` (SIGTERM → 5 s → SIGKILL) is the same exit line every other failure
    // takes, so a stuck child cannot outlive a cancelled turn.
    let mut cancelled = false;
    let mut thinking_sent = false;
    let mut cancel_deadline: Option<tokio::time::Instant> = None;
    // The last time the agent said anything at all. This — not the length of the turn — is what the
    // silence window measures, and it starts now because the prompt was just written.
    let mut last_output = tokio::time::Instant::now();
    // The tool calls the agent has open but not finished. A call in flight is *work*, not silence:
    // the child emits nothing between `tool_call` and its result, so a ten-minute build or test run
    // inside a turn looked exactly like a wedged harness and was cancelled as `harness_stalled`
    // ("no output for 600s") while it was plainly working — the owner saw it repeatedly at the end
    // of long turns. The silence window still applies when nothing is running, and the whole-turn
    // ceiling still bounds a tool that never returns.
    let mut open_tools: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    // The whole-turn backstop, measured from the turn's own start so it covers `initialize` and
    // `session/new` too. `ctx.hard_deadline` can tighten it (a caller that wants a shorter turn);
    // the default is `turn_ceiling()`, two hours, which no real turn reaches.
    let ceiling = ctx.hard_deadline.unwrap_or_else(turn_ceiling);
    let ceiling_at = tokio::time::Instant::from_std(timing.started) + ceiling;
    // One ticker for the whole turn, created **outside** the select. A `sleep(CANCEL_POLL)` built
    // inside the loop restarts on every finished branch, so a turn that streams events faster than
    // the poll interval never reaches the timeout and every control check in that arm — Stop, the
    // silence window, and the owner's mid-turn correction — is starved for as long as the stream is
    // chatty. That starvation is what refused a steer after 5 s on a turn that was plainly alive.
    let mut poll_tick = tokio::time::interval(CANCEL_POLL);
    poll_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    poll_tick.tick().await;
    // The loop ends with either the agent's stop reason or the first error. Both paths fall through
    // to the same drain below: a child that says something and then dies (or is cancelled) has
    // already put those words on the event queue, and dropping them would lose the partial answer
    // the transcript is supposed to keep.
    let stopped: Result<acp::PromptReply, HarnessError> = loop {
        tokio::select! {
            reply = &mut prompt_future => match reply {
                Ok(reply) => {
                    // A correction is outstanding: the prompt that just ended was the one it
                    // interrupted (omp answers that `cancelled`) or completed just before the
                    // correction was taken. Either way the correction's own reply is the next leg of
                    // this turn, and its words are already streaming. A Stop is different: the owner
                    // asked for the turn to end, so it ends even with a correction queued.
                    if !cancelled && !ctx.cancel.cancelled() && !pending_steers.is_empty() {
                        steered_usage = crate::auto_continue::merge_usage(
                            steered_usage,
                            reply.usage.as_ref().and_then(usage_from_reply),
                        );
                        // The new leg's own silence starts now; the interrupted prompt's wait does
                        // not count against it.
                        last_output = tokio::time::Instant::now();
                        prompt_future = pending_steers.pop_front().expect("checked not empty");
                        continue;
                    }
                    break Ok(reply);
                }
                Err(other) => break Err(other.into()),
            },
            _ = poll_tick.tick() => {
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
                // Silence, not length: the one thing worth cancelling is a turn that has stopped
                // saying anything. Skipped once a Stop is in flight — the owner's decision is
                // reported as `cancelled`, not as a stall.
                if !cancelled && open_tools.is_empty() && last_output.elapsed() >= idle_window {
                    let _ = client.session_cancel(&session_id);
                    break Err(HarnessError::new(
                        "harness_stalled",
                        format!(
                            "no output for {}s and no tool call running; sent `session/cancel`",
                            idle_window.as_secs()
                        ),
                    ));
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
                            // The route gives up at 5 s and answers "not recorded", so a waiter
                            // that has already gone must not have its words forwarded anyway: that
                            // would put a correction in the session the app never drew, and the
                            // owner's resend would land twice. A closed ack receiver is the only
                            // signal that the sender stopped listening.
                            if ack.is_closed() {
                                continue;
                            }
                            // A correction rides the session the turn already opened, which holds
                            // the standing block — unless it never got the current one (the agent
                            // compacted its own history, or the documents changed since the turn
                            // started). Then the correction may be the only prompt the model reads
                            // before it answers, so the block travels with it.
                            let stale_block = crate::prompt_delivery::stale(
                                &bot.harness_home,
                                &session_id,
                                &ctx.instructions,
                            );
                            // A picture or a file the owner sends *while* the turn runs is an
                            // `@image:`/`@file:` reference in the steer's own text, and the turn's
                            // planner ran on its first prompt, not on this one: forwarding the words
                            // verbatim sent the model a path it could not read and the picture never
                            // arrived (2026-12-08). So a steer goes through the same pipeline — the
                            // references come out of the text, the negotiated route decides image
                            // blocks or a named notice, and the files are granted to this turn's token
                            // so `fs_read` can reach them.
                            let (cleaned_steer, references) = images::parse_references(&text);
                            let steer_plan = images::plan(
                                &references,
                                &route,
                                &data_home.join("profiles"),
                                &bot.bot_id,
                            );
                            if !references.is_empty() {
                                emit(json!({
                                    "type": "attachments",
                                    "steer": true,
                                    "route": steer_plan.route_name,
                                    "reason": steer_plan.route_reason,
                                    "negotiatedImage": route.negotiated,
                                    "tableImages": route.claimed,
                                    "items": steer_plan.items,
                                }));
                                if !steer_plan.granted_paths.is_empty() {
                                    let mut widened = grant.clone();
                                    for path in &steer_plan.granted_paths {
                                        if !widened.attachments.contains(path) {
                                            widened.attachments.push(path.clone());
                                        }
                                    }
                                    host.store().renew(&token_value, widened);
                                }
                            }
                            let text = if stale_block {
                                let mut combined = String::with_capacity(
                                    ctx.instructions.len() + cleaned_steer.len() + 8,
                                );
                                combined.push_str(ctx.instructions.trim());
                                combined.push_str("\n\n---\n\n");
                                combined.push_str(&cleaned_steer);
                                combined
                            } else {
                                cleaned_steer
                            };
                            let mut blocks: Vec<Value> = Vec::new();
                            if let Some(notice) = &steer_plan.notice {
                                blocks.push(json!({"type": "text", "text": notice}));
                            }
                            blocks.push(json!({"type": "text", "text": text}));
                            blocks.extend(steer_plan.image_blocks.iter().cloned());
                            if !steer_plan.refusals.is_empty() {
                                blocks.push(json!({
                                    "type": "text",
                                    "text": steer_plan.refusals.join("\n"),
                                }));
                            }
                            match client.session_prompt_start(&session_id, &blocks) {
                                Ok(wait) => {
                                    if stale_block {
                                        crate::prompt_delivery::record(
                                            &bot.harness_home,
                                            &session_id,
                                            &ctx.instructions,
                                            true,
                                        );
                                    }
                                    // Written now, awaited after the interrupted prompt answers;
                                    // the words are on the stream either way, so the ack is honest.
                                    pending_steers.push_back(Box::pin(wait));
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
            _ = tokio::time::sleep_until(ceiling_at) => {
                // The existing cancel ladder, not a message-only cancel: `session/cancel`, SIGTERM
                // to the whole process group, `CANCEL_GRACE`, SIGKILL. Everything the turn started
                // (a build, a CI watch, a background job) is inside that group, so the ceiling ends
                // the work itself and not just the wait for it.
                let _ = client.session_cancel(&session_id);
                let _ = ctx.handle.stop(CANCEL_GRACE).await;
                break Err(HarnessError::new(
                    "turn_ceiling",
                    format!(
                        "the turn reached its {}-second whole-turn ceiling \
                         (`DUNE_HARNESS_TURN_CEILING`) and was stopped: its background work was \
                         killed and the bot is idle",
                        ceiling.as_secs()
                    ),
                ));
            },
            event = events.recv() => match event {
                Ok(acp::Event::Update { session_id, update }) => {
                    updates += 1;
                    // Anything the agent sends is output: it restarts the silence window, which is
                    // why a long build that keeps reporting itself is never mistaken for a stall.
                    last_output = tokio::time::Instant::now();
                    // …and a tool call is output without being an event: between `tool_call` and
                    // its result the child says nothing, so the call itself is what says "still
                    // working". Recorded here, consulted by the silence check above.
                    if matches!(
                        update.class(),
                        acp::UpdateClass::ToolCall | acp::UpdateClass::ToolResult
                    ) {
                        if let Some(id) = update.tool_call_id() {
                            if update.tool_call_finished() {
                                open_tools.remove(id);
                            } else if open_tools.len() < 64 {
                                open_tools.insert(id.to_string());
                            }
                        }
                    }
                    if let Some(seen) = update.usage() {
                        if let Some(gauge) = observe_gauge(&session_id, seen) {
                            context = Some(gauge);
                        }
                    }
                    // The agent has begun saying *something* — a thought, a tool call, or the first
                    // word. Said once, before the update itself, so a composer that was showing
                    // "waiting for the model" can switch to "thinking".
                    if !thinking_sent && timing.first_token.is_none() {
                        thinking_sent = true;
                        emit(json!({"type": "stage", "stage": "thinking", "sessionId": session_id}));
                    }
                    note_first_text(timing, &update);
                    emit(update_event(&session_id, &update));
                }
                Ok(acp::Event::Permission { id, request }) => {
                    permission_requests += 1;
                    // A request is the agent saying something too, and the wait for the owner's
                    // answer starts the silence window again rather than counting against it.
                    last_output = tokio::time::Instant::now();
                    // The owner chose "Allow always" for the whole host: answer here, with a button
                    // this very request advertised, and emit no card. That is what makes the
                    // setting apply to every driver — omp and dsh name their buttons
                    // `allow-always`/`approve`, and a mapped token would leave their prompt up.
                    // A request that offered no allowance has nothing honest to answer with, so it
                    // falls through to the owner; a headless turn keeps the narrowest allow.
                    if ctx.auto_approve {
                        if let Some(option) = request.always_option() {
                            client.answer_permission(&id, Some(option.option_id.as_str()))?;
                            emit(json!({
                                "type": "permission",
                                "sessionId": request.session_id,
                                "toolCallId": request.tool_call.tool_call_id,
                                "title": request.tool_call.title,
                                "kind": request.tool_call.kind,
                                "decision": option.option_id.clone(),
                                "decidedBy": "settings",
                            }));
                            continue;
                        }
                        eprintln!(
                            "duned harness: bot={} driver={} permission request offered no allow \
                             option; asking the owner instead of inventing consent",
                            bot.bot_id, bot.driver.id
                        );
                    }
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
                    last_output = tokio::time::Instant::now();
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

    // No `token.end()` here: whether this turn's bearer survives is `run_turn_with`'s call, because
    // it is the same question as "is the session kept" — a reused session's MCP entry names this
    // bearer, and revoking it would leave the agent's tools dead on the next prompt.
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
                if let Some(seen) = update.usage() {
                    if let Some(gauge) = observe_gauge(&session_id, seen) {
                        context = Some(gauge);
                    }
                }
                note_first_text(timing, &update);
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
    let reply = stopped?;
    let stop_reason = reply.stop_reason;
    // The driver's own numbers, when it sent any. Emitted with `turn_done` so `duned harness run`
    // shows them too, and returned in the outcome so both turn pipelines can record them. A turn that
    // replaced its prompt with corrections pays for every leg, so those totals are folded in.
    let usage = crate::auto_continue::merge_usage(
        steered_usage,
        reply.usage.as_ref().and_then(usage_from_reply),
    );
    let mut done = json!({
        "type": "turn_done",
        "sessionId": session_id,
        "stopReason": stop_reason,
        "updates": updates,
        "permissionRequests": permission_requests,
    });
    if let Some(usage) = usage {
        done["usage"] = json!({
            "input_tokens": usage.input_tokens,
            "output_tokens": usage.output_tokens,
            "total_tokens": usage.total_tokens,
            "cost_usd": usage.cost_usd,
        });
    }
    emit(done);
    Ok(TurnOutcome {
        session_id,
        stop_reason,
        updates,
        permission_requests,
        usage,
        context,
    })
}

/// `duned harness …`. Returns the process exit code, so `main` stays a one-liner and the CLI's error
/// contract (non-zero on failure) lives in one place.
pub async fn run_cli(dune_home: &Path, data_home: &Path, command: HarnessCommand) -> i32 {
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
            match run_turn(&bot, &prompt, &attachments, data_home, &mut emit).await {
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
        // The two clocks are separate knobs, and the ceiling is the larger of them by design: the
        // window is measured in minutes, the backstop in hours.
        assert_eq!(turn_ceiling(), DEFAULT_TURN_CEILING.max(turn_ceiling()));
        assert!(DEFAULT_TURN_CEILING > DEFAULT_TURN_TIMEOUT);
        // Pinned: a release pass (fix, build, CI, publish, verify) outgrew an hour twice.
        assert_eq!(DEFAULT_TURN_CEILING, Duration::from_secs(6 * 60 * 60));
    }

    /// A `usage_update` that fits the window it names is the request's occupancy and is taken as
    /// given — it must not be differenced against anything.
    #[test]
    fn an_occupancy_that_fits_the_window_is_taken_as_given() {
        let mut watch = GaugeWatch::default();
        assert_eq!(watch.observe((21_096, 1_048_576)), Some((21_096, 1_048_576)));
        // Two requests in one turn: the second is drawn, not the sum of them.
        assert_eq!(watch.observe((40_000, 1_048_576)), Some((40_000, 1_048_576)));
    }

    /// The live fault: opencode's adapter sums every token counter of the message, cache reads
    /// included, so a session that has read 9.5M cached tokens reported `used: 9_500_000` against a
    /// 1M window. That cannot be an occupancy, so it is differenced — and a first report with nothing
    /// to subtract from is refused rather than drawn as `9.5M/1M`.
    #[test]
    fn a_running_session_total_never_pushes_the_gauge_past_the_window() {
        let mut watch = GaugeWatch::default();
        // First report of the session: a total, and no earlier figure to subtract. Nothing honest to
        // draw, so the caller falls back to the prompt's own size.
        assert_eq!(watch.observe((9_500_000, 1_048_576)), None);
        // The next turn's report is the running total again: the difference is this request's work.
        let (used, size) = watch.observe((9_640_000, 1_048_576)).expect("a difference");
        assert_eq!((used, size), (140_000, 1_048_576));
        assert!(used <= size, "the gauge may never exceed the window it divides by");
        // And the one after that, from the figure just seen.
        let (used, _) = watch.observe((9_700_000, 1_048_576)).expect("a difference");
        assert_eq!(used, 60_000, "two turns show the second turn's occupancy, not the sum");
    }

    /// A report that drops back inside the window is a real measurement again, and the stale running
    /// total must not leak into the next difference.
    #[test]
    fn a_report_inside_the_window_clears_the_running_total() {
        let mut watch = GaugeWatch::default();
        assert_eq!(watch.observe((2_400_000, 1_048_576)), None);
        assert_eq!(watch.observe((30_000, 1_048_576)), Some((30_000, 1_048_576)));
        // The next big figure has no baseline (the watch forgot the old total), so it is refused
        // rather than differenced against a number from before the measurement changed meaning.
        assert_eq!(watch.observe((2_500_000, 1_048_576)), None);
    }

    /// The difference is taken **across turns**, which is what the session-keyed ledger is for: a turn
    /// gets a fresh `TurnContext`, and the driver's running total does not.
    #[test]
    fn two_turns_in_one_session_show_the_second_turns_occupancy() {
        let session = format!("ledger-test-{}", std::process::id());
        // Turn one: a running total with nothing before it — refused, so the row uses the prompt.
        assert_eq!(observe_gauge(&session, (4_800_000, 1_048_576)), None);
        // Turn two: the difference is the newest request, not the sum of both turns.
        assert_eq!(
            observe_gauge(&session, (4_912_000, 1_048_576)),
            Some((112_000, 1_048_576))
        );
        // A different session has its own baseline and cannot borrow this one's.
        assert_eq!(observe_gauge("ledger-test-other", (20_000, 1_048_576)), Some((20_000, 1_048_576)));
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
            acp::SessionUpdate::USAGE,
            "some_future_update",
        ] {
            let event = update_event("s", &update(kind, "not the answer"));
            assert_eq!(event["kind"], kind);
            assert!(event.get("text").is_none(), "{kind} carried text: {event}");
            assert!(event.get("thought").is_none(), "{kind} carried thought: {event}");
        }
    }

    #[test]
    fn a_usage_update_is_the_context_gauge_and_never_the_reply() {
        // ACP's `UsageUpdate`: the agent's own `used` of `size` for the request it just built.
        let update: acp::SessionUpdate = serde_json::from_value(json!({
            "sessionUpdate": "usage_update",
            "used": 149_000,
            "size": 1_048_576,
        }))
        .expect("a usage update");
        assert_eq!(update.class(), acp::UpdateClass::Usage);
        assert_eq!(update.usage(), Some((149_000, 1_048_576)));
        // It is a measurement, not an answer: it must never reach `text`.
        let event = update_event("s", &update);
        assert_eq!(event["kind"], "usage_update");
        assert!(event.get("text").is_none(), "the gauge landed in `text`: {event}");
        assert!(event.get("thought").is_none(), "{event}");
        // The raw frame still carries both numbers for a reader that wants them itself.
        assert_eq!(event["update"]["used"], json!(149_000));
        assert_eq!(event["update"]["size"], json!(1_048_576));
    }

    #[test]
    fn the_dialect_spellings_of_the_usage_fields_are_read() {
        // `usedTokens` / `sizeTokens`, and numbers sent as strings: the same gauge, not a `None`.
        let spelled: acp::SessionUpdate = serde_json::from_value(json!({
            "sessionUpdate": "usage_update",
            "usedTokens": "151000",
            "sizeTokens": 200_000,
        }))
        .expect("a usage update");
        assert_eq!(spelled.usage(), Some((151_000, 200_000)));
        // A window of zero is not a denominator, and another kind never reports a gauge at all.
        let empty: acp::SessionUpdate =
            serde_json::from_value(json!({"sessionUpdate": "usage_update", "used": 10, "size": 0}))
                .expect("a usage update");
        assert_eq!(empty.usage(), None);
        assert_eq!(update(acp::SessionUpdate::PLAN, "x").usage(), None);
    }

    #[test]
    fn the_gauge_prefers_the_engine_and_otherwise_the_prompt_alone() {
        let usage = TurnUsage {
            input_tokens: 149_000,
            output_tokens: 114_000,
            total_tokens: 263_000,
            cost_usd: None,
        };
        // 1. The engine measured the request: its `used` of its `size`, and the registry's window
        //    (200k here) is not consulted at all.
        assert_eq!(
            context_gauge(Some(&usage), Some((151_000, 1_048_576)), Some(200_000)),
            (151_000, Some(1_048_576))
        );
        // 2. No usage update: the prompt alone, over the model's own window.
        let (used, max) = context_gauge(Some(&usage), None, Some(1_048_576));
        assert_eq!(used, 149_000);
        assert_eq!(max, Some(1_048_576));
        // …and specifically *not* the spend: the answer is the generation, not the context.
        assert_ne!(used, usage.input_tokens + usage.output_tokens);
        // 3. No window either: the count with no denominator, never a made-up one.
        assert_eq!(context_gauge(Some(&usage), None, None), (149_000, None));
        // A turn the driver measured nothing for still states a gauge it did not spend on.
        assert_eq!(context_gauge(None, Some((7, 10)), Some(10)), (7, Some(10)));
    }
}
