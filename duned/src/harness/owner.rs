//! Asking the owner: one question from a harness, one app-visible request, one answer back.
//!
//! A harness turn now has a tool that can *stop*: `ask_owner` blocks the agent's call while the
//! owner's device renders the same card it always rendered for engine turns, and the answer — or the
//! lack of one — travels back to the waiting call. Everything here rides contracts that already
//! exist; nothing was invented for this module:
//!
//! * The **method names** are [`SERVER_REQUEST_METHODS`] — `approval`,
//!   `clarify`, `sudo`, `secret`, `vault.code`, `terminal.read`. Those are the names both apps' UIs
//!   switch on (`GatewayClientActor.answerableServerRequests`, `ServerRequestPresentation`), and a
//!   seventh name here would be a card no app knows how to draw.
//! * The **request id** is `srq-<12 hex>`, the id format the engine's own server requests use
//!   (`fixtures/NOTES.md` §6).
//! * The **params vocabulary** is the one the cards read: `prompt`/`command` for the headline,
//!   `detail`/`reason` for the body, `choices` for the buttons. The apps render exactly what they
//!   receive, and fall back to the raw JSON when a field is missing — so passing the harness's
//!   arguments through untouched is the faithful bridge, not a paraphrase.
//! * The **answer shapes** are the ones the apps send: `{"choice": <token>}` for approvals
//!   (`AppModel.respond`) and `{"answers": {field: value}}` for a typed answer
//!   (`AppModel.answers`). A choice this module never offered is not a denial either: it is an
//!   unknown shape, and unknown shapes are refused rather than read as consent.
//! * The **withdrawal** is `request.cancel` with `{id, method, reason}` — the event the apps
//!   already treat as "the request is gone; a withdrawal is not consent and not refusal".
//!
//! ## The secret rule
//!
//! For `secret`, `vault.code` and `sudo`, the *result the harness reads* is `{ok:true}` plus a
//! one-time handle. The owner's answer is parsed, stored in this turn's grant table, and never
//! written to the result: a tool result is text a model reads, and a value that reaches the model
//! has reached the transcript. [`OwnerGrant`]'s `Debug` redacts its values, so even a log line that
//! prints a grant cannot leak what the owner typed. The harness spends a grant with the
//! `use_secret` tool, which runs one `argv` with the value in the child's environment — the only
//! place a harness can genuinely *use* a value without reading it back.
//!
//! ## Waiting, timing out, queueing
//!
//! `ask` parks its caller on a `oneshot` filed under the request id. An answer that arrives is
//! routed to that exact waiter; a second `ask` from the same turn is parked beside the first
//! (bounded by [`MAX_PENDING_ASKS`], beyond which the tool fails instead of deadlocking); a request
//! nobody answers is withdrawn after [`ask_timeout()`] and the harness reads a refusal. The
//! withdrawal is logged without its payload — a prompt that timed out is not a prompt that must be
//! quoted forever.


/// The server requests an app can answer, in one list: a kind here is a card every client knows how
/// to draw, and a seventh name would be one it does not. The MCP `ask_owner` tool offers exactly
/// these, and the apps' switch is the other half of this contract.
pub const SERVER_REQUEST_METHODS: [&str; 6] = [
    "approval",
    "clarify",
    "sudo",
    "secret",
    "vault.code",
    "terminal.read",
];

use crate::harness::acp::PermissionRequest;
use rand::RngCore;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

/// How long one ask may wait for the owner. `DUNE_HARNESS_ASK_TIMEOUT` (seconds) overrides it, the
/// way `DUNE_HARNESS_TURN_TIMEOUT` overrides the turn's own clock. The engine gives clarify a 300 s
/// budget; five minutes is also the right ceiling here, because a turn that blocks the agent for an
/// hour on an unanswered card is a hung turn wearing a timeout's clothes.
pub const DEFAULT_ASK_TIMEOUT: Duration = Duration::from_secs(300);
pub const MAX_ASK_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// How many asks may be parked at once. The apps draw one card each; a model that floods eight
/// questions in a row is answered by eight cards, and a ninth is refused *now* rather than parked
/// behind an owner who may never appear.
pub const MAX_PENDING_ASKS: usize = 8;

/// Bounds on what a harness may put on the owner's screen: the prompt is the card's headline and
/// the detail its body, and neither should be a data dump.
pub const MAX_PROMPT_BYTES: usize = 4096;
pub const MAX_DETAIL_BYTES: usize = 8192;
pub const MAX_OPTIONS: usize = 8;

/// The `secret` family: the kinds whose answer may contain a value the harness must never read.
pub const SECRET_KINDS: &[&str] = &["secret", "vault.code", "sudo"];

/// The env var `use_secret` puts the granted value into, for the one `argv` it runs.
pub const SECRET_ENV: &str = "DUNE_OWNER_SECRET";

