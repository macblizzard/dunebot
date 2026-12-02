//! A bot's real skills: the directories its harness loads, and the one line each says about itself.
//!
//! ```text
//! GET   /v1/bots/{bot}/skills        -> 200 {bot, skills: [{name, description, enabled}], count}
//! PATCH /v1/bots/{bot}/skills/{name}  {"enabled": bool}
//!                                    -> 200 {bot, skill: {name, description, enabled}}
//! POST  /v1/bots/{bot}/skills         {"name", "description", "body"?}
//!                                    -> 201 {bot, skill: {…}, path, bytes}
//! ```
//!
//! ## Off without deleting: the marker file
//!
//! A skill is on when its directory holds `SKILL.md` and off when it holds `SKILL.md.disabled`.
//! That is not a private convention: it is the harness's **own** rule, already relied on by the list
//! below — a directory with no `SKILL.md` is not a skill the harness loads. So switching one off
//! renames one file inside its own folder, which is reversible, keeps the text (and the
//! description) intact, and needs no index the harness would have to read and no flag it might
//! ignore: an unknown frontmatter key would have been loaded anyway.
//!
//! ## Creating one
//!
//! `POST` writes `<skills>/{name}/SKILL.md` (directory 0700, file 0600) with the frontmatter the
//! harness reads (`name:`, `description:`) and the owner's body under a heading. The answer names
//! the file it wrote, relative to the bot's home, so the sheet can say what happened without the
//! host's own paths.
//!
//! Where they live is the **driver's** answer (`harness::drivers::Driver::skills_dir`), because the
//! two harnesses disagree about which directory they read:
//!
//! * `opencode` — `bots/{bot}/harness/.claude/skills/{name}/SKILL.md`. The harness child runs with
//!   the bot's own `HOME`, so that directory **is** the bot's `~/.claude/skills`.
//! * `omp` — `bots/{bot}/harness/.omp/agent/skills/{name}/SKILL.md`, the `skills/` folder of the
//!   agent directory its per-bot `PI_CODING_AGENT_DIR` names. Its Claude-compatible provider reads
//!   `.claude/skills` only at a *project* root, so that folder would be invisible to it.
//!
//! The bundled skills are written to the same place at boot and at bot creation (`skills.rs`,
//! `docs/LOCAL_COMPUTER.md`), and a skill the owner adds to that folder is loaded the same way. A directory with no `SKILL.md` is not a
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
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

/// The longest description a row prints. A `SKILL.md` is documentation; its first paragraph can be a
/// page, and a row that wraps to six lines is not a one-line description.
pub const MAX_DESCRIPTION_CHARS: usize = 160;

/// The file whose presence in a skill's directory is what makes the harness load it.
pub const SKILL_FILE: &str = "SKILL.md";
/// The same file under a name the harness does not look for. Renaming to it is "off"; renaming back
/// is "on" — see the module note.
pub const SKILL_OFF_FILE: &str = "SKILL.md.disabled";
/// A skill is instructions, not a repository. This is the ceiling on one `SKILL.md` the owner writes
/// through the route, so a mis-paste cannot fill the bot's home.
pub const MAX_SKILL_BYTES: usize = 256 * 1024;
/// The name rule for a **new** skill: a directory segment the harness will show as a name, lowercase
/// so two names cannot differ only by case on a file system that folds it.
pub const MAX_SKILL_NAME_CHARS: usize = 64;

/// One skill directory as it sits on disk.
struct OnDisk {
    name: String,
    /// The marker file that is actually there — `SKILL.md` or `SKILL.md.disabled`.
    file: PathBuf,
    /// Whether the harness loads it, i.e. whether the marker is the one it looks for.
    enabled: bool,
}

/// Read one directory as a skill. `None` when it is not one: no marker file at all is a folder the
/// harness never loads and this route never lists (the same rule, in both directions).
fn on_disk(path: &FsPath) -> Option<OnDisk> {
    let name = path.file_name()?.to_str()?.to_string();
    let on = path.join(SKILL_FILE);
    if on.is_file() {
        return Some(OnDisk { name, file: on, enabled: true });
    }
    let off = path.join(SKILL_OFF_FILE);
    if off.is_file() {
        return Some(OnDisk { name, file: off, enabled: false });
    }
    None
}

