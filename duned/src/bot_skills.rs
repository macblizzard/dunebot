//! A bot's real skills: the directories its harness loads, and the one line each says about itself.
//!
//! ```text
//! GET /v1/bots/{bot}/skills -> 200 {bot, skills: [{name, description}], count}
//! ```
//!
//! Where they live: `bots/{bot}/harness/.claude/skills/{name}/SKILL.md`. The harness child runs with
//! the bot's own `HOME`, so that directory **is** the bot's `~/.claude/skills` — the bundled skills
//! are written there at boot and at bot creation (`skills.rs`, `docs/LOCAL_COMPUTER.md`), and a skill
//! the owner adds to that folder is loaded the same way. A directory with no `SKILL.md` is not a
//! skill the harness loads, so it is not listed.
//!
//! Why a route and not `skills.manage`: that RPC enumerates the **engine's** `profiles/<bot>/skills/`,
//! which a harness-only host does not have. The apps' Skills pane therefore had nothing to ask for a
//! host-served bot, and showed the bot's instruction documents instead — two different things under
//! one heading (reported with a screenshot, 2026-12-01).
//!
//! The description is **read, never invented**: the frontmatter's `description:` when the file has
//! one, otherwise the first prose line of the body. A skill that says nothing about itself is listed
//! with no description at all, and the pane prints its name alone.

use crate::harness::binding;
use crate::routes::{require_device, AppState};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

/// The longest description a row prints. A `SKILL.md` is documentation; its first paragraph can be a
/// page, and a row that wraps to six lines is not a one-line description.
pub const MAX_DESCRIPTION_CHARS: usize = 160;

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({ "detail": msg.into() })))
}

/// The bot's own skills directory — its harness `HOME`'s `.claude/skills`.
fn skills_dir(home: &FsPath, bot: &str) -> PathBuf {
    binding::harness_home(home, bot)
        .join(".claude")
        .join("skills")
}

/// A bot with no binding is not this route's to serve: its skills live in the engine's profile, and
/// `skills.manage` is that bot's route.
fn require_binding(home: &FsPath, bot: &str) -> Result<(), Fail> {
    if !binding::valid_bot_id(bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if !binding::has_binding_file(home, bot) {
        return Err(bad(
            StatusCode::NOT_FOUND,
            format!("there is no bot called `{bot}` on this host"),
        ));
    }
    Ok(())
}

/// The one line a skill says about itself.
///
/// Order: the frontmatter's `description:`; else the first body line that is prose (not a heading, not
/// blank, not the `managed_by:` marker). Anything else yields `""` rather than a sentence this route
/// made up — a fabricated description is worse than none, because the pane would print it as the
/// skill's own words.
pub fn describe(text: &str) -> String {
    let mut frontmatter = false;
    let mut described: Option<String> = None;
    let mut first = true;
    let mut body: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if first {
            first = false;
            if trimmed == "---" {
                frontmatter = true;
                continue;
            }
        }
        if frontmatter {
            if trimmed == "---" {
                frontmatter = false;
                continue;
            }
            if described.is_none() {
                if let Some(rest) = trimmed.strip_prefix("description:") {
                    let value = rest.trim().trim_matches('"').trim_matches('\'').trim();
                    if !value.is_empty() {
                        described = Some(value.to_string());
                    }
                }
            }
            continue;
        }
        body.push(trimmed.to_string());
    }
    if let Some(value) = described {
        return clamp(&value);
    }
    for line in body {
        if line.is_empty() || line.starts_with('#') || line.starts_with("managed_by:") {
            continue;
        }
        return clamp(&line);
    }
    String::new()
}

/// One line, whitespace collapsed, cut at a word boundary inside the cap.
fn clamp(line: &str) -> String {
    let squeezed = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if squeezed.chars().count() <= MAX_DESCRIPTION_CHARS {
        return squeezed;
    }
    let cut: String = squeezed.chars().take(MAX_DESCRIPTION_CHARS).collect();
    let head = match cut.rsplit_once(' ') {
        Some((words, _partial)) => words.trim_end().to_string(),
        None => cut,
    };
    format!("{head}…")
}

