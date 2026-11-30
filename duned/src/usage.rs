//! What a bot has spent: `GET /v1/bots/{bot}/usage`, and the host total at `GET /v1/usage`.
//!
//! A turn's usage is written once, when it ends (`store::record_turn_usage`, from
//! `harness_turn::drive_turn` and `web::turn::run`), and the same row also rides the end of the
//! turn's event stream so an open composer needs no extra request. These routes are the *durable*
//! answer: a page that opens after the frame was published, a second device, and the number the
//! composer restores on launch all read from here.
//!
//! ```text
//! GET /v1/bots/{bot}/usage
//! {
//!   "bot": "aria",
//!   "conversation_id": "harness-aria",   // the conversation the `conversation` totals describe
//!   "conversation": { "turns": 4, "input_tokens": 3200, "output_tokens": 900,
//!                     "total_tokens": 4100, "cost_usd": 0.004, "priced_turns": 4 },
//!   "total": { … },                       // every conversation this bot has had
//!   "last":  { "turn_id": "…", "input_tokens": …, "output_tokens": …,
//!              "total_tokens": …, "cost_usd": …, "model": "…", "recorded_at": 1700000000.0 }
//! }
//!
//! GET /v1/usage
//! { "host": { …totals… }, "bots": [ {"bot": "aria", "total": { … }}, … ], "count": 1 }
//! ```
//!
//! `cost_usd` is `null` when no turn was priced — the same rule as the counter: a driver that says
//! nothing about money must not make the total read as free. A bot with no turns answers zeros and
//! `"last": null` rather than a 404: "this bot has spent nothing yet" is an answer, not an error.

use crate::routes::{require_device, AppState};
use crate::store::UsageTotals;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

fn no_such_bot(bot: &str) -> Fail {
    (
        StatusCode::NOT_FOUND,
        Json(json!({
            "detail": format!("there is no bot called `{bot}` on this host"),
            "code": "not_found",
        })),
    )
}

/// One conversation's totals and the bot's, in the shape both the composer and a settings row read.
fn totals_body(bot: &str, conversation_id: Option<&str>, conversation: UsageTotals, total: UsageTotals, last: Option<Value>) -> Value {
    json!({
        "bot": bot,
        "conversation_id": conversation_id,
        "conversation": conversation.to_json(),
        "total": total.to_json(),
        "last": last,
    })
}

/// `GET /v1/bots/{bot}/usage` — the running total for one bot, and for the conversation it is in.
pub async fn bot_usage(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !crate::harness::binding::has_binding_file(&st.home, &bot) {
        return Err(no_such_bot(&bot));
    }
    let conversation = st.store.conversation_current(&bot);
    let conversation_id = conversation.as_ref().map(|c| c.id.clone());
    let per_conversation = conversation_id
        .as_deref()
        .map(|id| st.store.usage_for_conversation(id))
        .unwrap_or_default();
    let total = st.store.usage_for_bot(&bot);
    // The newest row this bot has, which is the turn that just landed when the composer asks after
    // a frame: one turn, so a client that missed the event can still draw "this turn".
    let last = latest_turn(&st, &bot, conversation_id.as_deref());
    Ok(Json(totals_body(
        &bot,
        conversation_id.as_deref(),
        per_conversation,
        total,
        last,
    )))
}

/// `GET /v1/usage` — the whole host, and each bot that has spent anything.
pub async fn host_usage(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let by_bot = st.store.usage_by_bot();
    let mut host = UsageTotals::default();
    let mut bots: Vec<Value> = Vec::with_capacity(by_bot.len());
    for (bot, totals) in &by_bot {
        host.turns += totals.turns;
        host.input_tokens += totals.input_tokens;
        host.output_tokens += totals.output_tokens;
        host.total_tokens += totals.total_tokens;
        host.priced_turns += totals.priced_turns;
        host.cost_usd = match (host.cost_usd, totals.cost_usd) {
            (Some(a), Some(b)) => Some(a + b),
            (None, other) => other,
            (other, None) => other,
        };
        bots.push(json!({"bot": bot, "total": totals.to_json()}));
    }
    Ok(Json(json!({
        "host": host.to_json(),
        "bots": bots,
        "count": bots.len(),
    })))
}

/// The bot's newest turn record. `conversation_id` narrows it to the conversation on screen, so the
/// "this turn" a composer draws belongs to the chat the owner is looking at.
fn latest_turn(st: &AppState, bot: &str, conversation_id: Option<&str>) -> Option<Value> {
    let turn_id = st.store.latest_turn_usage(bot, conversation_id)?;
    st.store.usage_for_turn(&turn_id)
}