/// The row the app decodes: a name, the line the file says about itself, and whether it is on.
fn row(skill: &OnDisk) -> Value {
    let name = skill.name.clone();
    let enabled = skill.enabled;
    let text = std::fs::read_to_string(&skill.file).unwrap_or_default();
    json!({ "name": name, "description": describe(&text), "enabled": enabled })
}

/// A new skill's name is a directory and a word the harness prints, so it is validated as both:
/// lowercase letters, digits and single hyphens, starting and ending with a letter or digit.
pub fn valid_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_SKILL_NAME_CHARS
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Why a name was refused, in the sentence the picker shows.
fn name_refusal(name: &str) -> String {
    if name.is_empty() {
        return "a skill needs a name".to_string();
    }
    if name.chars().count() > MAX_SKILL_NAME_CHARS {
        return format!("a skill's name is at most {MAX_SKILL_NAME_CHARS} characters");
    }
    format!(
        "`{name}` is not a skill name: use lowercase letters, digits and hyphens, starting and \
         ending with a letter or digit (for example `release-notes`)"
    )
}

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({ "detail": msg.into() })))
}

/// The bot's own skills directory: the one **its driver** loads, from the table.
///
/// This used to be hard-coded to `.claude/skills` — right for `opencode`, wrong for `omp`, whose
/// Claude-compatible provider reads `.claude/skills` only at a *project* root while its own
/// highest-precedence provider scans `<agent dir>/skills`. Installing a skill where the harness
/// never looks would leave the Agents pane listing skills the bot does not have. Codex reads
/// `~/.agents/skills`, and a driver with no skills folder keeps the historical default.
fn skills_dir(home: &FsPath, bot: &str) -> PathBuf {
    let harness_home = binding::harness_home(home, bot);
    binding::load(home, bot)
        .map(|bound| bound.driver.skills_dir(&harness_home))
        .unwrap_or_else(|_| harness_home.join(".claude").join("skills"))
}

/// The same directory, relative to the bot's harness home — what an answer names so the sheet shows
/// a path without the host's own layout.
fn skills_relative_dir(home: &FsPath, bot: &str) -> String {
    binding::load(home, bot)
        .ok()
        .and_then(|bound| bound.driver.skills_dir)
        .unwrap_or(".claude/skills")
        .to_string()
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

/// `GET /v1/bots/{bot}/skills` — every skill this bot's harness loads, by name, and whether it is on.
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
            // A folder with neither marker is not a skill, in either state — the harness would not
            // load it, so listing it would be a row for something that is not there. A skill that
            // cannot be read *is* still a skill the harness will try to load: it is listed with no
            // description rather than hidden (`row` reads the text and `describe` yields "").
            if let Some(skill) = on_disk(&path) {
                skills.push(row(&skill));
            }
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

#[derive(Deserialize)]
pub struct SkillEnabled {
    pub enabled: bool,
}

/// `PATCH /v1/bots/{bot}/skills/{name}` — switch one skill off, or back on, without deleting it.
///
/// The write is one `rename` inside the skill's own directory (`SKILL.md` ⇄ `SKILL.md.disabled`), so
/// it is atomic, reversible, and leaves the text untouched. Idempotent: asking for the state a skill
/// is already in answers `200` with the row rather than an error, because a phone that reopened the
/// sheet must be able to say "off" again without the host inventing a failure.
pub async fn set_enabled(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((bot, name)): Path<(String, String)>,
    Json(body): Json<SkillEnabled>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_binding(&st.home, &bot)?;
    if !valid_skill_name(&name) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, name_refusal(&name)));
    }
    let dir = skills_dir(&st.home, &bot).join(&name);
    let Some(skill) = on_disk(&dir) else {
        return Err(bad(
            StatusCode::NOT_FOUND,
            format!("there is no skill called `{name}` for {bot}"),
        ));
    };
    if skill.enabled != body.enabled {
        let target = dir.join(if body.enabled { SKILL_FILE } else { SKILL_OFF_FILE });
        std::fs::rename(&skill.file, &target).map_err(|e| {
            bad(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!(
                    "could not switch `{name}` {}: {e}",
                    if body.enabled { "on" } else { "off" }
                ),
            )
        })?;
    }
    // Re-read rather than reporting what was asked for: the row must say what is on disk, and the
    // description comes from whichever file is now the marker.
    let after = on_disk(&dir).ok_or_else(|| {
        bad(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("`{name}` disappeared while it was being switched"),
        )
    })?;
    Ok(Json(json!({ "bot": bot, "skill": row(&after) })))
}

