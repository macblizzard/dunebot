//! `GET /v1/bots` — the bots this host can serve, **with or without an engine**.
//!
//! Every other list of bots the apps have came from the engine: `profiles.list` over the relay
//! socket, answered by the engine's own profile registry. A host that runs harness bots has no
//! engine to ask (`relay: engine unreachable at ws://127.0.0.1:9121`), so the bot list was empty,
//! the header had no name to show, and the app looked like it was not connected. This route is
//! the host's own answer, read from what the daemon already owns:
//!
//! * **the roster** — a bot with `$DUNE_HOME/bots/<id>/harness/binding.json` is harness-backed
//!   (`binding::bound_bots`, the same predicate `harness_turn` routes on);
//! * **harness, model and persona** — from the binding file itself, which is the one authority for
//!   a harness bot (there is no engine field to disagree with);
//! * **the last line and the unread count** — from `bridge.db`'s `harness_messages`, the store
//!   `harness_turn` writes every row into. Both were already there for the list
//!   (`store::harness_preview`, `store::harness_unread`) and had no route to reach the apps.
//!
//! ## The unread count and the device's mark
//!
//! A read mark belongs to a device, not to a host (`AppModel.lastRead`), so the route cannot
//! invent one. It accepts the marks the caller already holds as a query parameter:
//!
//! ```text
//! GET /v1/bots?since=aria:1699999999,cody:1700000000.5
//! ```
//!
//! A bot with no mark gets `unread: 0` — a fresh install must not badge every row, exactly as the
//! preview route's first sight behaves. A malformed pair is skipped, never fatal: the roster is
//! worth answering even when one mark is unreadable.
//!
//! ## What this route deliberately does not do
//!
//! It does not list engine-only bots. Their roster is the engine's (`profiles.list`) and the apps
//! merge the two lists, keeping the engine's order and adding the harness entries. It does not
//! answer another profile's state either: `last` and `unread` are read for the bot named in the
//! response and nothing else.

use crate::harness::binding;
use crate::routes::{require_device, AppState};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

#[derive(Deserialize)]
pub struct BotsQuery {
    /// `bot:epochSeconds,bot:epochSeconds` — the caller's read marks, as described above.
    #[serde(default)]
    pub since: Option<String>,
}

/// `bot:seconds` pairs, of which the unreadable ones are dropped.
pub fn parse_marks(raw: Option<&str>) -> HashMap<String, f64> {
    let mut marks = HashMap::new();
    let Some(raw) = raw else { return marks };
    for pair in raw.split(',') {
        let Some((bot, at)) = pair.split_once(':') else { continue };
        let bot = bot.trim();
        if bot.is_empty() || !binding::valid_bot_id(bot) {
            continue;
        }
        let Ok(at) = at.trim().parse::<f64>() else { continue };
        if at > 0.0 && at.is_finite() {
            marks.insert(bot.to_string(), at);
        }
    }
    marks
}

/// One bot, as the apps draw it. The field names are the ones the app's `HarnessBot` decodes, and
/// the same names `GET /v1/bots/{bot}/turn` and the transcript route already speak.
///
/// Takes the state roots rather than [`AppState`]: a roster is host state, and a host that serves
/// harness bots has no engine to reach for. `pub(crate)` because the bot lifecycle's tests assert
/// that a bot created through the route is already in this shape — the roster is the acceptance
/// criterion for a create, not a separate view.
pub(crate) fn row(
    home: &std::path::Path,
    store: &crate::store::Store,
    bot: &str,
    marks: &HashMap<String, f64>,
    categories: &crate::categories::Categories,
) -> Value {
    let loaded = binding::load(home, bot);
    let (harness, model, persona, effort, problem) = match &loaded {
        Ok(bound) => (
            bound.driver.id.to_string(),
            bound.binding.model.clone(),
            bound.binding.persona.clone(),
            bound.binding.effort.clone(),
            Value::Null,
        ),
        Err(error) => ("—".to_string(), None, None, None, json!(error.message)),
    };
    let last = store.harness_preview(bot).map(|row| {
        json!({
            "text": row.content,
            "role": row.role,
            "at": row.timestamp,
        })
    });
    let unread = marks
        .get(bot)
        .map(|since| store.harness_unread(bot, *since))
        .unwrap_or(0);
    // The conversation the bot is having now: its id, the owner's title for it, and whether it is
    // hidden. Read here so the list draws the row the conversation routes changed without a second
    // request — the same three fields `PATCH /v1/bots/{bot}/conversation` answers.
    let conversation = store.conversation_current(bot);
    json!({
        "bot": bot,
        // The id is the name a host without an engine can state. A display label is the engine's
        // to send (`profiles.list`); inventing one here is the placeholder this route replaces.
        "name": bot,
        "harness": harness,
        "model": model,
        // The pinned reasoning effort, when the sheet set one — so the picker's tick survives a
        // relaunch and a second device, from the roster the apps already fetch.
        "effort": effort,
        "persona": persona,
        // The owner's group for this bot, or `null` for Uncategorized. It is a field of the bot on
        // the host (`categories.json`), so the list and `GET /v1/categories` cannot disagree, and
        // the phone draws the grouping the Mac wrote without a second request.
        "category": categories.category_of(bot),
        "bound": true,
        "live": crate::harness_turn::is_running(bot),
        "last": last,
        "unread": unread,
        "problem": problem,
        "session_id": conversation.as_ref().map(|c| c.id.clone()),
        "title": conversation.as_ref().and_then(|c| c.title.clone()),
        "hidden": conversation.map(|c| c.hidden).unwrap_or(false),
    })
}

