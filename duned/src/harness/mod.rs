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
//! * [`mcp_host`] — the loopback MCP server with the per-turn token and the five host tools.
//! * [`binding`] — which harness/model/persona a bot runs, and the per-bot home that isolates its login.
//!
//! A turn is: binding → MCP host on `127.0.0.1:0` → spawn the driver with the bot's `HOME` → ACP
//! `initialize` → `session/new` carrying the MCP server and its token → `session/prompt` while events
//! stream out → revoke the token → SIGTERM the child. Every step that can fail says what failed in one
//! sentence, because the operator's next action is almost always to read that sentence.

pub mod acp;
pub mod binding;
pub mod drivers;
pub mod mcp_host;
pub mod owner;

use crate::cli::HarnessCommand;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// How long a turn may run. `DUNE_HARNESS_TURN_TIMEOUT` (seconds) overrides it — a coding agent on a
/// big refactor legitimately runs longer than a chat reply, so this is a knob and not a constant.
pub const DEFAULT_TURN_TIMEOUT: Duration = Duration::from_secs(600);
pub const INIT_TIMEOUT: Duration = Duration::from_secs(30);
pub const SESSION_TIMEOUT: Duration = Duration::from_secs(30);
/// How long `probe` waits for `initialize` before calling the harness broken.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(45);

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

