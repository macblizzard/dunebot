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
//! **The words go into the harness transcript, not into a file of this app's own.** `start` writes the
//! owner's row and opens the answer's row through `Store` — the same `harness_messages` rows
//! `GET /v1/bots/{bot}/messages` serves the Mac and iOS apps — before the child is spawned, so a
//! message sent in a browser is already a message the apps can page. The turn finishes that row with
//! the words it produced, or removes it when the turn said nothing at all. A failed turn stays a
//! **live event** (`error`), exactly as on the apps' path, which writes no row for a turn that did not
//! speak: an imported `error` row from the old browser log still draws as a failure rule.
//!
//! One turn per bot at a time. Two prompts racing into one harness child is not a queue the child
//! understands; it is two interleaved sessions in one process. `POST /send` answers 409 while a turn
//! is live, which is a sentence the owner can act on.
//!
//! The approval wait is `owner::ask_timeout()` — one knob for both surfaces, so a browser tab and a
//! native app are never told different things about the same request.

use crate::harness::owner::{OwnerEvent, OwnerHub};
use crate::harness::{self, binding, Approver};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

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
    /// The cancel switch the turn loop polls, and the live process handle a Stop signals. Both come
    /// from the same hub entry every other turn uses, so a browser turn and an app turn are one
    /// running turn and either Stop can end it.
    pub cancel: harness::CancelFlag,
    pub handle: harness::TurnHandle,
    /// The turn's owner channel: the same store the HTTP route uses. The sink below turns its
    /// requests into the `approval` event this page already draws, and the form's answer is routed
    /// back through `OwnerHub::answer` by the request's own id.
    pub hub: Arc<OwnerHub>,
}

