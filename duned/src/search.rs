//! Full-text-lite search across every bot's conversation.
//!
//! `GET /v1/search?q=&limit=&offset=` →
//! `{query, total, more, results:[{profile, session_id, role, at, snippet, match}]}`
//!
//! Deliberate choices, matching the production bridge so the page behaves the same:
//!
//! * A query shorter than two characters answers empty instead of erroring — the app fires this as
//!   the person types, and one keystroke is not a search.
//! * The store does the scan (`Store::search_harness` over `harness_messages`, current conversations
//!   only), so the API and the browser's search page read one implementation.
//! * Paging is global and newest first: the store answers a bounded page, and the offsets here are
//!   over that page.

use crate::routes::{require_device, AppState};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

const MIN_QUERY: usize = 2;
const MAX_QUERY: usize = 120;
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 100;
const SNIPPET_PAD: usize = 80;
const MAX_CONTENT_CHARS: usize = 100_000;

#[derive(Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    pub q: String,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The line around the first match, and the matched text as it was written.
fn snippet(text: &str, needle: &str) -> (String, String) {
    let body = flat(text);
    let hay = body.to_lowercase();
    let pin = needle.to_lowercase();
    let Some(byte_index) = hay.find(&pin) else {
        return (body.chars().take(SNIPPET_PAD * 2).collect(), String::new());
    };
    // Char boundaries: the needle may be multi-byte, and slicing by byte would panic.
    let start_chars = hay[..byte_index].chars().count();
    let needle_chars = pin.chars().count();
    let total = body.chars().count();
    let start = start_chars.saturating_sub(SNIPPET_PAD);
    let end = (start_chars + needle_chars + SNIPPET_PAD).min(total);
    let mut out: String = body.chars().skip(start).take(end - start).collect();
    if start > 0 {
        out.insert(0, '…');
    }
    if end < total {
        out.push('…');
    }
    let matched: String = body.chars().skip(start_chars).take(needle_chars).collect();
    (out, matched)
}

pub async fn search(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let needle: String = q.q.trim().chars().take(MAX_QUERY).collect();
    if needle.chars().count() < MIN_QUERY {
        return Ok(Json(json!({"query": needle, "total": 0, "more": false, "results": []})));
    }
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let offset = q.offset.unwrap_or(0);

    // One bounded page from the store, newest first, then the requested slice of it.
    let hits = st.store.search_harness(&needle, (offset + limit) as i64);
    let total = hits.len();
    let results: Vec<Value> = hits
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|hit| {
            let trimmed: String = hit.row.content.chars().take(MAX_CONTENT_CHARS).collect();
            let (snip, matched) = snippet(&trimmed, &needle);
            json!({
                "profile": hit.bot,
                "session_id": hit.row.session_id,
                "role": hit.row.role,
                "at": hit.row.timestamp,
                "snippet": snip,
                "match": matched,
            })
        })
        .collect();

    Ok(Json(json!({
        "query": needle,
        "total": total,
        "more": offset + limit < total,
        "results": results,
    })))
}
