//! One turn, running in the host, streamed to browsers.
//!
//! The web app does not speak the engine's JSON-RPC: a turn here is `harness::run_turn_with`, the same
//! code `duned harness run` uses, with an [`Approver`] attached so a permission request becomes a form
//! in the browser instead of a policy choice nobody saw. Events are published to a broadcast channel
//! and kept in a bounded per-turn log, so a page that connects a moment after the send — or reloads
//! halfway through — still sees the whole turn from its start.
//!
//! One turn per bot at a time. Two prompts racing into one harness child is not a queue the child
//! understands; it is two interleaved sessions in one process. `POST /send` answers 409 while a turn
//! is live, which is a sentence the owner can act on.

use crate::harness::{self, binding, Approver};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, oneshot};

use super::store::Transcript;

/// How long a permission request may sit unanswered before the turn is told "no". The apps wait 300 s
/// on a clarify; this is shorter on purpose — a browser tab that was closed cannot be noticed, and a
/// turn that waits forever holds the bot.
pub const APPROVAL_TTL_SECONDS: u64 = 180;
/// How many events one turn keeps for a late subscriber. A turn that emits more than this has its
/// oldest events dropped; the stream then starts at whatever is retained. Small enough that a hundred
/// turns cannot grow the daemon's heap without bound.
pub const EVENT_LOG_CAP: usize = 2_000;
/// How many finished turns the registry keeps, so `?turn=` from a page opened a moment ago still
/// resolves. Done turns are pruned oldest-first.
pub const TURN_RETENTION: usize = 24;

#[derive(Debug, Clone)]
pub struct Approval {
    pub key: String,
    pub title: String,
    pub kind: String,
    pub options: Vec<(String, String)>,
    /// The option id the owner chose, or `None` while it is still open.
    pub answered: Option<String>,
}

#[derive(Default)]
pub struct TurnState {
    pub log: Vec<Value>,
    pub next_n: u64,
    pub approvals: Vec<Approval>,
    pub pending: HashMap<String, oneshot::Sender<String>>,
    pub assistant: String,
    pub done: bool,
    pub error: Option<String>,
    pub stop_reason: Option<String>,
}

pub struct Turn {
    pub id: String,
    pub bot: String,
    pub events: broadcast::Sender<Value>,
    pub state: Mutex<TurnState>,
    pub started: f64,
    /// Read without the lock by the send path: "is this bot busy" must not queue behind a turn that
    /// is publishing an event.
    pub finished: AtomicBool,
}

impl Turn {
    fn new(id: String, bot: String) -> Self {
        let (events, _) = broadcast::channel(512);
        Self {
            id,
            bot,
            events,
            state: Mutex::new(TurnState::default()),
            started: super::store::now(),
            finished: AtomicBool::new(false),
        }
    }

    /// Stamp, keep and publish one event. `n` is the only ordering a subscriber needs: the replay
    /// sends the log, the live stream skips anything at or below the last `n` it emitted.
    pub fn publish(&self, mut event: Value) {
        let mut state = self.state.lock().unwrap();
        state.next_n += 1;
        let n = state.next_n;
        if let Some(object) = event.as_object_mut() {
            object.insert("n".to_string(), json!(n));
        }
        state.log.push(event.clone());
        if state.log.len() > EVENT_LOG_CAP {
            let drop = state.log.len() - EVENT_LOG_CAP;
            state.log.drain(0..drop);
        }
        drop(state);
        let _ = self.events.send(event);
    }

    pub fn snapshot(&self) -> (Vec<Value>, bool) {
        let state = self.state.lock().unwrap();
        (state.log.clone(), state.done)
    }

    pub fn approvals(&self) -> Vec<(String, String, String, Vec<(String, String)>)> {
        let state = self.state.lock().unwrap();
        state
            .approvals
            .iter()
            .filter(|a| a.answered.is_none())
            .map(|a| (a.key.clone(), a.title.clone(), a.kind.clone(), a.options.clone()))
            .collect()
    }