#[derive(Deserialize)]
pub struct SkillCreate {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
}

/// `POST /v1/bots/{bot}/skills` — write a new skill into this bot's own folder.
///
/// The file is `SKILL.md` with the frontmatter the harness reads, so what the route creates is what
/// the next turn loads: no index to refresh, no second store. Directory `0700`, file `0600` — the
/// same rule as every other document in the bot's home, and the reason a skill's body (often the
/// bot's own private instructions) is not readable by another account on the host.
pub async fn create(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
    Json(body): Json<SkillCreate>,
) -> Result<(StatusCode, Json<Value>), Fail> {
    require_device(&st, &headers)?;
    require_binding(&st.home, &bot)?;

    let name = body.name.trim().to_string();
    if !valid_skill_name(&name) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, name_refusal(&name)));
    }
    let description = body
        .description
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let prose = body.body.unwrap_or_default();
    let text = skill_file_text(&name, &description, &prose);
    if text.len() > MAX_SKILL_BYTES {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "that skill is {} bytes; one `SKILL.md` is at most {MAX_SKILL_BYTES}",
                text.len()
            ),
        ));
    }

    let dir = skills_dir(&st.home, &bot).join(&name);
    // A directory that is already a skill is a duplicate; a leftover empty folder is not, and is
    // written into (an interrupted create must not leave a name unusable for ever).
    if on_disk(&dir).is_some() {
        return Err(bad(
            StatusCode::CONFLICT,
            format!("a skill called `{name}` already exists for {bot}"),
        ));
    }
    write_private_file(&dir, &text).map_err(|e| {
        bad(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("could not write `{name}` into {bot}'s skills: {e}"),
        )
    })?;

    let after = on_disk(&dir).ok_or_else(|| {
        bad(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("`{name}` was written but is not readable back"),
        )
    })?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "bot": bot,
            "skill": row(&after),
            // Relative to the bot's harness home: what was written, named without the host's paths.
            "path": format!("{}/{name}/{SKILL_FILE}", skills_relative_dir(&st.home, &bot)),
            "bytes": text.len(),
        })),
    ))
}

/// Install one of the host's **bundled** skills into this bot's own folder.
///
/// The bytes are `skills::render`'s and the write is `skills::write_skill`'s — the same two calls the
/// boot-time install makes, for one name — so a skill installed from a page is byte-for-byte the one
/// the next restart would have written, and the `managed_by:` marker keeps a hand-written skill of
/// the same name untouched (`Foreign`).
///
/// The answer is the row [`list`] draws, so a page can show what it just installed without a second
/// read. Every refusal is one sentence: a name this host does not bundle, a skill its `platforms:`
/// list excludes, a template that needs the local-computer CLI on a host that has none, or a write
/// that failed.
pub fn install_bundled(home: &FsPath, bot: &str, name: &str) -> Result<Value, String> {
    let Some(skill) = crate::skills::BUNDLED_SKILLS.iter().find(|skill| skill.name == name) else {
        return Err(format!("`{name}` is not one of the skills this host bundles"));
    };
    if !crate::skills::applies_on(skill.template, crate::skills::host_os()) {
        return Err(format!(
            "`{name}` does not apply to {} — its own `platforms:` list excludes it",
            crate::skills::host_os()
        ));
    }
    // The CLI path the boot install baked in, when the scripts made it to disk. A skill that only
    // names siblings of it is written either way (`needs_cli` is false for those).
    let cli = home.join("bin").join(crate::skills::CLI_SCRIPT);
    let cli = cli.is_file().then_some(cli);
    if cli.is_none() && crate::skills::needs_cli(skill) {
        return Err(format!(
            "`{name}` runs this host's local-computer script, which is not on disk — \
             `skills::install_scripts` writes it at boot"
        ));
    }
    let root = crate::skills::harness_skills_root(home, bot);
    let body = crate::skills::render(
        skill,
        cli.as_deref(),
        &crate::skills::Endpoints::from_process_env(home),
    );
    match crate::skills::write_skill(&root, skill.name, &body) {
        crate::skills::Outcome::Written | crate::skills::Outcome::Current => {}
        crate::skills::Outcome::Foreign => {
            return Err(format!(
                "a skill called `{name}` is already in this bot's folder and was not written by \
                 this host; it is left exactly as it is"
            ))
        }
        crate::skills::Outcome::PlatformSkipped => {
            return Err(format!("`{name}` does not apply to this host"))
        }
        crate::skills::Outcome::NoCli => {
            return Err(format!("`{name}` needs the local-computer script, which is not on this host"))
        }
        crate::skills::Outcome::Failed(reason) => {
            return Err(format!("`{name}` could not be written: {reason}"))
        }
    }
    let dir = root.join(name);
    let after = on_disk(&dir).ok_or_else(|| {
        format!("`{name}` was written but is not readable back as a skill")
    })?;
    Ok(row(&after))
}

