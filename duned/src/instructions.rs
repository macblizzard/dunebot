//! A bot's instructions: its **persona** and the named documents behind it (`skills.manage` on an
//! engine host, `/v1/bots/{bot}/instructions` here).
//!
//! ```text
//! GET  /v1/bots/{bot}/instructions            -> 200 {bot, persona: {…}, documents: [{…}]}
//! PUT  /v1/bots/{bot}/instructions            {"text": "…"} -> 200 {bot, persona: {…}}
//! GET  /v1/bots/{bot}/instructions/{name}     -> 200 {name, label, text, chars, bytes, limit, present, modified_at}
//!                                             -> 404 {"detail": "there is no instruction document called `…`"}
//! PUT  /v1/bots/{bot}/instructions/{name}     {"text": "…"} -> 200 (same shape)
//! ```
//!
//! Two stores, one authority each:
//!
//! * **The persona is `binding.json`'s `persona` field.** That file is what a turn loads, so a PUT here
//!   is what the bot reads on its next message — there is no second copy to drift, and the roster and
//!   `PATCH /v1/bots/{bot}` already read the same field. A PUT rewrites the whole binding atomically
//!   (temp + rename) and never touches `harness` or `model`.
//! * **A named document is `bots/{bot}/harness/instructions/{name}.md`**, one file per document. The name
//!   is a slug (`[a-z0-9][a-z0-9_-]{0,40}`), never a path: nothing a caller sends is joined onto a
//!   directory, so traversal is not a thing to defend against — a request cannot express one. A write
//!   is temp + rename with mode 0600 (the bot's own notes, not the host's public files), and a symlink
//!   is refused rather than followed or written through.
//!
//! The documents are **read into the turn's context** (`context_block`), after the compacted summary and
//! before the recent transcript rows, capped so a pile of documents cannot crowd out the conversation.
//! They are instructions, not transcript: nothing here becomes a `user` row.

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

/// The name the persona answers to in the `{name}` route, so a client can address it the same way it
/// addresses a document.
pub const PERSONA: &str = "persona";

/// The document a bot is told *who it is* by, beside its persona: `PUT /v1/bots/{bot}/instructions/soul`,
/// and `SOUL.md` on disk. A new bot may be seeded with it from the host's saved default
/// ([`seed_soul`]), which is the same file and the same route a later save writes.
pub const SOUL: &str = "soul";

/// The document a bot's remembered facts are read from: `PUT /v1/bots/{bot}/instructions/memory`,
/// and `memories/MEMORY.md` on an engine profile. Separate from [`SOUL`] because the Memory pane
/// saves it separately, and because an import has three documents to write, not one.
pub const MEMORY: &str = "memory";

/// The document behind "What it knows about you": `PUT /v1/bots/{bot}/instructions/user`, and
/// `memories/USER.md` on an engine profile. The Memory pane reads all three documents, so an import
/// that wrote only `soul` and `memory` left the owner's own portrait blank in the app while the file
/// on disk held it.
pub const USER: &str = "user";

/// One document's ceiling. Generous for instructions, small enough that a mis-pasted manual is refused
/// rather than replayed into every turn.
pub const MAX_DOCUMENT_BYTES: usize = 64 * 1024;

/// How many named documents a bot may have. Each one is replayed into every turn, so the count is a
/// cost bound, not an arbitrary limit.
pub const MAX_DOCUMENTS: usize = 32;

/// How much of all documents is injected into one turn's context. Documents past this are named but not
/// replayed, and the prompt says so — silently dropping half a document is the failure this bounds.
pub const MAX_CONTEXT_BYTES: usize = 48 * 1024;

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({"detail": msg.into()})))
}