/// `GET /v1/bots` — every harness-backed bot on this host, with its binding and its last line.
pub async fn list_bots(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<BotsQuery>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let marks = parse_marks(query.since.as_deref());
    // Read once, not once per bot: one file, one answer, and a corrupt one must not turn the
    // roster into an error — every bot simply reads Uncategorized until the file is fixed.
    let categories = crate::categories::read(&st.home).unwrap_or_default();
    let bots: Vec<Value> = binding::bound_bots(&st.home)
        .iter()
        .map(|bot| row(&st.home, &st.store, bot, &marks, &categories))
        .collect();
    // The roster's first read is the daemon's first chance to make the *next* message fast, and it
    // knows which bot that will be: the one the owner last spoke to. One bot, one time per process —
    // never every bot in the roster (that would be eighteen children for one conversation), and
    // never a second time (the pool's own idle window governs repeats after this). Spawned, not
    // awaited: a roster read must answer at the speed of a SQLite query.
    if let Some(bot) = first_roster_prewarm(&st) {
        crate::harness_turn::prewarm_in_background(&st, &bot);
    }
    Ok(Json(json!({
        "bots": bots,
        "count": bots.len(),
        // The apps use this to tell "no engine, harness bots only" from "an older host that does
        // not know this route" — a 404 is the latter and falls back to `profiles.list` alone.
        "harness": true,
    })))
}

/// The bot to pre-warm on this process's **first** roster read, or `None` afterwards.
///
/// `swap` is the whole idempotence: the first caller flips it and gets the answer, every later one
/// gets `None`. The bot comes from the transcript, so a host that has never answered a harness turn
/// pre-warms nothing rather than picking a bot out of the roster and spawning a child nobody asked
/// for.
fn first_roster_prewarm(st: &AppState) -> Option<String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ONCE: AtomicBool = AtomicBool::new(false);
    if ONCE.swap(true, Ordering::SeqCst) {
        return None;
    }
    let bot = st.store.harness_last_bot()?;
    binding::has_binding_file(&st.home, &bot).then_some(bot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_pairs_and_a_bad_one_is_not_fatal() {
        let marks = parse_marks(Some("aria:1700000000,cody:1700000000.5,bad,trash:no,x:1"));
        assert_eq!(marks.get("aria"), Some(&1_700_000_000.0));
        assert_eq!(marks.get("cody"), Some(&1_700_000_000.5));
        assert_eq!(marks.get("x"), Some(&1.0));
        assert!(!marks.contains_key("bad"));
        assert!(!marks.contains_key("trash"));
        assert!(parse_marks(None).is_empty());
    }

    #[test]
    fn a_mark_for_another_bot_does_not_leak_into_this_one() {
        let marks = parse_marks(Some("jason:1700000000"));
        assert!(marks.get("aria").is_none());
    }

    #[test]
    fn a_bot_id_with_a_separator_is_not_a_mark() {
        // `valid_bot_id` is the same predicate the routes use for a path segment.
        assert!(parse_marks(Some("../etc/passwd:1")).is_empty());
        assert!(parse_marks(Some("a/b:1")).is_empty());
    }
}
