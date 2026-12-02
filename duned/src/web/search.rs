//! Search: one query over the host's own message store, across every bot it serves.
//!
//! The Mac searches a conversation from the bot panel and the whole roster from the sidebar's field.
//! The browser's floor now opens this page (`GET /app/search?q=`), and it reads the **same**
//! transcript the pages draw — `Store::search_harness` over `harness_messages`, current conversations
//! only — so a hit is a line the bot page would show. Results are grouped by bot, each with the
//! matched line and a link into that conversation.
//!
//! Three states, each said rather than implied: an empty query (what this searches), a query shorter
//! than two characters (one keystroke is not a search, the same rule `search.rs` keeps for the API),
//! and a query with no matches.

use super::roster;
use super::{gate, Gate};
use crate::store::HarnessHit;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{html, Markup};
use std::sync::Arc;

#[derive(serde::Deserialize)]
pub(super) struct SearchQuery {
    #[serde(default)]
    q: Option<String>,
}

/// The API's own floor: a single character is not a search over a whole host.
const MIN_QUERY: usize = 2;
/// Long enough to be useful, short enough that a paste cannot become a table scan's whole cost.
const MAX_QUERY: usize = 120;
/// What one page asks the store for. Grouping happens here, so the cap is global and newest-first.
const LIMIT: i64 = 120;

pub(super) async fn page(
    State(web): State<Arc<super::Web>>,
    Query(query): Query<SearchQuery>,
    headers: HeaderMap,
) -> Response {
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => {
            return Redirect::to(&format!("/app/login?next=%2Fapp%2Fsearch")).into_response()
        }
    };
    let roster = roster::read(&web).await;
    let typed = query.q.unwrap_or_default();
    let needle = typed.trim().to_string();
    let hits: Vec<HarnessHit> = if needle.chars().count() >= MIN_QUERY {
        web.app
            .store
            .search_harness(&needle.chars().take(MAX_QUERY).collect::<String>(), LIMIT)
    } else {
        Vec::new()
    };

    // Grouped by bot, in the order the newest hit put each bot: the bot most recently heard from is
    // first, and inside a group the hits keep their newest-first order.
    let mut groups: Vec<(String, Vec<HarnessHit>)> = Vec::new();
    for hit in hits {
        match groups.iter_mut().find(|(bot, _)| *bot == hit.bot) {
            Some((_, rows)) => rows.push(hit),
            None => groups.push((hit.bot.clone(), vec![hit])),
        }
    }
    let total: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
    let too_short = !needle.is_empty() && needle.chars().count() < MIN_QUERY;

    let body = html! {
        div class="topbar" {
            h1 { "Search" }
            span class="spacer" {}
            form class="search-form" method="get" action="/app/search" role="search" {
                input type="search" name="q" value=(needle) placeholder="Search every conversation…"
                      aria-label="Search every conversation" autofocus;
                button type="submit" class="button small" { "Search" }
            }
        }
        div class="page" {
            @if needle.is_empty() {
                // ---- the empty state: what this searches --------------------------------
                section class="card" data-state="empty" {
                    h2 { "Search every bot's conversation" }
                    p {
                        "One query over the messages this host keeps — the same transcript each bot's "
                        "page draws — across every bot the owner has here. Results are grouped by bot."
                    }
                    p class="meta" { "Type at least two characters. Try a word you remember saying, or a phrase from an answer." }
                }
            } @else if too_short {
                section class="card" data-state="short" {
                    h2 { "One more character" }
                    p { "A search needs at least two characters; one keystroke is not a query." }
                }
            } @else if groups.is_empty() {
                // ---- the no-results state ----------------------------------------------
                section class="card" data-state="no-results" {
                    h2 { "No messages match “" (needle) "”" }
                    p {
                        "This searched every bot's current conversation on this host. Try a shorter "
                        "word, or check whether the conversation was reset — an archived conversation "
                        "is history the search does not page."
                    }
                }
            } @else {
                p class="search-count meta" {
                    (total) " message" @if total != 1 { "s" } " in " (groups.len()) " bot" @if groups.len() != 1 { "s" }
                }
                div class="search-groups" {
                    @for (bot, rows) in &groups {
                        section class="search-group" data-bot=(bot) {
                            h2 class="search-group-head" {
                                a href={ "/app/bots/" (bot) } { (bot) }
                                span class="group-count" { (rows.len()) }
                            }
                            ul class="search-hits" {
                                @for hit in rows {
                                    li {
                                        a class="search-hit" href={ "/app/bots/" (bot) }
                                          title=(format!("Open {}'s conversation", bot)) {
                                            span class="search-role" {
                                                (if hit.row.role == "user" { "You" } else { bot })
                                            }
                                            span class="search-line" {
                                                (excerpt(&hit.row.content, &needle))
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    };
    Html(super::shell(
        &web,
        &session,
        &roster,
        "Search",
        None,
        super::Section::Search,
        body,
    ))
    .into_response()
}

/// The matched line around the first occurrence: a little of what came before, the match drawn in
/// `<mark>`, and the rest. Whitespace is collapsed first — a hit is one readable line, not the body.
fn excerpt(text: &str, needle: &str) -> Markup {
    const BEFORE: usize = 60;
    const AFTER: usize = 120;
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = flat.to_lowercase();
    let pin = needle.to_lowercase();
    let Some(byte) = lower.find(&pin) else {
        let head: String = flat.chars().take(BEFORE + AFTER).collect();
        return html! { (head) };
    };
    let start = lower[..byte].chars().count();
    let matched = pin.chars().count();
    let total = flat.chars().count();
    let from = start.saturating_sub(BEFORE);
    let to = (start + matched + AFTER).min(total);
    let before: String = flat.chars().skip(from).take(start - from).collect();
    let hit: String = flat.chars().skip(start).take(matched.min(total.saturating_sub(start))).collect();
    let after: String = flat.chars().skip(start + matched).take(to.saturating_sub(start + matched)).collect();
    html! {
        @if from > 0 { "…" }
        (before)
        mark { (hit) }
        (after)
        @if to < total { "…" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excerpt_keeps_the_match_and_marks_it() {
        let body = "The vault key is rotated every quarter by the daemon.";
        let markup = excerpt(body, "rotated").into_string();
        assert!(markup.contains("<mark>rotated</mark>"), "{markup}");
        assert!(markup.contains("vault key is"), "the line around it survives: {markup}");
    }

    #[test]
    fn an_excerpt_of_a_missing_needle_is_still_one_line() {
        let markup = excerpt("one   two\nthree", "four").into_string();
        assert_eq!(markup, "one two three");
    }

    #[test]
    fn the_query_floor_is_the_apis() {
        assert_eq!(MIN_QUERY, 2);
        assert!(MAX_QUERY >= 120);
    }
}
