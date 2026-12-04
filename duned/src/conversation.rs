//! The conversation's own verbs: reset, rename/hide, archive, list the archive, compact.
//!
//! Dunebot is **one endless conversation per bot** (no session list in the UI), so a "session
//! capability" here is the bot's conversation and nothing else:
//!
//! ```text
//! POST  /v1/bots/{bot}/conversation/reset      → 200 {bot, session_id, conversation, archived, roster}
//! PATCH /v1/bots/{bot}/conversation            → 200 {bot, conversation}   {"title": …, "hidden": …}
//! POST  /v1/bots/{bot}/conversation/archive    → 200 {bot, session_id, conversation, archived, roster}
//! GET   /v1/bots/{bot}/conversation/archived   → 200 {bot, count, archived: [{session_id, title, …}]}
//! POST  /v1/bots/{bot}/conversation/compress   → 200 {bot, session_id, summary, folded, kept, total}
//! ```
//!
//! What each one does to **history** and to **context** is the whole design, so it is stated once, here,
//! and repeated in `docs/CONVERSATIONS.md`:
//!
//! * `reset` archives the current conversation (its rows stay in `harness_messages`, tagged with its id)
//!   and starts an empty one. The new conversation has a new id and no resume id, so the next turn is a
//!   `session/new` with nothing carried over: the working context is empty. History is not deleted.
//! * `PATCH` writes the title and the hidden flag on `conversations` — beside the conversation, never a
//!   transcript row. A rename must not be a message the bot can read.
//! * `archive` is `reset` with the archive made explicit: it refuses an empty conversation (there is
//!   nothing to keep) and reports what it kept.
//! * `compress` asks the *driver* to summarise the unfolded transcript, stores that summary as the
//!   conversation's base context, marks the rows it folded (`folded = 1`) and clears the resume id. Every
//!   original row stays in the table, so the UI shows the same history; only the context a new session is
//!   injected with is now "summary + the newest few rows".
//!
//! Every route is behind the device gate (`require_device`) and serves only a harness-bound bot: an
//! engine bot's conversation belongs to the engine, and this daemon does not reach for one.

use crate::harness::{self, binding};
use crate::routes::{require_device, AppState};
use crate::store::{CompressReport, Conversation};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

type Fail = (StatusCode, Json<Value>);

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({ "detail": msg.into() })))
}

fn refused(status: StatusCode, error: &str, msg: impl Into<String>) -> Fail {
    (status, Json(json!({ "error": error, "detail": msg.into() })))
}