/// Read the ask timeout through one function, so the env override cannot make a request wait
/// forever (or for zero seconds, which would deny every request).
pub fn ask_timeout() -> Duration {
    std::env::var("DUNE_HARNESS_ASK_TIMEOUT")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|s| *s > 0)
        .map(Duration::from_secs)
        .unwrap_or(DEFAULT_ASK_TIMEOUT)
        .min(MAX_ASK_TIMEOUT)
}

pub fn is_secret_kind(kind: &str) -> bool {
    SECRET_KINDS.contains(&kind)
}

/// Whether `kind` is one of the methods the apps already answer. The tool's contract is the app
/// contract: a kind outside this list would be a card no client can render.
pub fn is_known_kind(kind: &str) -> bool {
    SERVER_REQUEST_METHODS.contains(&kind)
}

// ---------------------------------------------------------------------------------------------
// The sink: what a UI layer attaches to see (and answer) owner requests
// ---------------------------------------------------------------------------------------------

/// Everything that must cross to the app side. The turn installs the sink that forwards these to
/// its event stream; a socket layer writes the same two frames the relay writes for engine turns.
#[derive(Debug, Clone, PartialEq)]
pub enum OwnerEvent {
    /// A JSON-RPC request frame minus `jsonrpc`: `id`, `method`, `params` — the exact frame a
    /// client answers.
    Request { id: String, method: String, params: Value },
    /// `request.cancel` with the payload the apps already read: a withdrawal, which is neither
    /// consent nor refusal.
    Cancelled { id: String, method: String, reason: String },
}

/// The app side of one turn. `None` means nobody is listening: a headless run.
pub type OwnerSink = Arc<dyn Fn(&OwnerEvent) + Send + Sync>;

impl OwnerEvent {
    /// The frame an app already knows how to answer, built in one place so no surface can drift:
    /// a JSON-RPC request (`jsonrpc:"2.0"`, `id` in the engine's `srq-…` shape, `method` = the card
    /// kind, `params` = what the card renders), exactly what the relay forwards for an engine turn.
    /// A withdrawal is `request.cancel`, which the apps treat as "gone", never as consent.
    pub fn frame(&self) -> Value {
        match self {
            Self::Request { id, method, params } => json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params,
            }),
            Self::Cancelled { id, method, reason } => json!({
                "id": id,
                "method": method,
                "reason": reason,
            }),
        }
    }
}

/// [`crate::harness::Approver`] over an [`OwnerHub`]: the ACP `session/request_permission` path and
/// the `ask_owner` tool then share one store, one card vocabulary and one set of answers. An
/// unattached hub keeps the headless behaviour (the narrowest allow) rather than waiting for an
/// owner who will never come.
pub struct OwnerApprover(pub Arc<OwnerHub>);

