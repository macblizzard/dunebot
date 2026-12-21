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
//!              "total_tokens": …, "cost_usd": …, "model": "…", "recorded_at": 1700000000.0 },
//!   "context": { "used": 14444, "window": 1048576, "model": "opencode-go/deepseek-v4.1-flash",
//!                "source": "last-turn" }  // the composer's gauge: used of the model's window
//! }
//!
//! GET /v1/usage
//! { "host": { …totals… }, "bots": [ {"bot": "aria", "total": { … }}, … ], "count": 1 }
//! ```
//!
//! `context` is the one block that is *not* a sum: `used` is the newest turn's prompt size
//! (`input_tokens` alone — the context the engine was handed, not the answer it generated), `window`
//! the model's own context window from the driver's registry (`null` when the driver states none).
//! The composer prints `used/window`; the `conversation`/`total` totals are what it keeps in the
//! tooltip. It is never the session total.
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

/// How full the conversation's context is: `used` of `window`, the pair the composer divides.
///
/// Deliberately not the session total. A total ("2.0M tokens") says what this chat has cost over its
/// whole life; the gauge the owner asked for says how much of the model's window the next request
/// will be handed. The two numbers therefore come from two different places, and both are measured:
///
/// * `used` is the newest turn's **`input_tokens` alone** — the prompt that turn was sent, which is
///   the context the engine was given. Not `input + output`: the answer is what the turn generated,
///   not what the window holds, and adding it is what made a 149k request read as 263k. `null` when no turn
///   has reported one, so a driver that does not publish usage is not drawn as an empty window.
/// * `window` is the model's context window from the driver's own registry
///   (`model_catalogue::context_window`, models.dev's `limit.context`). `null` when the driver has
///   never stated one; the composer then prints the count without a denominator.
///
/// The live frame is better than this snapshot when the engine cooperates: a `usage_update` during
/// the turn carries the agent's own `used` of `size`, and `message.done` publishes that. This route
/// is what a reader that arrives later sees, and it answers the same question from the stored row.
/// [`gauge_for`] is the one place both numbers are read, so the REST block and the web page cannot
/// disagree about what the composer shows.
pub fn gauge_for(
    home: &std::path::Path,
    bot: &str,
    last: Option<&Value>,
) -> (Option<i64>, Option<u64>) {
    // `null`, never a stand-in `0` when nothing was reported: a driver that does not publish usage
    // (dsh's ACP profile returns no `usage` on `session/prompt`) used to answer `used: 0` beside the
    // catalogue's window, and the composer drew `0/1M` for a conversation that plainly had turns in
    // it. That reads as a measured empty window, which is worse than saying nothing.
    let used = last.and_then(|turn| turn.get("input_tokens").and_then(Value::as_i64));
    let used = used.map(|n| n.max(0));
    let bound = crate::harness::binding::load(home, bot).ok();
    let model = bound.as_ref().and_then(|b| b.binding.model.clone());
    let window = bound.as_ref().and_then(|b| {
        crate::model_catalogue::context_window(home, b.driver.id, model.as_deref())
    });
    (used, window)
}

fn context_block(home: &std::path::Path, bot: &str, last: Option<&Value>) -> Value {
    let (used, window) = gauge_for(home, bot, last);
    let bound = crate::harness::binding::load(home, bot).ok();
    let model = bound.as_ref().and_then(|b| b.binding.model.clone());
    json!({
        "used": used,
        "window": window,
        "model": model,
        "source": if used.is_some() { "last-turn" } else { "unreported" },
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
    let context = context_block(&st.home, &bot, last.as_ref());
    let mut body = totals_body(
        &bot,
        conversation_id.as_deref(),
        per_conversation,
        total,
        last,
    );
    body["context"] = context;
    Ok(Json(body))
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
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
        - 90.0 * 86_400.0;
    Ok(Json(json!({
        "host": host.to_json(),
        "bots": bots,
        "count": bots.len(),
        "daily": st.store.usage_daily(since),
        "models": st.store.usage_by_model(),
    })))
}

/// The bot's newest turn record. `conversation_id` narrows it to the conversation on screen, so the
/// "this turn" a composer draws belongs to the chat the owner is looking at.
fn latest_turn(st: &AppState, bot: &str, conversation_id: Option<&str>) -> Option<Value> {
    let turn_id = st.store.latest_turn_usage(bot, conversation_id)?;
    st.store.usage_for_turn(&turn_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-usage-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    /// A bot with a binding pinned to a model the driver's registry sizes.
    fn bound_bot(home: &Path, model: &str, window: u64) {
        let harness = home.join("bots/aria/harness");
        std::fs::create_dir_all(&harness).expect("harness home");
        std::fs::write(
            harness.join("binding.json"),
            format!(r#"{{"harness": "opencode", "model": "{model}"}}"#),
        )
        .expect("binding");
        let driver = home.join("harness/opencode");
        std::fs::create_dir_all(driver.join(".cache/opencode")).expect("driver dir");
        std::fs::write(
            driver.join(".cache/opencode/models.json"),
            format!(
                r#"{{"opencode-go": {{"id": "opencode-go", "models": {{
                    "{}": {{"limit": {{"context": {window}}}}}}}}}}}"#,
                model.rsplit('/').next().unwrap_or(model)
            ),
        )
        .expect("registry");
    }

    /// The gauge the composer prints: the newest turn's **prompt** — the context the engine was
    /// handed — over the model's window. Not its prompt plus its answer, and not the conversation's
    /// lifetime total.
    #[test]
    fn the_context_block_is_used_of_the_models_window() {
        let home = scratch("context");
        bound_bot(&home, "opencode-go/deepseek-v4.1-flash", 1_048_576);

        let last = serde_json::json!({
            "input_tokens": 13_908, "output_tokens": 536, "total_tokens": 316_203,
        });
        let block = context_block(&home, "aria", Some(&last));
        assert_eq!(
            block["used"], 13_908,
            "the prompt alone — not prompt plus answer, and not the driver's cached total"
        );
        assert_eq!(block["window"], 1_048_576);
        assert_eq!(block["model"], "opencode-go/deepseek-v4.1-flash");
        assert_eq!(block["source"], "last-turn");

        // With no turn to read, `used` is null and the block says why: a driver that publishes no
        // usage must not be drawn as a measured empty window.
        let fresh = context_block(&home, "aria", None);
        assert!(fresh["used"].is_null(), "an unreported window is null, not 0");
        assert_eq!(fresh["source"], "unreported");
        assert_eq!(fresh["window"], 1_048_576);
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A driver that states no window leaves `window` null: a gauge with no denominator is honest,
    /// a made-up one is not.
    #[test]
    fn a_model_of_unknown_size_reports_no_window() {
        let home = scratch("no-window");
        let harness = home.join("bots/aria/harness");
        std::fs::create_dir_all(&harness).unwrap();
        std::fs::write(
            harness.join("binding.json"),
            r#"{"harness": "opencode", "model": "opencode-go/unlisted"}"#,
        )
        .unwrap();
        let block = context_block(&home, "aria", None);
        assert!(block["window"].is_null(), "{block}");
        // Nothing reported a turn, so the numerator is null too — the same rule the sibling test
        // holds: an unreported window is null, never a measured `0`.
        assert!(block["used"].is_null(), "{block}");
        assert_eq!(block["source"], "unreported");
        let _ = std::fs::remove_dir_all(&home);
    }
}