/// Remove one skill from this bot's own folder — the directory and the file inside it.
///
/// **A bundled name is refused.** `skills::install` writes every bundled skill again at boot, so a
/// delete here would look like it worked and be back after a restart; `set_enabled` (off) is the
/// reversible switch for those, and the page says so instead of offering a button that undoes itself.
///
/// The directory is checked before it is removed: it must be the one `skills_dir` names, it must not
/// be a symlink, and it must hold a marker file — the same three facts that made it a row in
/// [`list`]. A path that is not a skill this route lists is never a path this route deletes.
pub fn remove(home: &FsPath, bot: &str, name: &str) -> Result<(), String> {
    if crate::skills::BUNDLED_SKILLS.iter().any(|skill| skill.name == name) {
        return Err(format!(
            "`{name}` is bundled with this host, which writes it again at every boot — it cannot be \
             removed here. Switch it off instead, or leave it; the file is read-only on this page."
        ));
    }
    if !valid_skill_name(name) {
        return Err(name_refusal(name));
    }
    let dir = skills_dir(home, bot).join(name);
    let meta = std::fs::symlink_metadata(&dir)
        .map_err(|_| format!("there is no skill called `{name}` for {bot}"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!("`{name}` is not a skill directory in {bot}'s folder"));
    }
    if on_disk(&dir).is_none() {
        return Err(format!("there is no skill called `{name}` for {bot}"));
    }
    std::fs::remove_dir_all(&dir)
        .map_err(|e| format!("could not remove `{name}` from {bot}'s skills: {e}"))
}

/// The `SKILL.md` a create writes: frontmatter first, then a heading, then the owner's prose.
///
/// `description:` is written only when there is one — an empty key would make `describe` return "" by
/// contract and put a line in the file that says nothing.
fn skill_file_text(name: &str, description: &str, body: &str) -> String {
    let mut text = String::from("---\n");
    text.push_str(&format!("name: {name}\n"));
    if !description.is_empty() {
        text.push_str(&format!("description: {description}\n"));
    }
    text.push_str("---\n\n");
    text.push_str(&format!("# {name}\n"));
    let prose = body.trim();
    if !prose.is_empty() {
        text.push('\n');
        text.push_str(prose);
        text.push('\n');
    }
    text
}

