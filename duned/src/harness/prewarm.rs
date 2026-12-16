//! Opening the session **before** the owner types.
//!
//! [`super::warm`] keeps a child and its live session after a turn. That is why the *second* message
//! is fast (measured on a live container: 12.65 s for the first frame, 1.68 s for the second). The
//! first message after an idle window is still the expensive one, and nothing about the pool fixes
//! it: there is nothing parked yet, so the turn pays `spawn` + `initialize` + `session/new` before
//! the model is asked anything.
//!
//! The fix is not a faster spawn. It is *timing*: the apps know when a conversation is about to be
//! used — a row is tapped, the window comes back — several seconds before the owner has typed a
//! sentence and pressed send. So this module does exactly what a turn's opening does, and nothing
//! else: bind, spawn the driver, `initialize` it, `session/new` carrying the MCP server and the
//! persona, and park the pair in the pool. No turn runs, no prompt is sent, no transcript row is
//! written, and the model is never asked anything — so a pre-warm costs a process and one round
//! trip, not tokens.
//!
//! ## The rules
//!
//! * **Idempotent.** A bot already in the pool answers [`Outcome::AlreadyWarm`] and no second child
//!   is spawned. Concurrent callers are serialised per bot, so two taps cannot become two children.
//! * **One attempt per retry window.** A pre-warm for one bot that fails (a driver that will not
//!   boot) is not retried in a loop: inside [`RETRY_WINDOW`] the answer is
//!   [`Outcome::RecentlyWarmed`]. That window is deliberately *short* and *not* the pool's idle
//!   window — with a fifteen-minute idle window, a bot whose child was swept or evicted would
//!   otherwise be refused a second pre-warm for fifteen minutes, which is the opposite of the
//!   point.
//! * **Never fights a turn.** The route refuses while the bot is answering (409 `turn_running`)
//!   rather than queueing behind it, and the caller puts a ceiling over the whole thing so a wedged
//!   driver becomes an answer, not a hanging request.
//! * **A hint, never a dependency.** A pre-warm that fails opens nothing and breaks nothing: the turn
//!   path never requires it, and a session that died after being parked is dropped by
//!   [`super::run_turn_with`], which silently starts cold. Pre-warming is an optimisation that is
//!   allowed to be wrong.
//!
//! The saving is reported by this module's own log line (`duned prewarm bot=… warm=… spawn_ms=…
//! initialize_ms=… session_new_ms=… total_ms=…`), and by the next turn's `child=warm
//! session_reuse=true spawn_ms=0 initialize_ms=0 session_new_ms=0`.

use super::acp;
use super::binding::BoundBot;
use super::mcp_host::{self, McpHost};
use super::warm::{Pool, SessionLink, Warm};
use super::{persona_for_session, HarnessError, INIT_TIMEOUT, SESSION_TIMEOUT};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The quickest a second pre-warm attempt for one bot may start.
///
/// This is *not* the pool's idle window. Its job is only to stop a storm — a wedged driver asked
/// again by every tap, stream dial and roster read — while still letting a bot whose child was swept
/// or evicted be warmed again a few seconds later. Ten seconds collapses a burst of taps; a person
/// typing does not notice it.
pub const RETRY_WINDOW: Duration = Duration::from_secs(10);

/// What one pre-warm call did.
///
/// Only [`Outcome::Warmed`] spawned anything; the rest are the honest answers to "why is there no
/// new child" — already covered, covered a moment ago, or pooling switched off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// A child and a session were opened and parked.
    Warmed,
    /// This bot already had a live child and session in the pool. Nothing was spawned.
    AlreadyWarm,
    /// A pre-warm for this bot ran inside the current idle window. Nothing was spawned.
    RecentlyWarmed,
    /// Pooling is off (`DUNE_HARNESS_WARM_IDLE=0`), so a parked child would be closed at once.
    Disabled,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Warmed => "warmed",
            Outcome::AlreadyWarm => "already_warm",
            Outcome::RecentlyWarmed => "recently_warmed",
            Outcome::Disabled => "disabled",
        }
    }
}

/// Where one pre-warm's time went, and whether it was needed at all.
#[derive(Debug, Clone)]
pub struct PrewarmReport {
    pub bot: String,
    pub driver: &'static str,
    pub outcome: Outcome,
    /// Spawning the driver's process. Zero unless [`Outcome::Warmed`].
    pub spawn: Duration,
    /// ACP `initialize`. Zero unless [`Outcome::Warmed`].
    pub initialize: Duration,
    /// `session/new`. Zero unless [`Outcome::Warmed`].
    pub session_new: Duration,
    pub total: Duration,
    /// The session id now parked, empty when nothing was opened.
    pub session: String,
    /// The conversation the parked session speaks in — the id the next turn must match to reuse it.
    pub conversation: String,
}

