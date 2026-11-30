//! One turn, running in the host, streamed to browsers.
//!
//! The web app does not speak the engine's JSON-RPC: a turn here is `harness::run_turn_with`, the same
//! code `duned harness run` uses. Requests from the harness — an ACP `session/request_permission`, or
//! the `ask_owner` tool — go through the same [`crate::harness::owner::OwnerHub`] the HTTP turn route
//! uses, so both surfaces ask the owner identically; this module only draws the hub's requests as a
//! form. Events are published to a broadcast channel and kept in a bounded per-turn log, so a page
//! that connects a moment after the send — or reloads halfway through — still sees the whole turn
//! from its start.
//!
//! One turn per bot at a time. Two prompts racing into one harness child is not a queue the child
//! understands; it is two interleaved sessions in one process. `POST /send` answers 409 while a turn
//! is live, which is a sentence the owner can act on.
//!
//! The approval wait is `owner::ask_timeout()` — one knob for both surfaces, so a browser tab and a
//! native app are never told different things about the same request.

use crate::harness::owner::{OwnerEvent, OwnerHub};
use crate::harness::{self, binding, Approver, CancelFlag};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

use super::store::Transcript;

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
    pub assistant: String,
    pub done: bool,
    pub error: Option<String>,
    pub stop_reason: Option<String>,
    /// The turn as the transcript will keep it: what was said, what was thought and what ran, in
    /// the order it happened. The Mac's transcript draws user, bot, reasoning and tool rows; this
    /// is the same four, recorded as they arrive rather than reconstructed afterwards.
    pub segments: Vec<Segment>,
}

/// One stretch of the turn that becomes one transcript row.
#[derive(Debug, Clone)]
pub struct Segment {
    /// `assistant`, `reasoning` or `tool`.
    pub role: String,
    pub text: String,
    pub status: Option<String>,
}

impl TurnState {
    /// Append text to the last segment when it is the same kind, otherwise start a new one. A tool
    /// call is always its own row; the answer either side of it is two rows, as it is on the Mac.
    fn push(&mut self, role: &str, text: &str, status: Option<String>) {
        if role != "tool" {
            if let Some(last) = self.segments.last_mut() {
                if last.role == role {
                    last.text.push_str(text);
                    return;
                }
            }
        }
        self.segments.push(Segment {
            role: role.to_string(),
            text: text.to_string(),
            status,
        });
    }

    /// A tool row is keyed by its call id: a `tool_call_update` for the same call rewrites the row
    /// rather than adding a second one, which is what the app's `ToolCard` does with a status flip.
    fn tool(&mut self, id: &str, title: &str, status: &str, output: Option<&str>) {
        let mapped = match status {
            "completed" | "done" | "success" => "done",
            "failed" | "error" => "failed",
            _ => "running",
        };
        let key = if id.is_empty() { title } else { id };
        let marker = format!("\u{1}{key}");
        if let Some(existing) = self
            .segments
            .iter_mut()
            .find(|s| s.role == "tool" && s.text.ends_with(&marker))
        {
            // The key rides invisibly at the end of the row's text; only this method writes it.
            // The title is whatever the call was announced as; a later update only moves the status.
            if existing.text.trim_end_matches(&marker).trim().is_empty() {
                existing.text = format!("{title}{marker}");
            }
            existing.status = Some(mapped.to_string());
            return;
        }
        let mut text = if title.is_empty() { "tool".to_string() } else { title.to_string() };
        if let Some(output) = output {
            text.push('\n');
            text.push_str(output);
        }
        text.push('\u{1}');
        text.push_str(key);
        self.segments.push(Segment {
            role: "tool".to_string(),
            text,
            status: Some(mapped.to_string()),
        });
    }
}