/// `^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$` — the bot key every route in this daemon accepts.
fn valid_bot(bot: &str) -> bool {
    let bytes = bot.as_bytes();
    match bytes.first() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    bytes.len() <= 64
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// The gate every route here shares: a bot name in the path, and a bot this host actually runs on a
/// harness. An engine bot answers 404 with the same sentence the transcript route uses, because its
/// conversation is `session.*` over the relay and this daemon must not pretend to own it.
fn require_harness_bot(st: &AppState, bot: &str) -> Result<(), Fail> {
    if !valid_bot(bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if !binding::has_binding_file(&st.home, bot) {
        return Err(bad(
            StatusCode::NOT_FOUND,
            format!(
                "`{bot}` runs on the engine; its conversation is `session.*` over the socket, \
                 not this host's"
            ),
        ));
    }
    Ok(())
}

/// A turn in flight owns the conversation: a reset or an archive under it would move the rows out from
/// under a turn that is mid-answer. `PATCH` is allowed (a rename cannot hurt a turn).
fn refuse_while_answering(bot: &str) -> Result<(), Fail> {
    if let Some(turn_id) = crate::harness_turn::running_turn(bot) {
        return Err(refused(
            StatusCode::CONFLICT,
            "turn_running",
            format!("`{bot}` is answering a turn ({turn_id}); wait for it, or cancel it"),
        ));
    }
    Ok(())
}

/// Holds the bot's turn slot for the length of a compaction.
///
/// A compaction *is* a turn: it spawns the same child in the same per-bot home, so a message arriving
/// mid-summary must be refused (`409 turn_running`) rather than starting a second child on top of it.
/// The guard releases the slot on every exit path, including the driver failing halfway — and says
/// `turn.idle` on the app event channel, because the surfaces watching this bot saw it go busy and
/// have no other way to learn the summary ended.
struct TurnSlot {
    bot: String,
    turn_id: String,
}

impl Drop for TurnSlot {
    fn drop(&mut self) {
        // Released first: a client that reads the idle frame and asks `GET …/turn` must already be
        // told nothing is running.
        crate::harness_turn::release_slot(&self.bot);
        crate::harness_turn::publish_turn_idle(&self.bot, &self.turn_id);
    }
}

/// One conversation, as the routes answer it: no `resume_id` (a driver's own id is not the app's
/// business) and no `base_context` (a summary can be long; `compress` reports its own size).
fn conversation_view(conversation: &Conversation) -> Value {
    json!({
        "session_id": conversation.id,
        "bot": conversation.bot,
        "title": conversation.title,
        "hidden": conversation.hidden,
        "archived": conversation.archived,
        "created_at": conversation.created_at,
        "updated_at": conversation.updated_at,
        "archived_at": conversation.archived_at,
        "compressed": conversation.base_context.as_deref().map(|c| !c.trim().is_empty()).unwrap_or(false),
    })
}

/// What one archived conversation kept, as both `reset` and `archive` report it.
fn archived_view(conversation: &Conversation, messages: i64) -> Value {
    json!({
        "session_id": conversation.id,
        "title": conversation.title,
        "hidden": conversation.hidden,
        "messages": messages,
        "archived_at": conversation.archived_at,
    })
}

/// The roster row for this bot, as `GET /v1/bots` answers it — so the list the app is holding can be
/// updated from this response instead of re-fetched. Empty marks: unread is a device's own claim.
fn roster_row(st: &AppState, bot: &str) -> Value {
    crate::bots_index::row(&st.home, &st.store, bot, &std::collections::HashMap::new(),
        &crate::categories::read(&st.home).unwrap_or_default())
}

/// `POST /v1/bots/{bot}/conversation/reset` — start a fresh conversation.
///
/// Archives the current one (rows kept), starts an empty one with a new id, forgets the ACP resume id and
/// the compacted summary, and answers with both plus the roster row so the list follows. Nothing is a
/// turn and nothing is sent to the driver.
pub async fn reset(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_harness_bot(&st, &bot)?;
    refuse_while_answering(&bot)?;

    let (archived, current) = st.store.conversation_reset(&bot);
    let kept = archived
        .as_ref()
        .map(|conversation| st.store.conversation_total(&bot, &conversation.id))
        .unwrap_or(0);
    Ok(Json(json!({
        "bot": bot,
        "session_id": current.id,
        "status": "fresh",
        "conversation": conversation_view(&current),
        "archived": archived.as_ref().map(|conversation| archived_view(conversation, kept)),
        "roster": roster_row(&st, &bot),
    })))
}

/// `PATCH /v1/bots/{bot}/conversation` — `{"title": "…", "hidden": true}`.
///
/// Absent leaves a field alone; an explicit `null` title clears it. The same absent-vs-null rule
/// `PATCH /v1/bots/{bot}` uses, and the same `{"detail": …}` answer for a body that asks for neither.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConversationEdit {
    /// Three states, not two: absent (leave it), `null` (clear it), a string (set it). A plain
    /// `Option<Option<String>>` collapses `null` into "absent", which would make clearing a title
    /// impossible — the same trap `PATCH /v1/bots/{bot}` avoids with `double_option`.
    #[serde(default, deserialize_with = "double_option")]
    title: Option<Option<String>>,
    #[serde(default)]
    hidden: Option<bool>,
}

/// `Option<Option<T>>` for a field that is present-and-null versus absent. Serde only calls this when
/// the key is in the body, so `None` from the outer option means "the body did not mention it".
fn double_option<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

pub async fn patch(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_harness_bot(&st, &bot)?;
    let edit: ConversationEdit = serde_json::from_slice(&body).map_err(|_| {
        bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "expected {\"title\": \"…\", \"hidden\": true} and nothing else",
        )
    })?;
    if edit.title.is_none() && edit.hidden.is_none() {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "nothing to change: send `title` and/or `hidden`",
        ));
    }
    // A title is a label, not a document: bounded, trimmed, and an empty one clears it.
    let title = match edit.title {
        Some(Some(title)) => {
            let title = title.trim().to_string();
            if title.chars().count() > 200 {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "a title is at most 200 characters",
                ));
            }
            Some(if title.is_empty() { None } else { Some(title) })
        }
        Some(None) => Some(None),
        None => None,
    };

    let conversation = st.store.conversation_ensure(&bot);
    if !st.store.conversation_set_meta(&bot, &conversation.id, title, edit.hidden) {
        return Err(bad(StatusCode::NOT_FOUND, "no current conversation"));
    }
    let updated = st
        .store
        .conversation_get(&bot, &conversation.id)
        .unwrap_or(conversation);
    Ok(Json(json!({
        "bot": bot,
        "conversation": conversation_view(&updated),
    })))
}