impl PrewarmReport {
    fn new(bot: &BoundBot, conversation: &str) -> Self {
        Self {
            bot: bot.bot_id.clone(),
            driver: bot.driver.id,
            outcome: Outcome::Warmed,
            spawn: Duration::ZERO,
            initialize: Duration::ZERO,
            session_new: Duration::ZERO,
            total: Duration::ZERO,
            session: String::new(),
            conversation: conversation.to_string(),
        }
    }

    /// The shape the route answers, and the shape the apps log. Milliseconds because every other
    /// timing line this daemon writes is milliseconds.
    pub fn to_json(&self) -> Value {
        json!({
            "bot": self.bot,
            "driver": self.driver,
            "status": self.outcome.name(),
            "alreadyWarm": self.outcome == Outcome::AlreadyWarm,
            "spawnMs": self.spawn.as_millis(),
            "initializeMs": self.initialize.as_millis(),
            "sessionNewMs": self.session_new.as_millis(),
            "totalMs": self.total.as_millis(),
            "session": self.session,
            "conversation": self.conversation,
        })
    }

    /// One line, `key=value`, like every other harness line: `grep prewarm` is all an operator needs.
    pub fn log(&self) {
        eprintln!(
            "duned prewarm bot={} driver={} warm={} spawn_ms={} initialize_ms={} session_new_ms={} \
             total_ms={} conversation={} session={}",
            self.bot,
            self.driver,
            self.outcome.name(),
            self.spawn.as_millis(),
            self.initialize.as_millis(),
            self.session_new.as_millis(),
            self.total.as_millis(),
            self.conversation,
            if self.session.is_empty() { "-" } else { self.session.as_str() },
        );
    }
}

/// The per-bot guard: one attempt at a time, and the clock that makes a repeat cheap.
struct Gate {
    /// `bot → when an attempt last started`. Read against the pool's idle window.
    last: Mutex<HashMap<String, Instant>>,
    /// `bot → the lock one attempt holds`. A second caller waits for the first, then finds the pool
    /// already filled and answers [`Outcome::AlreadyWarm`] — two taps, one child.
    slots: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Gate {
    fn new() -> Self {
        Self {
            last: Mutex::new(HashMap::new()),
            slots: Mutex::new(HashMap::new()),
        }
    }

    fn slot(&self, bot: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(slots.entry(bot.to_string()).or_default())
    }

    fn within_window(&self, bot: &str, window: Duration) -> bool {
        let last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        last.get(bot).map(|at| at.elapsed() < window).unwrap_or(false)
    }

    fn note(&self, bot: &str) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        last.insert(bot.to_string(), Instant::now());
    }
}

/// The process-wide gate. Like the pool, one per process: "one pre-warm per bot" is a property of
/// the daemon, not of whatever route happened to call it.
fn gate() -> &'static Gate {
    static GATE: std::sync::OnceLock<Gate> = std::sync::OnceLock::new();
    GATE.get_or_init(Gate::new)
}

/// Open this bot's child and session and park them, unless that is already true or was just done.
///
/// The three cheap answers (disabled, already warm, warmed a moment ago) return before anything is
/// spawned, so calling this on every tap and every foreground is not a storm — it is a map lookup.
/// Only [`Outcome::Warmed`] costs a process and two round trips, and only the first caller inside a
/// window pays it.
pub async fn warm(
    bound: &BoundBot,
    conversation: &str,
    reasoning_off: bool,
) -> Result<PrewarmReport, HarnessError> {
    let started = Instant::now();
    let mut report = PrewarmReport::new(bound, conversation);
    let pool = Pool::shared();

    // A child parked with pooling off is closed the moment it is put (and `take` never hands it
    // back), so there is nothing honest to do but say so.
    if pool.idle().is_zero() {
        report.outcome = Outcome::Disabled;
        report.total = started.elapsed();
        return Ok(report);
    }

    let slot = gate().slot(&bound.bot_id);
    let _held = slot.lock().await;

    // Re-checked under the lock: the caller that held it before us may have filled the pool.
    // The answer names the session that is *already open*, not just the fact of one: a repeat call
    // is a no-op, and a no-op that reports an empty session reads like a fresh one to the client.
    if let Some(session) = pool.parked_session(&bound.bot_id, bound.driver.id) {
        report.outcome = Outcome::AlreadyWarm;
        report.session = session;
        report.total = started.elapsed();
        return Ok(report);
    }
    if gate().within_window(&bound.bot_id, RETRY_WINDOW) {
        report.outcome = Outcome::RecentlyWarmed;
        report.session = pool
            .parked_session(&bound.bot_id, bound.driver.id)
            .unwrap_or_default();
        report.total = started.elapsed();
        return Ok(report);
    }
    // Recorded before the attempt, not after: a driver that fails to boot must not be retried in a
    // loop by every tap, and the window is the thing that bounds it.
    gate().note(&bound.bot_id);

    open(bound, conversation, reasoning_off, &mut report).await?;
    report.total = started.elapsed();
    Ok(report)
}