/// Create `<dir>` (0700) and write `SKILL.md` inside it with 0600.
///
/// `OpenOptions::mode` applies only when the file is **created**, which is what makes this the whole
/// permission rule: a create cannot widen an existing file's mode, and a skill is never more readable
/// than the bot's home already is.
fn write_private_file(dir: &FsPath, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(dir.join(SKILL_FILE))?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    // `create(true)` on an existing file keeps its old mode; the writer is the owner either way, so
    // the mode is set after the write instead of trusted to the open.
    std::fs::set_permissions(dir.join(SKILL_FILE), std::fs::Permissions::from_mode(0o600))?;
    Ok(())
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

    // MARK: On and off, without deleting

    #[tokio::test]
    async fn a_skill_is_switched_off_and_back_on_round_trip() {
        let dir = scratch("bot-skills-toggle");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"claude-code"}"#);
        skill_for(&st.home, "aria", "arxiv", "---\ndescription: Search arXiv.\n---\n");

        // Off.
        let answer = set_enabled(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "arxiv".to_string())),
            Json(SkillEnabled { enabled: false }),
        )
        .await
        .expect("the switch answers");
        assert_eq!(answer.0["skill"]["enabled"], false);
        // The description survives the rename: it is read from whichever file is the marker.
        assert_eq!(answer.0["skill"]["description"], "Search arXiv.");
        let folder = skills_dir(&st.home, "aria").join("arxiv");
        assert!(!folder.join(SKILL_FILE).is_file(), "SKILL.md is still loadable");
        assert!(folder.join(SKILL_OFF_FILE).is_file(), "the off marker was not written");

        // The list reports it, so a reopened sheet cannot draw it as on.
        let listed = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("the list answers");
        let rows = listed.0["skills"].as_array().expect("skills");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["enabled"], false);
        assert_eq!(rows[0]["description"], "Search arXiv.");

        // Asking again is not a failure: the state asked for is the state on disk.
        let again = set_enabled(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "arxiv".to_string())),
            Json(SkillEnabled { enabled: false }),
        )
        .await
        .expect("an idempotent switch answers");
        assert_eq!(again.0["skill"]["enabled"], false);

        // And back on.
        let back = set_enabled(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "arxiv".to_string())),
            Json(SkillEnabled { enabled: true }),
        )
        .await
        .expect("the switch answers");
        assert_eq!(back.0["skill"]["enabled"], true);
        assert!(folder.join(SKILL_FILE).is_file());
        assert!(!folder.join(SKILL_OFF_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn switching_a_skill_that_is_not_there_says_so() {
        let dir = scratch("bot-skills-toggle-missing");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"claude-code"}"#);
        let refused = set_enabled(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "ghost".to_string())),
            Json(SkillEnabled { enabled: false }),
        )
        .await;
        let (status, body) = refused.expect_err("no such skill is not a switch");
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body.0["detail"], "there is no skill called `ghost` for aria");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_folder_that_is_not_a_skill_is_not_listed_in_either_state() {
        let dir = scratch("bot-skills-not-a-skill");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"claude-code"}"#);
        std::fs::create_dir_all(skills_dir(&st.home, "aria").join("stray")).unwrap();
        let listed = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("the list answers");
        assert_eq!(listed.0["count"], 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // MARK: Creating one

    #[tokio::test]
    async fn a_created_skill_is_the_file_the_harness_loads() {
        let dir = scratch("bot-skills-create");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"claude-code"}"#);

        let (status, answer) = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(SkillCreate {
                name: "release-notes".to_string(),
                description: Some("Write the notes for a release.".to_string()),
                body: Some("Read the commits, then write one paragraph per feature.".to_string()),
            }),
        )
        .await
        .expect("the create answers");
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(answer.0["skill"]["name"], "release-notes");
        assert_eq!(answer.0["skill"]["enabled"], true);
        assert_eq!(answer.0["skill"]["description"], "Write the notes for a release.");
        assert_eq!(answer.0["path"], ".claude/skills/release-notes/SKILL.md");
        assert!(answer.0["bytes"].as_u64().unwrap() > 0);

        // What it says it wrote is what is on disk, and the list agrees because it is the same file.
        let folder = skills_dir(&st.home, "aria").join("release-notes");
        let text = std::fs::read_to_string(folder.join(SKILL_FILE)).unwrap();
        assert!(text.starts_with("---\nname: release-notes\n"), "{text}");
        assert!(text.contains("description: Write the notes for a release."), "{text}");
        assert!(text.contains("one paragraph per feature"), "{text}");
        let listed = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("the list answers");
        assert_eq!(listed.0["skills"][0]["name"], "release-notes");
        assert_eq!(listed.0["skills"][0]["description"], "Write the notes for a release.");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_create_answer_is_the_row_the_list_shows_and_the_size_it_wrote() {
        let dir = scratch("bot-skills-create-answer");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"claude-code"}"#);
        let (status, answer) = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(SkillCreate {
                name: "release-notes".to_string(),
                description: Some("Write the notes for a release.".to_string()),
                body: Some("Read the commits.".to_string()),
            }),
        )
        .await
        .expect("the create answers");
        assert_eq!(status, StatusCode::CREATED);
        // The four things an app reads: the bot, the row, the path (relative to the bot's home) and
        // the size — the same row `GET /skills` answers, so a sheet can insert it without a re-read.
        assert_eq!(answer.0["bot"], "aria");
        let row = &answer.0["skill"];
        assert_eq!(row["name"], "release-notes");
        assert_eq!(row["description"], "Write the notes for a release.");
        assert_eq!(row["enabled"], true);
        let path = answer.0["path"].as_str().unwrap();
        assert_eq!(path, ".claude/skills/release-notes/SKILL.md");
        assert!(!path.starts_with('/'), "the answer named an absolute host path: {path}");
        let on_disk = std::fs::read_to_string(
            skills_dir(&st.home, "aria").join("release-notes").join(SKILL_FILE),
        )
        .unwrap();
        assert_eq!(answer.0["bytes"].as_u64(), Some(on_disk.len() as u64));

        // And the list's first row is the same row, character for character.
        let listed = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("the list answers");
        assert_eq!(listed.0["skills"][0], *row);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_created_skill_is_private_to_its_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("bot-skills-create-perms");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"claude-code"}"#);
        let _ = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(SkillCreate {
                name: "private".to_string(),
                description: None,
                body: None,
            }),
        )
        .await
        .expect("the create answers");

        let folder = skills_dir(&st.home, "aria").join("private");
        let file = folder.join(SKILL_FILE);
        let dir_mode = std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777;
        let file_mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700, "the skill's directory is {dir_mode:o}");
        assert_eq!(file_mode, 0o600, "the skill's file is {file_mode:o}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_name_the_host_will_not_take_is_refused_in_a_sentence() {
        let dir = scratch("bot-skills-create-name");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"claude-code"}"#);
        for (name, because) in [
            ("Release Notes", "an uppercase name with a space"),
            ("arxiv_2", "an underscore"),
            ("-leading", "a leading hyphen"),
            ("two--hyphens", "a doubled hyphen"),
            ("", "no name at all"),
        ] {
            let refused = create(
                State(Arc::clone(&st)),
                auth(),
                Path("aria".to_string()),
                Json(SkillCreate {
                    name: name.to_string(),
                    description: None,
                    body: None,
                }),
            )
            .await;
            let (status, body) = refused.unwrap_err();
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{because}");
            let detail = body.0["detail"].as_str().unwrap();
            assert!(detail.len() > 12, "{because}: {detail}");
            assert!(
                detail.contains("lowercase") || detail.contains("needs a name"),
                "{because}: {detail}"
            );
        }
        // Nothing was written for a refused name.
        assert!(!skills_dir(&st.home, "aria").join("Release Notes").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_second_skill_of_the_same_name_is_refused() {
        let dir = scratch("bot-skills-create-dup");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"claude-code"}"#);
        skill_for(&st.home, "aria", "arxiv", "---\ndescription: Search arXiv.\n---\n");
        let refused = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(SkillCreate {
                name: "arxiv".to_string(),
                description: Some("A second one.".to_string()),
                body: None,
            }),
        )
        .await;
        let (status, body) = refused.expect_err("a duplicate is not a create");
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body.0["detail"], "a skill called `arxiv` already exists for aria");
        // The skill that was there is untouched.
        assert_eq!(
            std::fs::read_to_string(skills_dir(&st.home, "aria").join("arxiv").join(SKILL_FILE))
                .unwrap(),
            "---\ndescription: Search arXiv.\n---\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_skill_that_is_too_big_is_refused_by_its_size() {
        let dir = scratch("bot-skills-create-big");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"claude-code"}"#);
        let refused = create(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(SkillCreate {
                name: "huge".to_string(),
                description: None,
                body: Some("x".repeat(MAX_SKILL_BYTES + 1)),
            }),
        )
        .await;
        let (status, body) = refused.expect_err("too big is not a create");
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(body.0["detail"].as_str().unwrap().contains("at most"));
        assert!(!skills_dir(&st.home, "aria").join("huge").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