/// A document name is a file stem, so it is validated as one: lowercase, starts with a letter or digit,
/// no separators, no dots.
/// A client may name a document the way the files on disk are named (`soul.md`), because that is
/// what the apps show. The stored name is the slug, so a trailing `.md` is accepted and dropped
/// rather than refused — the alternative was a save that failed on a name the app had just shown.
fn slug(name: &str) -> String {
    match name.strip_suffix(".md") {
        Some(stem) if !stem.is_empty() => stem.to_string(),
        _ => name.to_string(),
    }
}

pub fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    match bytes.first() {
        Some(first) if first.is_ascii_lowercase() || first.is_ascii_digit() => {}
        _ => return false,
    }
    bytes.len() <= 41
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
}

/// The bot's own instructions directory.
fn documents_dir(home: &FsPath, bot: &str) -> PathBuf {
    binding::harness_home(home, bot).join("instructions")
}

fn document_path(home: &FsPath, bot: &str, name: &str) -> PathBuf {
    documents_dir(home, bot).join(format!("{name}.md"))
}

/// A bot with no binding is not this route's to serve: its instructions live in the engine's profile,
/// and inventing a second home for them here would be a copy the agent never reads.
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

fn modified_at(path: &FsPath) -> Option<String> {
    std::fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|age| crate::backup::iso_at(age.as_secs()))
}

/// The persona as the pane needs it: the text, its size, and whether it is set at all.
fn persona_value(home: &FsPath, bot: &str) -> Value {
    let path = binding::harness_home(home, bot).join(binding::BINDING_FILE);
    let text = binding::read(home, bot)
        .ok()
        .flatten()
        .and_then(|b| b.persona)
        .unwrap_or_default();
    json!({
        "name": PERSONA,
        "label": "Persona",
        "text": text,
        "chars": text.chars().count(),
        "bytes": text.len(),
        "limit": binding::MAX_PERSONA_BYTES,
        "present": !text.trim().is_empty(),
        "modified_at": modified_at(&path),
    })
}

/// One document, read fresh. `present` distinguishes "not written yet" from "there is a file I could not
/// read", which is the difference between an empty pane and a fault worth reporting.
fn document_value(home: &FsPath, bot: &str, name: &str) -> Value {
    let path = document_path(home, bot, name);
    let shape = |text: &str, present: bool, error: Option<String>| {
        let mut value = json!({
            "name": name,
            "label": name,
            "text": text,
            "chars": text.chars().count(),
            "bytes": text.len(),
            "limit": MAX_DOCUMENT_BYTES,
            "present": present,
            "modified_at": modified_at(&path),
        });
        if let Some(why) = error {
            value["error"] = json!(why);
        }
        value
    };
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            shape("", false, Some("this is a symlink, not an instruction document".to_string()))
        }
        Ok(_) => match std::fs::read_to_string(&path) {
            Ok(text) => {
                let present = !text.trim().is_empty();
                shape(&text, present, None)
            }
            Err(e) => shape("", false, Some(format!("could not read it: {e}"))),
        },
        Err(_) => shape("", false, None),
    }
}

/// Every document a bot has, sorted by name. A file whose stem is not a valid name is not listed and not
/// read: the allow-list is the same rule a request has to pass.
fn document_names(home: &FsPath, bot: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(documents_dir(home, bot))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    if !path.is_file() || path.is_symlink() {
                        return None;
                    }
                    if path.extension().and_then(|e| e.to_str()) != Some("md") {
                        return None;
                    }
                    let stem = path.file_stem()?.to_str()?.to_string();
                    valid_name(&stem).then_some(stem)
                })
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names.dedup();
    names
}

/// Why a document write was refused: the status the instructions route answers with, and the sentence.
///
/// One refusal type for both writers — the route and a create seeding a soul — so a symlink is
/// refused with `409` on both paths instead of a status one of them invented.
struct WriteRefusal {
    status: StatusCode,
    message: String,
}

fn refuse(status: StatusCode, message: impl Into<String>) -> WriteRefusal {
    WriteRefusal { status, message: message.into() }
}