/// Strip the invisible call-id key a tool row carries, so the page never draws it.
pub fn tool_text(text: &str) -> &str {
    match text.find('\u{1}') {
        Some(cut) => &text[..cut],
        None => text,
    }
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
    /// The turn's owner channel: the same store the HTTP route uses. The sink below turns its
    /// requests into the `approval` event this page already draws, and the form's answer is routed
    /// back through `OwnerHub::answer` by the request's own id.
    pub hub: Arc<OwnerHub>,
    /// The one switch `harness::run_turn_with` watches. Pressing Stop in the browser sets it, and
    /// the turn loop answers the agent's own `session/cancel` rather than being killed.
    pub cancel: CancelFlag,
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
            hub: OwnerHub::new(),
            cancel: CancelFlag::default(),
        }
    }

    /// Ask the running turn to stop. Idempotent: the second press does nothing the first did not.
    pub fn cancel(&self) {
        self.cancel.trigger();
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.cancelled()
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
        {
            let state = self.state.lock().unwrap();
            // Only an option this request actually offered. A form post is a string from a browser,
            // and the request's own list is the only authority on what may be answered.
            if !state
                .approvals
                .iter()
                .find(|a| a.key == key)
                .map(|a| a.options.iter().any(|(id, _)| *id == option))
                .unwrap_or(false)
            {
                return None;
            }
        }
        // The shared store is the one owner of the waiter. `optionId` is what the form posted, so
        // the permission bridge can map it back to the agent's own option rather than guessing from
        // a choice token.
        if !self.hub.answer(
            key,
            json!({ "choice": option, "optionId": option }),
        ) {
            // Answered already, withdrawn after its timeout, or never this turn's: the form the
            // owner is looking at is stale, and a stale form must not look like consent.
            return None;
        }
        let mut state = self.state.lock().unwrap();
        if let Some(approval) = state.approvals.iter_mut().find(|a| a.key == key) {
            approval.answered = Some(option.clone());
        }
        Some(option)
    }

    /// The owner's typed answer (a `clarify` with no choices, or a `secret`/`vault.code`/`sudo`
    /// entry). The value is handed to the same hub as a button answer and is never published, never
    /// put in the turn's event log and never echoed by this page — the secure-entry rule the browser
    /// already keeps for credential cards.
    ///
    /// `false` means the same three stale outcomes as [`Turn::answer`].
    pub fn answer_text(&self, key: &str, value: String) -> bool {
        {
            let state = self.state.lock().unwrap();
            if !state.approvals.iter().any(|a| a.key == key) {
                return false;
            }
        }
        if !self.hub.answer(key, json!({ "answers": { "value": value } })) {
            return false;
        }
        let mut state = self.state.lock().unwrap();
        if let Some(approval) = state.approvals.iter_mut().find(|a| a.key == key) {
            approval.answered = Some("answered".to_string());
        }
        true
    }

    fn close_approval(&self, key: &str, outcome: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(approval) = state.approvals.iter_mut().find(|a| a.key == key) {
            if approval.answered.is_none() {
                approval.answered = Some(outcome.to_string());
            }
        }
    }
}