/// The part that costs something: bind, spawn, `initialize`, `session/new`, park.
///
/// Every failure path ends the things it created — the token, the loopback host, the child — because
/// a pre-warm that half-succeeded has left a process listening for a turn that will never come.
async fn open(
    bound: &BoundBot,
    conversation: &str,
    reasoning_off: bool,
    report: &mut PrewarmReport,
) -> Result<(), HarnessError> {
    bound.prepare().map_err(|e| {
        HarnessError::new(
            "workspace",
            format!("{}: {e}", bound.workspace.display()),
        )
    })?;
    // The same model the binding asks for: a session opened under another model would be a session
    // the first turn cannot use (and the agent would answer with the wrong one).
    if let Err(e) = bound.apply_model() {
        return Err(e.into());
    }

    let host = Arc::new(
        McpHost::start()
            .await
            .map_err(|e| HarnessError::new("mcp_bind", format!("could not bind 127.0.0.1:0: {e}")))?,
    );
    // The bearer the session's MCP entry names. ACP cannot change a session's tools afterwards, so
    // the turn renews *this* token with its own grant rather than minting another (see `warm.rs`).
    let token = host.store().issue_value(mcp_host::Grant {
        bot_id: bound.bot_id.clone(),
        driver_id: bound.driver.id.to_string(),
        model: bound.binding.model.clone(),
        workspace: bound.workspace.clone(),
        harness_home: bound.harness_home.clone(),
        issued: Instant::now(),
        attachments: Vec::new(),
    });

    // A pinned model is part of the launch where the driver takes it on argv (`omp acp --model`).
    let (program, args) =
        bound
            .driver
            .spawn_argv_for_turn(bound.binding.model.as_deref(), reasoning_off);
    let spawning = Instant::now();
    let client = match acp::AcpClient::spawn(
        &program,
        &args,
        &bound.driver.home_env(&bound.harness_home),
        &bound.workspace,
    ) {
        Ok(client) => Arc::new(client),
        Err(e) => {
            host.store().revoke(&token);
            host.stop();
            return Err(HarnessError::new(
                "harness_spawn",
                format!("{e} — is `{program}` installed and on PATH for this user?"),
            ));
        }
    };
    report.spawn = spawning.elapsed();

    let initializing = Instant::now();
    let initialized = match client.initialize(INIT_TIMEOUT).await {
        Ok(initialized) => initialized,
        Err(e) => {
            host.store().revoke(&token);
            host.stop();
            let _ = client.close().await;
            return Err(e.into());
        }
    };
    report.initialize = initializing.elapsed();

    // The persona goes where the agent reads it at `session/new`, exactly as a turn would send it:
    // a reused session is never given one afterwards, so a pre-warm that omitted it would make the
    // bot's first answer forget who it is.
    let system_prompt = persona_for_session(bound, &initialized);
    let mut mcp_servers = vec![json!({
        "type": "http",
        "name": mcp_host::SERVER_NAME,
        "url": host.url(),
        "headers": [{"name": "Authorization", "value": format!("Bearer {token}")}],
    })];
    // Exactly what a turn would send, or a parked session would be missing the owner's own servers
    // and the next turn would reuse it believing it was complete (`bot_mcp.rs`).
    mcp_servers.extend(crate::bot_mcp::session_entries(&bound.harness_home));
    let mcp_servers = json!(mcp_servers);

    let opening = Instant::now();
    let (session, config_options) = match client
        .session_new_info(&bound.workspace, mcp_servers, system_prompt, SESSION_TIMEOUT)
        .await
    {
        Ok(session) => session,
        Err(e) => {
            host.store().revoke(&token);
            host.stop();
            let _ = client.close().await;
            return Err(e.into());
        }
    };
    report.session_new = opening.elapsed();
    report.session = session.clone();

    let parked = Pool::shared().put(
        Warm::new(
            bound.bot_id.clone(),
            bound.driver.id,
            Arc::clone(&client),
            initialized,
        )
        .holding(SessionLink {
            host: Arc::clone(&host),
            token: token.clone(),
            session,
            config_options,
            conversation: conversation.to_string(),
        }),
    );
    if !parked {
        // The pool refused it (switched off between the check and here, or the child died during
        // the session step). Say so rather than answer "warmed" about a child nobody holds.
        host.store().revoke(&token);
        host.stop();
        let _ = client.close().await;
        return Err(HarnessError::new(
            "prewarm_not_kept",
            format!("the child for `{}` could not be parked", bound.bot_id),
        ));
    }
    Ok(())
}