/// Write `text` to `path` through a temp file, then rename it into place, mode 0600.
///
/// Same two properties `bot_docs` keeps for a memory: the target only ever holds a complete document, and
/// a rewrite never widens the mode of a file that is the bot's private instruction. The refusal carries
/// its own status so the route (`write_atomic`) and a create seeding a soul (`seed_soul`) answer the
/// same way — a symlink is `409` on both, never a write through it.
fn write_document(path: &FsPath, text: &str) -> Result<(), WriteRefusal> {
    if std::fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(refuse(
            StatusCode::CONFLICT,
            "refusing to write through a symlink",
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| refuse(StatusCode::INTERNAL_SERVER_ERROR, "no instructions directory"))?;
    std::fs::create_dir_all(parent).map_err(|e| {
        refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("could not prepare: {e}"))
    })?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "document.md".to_string());
    let tmp = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        crate::auth::random_token(4)
    ));
    if let Err(e) = std::fs::write(&tmp, text.as_bytes()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("could not write: {e}")));
    }
    set_private(&tmp);
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("could not save: {e}")));
    }
    Ok(())
}

/// The route's own write: [`write_document`] with its refusal turned into the HTTP answer.
fn write_atomic(path: &FsPath, text: &str) -> Result<(), Fail> {
    write_document(path, text).map_err(|refusal| bad(refusal.status, refusal.message))
}

fn set_private(path: &FsPath) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// What seeding a document would do — decided once, so a writer and a preview cannot disagree.
///
/// A backup preview has to say what an import will write *and* what it will refuse, and the importer
/// must then do exactly that. One decision function, [`seed_plan`], and two thin callers
/// ([`seed_document`] and the import's preview) is how the two answers stay the same answer.
pub(crate) enum Seed {
    /// Empty text: nothing to write, and nothing to report.
    Nothing,
    /// The document would be (or was) written.
    Written,
    /// Refused, in the sentence the pane or the preview shows.
    Refused(String),
}

/// The document as it is on disk, or `""` when there is none — what an import reads to know whether
/// a bot already has its own soul before it decides to write one.
pub(crate) fn document_text(home: &FsPath, bot: &str, name: &str) -> String {
    std::fs::read_to_string(document_path(home, bot, name)).unwrap_or_default()
}

/// Whether `text` may become document `name`, and why not when it may not.
///
/// The same two limits the route applies — [`MAX_DOCUMENT_BYTES`] per document and [`MAX_DOCUMENTS`]
/// per bot — because a seeded or imported document that a save would refuse would leave the bot
/// holding instructions its own pane could not have produced. A document that already exists is
/// never counted as a new one, so re-seeding `soul` never trips the count.
pub(crate) fn seed_plan(home: &FsPath, bot: &str, name: &str, text: &str) -> Seed {
    if text.trim().is_empty() {
        return Seed::Nothing;
    }
    if !valid_name(name) {
        return Seed::Refused(format!("`{name}` is not an instruction name"));
    }
    if text.len() > MAX_DOCUMENT_BYTES {
        return Seed::Refused(format!(
            "the document `{name}` is larger than {MAX_DOCUMENT_BYTES} bytes (it is {})",
            text.len()
        ));
    }
    let existing = document_names(home, bot);
    if !existing.iter().any(|known| known == name) && existing.len() >= MAX_DOCUMENTS {
        return Seed::Refused(format!(
            "this bot already has {MAX_DOCUMENTS} instruction documents, so `{name}` was not added"
        ));
    }
    Seed::Written
}