    pub fn approval(&self, key: &str) -> Option<Approval> {
        let state = self.state.lock().unwrap();
        state.approvals.iter().find(|a| a.key == key).cloned()
    }

    /// The owner's answer to one request. Returns the option, or `None` when the request was already
    /// answered, timed out, or never existed — three outcomes the page shows the same way, because
    /// the form it came from is stale in all three.
    pub fn answer(&self, key: &str, option: String) -> Option<String> {
        let sender = {
            let mut state = self.state.lock().unwrap();
            // Only an option the agent actually offered. A form post is a string from a browser, and
            // the agent's own list is the only authority on what may be answered.
            if !state
                .approvals
                .iter()
                .find(|a| a.key == key)
                .map(|a| a.options.iter().any(|(id, _)| *id == option))
                .unwrap_or(false)
            {
                return None;
            }
            let sender = state.pending.remove(key)?;
            if let Some(approval) = state.approvals.iter_mut().find(|a| a.key == key) {
                approval.answered = Some(option.clone());
            }
            sender
        };
        let _ = sender.send(option.clone());
        Some(option)
    }

    fn close_approval(&self, key: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(approval) = state.approvals.iter_mut().find(|a| a.key == key) {
            if approval.answered.is_none() {
                approval.answered = Some("cancelled".to_string());
            }
        }
        state.pending.remove(key);
    }
}

pub struct Approvals {
    turn: Arc<Turn>,
}

impl Approver for Approvals {
    fn decide(
        &self,
        request: harness::acp::PermissionRequest,
    ) -> futures_util::future::BoxFuture<'static, Option<String>> {
        let turn = Arc::clone(&self.turn);
        Box::pin(async move {
            let key = crate::auth::random_token(9);
            let options: Vec<(String, String)> = request
                .options
                .iter()
                .map(|o| (o.option_id.clone(), o.name.clone()))
                .collect();
            let approval = Approval {
                key: key.clone(),
                title: request.tool_call.title.clone(),
                kind: request.tool_call.kind.clone(),
                options: options.clone(),
                answered: None,
            };
            let (tx, rx) = oneshot::channel();
            {
                let mut state = turn.state.lock().unwrap();
                state.approvals.push(approval);
                state.pending.insert(key.clone(), tx);
            }
            turn.publish(json!({
                "type": "approval",
                "key": key,
                "title": request.tool_call.title,
                "kind": request.tool_call.kind,
                "toolCallId": request.tool_call.tool_call_id,
                "options": options.iter().map(|(id, name)| json!({"optionId": id, "name": name})).collect::<Vec<_>>(),
            }));
            match tokio::time::timeout(Duration::from_secs(APPROVAL_TTL_SECONDS), rx).await {
                Ok(Ok(choice)) => Some(choice),
                // Timed out: the agent gets "cancelled" rather than a stalled turn. The page says so
                // the next time it draws the card.
                Ok(Err(_)) => {
                    turn.close_approval(&key);
                    None
                }
                Err(_) => {
                    turn.close_approval(&key);
                    turn.publish(json!({"type": "approval_expired", "key": key}));
                    None
                }
            }
        })
    }
}

pub struct Registry {
    pub home: std::path::PathBuf,
    turns: Mutex<HashMap<String, Arc<Turn>>>,
    active: Mutex<HashMap<String, String>>,
    seq: AtomicU64,
}

impl Registry {
    pub fn new(home: std::path::PathBuf) -> Self {
        Self {
            home,
            turns: Mutex::new(HashMap::new()),
            active: Mutex::new(HashMap::new()),
            seq: AtomicU64::new(1),
        }
    }

    pub fn get(&self, id: &str) -> Option<Arc<Turn>> {
        self.turns.lock().unwrap().get(id).cloned()
    }

    /// The bots with a turn in flight — what the bot list marks live.
    pub fn active_bots(&self) -> Vec<String> {
        let active = self.active.lock().unwrap();
        let turns = self.turns.lock().unwrap();
        active
            .iter()
            .filter(|(_, id)| turns.get(*id).map(|t| !t.finished.load(Ordering::SeqCst)).unwrap_or(false))
            .map(|(bot, _)| bot.clone())
            .collect()
    }