impl Turn {
    fn new(id: String, bot: String, cancel: harness::CancelFlag, handle: harness::TurnHandle) -> Self {
        let (events, _) = broadcast::channel(512);
        Self {
            id,
            bot,
            events,
            state: Mutex::new(TurnState::default()),
            started: super::store::now(),
            finished: AtomicBool::new(false),
            cancel,
            handle,
            hub: OwnerHub::new(),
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
    /// The daemon's state, so a finished turn can record what it cost in the one store both turn
    /// pipelines write (`store::record_turn_usage`). The registry has no store of its own: two
    /// ledgers is exactly how the web's number and the app's would drift.
    pub app: Arc<crate::routes::AppState>,
    turns: Mutex<HashMap<String, Arc<Turn>>>,
    active: Mutex<HashMap<String, String>>,
    seq: AtomicU64,
}

impl Registry {
    pub fn new(app: Arc<crate::routes::AppState>, home: std::path::PathBuf) -> Self {
        Self {
            home,
            app,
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

    /// End the bot's live turn: the cancel flag, then the shared process-group ladder. `None`-like
    /// (a default report) when the bot is idle, which the route treats as a successful press.
    ///
    /// The flag is set **before** the handle is taken: a Stop that lands while the child is still
    /// opening has no pid to signal yet, but the runner sees the flag at `session/prompt` and ends
    /// without asking the model anything.
    pub async fn stop(&self, bot: &str) -> harness::StopReport {
        let turn = match self.active_turn(bot) {
            Some(turn) if !turn.finished.load(Ordering::SeqCst) => turn,
            _ => return harness::StopReport::default(),
        };
        turn.cancel.trigger();
        turn.publish(json!({
            "type": "cancel",
            "turn": turn.id,
            "bot": bot,
            "reason": "requested",
        }));
        // The same window the HTTP route covers: between "turn registered" and "child spawned"
        // there is no pid to signal yet, but the flag already makes the runner end the turn at
        // `session/prompt`. Waiting briefly for the pid means the usual press kills it now rather
        // than leaving a just-spawned child to finish the boot.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        while !turn.handle.attached() && !turn.finished.load(Ordering::SeqCst) {
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        turn.handle.stop(harness::CANCEL_GRACE).await
    }

    /// Start a turn. Refused with a sentence while the bot is already mid-turn.
    ///
    /// The owner's row and the answer's row are written **here**, before the child is spawned and
    /// before this call returns, so the redirect that follows this send renders the message it just
    /// accepted — and so does every other client of the same bot. `attached` names the shelf files the
    /// composer had ticked; they are recorded beside the new row id, which is the one thing about an
    /// attachment the shared transcript has no column for.
    pub fn start(
        self: &Arc<Self>,
        bot: &str,
        prompt: &str,
        attached: &[String],
    ) -> Result<Arc<Turn>, String> {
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
        // The conversation the bot is having now: the transcript id the apps see, fixed here so a
        // reset or an archive mid-turn cannot move the rows this turn is about to open.
        let conversation = self.app.store.conversation_ensure(bot).id;
        // Register in the shared hub before anything is written or spawned. A `None` means another
        // surface (an app, a routine) is already answering this bot; refusing here is the same
        // one-turn-per-bot rule those routes enforce, stated in the browser's own words.
        let Some((cancel, handle)) =
            crate::harness_turn::claim_web(bot, &id, &conversation)
        else {
            return Err(format!(
                "{bot} is already answering a turn — wait for it, or press Stop"
            ));
        };
        let user_row = self.app.store.append_harness_message_to(
            bot,
            &conversation,
            &conversation,
            &id,
            "user",
            prompt,
        );
        // Opened empty so its id is known while the words are still streaming, exactly as the app's
        // turn pipeline does: the turn finishes it, and a turn that says nothing removes it.
        let answer_row = self.app.store.append_harness_message_to(
            bot,
            &conversation,
            &conversation,
            &id,
            "assistant",
            "",
        );
        if !attached.is_empty() {
            super::store::Shelf::in_home(&self.home).mark(bot, user_row, attached);
        }

        let turn = Arc::new(Turn::new(id.clone(), bot.to_string(), cancel, handle));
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
            run(registry, turn_for_task, bot_for_task, prompt, conversation, answer_row).await;
        });
        Ok(turn)
    }
}

async fn run(
    registry: Arc<Registry>,
    turn: Arc<Turn>,
    bot: String,
    prompt: String,
    conversation: String,
    answer_row: i64,
) {
    let bound = match binding::load(&registry.home, &bot) {
        Ok(bound) => bound,
        Err(error) => {
            finish_with_error(&turn, &registry, &bot, answer_row, "", error.message);
            crate::harness_turn::release_slot(&bot);
            // A turn that ended before it had a child is still a turn end: the app stream must
            // say so, exactly as a harness-run turn does.
            crate::harness_turn::publish_turn_idle(&bot, &turn.id);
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
                // The answer only. A `agent_thought_chunk` is the model thinking, and the page
                // reads it (if at all) from `message.thought`; it must not be appended here.
                if kind == harness::acp::SessionUpdate::ASSISTANT_TEXT {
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
    // does not hand this slice one. The turn context is the default apart from the host's saved
    // approval policy — one turn, one session, no resume id, no cancel switch — and the approver
    // is the browser: a permission request becomes the form below instead of a policy choice
    // nobody saw.
    let ctx = harness::TurnContext {
        auto_approve: crate::bridge_routes::auto_approve(&registry.app.store),
        // The browser turn carries the same two things every other turn does: the switch the loop
        // polls, and the live-child handle a Stop signals — plus the host's reasoning switch.
        cancel: turn.cancel.clone(),
        handle: turn.handle.clone(),
        reasoning_off: crate::bridge_routes::reasoning_disabled(&registry.app.store),
        ..harness::TurnContext::default()
    };
    match harness::run_turn_with(
        &bound,
        &prompt,
        &[],
        &registry.home.join("engine"),
        &ctx,
        &mut emit,
        Some(&approver),
    )
    .await {
        Ok(outcome) => {
            let text = {
                let state = turn.state.lock().unwrap();
                state.assistant.clone()
            };
            finish_answer(&registry, &bot, answer_row, &text);
            {
                let mut state = turn.state.lock().unwrap();
                state.done = true;
                state.stop_reason = Some(outcome.stop_reason.clone());
            }
            // What the turn cost, when the driver said: recorded once against the conversation the
            // turn spoke in — the id `GET /v1/bots/{bot}/messages` reports as `session_id`, so the
            // page's counter and an app's counter read one row — and on the terminal frame so the
            // counter moves without waiting for it.
            let usage = match outcome.usage {
                Some(usage) => {
                    registry.app.store.record_turn_usage(
                        &bot,
                        &conversation,
                        &turn.id,
                        bound.binding.model.as_deref(),
                        usage.input_tokens as i64,
                        usage.output_tokens as i64,
                        usage.total_tokens as i64,
                        usage.cost_usd,
                        "acp",
                    );
                    let totals = registry.app.store.usage_for_conversation(&conversation);
                    // The gauge the page's counter prints, on the same frame the totals ride: the
                    // request in flight, over the window it is sent into. The engine's own
                    // `usage_update` when it sent one, else the prompt's `input_tokens` alone —
                    // never `input + output`, which is spend and not occupancy. `context_window`
                    // is the fallback denominator, `null` when the driver states none.
                    let window = crate::model_catalogue::context_window(
                        &registry.home,
                        bound.driver.id,
                        bound.binding.model.as_deref(),
                    );
                    let (context_used, context_max) =
                        crate::harness::context_gauge(Some(&usage), outcome.context, window);
                    json!({
                        "input_tokens": usage.input_tokens,
                        "output_tokens": usage.output_tokens,
                        "total_tokens": usage.total_tokens,
                        "cost_usd": usage.cost_usd,
                        "model": bound.binding.model,
                        "session_total_tokens": totals.total_tokens,
                        "session_turns": totals.turns,
                        // The engine's own field names, so one decoder reads both hosts.
                        "context_used": context_used,
                        "context_max": context_max,
                    })
                }
                None => Value::Null,
            };
            turn.publish(json!({
                "type": "turn_done",
                "turn": turn.id,
                "bot": bot,
                "stopReason": outcome.stop_reason,
                "updates": outcome.updates,
                "permissionRequests": outcome.permission_requests,
                "usage": usage,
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
            finish_with_error(&turn, &registry, &bot, answer_row, &text, error.message);
        }
    }
    let mut active = registry.active.lock().unwrap();
    if active.get(&bot).map(String::as_str) == Some(turn.id.as_str()) {
        active.remove(&bot);
    }
    drop(active);
    // Hand the shared slot back only now: nobody else could have claimed it while this turn held
    // it, and a Stop after this point answers "nothing running" instead of signalling a parked child.
    crate::harness_turn::release_slot(&bot);
    // Every ending, success or failure: the app stream's closing frame. Released before it is
    // published, so a client that reads `turn.idle` and asks `GET …/turn` in the same breath is
    // told the truth (the slot is already free). A browser turn used to end silently here, which
    // left the other surfaces' turn state to a poll.
    crate::harness_turn::publish_turn_idle(&bot, &turn.id);
}

/// The answer's row, finished or removed. An assistant row is opened empty when the turn starts so
/// its id rides every delta; a turn that said nothing — a cancel before the first word, a dead child —
/// must not leave a blank bubble in the transcript every client then reads.
fn finish_answer(registry: &Registry, bot: &str, row: i64, text: &str) {
    if text.trim().is_empty() {
        registry.app.store.remove_harness_message(bot, row);
    } else {
        registry.app.store.finish_harness_message(bot, row, text);
    }
}

/// The turn failed. The owner's row is in the transcript already — the ask is a real message even when
/// nothing answered it — and the answer's row keeps whatever it managed to say. The failure itself is
/// the `error` event, not a row: `harness_messages` holds the words that were said, and the apps' turn
/// path writes no row for a turn that did not speak either.
fn finish_with_error(
    turn: &Arc<Turn>,
    registry: &Registry,
    bot: &str,
    answer_row: i64,
    said: &str,
    message: String,
) {
    finish_answer(registry, bot, answer_row, said);
    {
        let mut state = turn.state.lock().unwrap();
        state.done = true;
        state.error = Some(message.clone());
    }
    turn.publish(json!({"type": "error", "turn": turn.id, "message": message}));
    turn.finished.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_stamped_in_order_and_a_snapshot_is_what_a_late_subscriber_gets() {
        let turn = Turn::new("t1".into(), "aria".into(), Default::default(), Default::default());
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
        let turn = Turn::new("t2".into(), "aria".into(), Default::default(), Default::default());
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
        let turn = Arc::new(Turn::new("t3".into(), "aria".into(), Default::default(), Default::default()));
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
        let turn = Arc::new(Turn::new("t4".into(), "aria".into(), Default::default(), Default::default()));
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