/// Seed one document from text the host did not type: a create's default soul, or an import's soul
/// and memory.
///
/// The write goes through [`document_path`] and [`write_document`] — the same two the route uses — so
/// a seeded document is indistinguishable from one the owner typed into the pane: `document_names`
/// lists it, the next turn replays it, and the ceiling is the route's own. `Ok(false)` means there
/// was nothing to write, which is not a failure: an empty string is "unknown", never "erase".
///
/// The refusal is the route's own — a document left as a symlink is refused here exactly as
/// `PUT …/instructions/{name}` refuses it, so the caller leaves the bot without that document rather
/// than following the link or writing an empty file over it.
pub(crate) fn seed_document(home: &FsPath, bot: &str, name: &str, text: &str) -> Result<bool, String> {
    match seed_plan(home, bot, name, text) {
        Seed::Nothing => Ok(false),
        Seed::Refused(why) => Err(why),
        Seed::Written => write_document(&document_path(home, bot, name), text)
            .map(|_| true)
            .map_err(|refusal| refusal.message),
    }
}

/// Seed a new bot's soul with the host's saved default for new bots (`bot_defaults.soul`).
///
/// Kept as its own name because that is the step `bot_admin::create` takes; the write is
/// [`seed_document`]'s, so a seeded soul is indistinguishable from one the owner typed into the Soul
/// pane. Nothing is written when there is nothing to seed: a bot created while the default is empty
/// has **no** `soul.md`, which the pane reads as "Not written yet", whereas an empty file would read
/// as a soul that was written and then blanked.
pub(crate) fn seed_soul(home: &FsPath, bot: &str, text: &str) -> Result<(), String> {
    seed_document(home, bot, SOUL, text).map(|_| ())
}

/// The host's own rule about turns, injected into **every** turn ahead of the owner's documents.
///
/// It lives here, compiled in, rather than only in the default soul: the soul is the owner's text
/// and may be edited or replaced wholesale, and a bot with a custom soul must still know that
/// interim text belongs to the reply it is already writing. The host is the only party that knows
/// the turn boundary (`stopReason`), so the rule is the host's to state.
pub const TURN_RULE: &str = "Host rule: work continues inside one turn. Text you write while \
working streams into the same reply and never ends it; end the turn only when the work is done or a \
real decision needs the owner. Never stop just to say what you will do next.";

/// The rules every bot shares, stated **once** for the whole fleet.
///
/// The same paragraphs used to be copied into every profile's `soul.md` (a `fleet-base` block
/// maintained by hand), so seventeen copies could drift and a new bot could be born without them.
/// They are host text now: `context_block` prepends this constant to every turn, whatever soul the
/// bot has, and a profile's soul keeps only its role and personality.
///
/// Wording is the owner's, approved 2026-12-08. The cards rule is non-negotiable: two or more
/// options, and anything outward or irreversible, is a card — that is what makes the bot surfaces
/// look and behave the same.
pub const FLEET_RULES: &str = r#"You are a Dunebot. All bots share these rules; your own role and personality come after them.

- **Report as you work.** Short note when you start, when you find something, when you finish or change course. Silent stretches read as failure on a phone.
- **Outcome first.** Result, then the one or two facts that matter, then what is open. No preamble, no restating the question.
- **Short by default.** One to three lines; hard cap 60 words, 90 absolute. At most five one-line bullets. No tables. Need more: give the short answer and add "say 'detail' for the rest." Separate paragraphs with a blank line; code goes in a code block.
- **Ask only when it changes what you do.** Otherwise take the obvious reading and state the assumption.
- **Cards first, every bot, every turn.** A question with two or more options is an approval card (options as buttons, recommended first), never prose or a list. Anything outward or irreversible — send, post, publish, delete, pay, book, restart, recreate — is an approval card, never a printed "shall I?". Credentials are requested with the secure-entry/login card, never chat; a secret pasted in chat is never used, repeated or stored. Plain text only on surfaces without a renderer (Telegram, Slack, Discord, WhatsApp, CLI/TUI, api_server, cron, subagent): read the Platform line. Exact JSON and the surface table are in the agent-cards skill (signin for credentials).
- **Never present unverified work as verified.** If a tool or install blocks the real path, say so and try an alternative; never invent output.
- **Stay in your lane.** Hand another profile's work to that profile by message and name who you handed it to. Never edit another profile's skills, plugins, crons, or memories.
- **Big changes get notice.** Before any reboot, restart, or recreate of a monitored service, tell Aria and Atlas at least 10 minutes ahead with host, action, target, local window, and window id; confirm when done.
- **Files arrive as links.** Save with the `file-share` skill and hand its link exactly as the host answered it — never an address you guessed.
- **Time.** Use the owner's current local timezone, supplied with each message. Never assume or hardcode one; if it is missing, state times as "local time" and ask once.
- **Memory.** Record every important detail each session.
"#;