/// `POST /v1/bots/{bot}/conversation/archive` — put the current conversation away and start empty.
pub async fn archive(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_harness_bot(&st, &bot)?;
    refuse_while_answering(&bot)?;

    let current = st.store.conversation_ensure(&bot);
    let messages = st.store.conversation_total(&bot, &current.id);
    if messages == 0 {
        // Archiving nothing would fill the archive with empty conversations the owner never had.
        return Err(refused(
            StatusCode::CONFLICT,
            "empty_conversation",
            format!("`{bot}`'s conversation has nothing in it yet, so there is nothing to archive"),
        ));
    }
    let (archived, fresh) = st.store.conversation_reset(&bot);
    let Some(archived) = archived else {
        return Err(bad(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the conversation could not be archived",
        ));
    };
    Ok(Json(json!({
        "bot": bot,
        "session_id": fresh.id,
        "status": "fresh",
        "conversation": conversation_view(&fresh),
        "archived": archived_view(&archived, messages),
        "roster": roster_row(&st, &bot),
    })))
}

/// `GET /v1/bots/{bot}/conversation/archived` — the conversations that were put away, newest first.
pub async fn archived(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_harness_bot(&st, &bot)?;
    let rows = st.store.conversation_archived(&bot);
    let list: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "session_id": row.session_id,
                "title": row.title,
                "hidden": row.hidden,
                "messages": row.messages,
                "first_at": row.first_at,
                "last_at": row.last_at,
                "created_at": row.created_at,
                "archived_at": row.archived_at,
            })
        })
        .collect();
    Ok(Json(json!({
        "bot": bot,
        "count": list.len(),
        "archived": list,
    })))
}

/// How much of a transcript goes into the summarising prompt. A compaction's whole point is a bound, so
/// the request is bounded too: the newest part is what a summary needs, and a conversation past this
/// takes two compactions to settle rather than one enormous prompt.
const MAX_SUMMARY_INPUT_CHARS: usize = 24_000;

/// The instruction the driver is given. It is its own prompt — not a transcript row — so no compaction
/// ever appears in the conversation as something the owner said.
fn summary_prompt(transcript: &str) -> String {
    let mut input = transcript;
    if input.chars().count() > MAX_SUMMARY_INPUT_CHARS {
        let start = input
            .char_indices()
            .nth(input.chars().count() - MAX_SUMMARY_INPUT_CHARS)
            .map(|(at, _)| at)
            .unwrap_or(0);
        input = &input[start..];
    }
    format!(
        "Summarise the conversation below so it can replace the transcript as context for later \
         turns. Keep decisions, facts, names, numbers, open questions and what the user asked for; \
         drop pleasantries and repetition. Write it as terse notes for the assistant (not as a \
         message to the user), at most 300 words. Reply with the summary only.\n\n\
         Conversation (oldest first):\n{input}"
    )
}