    pub fn active_turn(&self, bot: &str) -> Option<Arc<Turn>> {
        let active = self.active.lock().unwrap();
        active.get(bot).and_then(|id| self.turns.lock().unwrap().get(id).cloned())
    }

    /// Start a turn. Refused with a sentence while the bot is already mid-turn.
    pub fn start(self: &Arc<Self>, bot: &str, prompt: &str) -> Result<Arc<Turn>, String> {
        {
            let active = self.active.lock().unwrap();
            if let Some(id) = active.get(bot) {
                if let Some(turn) = self.turns.lock().unwrap().get(id) {
                    if !turn.finished.load(Ordering::SeqCst) {
                        return Err(format!("{bot} is still answering the previous message"));
                    }
                }
            }
        }

        let id = crate::auth::random_token(12);
        let turn = Arc::new(Turn::new(id.clone(), bot.to_string()));
        {
            let mut turns = self.turns.lock().unwrap();
            turns.insert(id.clone(), Arc::clone(&turn));
            // Oldest finished turns go first; a live one is never evicted.
            while turns.len() > TURN_RETENTION {
                let doomed = turns
                    .values()
                    .filter(|t| t.finished.load(Ordering::SeqCst))
                    .min_by(|a, b| a.started.partial_cmp(&b.started).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|t| t.id.clone());
                match doomed {
                    Some(doomed) => {
                        turns.remove(&doomed);
                    }
                    None => break,
                }
            }
        }
        self.active.lock().unwrap().insert(bot.to_string(), id.clone());
        self.seq.fetch_add(1, Ordering::Relaxed);

        let registry = Arc::clone(self);
        let turn_for_task = Arc::clone(&turn);
        let bot_for_task = bot.to_string();
        let prompt = prompt.to_string();
        tokio::spawn(async move {
            run(registry, turn_for_task, bot_for_task, prompt).await;
        });
        Ok(turn)
    }
}

async fn run(registry: Arc<Registry>, turn: Arc<Turn>, bot: String, prompt: String) {
    let transcript = Transcript::in_home(&registry.home);
    let bound = match binding::load(&registry.home, &bot) {
        Ok(bound) => bound,
        Err(error) => {
            finish_with_error(&turn, &transcript, &bot, error.message);
            return;
        }
    };
    let approver = Approvals { turn: Arc::clone(&turn) };

    // The emit closure owns nothing but the turn: every event is stamped, logged and broadcast, and
    // assistant text is accumulated here rather than re-parsed from the log afterwards.
    let mut emit = {
        let turn = Arc::clone(&turn);
        move |mut event: Value| {
            // `drive` emits its own `turn_done` when the agent's prompt resolves — before the child
            // is torn down and, for this caller, before the answer is written. A page that stopped
            // reading there would reload into a conversation missing the message it just watched.
            // So the harness's event is renamed and this layer publishes the terminal one *after*
            // the record exists. `duned harness run` still prints `turn_done`: it has no record.
            if event.get("type").and_then(Value::as_str) == Some("turn_done") {
                event["type"] = json!("harness_done");
            }
            if event.get("type").and_then(Value::as_str) == Some("update") {
                let kind = event.get("kind").and_then(Value::as_str).unwrap_or("");
                if kind == "agent_message_chunk" {
                    if let Some(text) = event.get("text").and_then(Value::as_str) {
                        let mut state = turn.state.lock().unwrap();
                        state.assistant.push_str(text);
                    }
                }
            }
            turn.publish(event);
        }
    };

    // What this path actually has, and nothing invented: the browser sends a prompt and nothing
    // else, so the attachment list is empty (any `@image:` reference the prompt itself names is
    // still parsed by `drive`), and the engine home is derived from the web home because `serve`
    // does not hand this slice one. The turn context is the default — one turn, one session, no
    // resume id, no cancel switch — and the approver is the browser: a permission request becomes
    // the form below instead of a policy choice nobody saw.
    match harness::run_turn_with(
        &bound,
        &prompt,
        &[],
        &registry.home.join("engine"),
        &harness::TurnContext::default(),
        &mut emit,
        Some(&approver),
    )
    .await {
        Ok(outcome) => {
            let text = {
                let state = turn.state.lock().unwrap();
                state.assistant.clone()
            };
            if !text.trim().is_empty() {
                if let Err(e) = transcript.append(&bot, "assistant", &text, Some(&turn.id), Vec::new()) {
                    eprintln!("web: could not record the answer for {bot}: {e}");
                }
            }
            {
                let mut state = turn.state.lock().unwrap();
                state.done = true;
                state.stop_reason = Some(outcome.stop_reason.clone());
            }
            turn.publish(json!({
                "type": "turn_done",
                "turn": turn.id,
                "bot": bot,
                "stopReason": outcome.stop_reason,
                "updates": outcome.updates,
                "permissionRequests": outcome.permission_requests,
            }));
            turn.finished.store(true, Ordering::SeqCst);
        }
        Err(error) => {
            let text = {
                let state = turn.state.lock().unwrap();
                state.assistant.clone()
            };
            // Whatever the agent did say before it failed is kept: a partial answer is still the
            // answer, and throwing it away would hide where the turn actually stopped.
            if !text.trim().is_empty() {
                let _ = transcript.append(&bot, "assistant", &text, Some(&turn.id), Vec::new());
            }
            finish_with_error(&turn, &transcript, &bot, error.message);
        }
    }
    let mut active = registry.active.lock().unwrap();
    if active.get(&bot).map(String::as_str) == Some(turn.id.as_str()) {
        active.remove(&bot);
    }
}