/// The zone a client sent with a message, kept only when this host can resolve it.
///
/// The apps send the IANA name of the device's own zone (`Europe/Berlin`, `America/New_York`). It is
/// checked against the host's timezone database, so the prompt can never be handed an arbitrary
/// string; an unknown or malformed name is treated as "not supplied" rather than refusing the
/// message, because losing a send over a bad clock would be worse than the fallback sentence.
pub fn client_timezone(raw: Option<&str>) -> Option<String> {
    let zone = raw?.trim();
    if zone.is_empty() || zone.len() > 64 {
        return None;
    }
    crate::routines_schedule::Zone::parse(Some(zone))
        .ok()
        .map(|_| zone.to_string())
}

/// The line that tells a turn where the owner is, or says plainly that nobody said.
fn timezone_line(zone: Option<&str>) -> String {
    match zone.map(str::trim).filter(|zone| !zone.is_empty()) {
        Some(zone) => {
            format!("Owner's current local timezone, sent with this message: {zone}.\n")
        }
        None => "Owner's current local timezone: not supplied with this message — state times as \
\"local time\" and ask once.\n"
            .to_string(),
    }
}

/// The documents block a turn is injected with — the fleet rules first, then the owner's documents.
///
/// Read at turn time, not cached: a PUT is what the *next* message sees, which is the promise the route
/// makes. Everything past [`MAX_CONTEXT_BYTES`] is named but not replayed, so the bot can say which
/// document it could not read instead of quietly answering from half of one.
pub fn context_block(home: &FsPath, bot: &str, zone: Option<&str>) -> String {
    let names = document_names(home, bot);
    let mut out = String::new();
    out.push_str(
        "Fleet instructions (every Dunebot follows these; this bot's role and personality follow):\n",
    );
    out.push_str(FLEET_RULES);
    out.push('\n');
    out.push_str(&timezone_line(zone));
    out.push_str(TURN_RULE);
    out.push('\n');
    let mut labelled = false;
    let mut omitted: Vec<String> = Vec::new();
    for name in &names {
        let Ok(text) = std::fs::read_to_string(document_path(home, bot, name)) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        if out.len() + text.len() > MAX_CONTEXT_BYTES {
            omitted.push(name.clone());
            continue;
        }
        if !labelled {
            out.push_str("\nInstructions from the owner (documents this bot follows):\n");
            labelled = true;
        }
        out.push_str(&format!("\n## {name}\n{}\n", text.trim()));
    }
    if !omitted.is_empty() {
        out.push_str(&format!(
            "\n(These documents were too large to include in this turn: {}. \
             Read them with your file tools if they matter.)\n",
            omitted.join(", ")
        ));
    }
    out
}

/// `GET /v1/bots/{bot}/instructions` — the persona and the list of documents.
pub async fn list(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_binding(&st.home, &bot)?;
    let documents: Vec<Value> = document_names(&st.home, &bot)
        .iter()
        .map(|name| document_value(&st.home, &bot, name))
        .collect();
    Ok(Json(json!({
        "bot": bot,
        "persona": persona_value(&st.home, &bot),
        "documents": documents,
        "count": documents.len(),
    })))
}