impl crate::harness::Approver for OwnerApprover {
    fn decide(
        &self,
        request: PermissionRequest,
    ) -> futures_util::future::BoxFuture<'static, Option<String>> {
        let hub = Arc::clone(&self.0);
        Box::pin(async move {
            if !hub.is_attached() {
                return request.default_option().map(|o| o.option_id.clone());
            }
            hub.ask_permission(&request).await
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Grants: what the owner typed, kept where the harness cannot read it
// ---------------------------------------------------------------------------------------------

/// One answered secret-kind request. `values` are the owner's entries; the harness only ever holds
/// the [`OwnerHub::take_grant`] handle to it, and the handle is spent once.
#[derive(Clone, Default)]
pub struct OwnerGrant {
    pub kind: String,
    /// The approval-shaped part of the answer (`"once"`, `"deny"`, …), if the owner sent one.
    pub choice: Option<String>,
    /// Field → value. Never printed; `Debug` proves that.
    pub values: HashMap<String, String>,
}

impl fmt::Debug for OwnerGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names = self.values.keys().cloned().collect::<Vec<_>>();
        names.sort();
        f.debug_struct("OwnerGrant")
            .field("kind", &self.kind)
            .field("choice", &self.choice)
            .field("values", &names)
            .finish()
    }
}

impl OwnerGrant {
    /// The value to hand to a child's environment. Named fields first, because a card that asked
    /// for a password and an API key must not hand the harness the password when it asked for the
    /// key's slot; then any entry, because an app that sent one value under a name we do not know
    /// still answered the question that was asked.
    pub fn selected_value(&self) -> Option<String> {
        for preferred in ["value", "password", "secret", "token", "code", "api_key", "response"] {
            if let Some(v) = self.values.get(preferred) {
                return Some(v.clone());
            }
        }
        self.values.values().next().cloned()
    }
}

// ---------------------------------------------------------------------------------------------
// The hub
// ---------------------------------------------------------------------------------------------

/// Why a waiting ask stopped waiting without an answer.
#[derive(Debug, Clone)]
pub enum AskFail {
    NoOwner,
    TooMany,
    Timeout(Duration),
    Withdrawn,
}

impl AskFail {
    /// The one sentence the harness (the model) reads. It names the situation, never the request.
    pub fn message(&self) -> String {
        match self {
            Self::NoOwner => "no owner is attached to this turn, so nobody can answer this request; ask again once one is".to_string(),
            Self::TooMany => "there are already unanswered owner requests for this turn; wait for one to be answered before asking again".to_string(),
            Self::Timeout(wait) => format!(
                "the owner did not answer within {}s; the request was withdrawn and this call failed",
                wait.as_secs()
            ),
            Self::Withdrawn => "the request was withdrawn before an answer arrived".to_string(),
        }
    }
}

struct PendingAsk {
    tx: oneshot::Sender<Result<Value, AskFail>>,
}

#[derive(Default)]
struct Inner {
    sink: Option<OwnerSink>,
    pending: HashMap<String, PendingAsk>,
    order: VecDeque<String>,
    grants: HashMap<String, OwnerGrant>,
}

/// One turn's owner channel. Created per turn, handed to the MCP host and the permission bridge.
pub struct OwnerHub {
    inner: Mutex<Inner>,
}

impl OwnerHub {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { inner: Mutex::new(Inner::default()) })
    }

    /// Attach the app side. Only a turn with a sink can ask: without one, asking would either hang
    /// or be answered by nobody, and both are worse than an immediate refusal.
    pub fn attach(&self, sink: OwnerSink) {
        self.inner.lock().unwrap().sink = Some(sink);
    }

    /// Detach — the turn is ending and must not leave a way to surface requests afterwards.
    pub fn detach(&self) {
        self.inner.lock().unwrap().sink = None;
    }

    pub fn is_attached(&self) -> bool {
        self.inner.lock().unwrap().sink.is_some()
    }

    fn emit(&self, event: &OwnerEvent) {
        // Clone the sink out before calling it: the sink may *answer* synchronously, and answer()
        // takes this same lock. Calling it under the lock is the deadlock "a second request queues
        // rather than deadlocks" exists to prevent.
        let sink = self.inner.lock().unwrap().sink.clone();
        if let Some(sink) = sink {
            sink(event);
        }
    }

    /// Ask the owner. `params` is exactly what the card renders; the caller has validated it.
    async fn ask_raw(
        self: &Arc<Self>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AskFail> {
        let (id, rx) = {
            let mut inner = self.inner.lock().unwrap();
            if inner.sink.is_none() {
                return Err(AskFail::NoOwner);
            }
            if inner.pending.len() >= MAX_PENDING_ASKS {
                return Err(AskFail::TooMany);
            }
            let id = mint_request_id();
            let (tx, rx) = oneshot::channel();
            // Filed before it is emitted: there is no window in which an answer arrives for an id
            // the hub has not parked a waiter for.
            inner.pending.insert(id.clone(), PendingAsk { tx });
            inner.order.push_back(id.clone());
            (id, rx)
        };

        self.emit(&OwnerEvent::Request { id: id.clone(), method: method.to_string(), params });
        let answer = tokio::time::timeout(timeout, rx).await;

        // Every exit removes the entry first: the app's card and the hub's state agree, and a late
        // answer is refused instead of handed to a waiter that has already given up.
        self.inner.lock().unwrap().pending.remove(&id);

        match answer {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(fail))) => Err(fail),
            // The app side withdrew the ask (`request.cancel`): say that, not a timeout.
            Ok(Err(_recv)) => {
                let reason = "cancelled".to_string();
                eprintln!("harness: owner request {id} ({method}) not answered: {reason}");
                self.emit(&OwnerEvent::Cancelled { id, method: method.to_string(), reason });
                Err(AskFail::Withdrawn)
            }
            Err(_) => {
                let reason = format!("timed out after {}s without an answer", timeout.as_secs());
                // Logged without the payload: the timeout is the fact worth keeping.
                eprintln!("harness: owner request {id} ({method}) not answered: {reason}");
                self.emit(&OwnerEvent::Cancelled { id, method: method.to_string(), reason });
                Err(AskFail::Timeout(timeout))
            }
        }
    }

    /// The `ask_owner` tool's answer. `Ok` carries the result JSON the harness reads; a `deny` is a
    /// *successful round trip* with `denied: true`, not an error, because the owner answered.
    pub async fn ask(
        self: &Arc<Self>,
        kind: &str,
        prompt: &str,
        options: Option<Value>,
        detail: Option<&str>,
    ) -> Result<Value, String> {
        let params = build_request_params(kind, prompt, options, detail)?;
        let timeout = ask_timeout();
        let answer = match self.ask_raw(kind, params, timeout).await {
            Ok(answer) => answer,
            Err(fail) => return Err(fail.message()),
        };
        if is_secret_kind(kind) {
            return self.secret_result(kind, &answer);
        }
        // Non-secret kinds hand the whole answer over: a clarify's text is the point of asking. A
        // `deny` is still a delivered answer — `ok: false` with `denied: true`, so the harness can
        // read "the owner said no" without parsing the answer shape.
        let denied = answer.get("choice").and_then(Value::as_str) == Some("deny");
        Ok(json!({
            "ok": !denied,
            "kind": kind,
            "denied": denied,
            "answer": answer,
        }))
    }

    /// File one grant under a fresh handle and hand only the handle back.
    fn file_grant(self: &Arc<Self>, grant: OwnerGrant) -> String {
        let handle = mint_request_id();
        self.inner.lock().unwrap().grants.insert(handle.clone(), grant);
        handle
    }

    /// The answer a secret-kind request becomes. The grant is filed here, inside the hub; the
    /// harness sees only `{"ok":true,"handle":…}` — the value never rides a tool result.
    fn secret_result(self: &Arc<Self>, kind: &str, answer: &Value) -> Result<Value, String> {
        let grant = grant_from_answer(kind, answer);
        if grant.values.is_empty() {
            if grant.choice.as_deref() == Some("deny") {
                // The owner pressed Deny: the round trip worked, the answer is "no", and no value
                // moved. No grant is filed.
                return Ok(json!({ "ok": false, "kind": kind, "denied": true }));
            }
            if grant.choice.is_none() {
                // An unknown shape answered nothing. Treat it as "not answered" rather than as
                // consent: an app that cannot render this card answers `-32601`, and that refusal
                // never reaches here as a fake value.
                return Err("the owner's answer did not contain the value the request asked for; nothing was granted".to_string());
            }
            // An approval-shaped answer (a `choice`, no value) is still usable: `use_secret`
            // reports the owner's choice, so a harness can spend an "allowed once".
            let choice = grant.choice.clone();
            let handle = self.file_grant(grant);
            return Ok(json!({ "ok": true, "kind": kind, "handle": handle, "choice": choice }));
        }
        let handle = self.file_grant(grant);
        Ok(json!({ "ok": true, "kind": kind, "handle": handle }))
    }

    /// Route one app answer to the waiting ask. `false` means the id is unknown, ended, or was
    /// already answered — the app's card is stale and it should learn so.
    pub fn answer(&self, id: &str, result: Value) -> bool {
        let Some(ask) = self.inner.lock().unwrap().pending.remove(id) else {
            return false;
        };
        ask.tx.send(Ok(result)).is_ok()
    }

    /// Withdraw one ask from the app side, the way `request.cancel` works on the relay. The
    /// harness reads a refusal; the owner said nothing. `_reason` is deliberately not echoed back
    /// to the harness — the refusal names the situation, not what a client typed.
    pub fn cancel(&self, id: &str, _reason: &str) -> bool {
        let Some(ask) = self.inner.lock().unwrap().pending.remove(id) else {
            return false;
        };
        ask.tx.send(Err(AskFail::Withdrawn)).is_ok()
    }

    /// Spend a one-time handle. Second use is refused — the grant is consumed, not copied.
    pub fn take_grant(&self, handle: &str) -> Option<OwnerGrant> {
        self.inner.lock().unwrap().grants.remove(handle)
    }

    /// How many grants are still unspent. Test seam, kept public because "is anything still
    /// holding an owner's value" is exactly the question a leak report asks.
    pub fn unspent_grants(&self) -> usize {
        self.inner.lock().unwrap().grants.len()
    }

    /// Bridge one inbound ACP `session/request_permission` into the same app-visible request, and
    /// map the owner's answer back to the ACP option id. `None` means "answer the agent with
    /// `cancelled`" — an unanswered or withdrawn permission is not a deny.
    pub async fn ask_permission(
        self: &Arc<Self>,
        request: &PermissionRequest,
    ) -> Option<String> {
        let choices = permission_choices(request);
        let params = json!({
            "prompt": request.tool_call.title,
            "command": request.tool_call.title,
            "kind": request.tool_call.kind,
            "tool": request.tool_call.title,
            "tool_call_id": request.tool_call.tool_call_id,
            "choices": choices,
            // The agent's own buttons, so a surface that renders forms (the browser) posts the exact
            // optionId instead of translating a choice token back into one.
            "acp_options": request
                .options
                .iter()
                .map(|o| json!({"optionId": o.option_id, "name": o.name, "kind": o.kind}))
                .collect::<Vec<_>>(),
            "allow_once": choices.contains(&"once".to_string()),
            "allow_permanent": choices.contains(&"always".to_string()),
        });
        let timeout = ask_timeout();
        let answer = self.ask_raw("approval", params, timeout).await.ok()?;
        map_choice_to_option(request, &answer)
    }
}