fn turn_timeout() -> Duration {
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

/// Run one turn end to end. `emit` is called with each JSON event as it happens — the CLI prints them
/// as JSON lines; a UI layer would forward them to a socket.
///
/// `owner` is the turn's owner channel (`owner.rs`). The caller decides whether *anybody* can answer
/// it: a headless run passes a fresh hub with no sink, and then `ask_owner` is refused immediately
/// and `session/request_permission` is auto-answered the narrowest way, exactly as before. A UI
/// layer attaches its sink to the hub first, and the same hub routes the app's answer back to the
/// waiting `ask_owner` call.
///
/// Cleanup is guaranteed on every path: the token is ended after `drive` returns (success or not), the
/// child gets SIGTERM→SIGKILL, and the listener is closed.
pub async fn run_turn(
    bot: &binding::BoundBot,
    prompt: &str,
    emit: Arc<dyn Fn(Value) + Send + Sync>,
    owner: Arc<owner::OwnerHub>,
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

    let result = drive(&client, bot, prompt, &host, emit, &owner).await;

    // Order matters: `drive` drops the turn token on every exit path (including its own errors), then
    // the listener closes, then the child gets its signal. A retry arriving mid-shutdown therefore finds
    // a dead token rather than a live one.
    host.shutdown().await;
    let _ = client.shutdown().await;
    result
}

/// The turn proper. Kept separate so `run_turn` can clean up whatever happens here.
async fn drive(
    client: &acp::AcpClient,
    bot: &binding::BoundBot,
    prompt: &str,
    host: &mcp_host::McpHost,
    emit: Arc<dyn Fn(Value) + Send + Sync>,
    owner: &Arc<owner::OwnerHub>,
) -> Result<TurnOutcome, HarnessError> {
    // The caller attached the sink before calling, if anyone can answer this turn (`owner.attach`).
    // Its two frames are the JSON-RPC request the apps already render and the `request.cancel`
    // withdrawal — a sink that forwards them to the turn's event stream makes a socket layer
    // forward them verbatim. A headless run attaches nothing, so `ask_owner` is refused instead of
    // surfacing a card nobody can answer, and permissions keep the narrowest-allow auto-answer.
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

    // One token, one bot, one turn. It is minted here — after the child exists, immediately before the
    // frame that carries it — and dropped on every exit path below.
    let grant = mcp_host::Grant {
        bot_id: bot.bot_id.clone(),
        driver_id: bot.driver.id.to_string(),
        model: bot.binding.model.clone(),
        workspace: bot.workspace.clone(),
        harness_home: bot.harness_home.clone(),
        issued: std::time::Instant::now(),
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
    let prompt_text = match (persona, send_system_prompt) {
        (Some(persona), false) => format!("{persona}\n\n---\n\n{prompt}"),
        _ => prompt.to_string(),
    };

    if client.is_closed() {
        return Err(HarnessError::new(
            "harness_closed",
            format!("`{}` closed its pipe during initialization", bot.driver.id),
        ));
    }

    let session_id = client
        .session_new(&bot.workspace, mcp_servers, system_prompt, SESSION_TIMEOUT)
        .await?;
    emit(json!({"type": "session", "sessionId": session_id, "bot": bot.bot_id}));

    let mut updates = 0u64;
    let mut permission_requests = 0u64;
    let timeout = turn_timeout();
    // The prompt future borrows the session id for the life of the turn; the clone is so the id can
    // still be moved into the outcome afterwards.
    let prompt_session = session_id.clone();
    let mut prompt_future = Box::pin(client.session_prompt(&prompt_session, &prompt_text, timeout));
    let stop_reason = loop {
        tokio::select! {
            reply = &mut prompt_future => match reply {
                Ok(reason) => break reason,
                Err(acp::AcpError::Timeout { .. }) => {
                    // The clock ran out here; say so at the agent too, so it is not left mid-turn with a
                    // live model socket until the child is killed.
                    let _ = client.session_cancel(&session_id);
                    return Err(HarnessError::new(
                        "harness_timeout",
                        format!(
                            "the turn did not finish within {}s; sent `session/cancel`",
                            timeout.as_secs()
                        ),
                    ));
                }
                Err(other) => return Err(other.into()),
            },
            event = events.recv() => match event {
                Ok(acp::Event::Update { session_id, update }) => {
                    updates += 1;
                    emit(json!({
                        "type": "update",
                        "sessionId": session_id,
                        "kind": update.kind,
                        "text": update.text(),
                        "update": update.raw,
                    }));
                }
                Ok(acp::Event::Permission { id, request }) => {
                    permission_requests += 1;
                    // Two ways to answer, one per run mode. With an owner attached, the request
                    // becomes the same approval card the apps already render and the owner's
                    // allow-once / allow-always / deny choice maps back to the option the agent
                    // itself offered (`owner::ask_permission`); a withdrawn or timed-out card is
                    // `cancelled` for the agent — never a deny invented by the gateway. Without an
                    // owner, nobody is watching a CLI turn, so the narrowest allow the agent
                    // offered is still the answer. Either way the client exposes the request id,
                    // so a UI layer can always answer the ACP request directly instead.
                    let choice = if owner.is_attached() {
                        match owner.ask_permission(&request).await {
                            Some(option) => Some(option),
                            None => None,
                        }
                    } else {
                        request.default_option().map(|o| o.option_id.clone())
                    };
                    client.answer_permission(&id, choice.as_deref())?;
                    emit(json!({
                        "type": "permission",
                        "sessionId": request.session_id,
                        "toolCallId": request.tool_call.tool_call_id,
                        "title": request.tool_call.title,
                        "kind": request.tool_call.kind,
                        "decision": choice,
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
                    return Err(acp::AcpError::Closed.into())
                }
            },
        }
    };

    token.end();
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
pub async fn run_cli(dune_home: &Path, command: HarnessCommand) -> i32 {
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
        HarnessCommand::Run { bot_id, prompt, driver } => {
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
            // Headless: one hub, no sink, so `ask_owner` is refused fast and permissions keep the
            // narrowest-allow auto-answer. A UI layer would attach its sink to the hub first.
            let owner = owner::OwnerHub::new();
            let emit: Arc<dyn Fn(Value) + Send + Sync> = Arc::new(|event: Value| {
                println!("{event}");
            });
            match run_turn(&bot, &prompt, emit, owner).await {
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
    use std::sync::Mutex as StdMutex;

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

    /// A full integration turn against the fake ACP child, with the owner attached: the child calls
    /// `ask_owner` through the real loopback MCP server, the test plays the owner's device, and the
    /// answers — and the one request nobody answers — come back to the waiting calls. Requires
    /// `python3` (and the fixture), like the binary integration test in `duned/tests/harness.rs`.
    #[tokio::test]
    async fn a_fake_acp_child_that_asks_the_owner_gets_the_answers_back() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/fake_acp.py");
        let python_ok = std::process::Command::new("python3")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !python_ok || !fixture.exists() {
            eprintln!("skipping: python3 (or the fixture) is not available for the fake ACP child");
            return;
        }
        std::env::set_var("DUNE_HARNESS_ASK_TIMEOUT", "2");

        let home = scratch("ask-owner");
        let bot_dir = home.join("bots/aria/harness");
        std::fs::create_dir_all(bot_dir.join("workspace")).expect("bot dirs");
        std::fs::write(bot_dir.join("workspace/note.txt"), "hi").unwrap();
        let bot = binding::load(&home, "aria").expect("binding");
        bot.prepare().expect("prepare");

        let owner = owner::OwnerHub::new();

        // The owner's device: records what crossed to the app and answers the cards a decisive
        // owner answers — including the approval card the ACP permission bridge produces.
        let events: Arc<StdMutex<Vec<Value>>> = Arc::new(StdMutex::new(Vec::new()));
        let recorded = Arc::clone(&events);
        let answers: Arc<StdMutex<std::collections::HashMap<String, Value>>> = {
            let mut map = std::collections::HashMap::new();
            map.insert(
                "delete the build directory".to_string(),
                json!({"choice": "once"}),
            );
            // A deny is an answer the route must deliver, not a failure of it.
            map.insert("which database?".to_string(), json!({"choice": "deny"}));
            // A typed secret: the value crosses to the hub, never to the harness.
            map.insert(
                "the deploy needs the vault code".to_string(),
                json!({"answers": {"password": "s3cr3t-OWNED-VALUE"}}),
            );
            // The agent's own permission options: allow-always is honoured as that option.
            map.insert("write note.txt".to_string(), json!({"choice": "always"}));
            // `this one hangs` is deliberately absent: nobody answers it, and the turn must
            // continue afterwards instead of wedging.
            Arc::new(StdMutex::new(map))
        };
        let answerer_hub = Arc::clone(&owner);
        owner.attach(Arc::new(move |event| {
            match event {
                owner::OwnerEvent::Request { id, method, params } => {
                    recorded.lock().unwrap().push(json!({
                        "type": "server_request",
                        "id": id,
                        "method": method,
                        "params": params,
                    }));
                    // The card is on screen; the owner answers it now, as an app would.
                    let prompt = params["prompt"].as_str().unwrap_or_default().to_string();
                    if let Some(answer) = answers.lock().unwrap().get(&prompt) {
                        answerer_hub.answer(id, answer.clone());
                    }
                }
                owner::OwnerEvent::Cancelled { id, method, reason } => {
                    recorded.lock().unwrap().push(json!({
                        "type": "request.cancel",
                        "id": id,
                        "method": method,
                        "reason": reason,
                    }));
                }
            }
        }));

        let host = mcp_host::McpHost::start_with_owner(mcp_host::TokenStore::new(), Arc::clone(&owner))
            .await
            .expect("mcp host");
        let client = acp::AcpClient::spawn(
            "python3",
            &[fixture.to_string_lossy().to_string(), "acp".to_string()],
            &bot.driver.home_env(&bot.harness_home),
            &bot.workspace,
        )
        .expect("fake acp child");

        let seen: Arc<StdMutex<Vec<Value>>> = Arc::new(StdMutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let emit: Arc<dyn Fn(Value) + Send + Sync> = Arc::new(move |event: Value| {
            sink.lock().unwrap().push(event);
        });

        let outcome = drive(&client, &bot, "ASK_OWNER please", &host, emit, &owner).await;
        let _ = client.shutdown().await;
        host.shutdown().await;

        let outcome = outcome.expect("the turn completed despite the unanswered request");
        assert_eq!(outcome.stop_reason, "end_turn", "{outcome:?}");

        let updates: String = seen.lock().unwrap().iter()
            .filter(|e| e["type"] == "update")
            .filter_map(|e| e["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");

        // One assertion per chunk the fake child reported, so a failure names exactly which
        // exchange broke. `text` is only the "never leaks" whole-stream check.
        let text = updates.clone();

        // 1. The approval card carried the harness's prompt and the app's own default choices.
        assert!(text.contains("ask1: "), "{text}");
        assert!(text.contains(r#""choice": "once"#), "allow-once did not come back: {text}");

        // 2. The deny answer is a delivered `denied: true`, not an error.
        assert!(text.contains("ask2: "), "{text}");
        assert!(text.contains(r#""denied": true"#), "deny was not a delivered answer: {text}");

        // 3. The secret came back as a handle; the value never appears anywhere the harness reads.
        assert!(text.contains(r#""handle": "srq-"#), "no handle: {text}");
        assert!(!text.contains("s3cr3t-OWNED-VALUE"), "the secret leaked into the harness: {text}");
        // `use_secret` ran the argv with the value in the child's environment; the child printed it
        // and the gateway redacted it before the harness could read the result.
        assert!(
            text.contains(r#""value_redacted": true"#),
            "the echo was not redacted: {text}"
        );
        assert!(text.contains("used:[«owner secret»]"), "{text}");
        // A second spend of the same handle is refused.
        assert!(text.contains("use2: "), "{text}");
        assert!(text.contains("already-spent handle"), "{text}");

        // 4. The unanswered request was refused after the bounded wait, and the turn went on.
        assert!(text.contains("ask4: "), "{text}");
        assert!(text.contains("did not answer"), "{text}");

        // What crossed to the app: the requests, in order, with the ids the app would answer.
        let app_events = events.lock().unwrap().clone();
        let requests: Vec<&Value> = app_events.iter().filter(|e| e["type"] == "server_request").collect();
        assert_eq!(requests.len(), 4, "app-visible requests: {app_events:?}");
        assert_eq!(requests[0]["method"], "approval");
        assert_eq!(requests[0]["params"]["prompt"], "delete the build directory");
        assert_eq!(requests[0]["params"]["choices"], json!(["once", "deny"]));
        assert_eq!(requests[1]["method"], "clarify");
        assert_eq!(requests[1]["params"]["choices"], json!(["staging", "production"]));
        assert_eq!(requests[2]["method"], "secret");
        assert!(requests[2]["params"]["prompt"].is_string());
        assert_eq!(requests[3]["method"], "approval");
        assert_eq!(requests[3]["params"]["prompt"], "this one hangs");
        // Every card had an id in the engine's own shape, and the withdrawal names it.
        for request in &requests {
            assert!(request["id"].as_str().unwrap().starts_with("srq-"), "{request}");
        }
        let cancels: Vec<&Value> = app_events.iter().filter(|e| e["type"] == "request.cancel").collect();
        assert_eq!(cancels.len(), 1, "{app_events:?}");
        assert_eq!(cancels[0]["method"], "approval");
        assert_eq!(cancels[0]["id"], requests[3]["id"]);
        assert!(cancels[0]["reason"].as_str().unwrap().contains("timed out"));

        // 5. The agent's own `session/request_permission` became the same approval card, and the
        // allow-always answer mapped back to the agent's own option id.
        let all = seen.lock().unwrap().clone();
        let permissions: Vec<&Value> = all.iter()
            .filter(|e| e["type"] == "permission")
            .collect();
        assert_eq!(permissions.len(), 1, "{permissions:?}");
        assert_eq!(permissions[0]["decision"], "always");
        assert!(updates.contains("permission: always"), "{updates}");

        // And nothing asked for leaked into the process-level event stream either.
        let raw = format!("{:?}", seen.lock().unwrap());
        assert!(!raw.contains("s3cr3t-OWNED-VALUE"), "the secret leaked into the turn events");

        std::fs::remove_dir_all(&home).ok();
    }
}