/// `GET /v1/bots/{bot}/instructions/{name}` — the persona (`name` = `persona`) or one document.
pub async fn get_one(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((bot, name)): Path<(String, String)>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_binding(&st.home, &bot)?;
    let name = slug(&name);
    if name == PERSONA {
        return Ok(Json(json!({ "bot": bot, "document": persona_value(&st.home, &bot) })));
    }
    if !valid_name(&name) {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "`{name}` is not an instruction name: lowercase letters, digits, `-` and `_`, at most \
                 41, starting with a letter or digit (the persona is `{PERSONA}`)"
            ),
        ));
    }
    if !document_path(&st.home, &bot, &name).is_file() {
        return Err(bad(
            StatusCode::NOT_FOUND,
            format!("there is no instruction document called `{name}`"),
        ));
    }
    Ok(Json(json!({ "bot": bot, "document": document_value(&st.home, &bot, &name) })))
}

#[derive(Deserialize)]
pub struct InstructionPut {
    #[serde(default)]
    pub text: String,
}

/// `PUT /v1/bots/{bot}/instructions` — replace the persona.
///
/// The whole text, last write wins, empty clears it. The binding is rewritten in one rename, so a turn
/// that starts mid-save reads the old persona or the new one, never half of either.
pub async fn put_persona(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
    Json(body): Json<InstructionPut>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_binding(&st.home, &bot)?;
    if body.text.len() > binding::MAX_PERSONA_BYTES {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "the persona is longer than {} bytes (it is {})",
                binding::MAX_PERSONA_BYTES,
                body.text.len()
            ),
        ));
    }
    let mut current = binding::read(&st.home, &bot)
        .map_err(|e| bad(StatusCode::UNPROCESSABLE_ENTITY, e.message))?
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, format!("there is no bot called `{bot}` on this host")))?;
    // A persona save rewrites the whole binding, so it must not carry a model its own driver does
    // not offer: a read that raced the boot repair would otherwise put a stale id back. This is the
    // same judge `bot_admin::edit` uses, and it changes nothing else in the file.
    let foreign = current
        .model
        .as_deref()
        .map(|model| {
            crate::model_catalogue::tenancy(&st.home, &current.harness, model).foreign()
        })
        .unwrap_or(false);
    if foreign {
        current.model = None;
    }
    let text = body.text.trim().to_string();
    current.persona = if text.is_empty() { None } else { Some(text) };
    binding::write(&st.home, &bot, &current)
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.message))?;
    Ok(Json(json!({ "bot": bot, "persona": persona_value(&st.home, &bot) })))
}