/// `srq-<12 hex>` — the engine's own id shape, so the apps cannot tell this request apart from one
/// the engine sent.
fn mint_request_id() -> String {
    let mut bytes = [0u8; 6];
    rand::thread_rng().fill_bytes(&mut bytes);
    format!("srq-{}", hex(&bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The card's params, built from the harness's arguments. Field names are the apps' reading order
/// (`PendingRequestPresentation` / `ServerRequestPresentation`): `prompt` first, `detail` as the
/// body, `choices` for the buttons.
fn build_request_params(
    kind: &str,
    prompt: &str,
    options: Option<Value>,
    detail: Option<&str>,
) -> Result<Value, String> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err("`prompt` is required: a card with no question would ask the owner nothing".to_string());
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err(format!("`prompt` is longer than {MAX_PROMPT_BYTES} bytes"));
    }
    let mut params = json!({
        "prompt": prompt,
        "command": prompt,
    });
    if let Some(detail) = detail.map(str::trim).filter(|d| !d.is_empty()) {
        if detail.len() > MAX_DETAIL_BYTES {
            return Err(format!("`detail` is longer than {MAX_DETAIL_BYTES} bytes"));
        }
        params["detail"] = json!(detail);
        params["reason"] = json!(detail);
    }
    if let Some(options) = options {
        let list = options.as_array().ok_or_else(|| {
            "`options` must be an array of strings (or {value,label} objects)".to_string()
        })?;
        if list.len() > MAX_OPTIONS {
            return Err(format!("`options` has more than {MAX_OPTIONS} entries"));
        }
        // The apps read `choices` for buttons and draw one per entry; `options` is what the tool
        // called it, `choices` is what the card reads. Both carry the same array.
        params["choices"] = json!(list);
        params["options"] = json!(list);
        if !list.is_empty() {
            params["allow_once"] = json!(list.iter().any(|o| o.as_str() == Some("once")));
            params["allow_permanent"] = json!(list.iter().any(|o| o.as_str() == Some("always")));
        }
    } else if kind == "approval" || kind == "sudo" || kind == "terminal.read" {
        // The narrowest honest default for an approval-shaped card: once, or deny. The apps refuse
        // to invent an "Always" the host did not offer (`test_approvals_and_sheets.py`), so the
        // host must not offer one it cannot honour — a harness grant is per-turn by construction.
        params["choices"] = json!(["once", "deny"]);
        params["options"] = json!(["once", "deny"]);
        params["allow_once"] = json!(true);
        params["allow_permanent"] = json!(false);
    }
    Ok(params)
}

/// Whatever the owner's client sent, read tolerantly: `{"choice": …}` for approvals,
/// `{"answers": {field: value}}` for typed entries, and the bare single-value shapes some clients
/// send for a one-field secret.
fn grant_from_answer(kind: &str, answer: &Value) -> OwnerGrant {
    let mut grant = OwnerGrant { kind: kind.to_string(), ..Default::default() };
    if let Some(choice) = answer.get("choice").and_then(Value::as_str) {
        grant.choice = Some(choice.to_string());
    }
    if let Some(Value::Object(entries)) = answer.get("answers") {
        for (field, value) in entries {
            if let Some(text) = value.as_str() {
                grant.values.insert(field.clone(), text.to_string());
            }
        }
    }
    for key in ["value", "password", "secret", "token", "code", "api_key"] {
        if let Some(text) = answer.get(key).and_then(Value::as_str) {
            grant.values.insert(key.to_string(), text.to_string());
        }
    }
    grant
}

/// The choices an approval card gets for one ACP permission request, in the engine's vocabulary
/// and order. ACP's `session` scope does not exist for a harness grant (every turn is a new
/// session), so `allow_always` is offered as `always` only when the agent itself offered it — and
/// `always` still maps back to exactly the option the agent named.
fn permission_choices(request: &PermissionRequest) -> Vec<String> {
    let mut choices = Vec::new();
    if request.options.iter().any(|o| o.kind == "allow_once") {
        choices.push("once".to_string());
    }
    if request.options.iter().any(|o| o.kind == "allow_always") {
        choices.push("always".to_string());
    }
    if request.options.iter().any(|o| o.kind.starts_with("reject")) {
        choices.push("deny".to_string());
    }
    choices
}

/// The owner's answer becomes the ACP option the agent offered. An unrecognised choice is a refusal
/// to allow, never an allow: the client must not widen the agent's permissions by guessing.
///
/// `optionId` wins when the app sent one: the browser's approval form posts the exact `optionId` it
/// rendered, and matching it byte for byte is the only mapping that cannot silently pick a different
/// permission than the button the owner pressed. The choice tokens (`once`/`always`/`deny`) are the
/// native apps' vocabulary, mapped onto the agent's `kind`s.
fn map_choice_to_option(request: &PermissionRequest, answer: &Value) -> Option<String> {
    if let Some(option_id) = answer.get("optionId").and_then(Value::as_str) {
        if let Some(option) = request.options.iter().find(|o| o.option_id == option_id) {
            return Some(option.option_id.clone());
        }
        // An option id this request never offered is not an answer to this request.
        return request
            .options
            .iter()
            .find(|o| o.kind.starts_with("reject"))
            .map(|o| o.option_id.clone());
    }
    let choice = answer.get("choice").and_then(Value::as_str).unwrap_or("deny");
    match choice {
        "once" | "session" => request
            .options
            .iter()
            .find(|o| o.kind == "allow_once")
            .or_else(|| request.options.iter().find(|o| o.allows()))
            .map(|o| o.option_id.clone()),
        "always" => request
            .options
            .iter()
            .find(|o| o.kind == "allow_always")
            .or_else(|| request.options.iter().find(|o| o.allows()))
            .map(|o| o.option_id.clone()),
        // `deny` and anything the hub did not offer: the narrowest refusal the agent offered.
        _ => request
            .options
            .iter()
            .find(|o| o.kind.starts_with("reject"))
            .map(|o| o.option_id.clone()),
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::acp::{PermissionOption, ToolCallRef};
    use std::time::{Duration, Instant};

    /// A sink that answers the moment a card is on screen — the shape of an app with a decisive
    /// owner. Capturing the hub is safe: `answer` does not call back into the sink.
    fn answer_only(hub: Arc<OwnerHub>, answer: Value) -> OwnerSink {
        Arc::new(move |event| {
            if let OwnerEvent::Request { id, .. } = event {
                hub.answer(id, answer.clone());
            }
        })
    }

    /// A sink that only records what would have crossed to the app.
    fn record() -> (OwnerSink, Arc<Mutex<Vec<OwnerEvent>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = Arc::clone(&events);
        let sink: OwnerSink = Arc::new(move |event| {
            sink_events.lock().unwrap().push(event.clone());
        });
        (sink, events)
    }

    fn set_env(seconds: u64) {
        std::env::set_var("DUNE_HARNESS_ASK_TIMEOUT", seconds.to_string());
    }

    #[test]
    fn kinds_are_the_apps_contract() {
        for kind in SERVER_REQUEST_METHODS {
            assert!(is_known_kind(kind));
        }
        assert!(!is_known_kind("ask_owner"));
        assert!(!is_known_kind("theme.pick"), "a card no app knows how to draw");
        for kind in SECRET_KINDS {
            assert!(is_known_kind(kind), "{kind} is in the secret family but not answerable");
        }
        // `sudo` behaves like a secret per the tool contract: the answer is a handle, never text.
        assert!(is_secret_kind("sudo"));
    }

    #[test]
    fn the_request_id_has_the_engines_shape() {
        for _ in 0..50 {
            let id = mint_request_id();
            assert!(id.starts_with("srq-"), "{id}");
            assert_eq!(id.len(), 16, "{id}");
            let suffix = &id["srq-".len()..];
            assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()), "{id}");
        }
    }

    #[tokio::test]
    async fn asking_without_an_owner_is_refused_immediately_not_eternally() {
        set_env(1);
        let hub = OwnerHub::new();
        let started = Instant::now();
        let error = hub.ask("approval", "may I?", None, None).await.expect_err("no sink");
        assert!(error.contains("no owner"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(1), "a headless ask must not wait");
    }

    #[tokio::test]
    async fn an_answered_approval_reaches_back_with_the_owners_choice() {
        set_env(5);
        let hub = OwnerHub::new();
        let (sink, events) = record();
        hub.attach(sink);

        let answerer = hub.clone();
        let worker = tokio::spawn(async move {
            // Answer on a task, the way a UI answers after the card is on screen.
            loop {
                tokio::time::sleep(Duration::from_millis(20)).await;
                let id = {
                    let inner = answerer.inner.lock().unwrap();
                    inner.order.back().cloned()
                };
                if let Some(id) = id {
                    answerer.answer(&id, json!({"choice": "once"}));
                    break;
                }
            }
        });

        let result = hub.ask("approval", "rm -rf build/", None, None).await.expect("answered");
        worker.await.expect("answerer");
        assert_eq!(result["ok"], true);
        assert_eq!(result["answer"]["choice"], "once");

        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1, "{events:?}");
        match &events[0] {
            OwnerEvent::Request { id, method, params } => {
                assert!(id.starts_with("srq-"), "{id}");
                assert_eq!(method, "approval");
                assert_eq!(params["prompt"], "rm -rf build/");
                assert_eq!(params["choices"], json!(["once", "deny"]));
            }
            other => panic!("a withdrawal with no withdrawal: {other:?}"),
        }
        assert_eq!(hub.unspent_grants(), 0);
    }

    #[tokio::test]
    async fn a_deny_is_a_delivered_answer_not_a_failure_of_the_route() {
        set_env(5);
        let hub = OwnerHub::new();
        hub.attach(answer_only(hub.clone(), json!({"choice": "deny"})));
        let result = hub.ask("approval", "install the package", None, None).await.expect("answered");
        assert_eq!(result["denied"], true, "{result}");
    }

    #[tokio::test]
    async fn a_clarify_carries_the_owners_typed_answer_back() {
        set_env(5);
        let hub = OwnerHub::new();
        hub.attach(answer_only(hub.clone(), json!({"answers": {"response": "use the backup key"}})));
        let result = hub
            .ask("clarify", "Which key should I ship with?", None, Some("the staging deploy is waiting"))
            .await
            .expect("answered");
        assert_eq!(result["answer"]["answers"]["response"], "use the backup key");
        assert_eq!(result["answer"]["answers"]["response"].as_str().unwrap().contains("backup"), true);
    }

    #[tokio::test]
    async fn a_secret_is_delivered_as_a_handle_and_never_as_text() {
        set_env(5);
        let hub = OwnerHub::new();
        hub.attach(answer_only(
            hub.clone(),
            json!({"answers": {"password": "s3cr3t-value", "user": "aria"}}),
        ));
        let result = hub.ask("secret", "The vault wants the deploy password", None, None).await.expect("answered");

        // The result the harness (the model) reads: ok + handle. The value is not in it.
        let text = result.to_string();
        assert_eq!(result["ok"], true);
        assert!(result["handle"].as_str().unwrap().starts_with("srq-"), "{result}");
        assert!(!text.contains("s3cr3t-value"), "the secret leaked into the tool result: {text}");
        assert!(!text.contains("aria\""), "the field values leaked: {text}");

        // The value is filed, once, under that handle.
        assert_eq!(hub.unspent_grants(), 1);
        let grant = hub.take_grant(result["handle"].as_str().unwrap()).expect("grant");
        assert_eq!(grant.selected_value().as_deref(), Some("s3cr3t-value"));
        assert_eq!(hub.unspent_grants(), 0, "the handle was spent by taking it");
        assert!(hub.take_grant(result["handle"].as_str().unwrap()).is_none(), "a second take succeeded");
    }

    #[test]
    fn a_grants_debug_never_prints_what_the_owner_typed() {
        let mut values = HashMap::new();
        values.insert("password".to_string(), "the-actual-password".to_string());
        let grant = OwnerGrant { kind: "secret".into(), choice: Some("once".into()), values };
        let debug = format!("{grant:?}");
        assert!(!debug.contains("the-actual-password"), "Debug leaked the value: {debug}");
        assert!(debug.contains("password"), "the field names should survive: {debug}");
    }

    #[tokio::test]
    async fn an_unanswered_request_is_withdrawn_and_the_waiter_refused() {
        set_env(1);
        let hub = OwnerHub::new();
        let (sink, events) = record();
        hub.attach(sink);

        let started = Instant::now();
        let error = hub.ask("vault.code", "unlock the vault", None, None).await.expect_err("no answer");
        assert!(error.contains("did not answer"), "{error}");
        assert!(started.elapsed() >= Duration::from_millis(900), "returned before the timeout: {error}");

        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2, "{events:?}");
        match (&events[0], &events[1]) {
            (
                OwnerEvent::Request { method, .. },
                OwnerEvent::Cancelled { id, method: cancel_method, reason },
            ) => {
                assert_eq!(method, "vault.code");
                assert_eq!(cancel_method, "vault.code");
                assert!(reason.contains("timed out"), "{reason}");
                assert!(id.starts_with("srq-"), "{id}");
            }
            other => panic!("expected a request then its withdrawal: {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_second_ask_is_parked_beside_the_first_not_blocked_by_it() {
        set_env(5);
        let hub = OwnerHub::new();
        let (sink, _events) = record();
        hub.attach(sink);

        let first = hub.clone();
        let ask_a = tokio::spawn(async move {
            first.ask("approval", "first question", None, None).await
        });
        // Give the first ask a moment to park itself, then ask again from the same turn.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let second = hub.clone();
        let ask_b = tokio::spawn(async move {
            second.ask("clarify", "second question", None, None).await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;

        // Both are pending at once: the queue, not a deadlock.
        let pending = hub.inner.lock().unwrap().pending.len();
        assert_eq!(pending, 2, "the second ask was not parked");

        // Answer in arrival order (both were emitted in order) and both waiters get their own.
        let order = hub.inner.lock().unwrap().order.clone();
        let (a_id, b_id) = (order[0].clone(), order[1].clone());
        hub.answer(&a_id, json!({"choice": "once"}));
        hub.answer(&b_id, json!({"answers": {"response": "because"}}));
        let a = ask_a.await.expect("task").expect("answered");
        let b = ask_b.await.expect("task").expect("answered");
        assert_eq!(a["answer"]["choice"], "once");
        assert_eq!(b["answer"]["answers"]["response"], "because");
    }

    #[tokio::test]
    async fn beyond_the_pending_cap_the_tool_fails_instead_of_deadlocking() {
        set_env(5);
        let hub = OwnerHub::new();
        hub.attach(record().0);
        for _ in 0..MAX_PENDING_ASKS {
            let hub = hub.clone();
            tokio::spawn(async move {
                let _ = hub.ask("approval", "flood", None, None).await;
            });
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let error = hub.ask("approval", "one more", None, None).await.expect_err("over cap");
        assert!(error.contains("already unanswered"), "{error}");
        assert_eq!(hub.inner.lock().unwrap().pending.len(), MAX_PENDING_ASKS);
    }

    #[tokio::test]
    async fn an_answer_for_an_unknown_id_is_refused() {
        set_env(5);
        let hub = OwnerHub::new();
        assert!(!hub.answer("srq-000000000000", json!({"choice": "once"})), "a stale id was accepted");
        assert!(!hub.cancel("srq-000000000000", "gone"), "a stale withdrawal was accepted");
    }

    #[test]
    fn a_prompt_must_exist_and_the_params_carry_both_spellings_the_apps_read() {
        let params = build_request_params("approval", "  deploy to prod  ", None, None).expect("params");
        assert_eq!(params["prompt"], "deploy to prod");
        assert_eq!(params["command"], "deploy to prod");
        assert_eq!(params["choices"], json!(["once", "deny"]));
        assert_eq!(params["allow_permanent"], false, "a per-turn grant cannot honour `always`");

        let params = build_request_params(
            "clarify",
            "which key?",
            Some(json!(["production", "backup"])),
            Some("staging is blocked"),
        )
        .expect("params");
        assert_eq!(params["choices"], json!(["production", "backup"]));
        assert_eq!(params["options"], json!(["production", "backup"]));
        assert_eq!(params["detail"], "staging is blocked");
        assert_eq!(params["reason"], "staging is blocked");

        for bad in [("approval", "", None, None), ("approval", "x", Some(json!("a string")), None)] {
            let error = build_request_params(bad.0, bad.1, bad.2, bad.3).expect_err("bad args");
            assert!(!error.is_empty());
        }
        let long = "x".repeat(MAX_PROMPT_BYTES + 1);
        assert!(build_request_params("approval", &long, None, None).is_err());
    }

    fn permission_fixture(options: Vec<(&str, &str, &str)>) -> PermissionRequest {
        PermissionRequest {
            session_id: "s".into(),
            tool_call: ToolCallRef {
                tool_call_id: "t1".into(),
                title: "write note.txt".into(),
                kind: "edit".into(),
                ..Default::default()
            },
            options: options
                .into_iter()
                .map(|(id, name, kind)| PermissionOption { option_id: id.into(), name: name.into(), kind: kind.into() })
                .collect(),
        }
    }

    #[test]
    fn an_acp_permission_request_becomes_the_approval_card_the_apps_draw() {
        let request = permission_fixture(vec![
            ("always", "Always allow", "allow_always"),
            ("once", "Allow once", "allow_once"),
            ("never", "Reject", "reject_once"),
        ]);
        let choices = permission_choices(&request);
        assert_eq!(choices, vec!["once", "always", "deny"], "engine order: once, session, always, deny");
        assert!(
            !choices.contains(&"session".to_string()),
            "a harness grant is per-turn: advertising `session` would be a choice we cannot honour"
        );
    }

    #[test]
    fn the_owners_choice_maps_back_to_the_exact_option_the_agent_offered() {
        let request = permission_fixture(vec![
            ("always", "Always allow", "allow_always"),
            ("once", "Allow once", "allow_once"),
            ("never", "Reject", "reject_once"),
        ]);
        assert_eq!(
            map_choice_to_option(&request, &json!({"choice": "once"})).as_deref(),
            Some("once"),
            "allow-once is honoured as the option that grants it"
        );
        assert_eq!(
            map_choice_to_option(&request, &json!({"choice": "always"})).as_deref(),
            Some("always"),
            "allow-always is honoured as the option that grants it"
        );
        assert_eq!(
            map_choice_to_option(&request, &json!({"choice": "deny"})).as_deref(),
            Some("never"),
            "deny picks the agent's reject option"
        );
        // An unknown choice must never become an allow.
        assert_eq!(map_choice_to_option(&request, &json!({"choice": "sure-why-not"})).as_deref(), Some("never"));
        // A deny-only request answered `once`: no allow option exists, so the answer is cancelled.
        let deny_only = permission_fixture(vec![("no", "Reject", "reject_once")]);
        assert_eq!(map_choice_to_option(&deny_only, &json!({"choice": "once"})), None);
    }

    #[tokio::test]
    async fn the_permission_bridge_surfaces_the_same_request_and_routes_the_answer() {
        set_env(5);
        let hub = OwnerHub::new();
        hub.attach(answer_only(hub.clone(), json!({"choice": "always"})));
        let request = permission_fixture(vec![
            ("ok-once", "Allow", "allow_once"),
            ("ok-always", "Always", "allow_always"),
        ]);
        let option = hub.ask_permission(&request).await.expect("answered");
        assert_eq!(option, "ok-always", "the agent's own option id travels back");
    }

    #[tokio::test]
    async fn a_withdrawn_permission_cancels_for_the_agent() {
        set_env(1);
        let hub = OwnerHub::new();
        let (sink, _events) = record();
        hub.attach(sink);
        // Nobody answers: the bridge must say `cancelled`, which is not a deny.
        let request = permission_fixture(vec![("ok", "Allow", "allow_once")]);
        let option = hub.ask_permission(&request).await;
        assert!(option.is_none(), "an unanswered permission was answered with an option");
    }
}