fn finish_with_error(turn: &Arc<Turn>, transcript: &Transcript, bot: &str, message: String) {
    {
        let mut state = turn.state.lock().unwrap();
        state.done = true;
        state.error = Some(message.clone());
    }
    let _ = transcript.append(bot, "error", &message, Some(&turn.id), Vec::new());
    turn.publish(json!({"type": "error", "turn": turn.id, "message": message}));
    turn.finished.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_stamped_in_order_and_a_snapshot_is_what_a_late_subscriber_gets() {
        let turn = Turn::new("t1".into(), "aria".into());
        turn.publish(json!({"type": "update", "text": "a"}));
        turn.publish(json!({"type": "update", "text": "b"}));
        let (log, done) = turn.snapshot();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0]["n"], json!(1));
        assert_eq!(log[1]["n"], json!(2));
        assert!(!done);
    }

    #[test]
    fn the_event_log_is_bounded() {
        let turn = Turn::new("t2".into(), "aria".into());
        for i in 0..(EVENT_LOG_CAP + 25) {
            turn.publish(json!({"type": "update", "i": i}));
        }
        let (log, _) = turn.snapshot();
        assert_eq!(log.len(), EVENT_LOG_CAP);
        assert_eq!(log.last().unwrap()["i"], json!(EVENT_LOG_CAP + 24));
    }

    #[test]
    fn answering_a_request_twice_answers_once() {
        let turn = Turn::new("t3".into(), "aria".into());
        let (tx, mut rx) = oneshot::channel();
        {
            let mut state = turn.state.lock().unwrap();
            state.approvals.push(Approval {
                key: "k".into(),
                title: "write note.txt".into(),
                kind: "edit".into(),
                options: vec![("once".into(), "Allow once".into())],
                answered: None,
            });
            state.pending.insert("k".into(), tx);
        }
        assert_eq!(turn.answer("k", "once".into()), Some("once".into()));
        assert_eq!(rx.try_recv().ok(), Some("once".to_string()));
        assert_eq!(turn.answer("k", "never".into()), None);
        assert!(turn.approvals().is_empty(), "an answered request stops being offered");
    }
}
