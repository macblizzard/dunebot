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
    let (harness, stored_model, persona, effort, problem) = match &loaded {
        Ok(bound) => (
            bound.driver.id.to_string(),
            bound.binding.model.clone(),
            bound.binding.persona.clone(),
            bound.binding.effort.clone(),
            Value::Null,
        ),
        Err(error) => ("—".to_string(), None, None, None, json!(error.message)),
    };
    // A stored model is only reported when it belongs to the driver that will answer. The binding can
    // carry an id from a previous harness — a switch used to keep it — and echoing it here is how the
    // composer came to show an OpenCode model on a `dsh` bot. `null` is the driver's own default,
    // which is what the pill already draws for a bot with no pin.
    let model = match &loaded {
        Ok(bound) => crate::model_catalogue::reported_model(
            home,
            bound.driver.id,
            bound.binding.model.as_deref(),
        ),
        Err(_) => None,
    };
    let model_note = stored_model
        .as_deref()
        .filter(|stored| model.as_deref() != Some(*stored))
        .map(|stored| {
            if logged_once(bot) {
                eprintln!(
                    "model: {bot} carried {stored} from another driver; showing the driver default"
                );
            }
            crate::model_catalogue::FOREIGN_MODEL_NOTE
        });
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
        // A sentence instead of a model when the binding carried one from another harness: the app
        // can show why the pill says "driver default" for a bot that has a model in its file.
        "model_note": model_note,
        // The pinned reasoning effort, when the sheet set one — so the picker's tick survives a
        // relaunch and a second device, from the roster the apps already fetch.
        "effort": effort,
        "persona": persona,
        // The owner's group for this bot, or `null` for Uncategorized. It is a field of the bot on
        // the host (`categories.json`), so the list and `GET /v1/categories` cannot disagree, and
        // the phone draws the grouping the Mac wrote without a second request.
        "category": categories.category_of(bot),
        "bound": true,
        // Two different facts, on purpose. `live` is "the harness behind this bot is loaded" — the
        // warm ACP child and its session, which is kept across an idle gap (fifteen minutes by
        // default), so it is true long after an answer landed. `answering` is "a turn is in flight
        // right now", read from the turn registry. A client that badges on `live` shows a thinking
        // indicator across every idle gap, which is the report this field exists to end.
        "live": crate::harness::warm::Pool::shared().is_warm(bot),
        "answering": crate::harness_turn::is_running(bot),
        "last": last,
        "unread": unread,
        "problem": problem,
        "session_id": conversation.as_ref().map(|c| c.id.clone()),
        "title": conversation.as_ref().and_then(|c| c.title.clone()),
        "hidden": conversation.map(|c| c.hidden).unwrap_or(false),
    })
}

/// One line per bot per process. A roster is read on every page load and every app launch, and the
/// same stale id must not fill the daemon's stderr with the same sentence.
fn logged_once(bot: &str) -> bool {
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
    let mut seen = match seen.lock() {
        Ok(seen) => seen,
        Err(poisoned) => poisoned.into_inner(),
    };
    seen.insert(bot.to_string())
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

    fn scratch(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-index-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn write_binding(home: &std::path::Path, bot: &str, json: &str) {
        let dir = binding::harness_home(home, bot);
        std::fs::create_dir_all(&dir).expect("harness home");
        std::fs::write(dir.join(binding::BINDING_FILE), json).expect("binding");
    }

    /// The roster is where the apps read a bot's model, so it must never echo one from a harness the
    /// bot no longer runs: `null` says "the driver's own default", which is true, and the note says
    /// why a bot with a model in its file shows none.
    #[test]
    fn a_row_reports_null_and_a_note_for_a_model_from_another_driver() {
        let home = scratch("foreign");
        // `dsh` keeps its model in its own profile; its catalogue here is empty.
        write_binding(&home, "jason", r#"{"harness":"dsh","model":"opencode-go/deepseek-v4.1-flash"}"#);
        // A driver whose catalogue really lists the model keeps it.
        let registry = home.join("harness/opencode/.cache/opencode");
        std::fs::create_dir_all(&registry).unwrap();
        std::fs::write(
            registry.join("models.json"),
            r#"{"opencode-go": {"id": "opencode-go", "models": {"deepseek-v4.1-flash": {}}}}"#,
        )
        .unwrap();
        write_binding(&home, "cody", r#"{"harness":"opencode","model":"opencode-go/deepseek-v4.1-flash"}"#);

        let store = crate::store::Store::open(&home.join("bridge.db")).expect("store");
        let categories = crate::categories::read(&home).unwrap_or_default();
        let foreign = row(&home, &store, "jason", &HashMap::new(), &categories);
        assert_eq!(foreign["harness"], "dsh");
        assert!(foreign["model"].is_null(), "{foreign}");
        assert_eq!(
            foreign["model_note"],
            crate::model_catalogue::FOREIGN_MODEL_NOTE,
            "{foreign}"
        );

        let own = row(&home, &store, "cody", &HashMap::new(), &categories);
        assert_eq!(own["model"], "opencode-go/deepseek-v4.1-flash", "{own}");
        assert!(own["model_note"].is_null(), "a model its driver offers carries no note: {own}");
        let _ = std::fs::remove_dir_all(&home);
    }

    /// The two flags are different facts. A bot can be `live` (its warm ACP session is parked) with
    /// `answering: false` — the idle gap the owner photographed as a stuck thinking badge — and it
    /// can be answering with no warm session at all (the first turn of a cold bot).
    #[test]
    fn answering_is_the_turn_registry_and_live_is_the_warm_session() {
        let home = scratch("answering");
        write_binding(&home, "answerprobe", r#"{"harness":"opencode"}"#);
        let store = crate::store::Store::open(&home.join("bridge.db")).expect("store");
        let categories = crate::categories::read(&home).unwrap_or_default();

        let idle = row(&home, &store, "answerprobe", &HashMap::new(), &categories);
        assert_eq!(idle["answering"], false, "{idle}");
        assert_eq!(idle["live"], false, "nothing is parked for this bot: {idle}");

        crate::harness_turn::claim_for_tests("answerprobe", "turn-1")
            .expect("the probe bot's slot is free");
        let busy = row(&home, &store, "answerprobe", &HashMap::new(), &categories);
        assert_eq!(busy["answering"], true, "a turn in flight: {busy}");
        assert_eq!(busy["live"], false, "a running turn is not a warm session: {busy}");

        crate::harness_turn::release_for_tests("answerprobe");
        let _ = std::fs::remove_dir_all(&home);
    }
}