/// Test seam: forget every window and every slot, so `DUNE_HARNESS_WARM_IDLE` and a module-level
/// static do not leak between tests in one process.
#[cfg(test)]
pub(crate) fn reset_for_tests() {
    *gate().last.lock().unwrap() = HashMap::new();
    gate().slots.lock().unwrap().clear();
}

/// Whether a pre-warm for this bot is **running right now**.
///
/// The turn path asks this before it decides to spawn a child. The apps dial the events stream and
/// then send, so the pre-warm that dial started can still be opening exactly the child and session
/// this turn needs: waiting for it costs the same wall-clock time and one process instead of two.
/// `false` is "nobody is warming it", which is the common case.
pub fn in_flight(bot: &str) -> bool {
    let slot = {
        let slots = gate().slots.lock().unwrap_or_else(|e| e.into_inner());
        slots.get(bot).cloned()
    };
    // A held slot *is* an attempt in progress: `warm` holds it from the first check to the park.
    slot.map(|slot| slot.try_lock().is_err()).unwrap_or(false)
}

/// A hint that is worth waiting for: the ceiling `duned` puts over a pre-warm request. A driver that
/// wedges must become a 503 with a sentence, never a request that never answers.
pub fn ceiling() -> Duration {
    INIT_TIMEOUT + SESSION_TIMEOUT + Duration::from_secs(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_cheap_answers_read_as_themselves() {
        assert_eq!(Outcome::Warmed.name(), "warmed");
        assert_eq!(Outcome::AlreadyWarm.name(), "already_warm");
        assert_eq!(Outcome::RecentlyWarmed.name(), "recently_warmed");
        assert_eq!(Outcome::Disabled.name(), "disabled");
    }

    #[test]
    fn a_report_says_what_it_cost_and_whether_it_was_needed() {
        let mut report = PrewarmReport {
            bot: "aria".into(),
            driver: "opencode",
            outcome: Outcome::AlreadyWarm,
            spawn: Duration::from_millis(120),
            initialize: Duration::from_millis(80),
            session_new: Duration::from_millis(430),
            total: Duration::from_millis(640),
            session: "sess-1".into(),
            conversation: "harness-aria".into(),
        };
        let json = report.to_json();
        assert_eq!(json["bot"], "aria");
        assert_eq!(json["status"], "already_warm");
        assert_eq!(json["alreadyWarm"], true);
        assert_eq!(json["spawnMs"], 120);
        assert_eq!(json["sessionNewMs"], 430);
        assert_eq!(json["totalMs"], 640);
        report.outcome = Outcome::Warmed;
        assert_eq!(report.to_json()["alreadyWarm"], false);
    }

    #[test]
    fn the_retry_window_is_short_and_its_own() {
        let gate = Gate::new();
        assert!(!gate.within_window("aria", RETRY_WINDOW), "nothing attempted yet");
        gate.note("aria");
        assert!(gate.within_window("aria", RETRY_WINDOW));
        assert!(!gate.within_window("bruno", RETRY_WINDOW), "per bot, not per process");
        // A window of zero is never "inside it" — the shape the pool's own `0` has.
        assert!(!gate.within_window("aria", Duration::ZERO));
        // Short on purpose: it must not outlive the pool's idle window, or a bot whose child was
        // swept could not be warmed again for the length of that window.
        assert!(RETRY_WINDOW < super::super::warm::DEFAULT_IDLE);
    }

    #[test]
    fn one_bot_gets_one_slot_however_often_it_is_asked() {
        let gate = Gate::new();
        let first = gate.slot("aria");
        let again = gate.slot("aria");
        assert!(Arc::ptr_eq(&first, &again), "one lock per bot, so two callers serialise");
        assert!(!Arc::ptr_eq(&first, &gate.slot("bruno")));
    }
}