/// `PUT /v1/bots/{bot}/instructions/{name}` — write one document (creating it when it is new).
pub async fn put_one(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((bot, name)): Path<(String, String)>,
    Json(body): Json<InstructionPut>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    require_binding(&st.home, &bot)?;
    let name = slug(&name);
    if name == PERSONA {
        // One implementation of "set the persona", whichever path the client used.
        return put_persona(State(st), headers, Path(bot), Json(body)).await;
    }
    if !valid_name(&name) {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "`{name}` is not an instruction name: lowercase letters, digits, `-` and `_`, at most \
                 41, starting with a letter or digit (the persona is `{PERSONA}`)"
            ),
        ));
    }
    if body.text.len() > MAX_DOCUMENT_BYTES {
        return Err(bad(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "that document is larger than {MAX_DOCUMENT_BYTES} bytes (it is {})",
                body.text.len()
            ),
        ));
    }
    let existing = document_names(&st.home, &bot);
    if !existing.iter().any(|known| known == &name) && existing.len() >= MAX_DOCUMENTS {
        return Err(bad(
            StatusCode::CONFLICT,
            format!(
                "this bot already has {MAX_DOCUMENTS} instruction documents; delete one before adding \
                 another (every document is replayed into every turn)"
            ),
        ));
    }
    write_atomic(&document_path(&st.home, &bot, &name), &body.text)?;
    Ok(Json(json!({ "bot": bot, "document": document_value(&st.home, &bot, &name) })))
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

    #[test]
    fn a_document_name_is_a_slug_not_a_path() {
        for good in ["house-style", "tone_of_voice", "notes2", "a"] {
            assert!(valid_name(good), "{good}");
        }
        for bad in ["../x", "a/b", "A", "-x", ".hidden", "a.b", ""] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[tokio::test]
    async fn the_persona_round_trips_through_the_binding_and_a_turn_will_read_it() {
        let dir = scratch("instructions-persona");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"opencode","model":"m"}"#);

        let put = put_persona(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(InstructionPut { text: "You are Nova. Be brief.".to_string() }),
        )
        .await
        .expect("the persona is stored");
        assert_eq!(put.0["persona"]["text"], "You are Nova. Be brief.");
        assert_eq!(put.0["persona"]["present"], true);

        // What a turn reads: binding::load is the reader `drive_turn` uses on every message.
        let bound = binding::load(&st.home, "aria").expect("binding");
        assert_eq!(bound.binding.persona.as_deref(), Some("You are Nova. Be brief."));
        assert_eq!(bound.binding.model.as_deref(), Some("m"), "the model is untouched");

        // The file on disk is the same fact, not a second copy.
        let text = std::fs::read_to_string(binding::harness_home(&st.home, "aria").join(binding::BINDING_FILE))
            .expect("binding file");
        let written: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(written["persona"], "You are Nova. Be brief.");

        let list = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("list");
        assert_eq!(list.0["persona"]["text"], "You are Nova. Be brief.");
        assert_eq!(list.0["documents"].as_array().map(Vec::len), Some(0));

        // Clearing it is an explicit empty PUT, and reads as `present: false` again.
        let cleared = put_persona(
            State(Arc::clone(&st)),
            auth(),
            Path("aria".to_string()),
            Json(InstructionPut { text: "  ".to_string() }),
        )
        .await
        .expect("clear");
        assert_eq!(cleared.0["persona"]["present"], false);
        assert!(binding::load(&st.home, "aria").unwrap().binding.persona.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_turn_is_given_the_fleet_rules_and_its_zone() {
        // The fleet block rides every turn, whatever the soul says. A bot with no documents yet
        // still reads it, which is the common case for a freshly created bot.
        let dir = scratch("instructions-fleet-rules");
        let block = context_block(&dir, "aria", Some("Europe/Berlin"));
        assert!(block.contains(FLEET_RULES), "{block}");
        assert!(block.contains(TURN_RULE), "{block}");
        assert!(block.contains("sent with this message: Europe/Berlin"), "{block}");
        assert!(block.contains("separate paragraphs with a blank line"), "{block}");
        // The cards rule is the owner's, verbatim, and survives a soul that never mentions cards.
        assert!(block.contains("**Cards first, every bot, every turn.**"), "{block}");
        assert!(block.contains("never prose or a list"), "{block}");
        assert!(block.contains("approval card"), "{block}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_zone_says_so_instead_of_assuming_one() {
        let dir = scratch("instructions-no-zone");
        let block = context_block(&dir, "aria", None);
        assert!(block.contains("not supplied with this message"), "{block}");
        assert!(!block.contains("Europe/Berlin"), "{block}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_zone_is_kept_only_when_this_host_can_resolve_it() {
        assert_eq!(client_timezone(Some("Europe/Berlin")).as_deref(), Some("Europe/Berlin"));
        assert_eq!(client_timezone(Some("America/New_York")).as_deref(), Some("America/New_York"));
        assert_eq!(client_timezone(Some("Mars/Olympus_Mons")), None);
        assert_eq!(client_timezone(Some("../../etc/passwd")), None);
        assert_eq!(client_timezone(Some("   ")), None);
        assert_eq!(client_timezone(None), None);
    }

    #[tokio::test]
    async fn a_document_is_written_0600_and_read_back_into_the_turn_context() {
        let dir = scratch("instructions-doc");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"opencode"}"#);

        let put = put_one(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "house-style".to_string())),
            Json(InstructionPut { text: "Always answer in French.".to_string() }),
        )
        .await
        .expect("document written");
        assert_eq!(put.0["document"]["text"], "Always answer in French.");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = document_path(&st.home, "aria", "house-style");
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "an instruction document is the bot's own note");
        }

        let block = context_block(&st.home, "aria", None);
        assert!(block.contains("## house-style"), "{block}");
        assert!(block.contains("Always answer in French."), "{block}");

        // Listing names it, and the whole document route answers it.
        let list = list(State(Arc::clone(&st)), auth(), Path("aria".to_string()))
            .await
            .expect("list");
        assert_eq!(list.0["count"], 1);
        let one = get_one(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "house-style".to_string())),
        )
        .await
        .expect("one");
        assert_eq!(one.0["document"]["present"], true);
        assert_eq!(one.0["document"]["bytes"], 24);

        // The persona answers to its own name through the same route.
        let persona = get_one(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), PERSONA.to_string())),
        )
        .await
        .expect("persona");
        assert_eq!(persona.0["document"]["name"], PERSONA);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_unknown_document_is_a_404_and_a_path_is_a_422() {
        let dir = scratch("instructions-guards");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"opencode"}"#);

        let missing = get_one(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "nope".to_string())),
        )
        .await
        .unwrap_err();
        assert_eq!(missing.0, StatusCode::NOT_FOUND);

        let traversal = get_one(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "../MEMORY".to_string())),
        )
        .await
        .unwrap_err();
        assert_eq!(traversal.0, StatusCode::UNPROCESSABLE_ENTITY);

        // An engine bot is not this route's: there is no binding, so nothing is invented.
        let engine = get_one(
            State(Arc::clone(&st)),
            auth(),
            Path(("bruno".to_string(), PERSONA.to_string())),
        )
        .await
        .unwrap_err();
        assert_eq!(engine.0, StatusCode::NOT_FOUND);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_symlinked_document_is_not_written_through() {
        let dir = scratch("instructions-link");
        let st = state_on(&dir);
        binding_for(&st.home, "aria", r#"{"harness":"opencode"}"#);
        let target = dir.join("outside.md");
        std::fs::write(&target, "secret").unwrap();
        std::fs::create_dir_all(documents_dir(&st.home, "aria")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, document_path(&st.home, "aria", "linked")).unwrap();

        let refused = put_one(
            State(Arc::clone(&st)),
            auth(),
            Path(("aria".to_string(), "linked".to_string())),
            Json(InstructionPut { text: "written through".to_string() }),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::CONFLICT);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "secret");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same refusal on the seed path: a create writes a soul through `write_document`, the one
    /// the route uses, so a `soul.md` left as a symlink is refused there too rather than followed.
    /// The create keeps its bot (best effort) and the link's target keeps its own bytes.
    #[cfg(unix)]
    #[test]
    fn a_seeded_soul_is_not_written_through_a_symlink() {
        let dir = scratch("instructions-seed-link");
        let home = dir.join("home");
        binding_for(&home, "aria", r#"{"harness":"opencode"}"#);
        let target = dir.join("outside.md");
        std::fs::write(&target, "secret").unwrap();
        std::fs::create_dir_all(documents_dir(&home, "aria")).unwrap();
        let soul = document_path(&home, "aria", SOUL);
        std::os::unix::fs::symlink(&target, &soul).unwrap();

        let refused = seed_soul(&home, "aria", "written through").expect_err("a symlink is refused");
        assert!(refused.contains("symlink"), "{refused}");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "secret",
                   "the write must not land outside the bot");
        assert!(std::fs::symlink_metadata(&soul).expect("the link").file_type().is_symlink(),
                "the link is neither replaced nor written through");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