/// `GET /v1/bots/{bot}/skills` — every skill this bot's harness loads, by name.
///
/// An empty directory is `200` with an empty list, not an error: "this bot has no skills of its own"
/// is an answer, and the pane has an empty state for it.
pub async fn list(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_binding(&st.home, &bot)?;

    let mut skills: Vec<Value> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(skills_dir(&st.home, &bot)) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || path.is_symlink() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let file = path.join("SKILL.md");
            if !file.is_file() {
                continue;
            }
            // A skill that cannot be read is still a skill the harness will try to load: it is
            // listed with no description rather than hidden.
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            skills.push(json!({ "name": name, "description": describe(&text) }));
        }
    }
    skills.sort_by(|left, right| {
        left["name"]
            .as_str()
            .unwrap_or("")
            .cmp(right["name"].as_str().unwrap_or(""))
    });
    let count = skills.len();
    Ok(Json(json!({ "bot": bot, "skills": skills, "count": count })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::scratch;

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

    fn binding_for(home: &FsPath, bot: &str, json: &str) {
        let dir = binding::harness_home(home, bot);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(binding::BINDING_FILE), json).unwrap();
    }

    fn skill_for(home: &FsPath, bot: &str, name: &str, body: &str) {
        let dir = skills_dir(home, bot).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), body).unwrap();
    }

    #[test]
    fn the_description_is_the_frontmatter_line_or_the_first_prose_line() {
        assert_eq!(
            describe("---\nname: arxiv\ndescription: Search arXiv papers.\n---\n\n# Arxiv\n\nBody.\n"),
            "Search arXiv papers."
        );
        assert_eq!(
            describe("---\nname: theme\nmanaged_by: dune-bridge\n---\n\n# Theme\n\nPick a palette.\n"),
            "Pick a palette."
        );
        // Nothing to say is not something to invent.
        assert_eq!(describe("---\nname: bare\n---\n"), "");
        assert_eq!(describe(""), "");
    }

    #[test]
    fn a_long_description_is_one_line_inside_the_cap() {
        let long = format!("---\ndescription: {}\n---\n", "word ".repeat(120));
        let described = describe(&long);
        assert!(described.chars().count() <= MAX_DESCRIPTION_CHARS + 1, "{described}");
        assert!(!described.contains('\n'));
    }

    #[tokio::test]
    async fn the_list_names_the_skills_the_harness_loads() {
        let dir = scratch("bot-skills-list");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"claude-code"}"#);
        skill_for(&st.home, "aria", "arxiv", "---\ndescription: Search arXiv.\n---\n");
        skill_for(&st.home, "aria", "spotify", "---\nname: spotify\n---\n\n# Spotify\n\nPlay music.\n");
        // A directory with no SKILL.md is not a skill the harness loads.
        std::fs::create_dir_all(skills_dir(&st.home, "aria").join("empty")).unwrap();

        let answer = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("the list answers");
        let rows = answer.0["skills"].as_array().expect("skills");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["name"], "arxiv");
        assert_eq!(rows[0]["description"], "Search arXiv.");
        assert_eq!(rows[1]["name"], "spotify");
        assert_eq!(rows[1]["description"], "Play music.");
        assert_eq!(answer.0["count"], 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_bot_with_no_skills_answers_an_empty_list() {
        let dir = scratch("bot-skills-empty");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"claude-code"}"#);
        let answer = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("the list answers");
        assert_eq!(answer.0["skills"].as_array().map(Vec::len), Some(0));
        assert_eq!(answer.0["count"], 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_bot_the_host_does_not_have_is_404() {
        let dir = scratch("bot-skills-missing");
        let st = state_on(&dir);
        let refused = list(State(Arc::clone(&st)), auth(), Path("ghost".to_string())).await;
        assert_eq!(refused.map(|_| ()).unwrap_err().0, StatusCode::NOT_FOUND);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