/// Run the summarising turn and return its text. This is the one place a conversation route talks to a
/// driver, and it is a real ACP turn on the bot's own binding — the same child a message runs, so the
/// summary is produced by the model the bot actually uses.
async fn summarise(
    st: &AppState,
    bot: &str,
    transcript: &str,
    cancel: harness::CancelFlag,
    handle: harness::TurnHandle,
) -> Result<String, Fail> {
    let bound = binding::load(&st.home, bot)
        .map_err(|e| refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid_binding", e.message))?;
    let text = Arc::new(Mutex::new(String::new()));
    let sink = Arc::clone(&text);
    let mut emit = move |event: Value| {
        if event.get("type").and_then(Value::as_str) == Some("update")
            && event.get("kind").and_then(Value::as_str)
                == Some(harness::acp::SessionUpdate::ASSISTANT_TEXT)
        {
            if let Some(chunk) = event.get("text").and_then(Value::as_str) {
                if let Ok(mut text) = sink.lock() {
                    text.push_str(chunk);
                }
            }
        }
    };
    let ctx = harness::TurnContext {
        // No resume, no injected history: the transcript is already in the prompt, and loading a session
        // would both double it and write the summary into the bot's session rather than a fresh one.
        hard_deadline: Some(harness::turn_timeout() + harness::INIT_TIMEOUT + harness::SESSION_TIMEOUT),
        // The slot's own switch and child handle: a Stop aimed at the bot ends a compaction too.
        cancel,
        handle,
        ..harness::TurnContext::default()
    };
    let outcome = harness::run_turn_with(
        &bound,
        &summary_prompt(transcript),
        &[],
        &st.engine_home,
        &ctx,
        &mut emit,
        None,
    )
    .await
    .map_err(|error| refused(StatusCode::BAD_GATEWAY, "compress_failed", error.message))?;
    let summary = text.lock().map(|t| t.trim().to_string()).unwrap_or_default();
    if summary.is_empty() {
        return Err(refused(
            StatusCode::BAD_GATEWAY,
            "compress_empty",
            format!(
                "`{}` ended the summarising turn without any text (stop_reason: {})",
                bound.driver.id, outcome.stop_reason
            ),
        ));
    }
    Ok(summary)
}

/// `POST /v1/bots/{bot}/conversation/compress` — fold the older transcript into a summary.
///
/// The rows the summary replaces are marked, never removed; the summary becomes the base context of the
/// conversation; the resume id is cleared so the next turn opens a fresh session that starts from the
/// summary instead of the full history. The response says what was folded and what was kept verbatim.
pub async fn compress(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_harness_bot(&st, &bot)?;
    refuse_while_answering(&bot)?;

    let conversation = st.store.conversation_ensure(&bot);
    let unfolded = st.store.conversation_unfolded(&bot, &conversation.id);
    if unfolded.is_empty() {
        return Err(refused(
            StatusCode::CONFLICT,
            "empty_conversation",
            format!("`{bot}`'s conversation has no unfolded messages to compact"),
        ));
    }
    let mut transcript = String::new();
    for row in &unfolded {
        let who = if row.role == "assistant" { "Assistant" } else { "User" };
        transcript.push_str(&format!("{who}: {}\n", row.content.trim()));
    }

    // Take the turn slot for the whole compaction: the summarising child runs in the bot's own home,
    // so a message must not start a second one beside it. The guard releases it however we leave.
    let turn_id = format!("turn-{}", crate::auth::random_token(12));
    let Some((cancel, handle)) = crate::harness_turn::claim_slot(&bot, &turn_id, &conversation.id)
    else {
        return Err(refused(
            StatusCode::CONFLICT,
            "turn_running",
            format!("`{bot}` is already answering a turn; wait for it, or cancel it"),
        ));
    };
    let _slot = TurnSlot { bot: bot.clone(), turn_id: turn_id.clone() };

    let summary = summarise(&st, &bot, &transcript, cancel, handle).await?;

    // Fold after the summary exists: a driver that failed must leave the context exactly as it was.
    let report: CompressReport = st.store.conversation_fold(&bot, &conversation.id);
    st.store
        .conversation_set_base_context(&bot, &conversation.id, Some(&summary));
    // The next turn must start a session that does not carry the folded rows of its own: with the
    // summary as the base context, a resumed session would hold both.
    st.store.conversation_set_resume(&bot, &conversation.id, None);

    Ok(Json(json!({
        "bot": bot,
        "session_id": conversation.id,
        "summary": summary,
        "summary_chars": summary.chars().count(),
        "folded": report.folded,
        "kept": report.kept,
        "total": report.total,
        "resume_id": Value::Null,
        "next_turn": "a fresh session, injected with the summary and the kept messages",
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::scratch;
    use std::path::Path as FsPath;

    fn state_on(dir: &FsPath) -> Arc<AppState> {
        Arc::new(crate::test_support::state(dir))
    }

    fn auth() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer test-local-token".parse().unwrap(),
        );
        headers
    }

    fn binding_for(home: &FsPath, bot: &str) {
        let dir = binding::harness_home(home, bot);
        std::fs::create_dir_all(dir.join("workspace")).unwrap();
        std::fs::write(dir.join(binding::BINDING_FILE), r#"{"harness":"opencode"}"#).unwrap();
    }

    fn seed(st: &AppState, bot: &str, turns: usize) {
        for i in 0..turns {
            st.store
                .append_harness_message(bot, "harness-aria", &format!("t{i}"), "user", &format!("question {i}"));
            st.store.append_harness_message(
                bot,
                "harness-aria",
                &format!("t{i}"),
                "assistant",
                &format!("answer {i}"),
            );
        }
    }

    /// The point of a reset: the old conversation's rows are still there (archived and counted), the new
    /// one is empty, and the next turn has no context and no resume id to carry over.
    #[tokio::test]
    async fn a_reset_archives_the_history_and_starts_empty() {
        let dir = scratch("conversation-reset");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        seed(&st, "aria", 3);
        assert_eq!(st.store.harness_total("aria"), 6);

        let answer = reset(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("reset");
        assert_eq!(answer.0["status"], "fresh");
        assert_eq!(answer.0["archived"]["session_id"], "harness-aria");
        assert_eq!(answer.0["archived"]["messages"], 6);
        let fresh = answer.0["session_id"].as_str().expect("session id").to_string();
        assert_ne!(fresh, "harness-aria", "the fresh conversation is a different conversation");

        // History is archived, not deleted: the rows are still in the table under the old id.
        assert_eq!(st.store.conversation_total("aria", "harness-aria"), 6);
        let archived = st.store.conversation_archived("aria");
        assert_eq!(archived.len(), 1);
        assert_eq!(archived[0].session_id, "harness-aria");
        assert_eq!(archived[0].messages, 6);
        assert!(archived[0].first_at.is_some() && archived[0].last_at.is_some());

        // The current conversation is empty: no transcript rows, no preview, no context.
        assert_eq!(st.store.harness_total("aria"), 0);
        assert!(st.store.harness_preview("aria").is_none());
        assert!(st.store.harness_recent("aria", 20).is_empty());
        assert_eq!(st.store.conversation_resume("aria"), None);
        assert_eq!(answer.0["roster"]["last"], Value::Null, "the roster preview follows");

        // A turn after the reset starts a new row under the new conversation, and reads nothing.
        st.store
            .append_harness_message("aria", &fresh, "t9", "user", "after the reset");
        assert_eq!(st.store.harness_total("aria"), 1);
        assert_eq!(st.store.conversation_total("aria", "harness-aria"), 6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_title_and_a_hidden_flag_live_beside_the_conversation() {
        let dir = scratch("conversation-patch");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        seed(&st, "aria", 1);
        let before = st.store.harness_total("aria");

        let renamed = patch(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            axum::body::Bytes::from(r#"{"title":"  Roadmap  "}"#),
        )
        .await
        .expect("rename");
        assert_eq!(renamed.0["conversation"]["title"], "Roadmap");
        assert_eq!(renamed.0["conversation"]["hidden"], false);
        // A rename is not a message: the transcript did not grow by a row.
        assert_eq!(st.store.harness_total("aria"), before);
        assert_eq!(st.store.harness_page("aria", None, 50).len(), before as usize);

        let hidden = patch(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            axum::body::Bytes::from(r#"{"hidden":true}"#),
        )
        .await
        .expect("hide");
        assert_eq!(hidden.0["conversation"]["hidden"], true);
        assert_eq!(hidden.0["conversation"]["title"], "Roadmap", "hidden left the title alone");

        // Persisted: a fresh read (and a restart's store) sees both.
        let stored = st.store.conversation_current("aria").expect("conversation");
        assert_eq!(stored.title.as_deref(), Some("Roadmap"));
        assert!(stored.hidden);

        // An explicit null clears the title; an empty body asks for nothing and is refused.
        let cleared = patch(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            axum::body::Bytes::from(r#"{"title":null}"#),
        )
        .await
        .expect("clear");
        assert_eq!(cleared.0["conversation"]["title"], Value::Null);
        let empty = patch(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            axum::body::Bytes::from("{}"),
        )
        .await
        .unwrap_err();
        assert_eq!(empty.0, StatusCode::UNPROCESSABLE_ENTITY);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_archive_lists_what_it_kept_and_refuses_an_empty_conversation() {
        let dir = scratch("conversation-archive");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");

        // Nothing said yet: there is nothing to archive, and the answer says so rather than filling the
        // archive with empty conversations.
        let empty = archive(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .unwrap_err();
        assert_eq!(empty.0, StatusCode::CONFLICT);

        seed(&st, "aria", 2);
        let answer = archive(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("archive");
        assert_eq!(answer.0["archived"]["messages"], 4);
        assert_eq!(answer.0["archived"]["session_id"], "harness-aria");

        seed(&st, "aria", 1);
        st.store.conversation_set_meta(
            "aria",
            answer.0["session_id"].as_str().unwrap(),
            Some(Some("Second".to_string())),
            None,
        );
        let _ = archive(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("archive again");

        let listed = archived(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("list");
        assert_eq!(listed.0["count"], 2);
        let rows = listed.0["archived"].as_array().expect("archived");
        // Newest archived first.
        assert_eq!(rows[0]["title"], "Second");
        assert_eq!(rows[0]["messages"], 2);
        assert_eq!(rows[1]["messages"], 4);
        assert_eq!(rows[1]["title"], Value::Null);
        for row in rows {
            assert!(row["first_at"].as_f64().is_some(), "{row}");
            assert!(row["last_at"].as_f64().is_some(), "{row}");
            assert!(row["archived_at"].as_f64().is_some(), "{row}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_compaction_keeps_every_row_and_changes_the_base_context() {
        let dir = scratch("conversation-compress");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");
        seed(&st, "aria", 6); // 12 rows
        let conversation = st.store.conversation_current("aria").expect("conversation");
        st.store.conversation_set_resume("aria", &conversation.id, Some("acp-session-1"));

        // The context the next turn would be injected with, before the compaction: every row.
        assert_eq!(st.store.harness_recent("aria", 20).len(), 12);
        assert_eq!(st.store.conversation_resume("aria").as_deref(), Some("acp-session-1"));

        // What `compress` does after the driver answers: fold, store the summary, forget the resume id.
        let report = st.store.conversation_fold("aria", &conversation.id);
        assert_eq!(report.total, 12);
        assert_eq!(report.folded, 8, "the newest four rows stay verbatim");
        assert_eq!(report.kept, 4);
        st.store
            .conversation_set_base_context("aria", &conversation.id, Some("SUMMARY: six questions were answered."));
        st.store.conversation_set_resume("aria", &conversation.id, None);

        // Every original row is still in the transcript the UI pages.
        assert_eq!(st.store.harness_total("aria"), 12);
        assert_eq!(st.store.harness_page("aria", None, 50).len(), 12);

        // The context changed: the summary plus the kept rows, not the twelve originals.
        let context = st.store.harness_recent("aria", 20);
        assert_eq!(context.len(), 4);
        let stored = st.store.conversation_current("aria").unwrap();
        assert_eq!(
            stored.base_context.as_deref(),
            Some("SUMMARY: six questions were answered."),
            "the summary is the conversation's new base context"
        );
        assert_eq!(st.store.conversation_resume("aria"), None, "the next turn starts a fresh session");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn only_a_harness_bot_is_served_and_the_gate_is_the_device() {
        let dir = scratch("conversation-gate");
        let st = state_on(&dir);
        binding_for(&st.home, "aria");

        // No credential: 401, like every other device route.
        let unauth = reset(State(Arc::clone(&st)), HeaderMap::new(), Path("aria".to_string()))
            .await
            .unwrap_err();
        assert_eq!(unauth.0, StatusCode::UNAUTHORIZED);

        // An engine bot's conversation is not this daemon's.
        let engine = reset(State(Arc::clone(&st)), auth(), Path("bruno".to_string()))
            .await
            .unwrap_err();
        assert_eq!(engine.0, StatusCode::NOT_FOUND);

        let invalid = archive(State(Arc::clone(&st)), auth(), Path("../x".to_string()))
            .await
            .unwrap_err();
        assert_eq!(invalid.0, StatusCode::UNPROCESSABLE_ENTITY);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_reset_under_a_running_turn_is_refused() {
        let dir = scratch("conversation-running");
        let st = state_on(&dir);
        // A bot of this test's own. The turn hub is process-global and the suite runs in parallel,
        // so holding the slot for `aria` refused the *other* reset test's conversation instead of
        // this test's — a flake with a 409 nobody could reproduce on its own.
        let bot = "held-aria";
        binding_for(&st.home, bot);
        seed(&st, bot, 1);
        let held = crate::harness_turn::claim_steerable_for_tests(bot, "turn-held");
        assert!(held.is_some(), "the slot was free");

        let refused_reset = reset(State(Arc::clone(&st)), auth(), Path(bot.to_string()))
            .await
            .unwrap_err();
        assert_eq!(refused_reset.0, StatusCode::CONFLICT);
        assert_eq!(refused_reset.1 .0["error"], "turn_running");
        // Nothing moved while the turn owns the conversation.
        assert_eq!(st.store.harness_total(bot), 2);
        crate::harness_turn::release_for_tests(bot);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