/// The card labels for a request's buttons. The agent's own options win (`acp_options`) because the
/// form posts their exact `optionId`; `ask_owner` cards carry `choices`, whose token is both the
/// button's value and — when it has no friendlier name — its label.
fn card_options(params: &Value) -> Vec<(String, String)> {
    if let Some(list) = params.get("acp_options").and_then(Value::as_array) {
        let pairs: Vec<(String, String)> = list
            .iter()
            .filter_map(|o| {
                Some((
                    o.get("optionId")?.as_str()?.to_string(),
                    o.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                ))
            })
            .collect();
        if !pairs.is_empty() {
            return pairs;
        }
    }
    params
        .get("choices")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(|token| (token.to_string(), choice_label(token).to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn choice_label(token: &str) -> &str {
    match token {
        "once" => "Allow once",
        "always" => "Always allow",
        "deny" => "Deny",
        other => other,
    }
}

/// Point a turn's owner hub at this page: every request becomes the `approval` event the UI already
/// draws, and a withdrawal becomes `approval_expired`. Holding only a `Weak<Turn>` keeps the hub's
/// sink from keeping the turn alive — the cycle the old oneshot map did not have.
fn attach_owner_ui(turn: &Arc<Turn>) {
    let weak = Arc::downgrade(turn);
    turn.hub.attach(Arc::new(move |event: &OwnerEvent| {
        let Some(turn) = weak.upgrade() else { return };
        match event {
            OwnerEvent::Request { id, method, params } => {
                let title = params
                    .get("prompt")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let options = card_options(params);
                {
                    let mut state = turn.state.lock().unwrap();
                    state.approvals.push(Approval {
                        key: id.clone(),
                        title: title.clone(),
                        kind: method.clone(),
                        options: options.clone(),
                        answered: None,
                    });
                }
                turn.publish(json!({
                    "type": "approval",
                    "key": id,
                    "title": title,
                    "kind": method,
                    "toolCallId": params.get("tool_call_id").cloned().unwrap_or(Value::Null),
                    "options": options.iter().map(|(id, name)| json!({"optionId": id, "name": name})).collect::<Vec<_>>(),
                }));
            }
            OwnerEvent::Cancelled { id, method, reason } => {
                turn.close_approval(id, "withdrawn");
                turn.publish(json!({
                    "type": "approval_expired",
                    "key": id,
                    "method": method,
                    "reason": reason,
                }));
            }
        }
    }));
}

/// [`Approver`] over the turn's owner hub: ACP `session/request_permission` goes down the same path
/// as `ask_owner`, so the browser and the HTTP route ask the owner in exactly the same way.
pub struct Approvals {
    hub: Arc<OwnerHub>,
}

impl Approver for Approvals {
    fn decide(
        &self,
        request: harness::acp::PermissionRequest,
    ) -> futures_util::future::BoxFuture<'static, Option<String>> {
        let hub = Arc::clone(&self.hub);
        Box::pin(async move { hub.ask_permission(&request).await })
    }
}

pub struct Registry {
    pub home: std::path::PathBuf,
    turns: Mutex<HashMap<String, Arc<Turn>>>,
    active: Mutex<HashMap<String, String>>,
    /// Prompts the reader sent while a turn was running. The Mac's busy policy is "steer,
    /// redirect or queue"; the harness turn route has no steer verb, so this path queues — and the
    /// page says so above the composer, which is the honest half of that promise.
    pending: Mutex<HashMap<String, VecDeque<String>>>,
    seq: AtomicU64,
}

/// How many queued messages one bot may hold. A browser tab cannot fill the daemon's heap.
pub const QUEUE_CAP: usize = 4;

impl Registry {
    pub fn new(home: std::path::PathBuf) -> Self {
        Self {
            home,
            turns: Mutex::new(HashMap::new()),
            active: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            seq: AtomicU64::new(1),
        }
    }

    /// Hold a message for the next turn. `Err` says the queue is full, in the sentence the page
    /// shows; `Ok(position)` is the message's place in the queue, one-based.
    pub fn queue(&self, bot: &str, prompt: &str) -> Result<usize, String> {
        let mut pending = self.pending.lock().unwrap();
        let queue = pending.entry(bot.to_string()).or_default();
        if queue.len() >= QUEUE_CAP {
            return Err(format!(
                "{bot} already has {QUEUE_CAP} messages waiting. Wait for one, or cancel the turn."
            ));
        }
        queue.push_back(prompt.to_string());
        Ok(queue.len())
    }

    /// What is waiting for this bot, oldest first — the strip above the composer.
    pub fn pending(&self, bot: &str) -> Vec<String> {
        self.pending
            .lock()
            .unwrap()
            .get(bot)
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn dequeue(&self, bot: &str) -> Option<String> {
        let mut pending = self.pending.lock().unwrap();
        let queue = pending.get_mut(bot)?;
        let next = queue.pop_front();
        if queue.is_empty() {
            pending.remove(bot);
        }
        next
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
        // Wired before the turn is spawned, so the harness's first request cannot race the sink.
        attach_owner_ui(&turn);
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
    let approver = Approvals { hub: Arc::clone(&turn.hub) };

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
                let text = event.get("text").and_then(Value::as_str);
                let thought = event.get("thought").and_then(Value::as_str);
                let raw = event.get("update");
                // The answer only. A `agent_thought_chunk` is the model thinking, and the page
                // reads it (if at all) from `message.thought`; it must not be appended here.
                if kind == harness::acp::SessionUpdate::ASSISTANT_TEXT {
                    if let Some(text) = text {
                        let mut state = turn.state.lock().unwrap();
                        state.assistant.push_str(text);
                        state.push("assistant", text, None);
                    }
                } else if kind == harness::acp::SessionUpdate::THOUGHT
                    || kind == harness::acp::SessionUpdate::THOUGHT_MESSAGE
                {
                    // Reasoning is its own row in the transcript, folded on the page: the same
                    // `sparkles` row the Mac keeps for a finished turn.
                    if let Some(thought) = thought {
                        turn.state.lock().unwrap().push("reasoning", thought, None);
                    }
                } else if kind == harness::acp::SessionUpdate::TOOL_CALL
                    || kind == harness::acp::SessionUpdate::TOOL_RESULT
                {
                    let update = raw.cloned().unwrap_or(Value::Null);
                    let id = update.get("toolCallId").and_then(Value::as_str).unwrap_or("");
                    let title = update.get("title").and_then(Value::as_str).unwrap_or("");
                    let status = update.get("status").and_then(Value::as_str).unwrap_or("");
                    let output = update
                        .get("content")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty());
                    turn.state.lock().unwrap().tool(id, title, status, output);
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
        &harness::TurnContext { cancel: turn.cancel.clone(), ..Default::default() },
        &mut emit,
        Some(&approver),
    )
    .await {
        Ok(outcome) => {
            record_segments(&turn, &transcript, &bot);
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
            // Whatever the agent did say before it failed is kept: a partial answer is still the
            // answer, and throwing it away would hide where the turn actually stopped.
            record_segments(&turn, &transcript, &bot);
            finish_with_error(&turn, &transcript, &bot, error.message);
        }
    }
    let mut active = registry.active.lock().unwrap();
    if active.get(&bot).map(String::as_str) == Some(turn.id.as_str()) {
        active.remove(&bot);
    }
    drop(active);
    // A message the reader sent while this turn ran waits here, and starts the moment the bot is
    // free. Nothing is dropped, and nothing is interleaved into a child that has gone.
    if let Some(next) = registry.dequeue(&bot) {
        if let Err(error) = registry.start(&bot, &next) {
            eprintln!("web: could not start the queued turn for {bot}: {error}");
        }
    }
}

/// Write what the turn actually produced, in the order it happened: reasoning, tool calls and the
/// answer. The answer keeps its own row even when it is empty — a turn that only ran tools is still
/// a turn that said something about what it did.
fn record_segments(turn: &Turn, transcript: &Transcript, bot: &str) {
    let segments = {
        let state = turn.state.lock().unwrap();
        state.segments.clone()
    };
    for segment in segments {
        if segment.text.trim().is_empty() {
            continue;
        }
        let text = if segment.role == "tool" {
            tool_text(&segment.text).to_string()
        } else {
            segment.text.clone()
        };
        if let Err(e) = transcript.append_full(
            bot,
            &segment.role,
            &text,
            Some(&turn.id),
            Vec::new(),
            segment.status.clone(),
        ) {
            eprintln!("web: could not record the {} row for {bot}: {e}", segment.role);
        }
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

    #[tokio::test]
    async fn the_form_answers_the_shared_request_store_once() {
        use std::time::Duration;
        let turn = Arc::new(Turn::new("t3".into(), "aria".into()));
        attach_owner_ui(&turn);

        // A real ask through the hub, exactly as `ask_owner` or a permission bridge would file it.
        let hub = Arc::clone(&turn.hub);
        let asked = tokio::spawn(async move { hub.ask("approval", "write note.txt", None, None).await });
        for _ in 0..200 {
            if !turn.approvals().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let approvals = turn.approvals();
        let (key, title, kind, options) = approvals.first().expect("the card the page draws").clone();
        assert_eq!(title, "write note.txt");
        assert_eq!(kind, "approval");
        assert_eq!(options, vec![("once".to_string(), "Allow once".to_string()), ("deny".to_string(), "Deny".to_string())]);

        // The form posts the option id; the answer reaches the waiting harness call.
        assert_eq!(turn.answer(&key, "once".into()), Some("once".into()));
        let result = asked.await.expect("task").expect("answered");
        assert_eq!(result["answer"]["choice"], "once");

        // A second post of the same form is the same stale card: refused, not answered again.
        assert_eq!(turn.answer(&key, "once".into()), None);
        assert!(turn.approvals().is_empty(), "an answered request stops being offered");
    }

    #[tokio::test]
    async fn a_typed_answer_reaches_the_hub_and_is_never_echoed() {
        use std::time::Duration;
        let turn = Arc::new(Turn::new("t4".into(), "aria".into()));
        attach_owner_ui(&turn);

        let hub = Arc::clone(&turn.hub);
        let asked = tokio::spawn(async move {
            hub.ask("secret", "the deploy needs the vault code", None, None).await
        });
        for _ in 0..200 {
            if !turn.approvals().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let (key, _, kind, options) = turn.approvals().first().expect("the card").clone();
        assert_eq!(kind, "secret");
        assert!(options.is_empty(), "a secret request offers no buttons: {options:?}");

        assert!(turn.answer_text(&key, "s3cr3t-BROWSER".into()));
        let result = asked.await.expect("task").expect("answered");
        assert!(result["handle"].as_str().unwrap_or_default().starts_with("srq-"), "{result}");
        assert!(!result.to_string().contains("s3cr3t-BROWSER"), "{result}");

        // Nothing the page can read carries what the owner typed.
        let (log, _) = turn.snapshot();
        assert!(!serde_json::to_string(&log).unwrap().contains("s3cr3t-BROWSER"), "the value is on the page");
        assert!(!turn.answer_text(&key, "again".into()), "a stale card is refused");
    }
}
