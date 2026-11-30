//! Attachments on a harness turn: the references the apps already send, as ACP content blocks.
//!
//! A picture a device attaches is stored **on the host** and the stored message carries a
//! *reference* to it — `@image:<host path>` on its own line, or a `📎 @file:<path> (mime, size)`
//! line inside the engine's `📎 … — Attached Context —` block. `Sources/DuneKit/MessageAttachments.swift`
//! is the Swift parser for that shape; this module is the gateway's parser for the same shape, plus
//! the explicit `--attach PATH` form the operator passes on `duned harness run`. Either way the
//! gateway holds the bytes by the end of this module's work, and the model either *sees* them or is
//! *told* about them — never silently dropped, never a crash.
//!
//! ## The one honest decision
//!
//! Whether a turn may carry image content blocks is not an assumption: ACP's `initialize` result
//! says what the agent accepts (`promptCapabilities.image`), and the driver table claims what we
//! believe (`Capabilities.images`). When the two disagree the **negotiation wins**, because the
//! negotiation is the agent speaking and the table is our memory — a stale table must not stop the
//! model from seeing a picture, and an advertised capability must not be blocked by our own
//! out-of-date belief. Both values travel on the `attachments` event either way, so the mismatch is
//! evidence, not a hidden fallback. (This is the same order `probe` applies: the negotiation is the
//! only evidence that outranks the table.)
//!
//! ## Caps and refusals
//!
//! `MAX_IMAGES_PER_TURN`, `MAX_IMAGE_BYTES` and `MAX_TOTAL_IMAGE_BYTES` bound one turn. Every
//! refusal — too big, unsupported type, missing file, over budget — becomes a *sentence in the
//! prompt* naming the attachment and why, and the same sentence lands on the `attachments` event.
//! A refused attachment is not a failed turn: the rest of the prompt runs.
//!
//! ## What is deliberately not done
//!
//! No EXIF re-encode. Stripping metadata means re-encoding, and re-encoding needs an image codec
//! crate — a bigger dependency than this whole slice, for a transformation that risks corrupting a
//! picture we cannot verify afterwards. The bytes are forwarded as they are; the size cap bounds the
//! exposure instead. (See docs/HARNESS.md.)

use crate::attachment_refs;
use base64::Engine as _;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// At most this many images in one turn's prompt — the same number of documents a bot-message
/// delivery accepts, so the two attachment paths agree on what "a few" means.
pub const MAX_IMAGES_PER_TURN: usize = 4;
/// The bytes cap per image. The upload route (`routes.rs`) accepts exactly this much, so an
/// attachment the app could upload is always small enough to send — the cap exists for a file
/// placed by hand.
pub const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
/// All images of one turn added together. Four pictures at the per-image cap would otherwise be
/// 32 MiB of base64 (43 MiB on the wire) in one prompt.
pub const MAX_TOTAL_IMAGE_BYTES: u64 = 24 * 1024 * 1024;

/// The picture types the gateway will send as image blocks. This is a whitelist, not a decoder: a
/// file whose name says `.png` must also *be* a PNG (`sniff` checks the magic), because a random
/// binary labelled `image/png` is a model-side failure, not an image.
pub const IMAGE_MIME_TYPES: [&str; 5] = ["image/png", "image/jpeg", "image/heic", "image/heif", "image/webp"];

/// One attachment this turn carries: where the bytes are, and what the apps said about them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    /// The reference or path exactly as it arrived, for the notice and the event.
    pub source: String,
    /// The last path component — what the notice names.
    pub name: String,
    /// The resolved file, when the reference could be turned into one at all.
    pub path: Option<PathBuf>,
    /// Mime type the `📎` block spelled out, when it carried one.
    pub declared_mime: Option<String>,
    /// Size the `📎` block spelled out, when it carried one. Informational: the file itself is
    /// measured, never trusted from the prose.
    pub declared_size: Option<u64>,
    /// `@image:` (or a `--attach` file whose name is a whitelisted picture type), versus a
    /// `@file:` of a document.
    pub is_image: bool,
}

impl Attachment {
    /// An explicit `--attach PATH`: a host path the operator named. The kind follows the file
    /// name, exactly as the Swift side decides what a bubble can draw.
    pub fn from_path(raw: &str) -> Attachment {
        let name = Path::new(raw)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| raw.to_string());
        let mime = image_mime(&name);
        Attachment {
            source: raw.to_string(),
            name,
            path: Some(PathBuf::from(raw)),
            declared_mime: None,
            declared_size: None,
            is_image: mime.is_some(),
        }
    }
}

/// The image mime a file name claims, or `None` when the name does not name a sendable picture.
/// Extension-based on purpose: the *content* is checked separately (`sniff`), and a mime guessed
/// from bytes here would just be a second opinion to disagree with.
pub fn image_mime(name: &str) -> Option<&'static str> {
    let extension = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "heic" => Some("image/heic"),
        "heif" => Some("image/heif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Cheap content check: the bytes must look like the mime we are about to claim. PNG, JPEG and
/// WebP have fixed magic; HEIC/HEIF are ISO boxes whose `ftyp` brand sits at bytes 4..12. A
/// mismatch is a refusal, not a "send it anyway" — claiming `image/png` for random bytes fails at
/// the model, which is the worst place to learn a file is not a picture.
pub fn sniff(bytes: &[u8], mime: &str) -> bool {
    match mime {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "image/webp" => bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP",
        "image/heic" | "image/heif" => {
            if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
                return false;
            }
            let brand = &bytes[8..12];
            // The brands both variants are written under; `mif1`/`msf1` are the plain HEIF image
            // sequences a .heif may hold.
            [
                b"heic", b"heix", b"hevc", b"hevx", b"mif1", b"msf1", b"heim", b"avif",
            ]
            .iter()
            .any(|known| brand == *known)
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------
// Parsing the references a stored message already carries
// ---------------------------------------------------------------------------------------------

/// The two markers a reference line can start with — the same pair the Swift parser reads.
const MARKERS: [&str; 2] = ["@image:", "@file:"];
/// The heading that starts the engine's Attached Context block.
const CONTEXT_HEADING: &str = "--- Attached Context ---";
/// The block's own mark.
const PIN: &str = "📎";

/// Parse the attachment references out of a stored prompt, the way the Swift parser reads them:
///
///   * a reference is a **line** starting with `@image:` or `@file:` — a mention mid-sentence is
///     prose, because an upload is a host-appended line and a mention is not one;
///   * the path is everything after the marker, up to whitespace, with a sentence's trailing
///     punctuation trimmed — or the contents of backticks/quotes when the name holds a space;
///   * a `📎` line (anywhere, and inside the Attached Context block) repeats a reference with its
///     mime and size in parentheses; it *fills in* the reference the line above already gave
///     instead of adding a second attachment.
///
/// Returns the prompt with the reference lines and the context block removed — host bookkeeping
/// the model does not need twice — and the attachments in order. With nothing to parse the text
/// comes back byte for byte.
pub fn parse_references(prompt: &str) -> (String, Vec<Attachment>) {
    let mut body: Vec<&str> = Vec::new();
    let mut found: Vec<Attachment> = Vec::new();
    let mut in_context_block = false;

    for raw_line in prompt.split('\n') {
        let trimmed = raw_line.trim();
        if trimmed.starts_with(CONTEXT_HEADING) {
            in_context_block = true;
            continue;
        }
        if in_context_block {
            if trimmed.starts_with(PIN) {
                if let Some(pin) = pin_reference(trimmed) {
                    merge(pin, &mut found);
                }
            }
            continue;
        }
        if trimmed.starts_with(PIN) {
            if let Some(pin) = pin_reference(trimmed) {
                merge(pin, &mut found);
            }
            continue;
        }
        if let Some(reference) = line_reference(trimmed) {
            merge(reference, &mut found);
            continue;
        }
        body.push(raw_line);
    }

    // Byte for byte what was typed, minus the lines that carried references. No re-wrapping: the
    // trailing newline the prompt may or may not have had is preserved by joining what is left.
    let cleaned = body.join("\n");
    (cleaned, found)
}

/// `@image:<path>` or `@file:<path>` starting the line.
fn line_reference(line: &str) -> Option<Attachment> {
    for marker in MARKERS {
        if !line.starts_with(marker) {
            continue;
        }
        let rest = line[marker.len()..].trim();
        if rest.is_empty() {
            return None;
        }
        return Some(from_reference(marker, rest));
    }
    None
}

/// The `📎 @file:<path> (mime, size) — …` line of an Attached Context block.
fn pin_reference(line: &str) -> Option<Attachment> {
    let (marker, offset) = MARKERS
        .iter()
        .filter_map(|m| line.find(m).map(|at| (*m, at)))
        .min_by_key(|(_, at)| *at)?;
    let rest = line[offset + marker.len()..].trim();
    if rest.is_empty() {
        return None;
    }
    let mut attachment = from_reference(marker, rest);
    // The type and size live in the parentheses that follow the path, when they are there at all:
    // `(application/vnd…sheet, 20.8 KB)`.
    if let Some(open) = rest.find('(') {
        if let Some(close) = rest[open..].find(')') {
            let inside = &rest[open + 1..open + close];
            let parts: Vec<&str> = inside.split(',').map(str::trim).collect();
            if parts.len() == 2 {
                if !parts[0].is_empty() {
                    attachment.declared_mime = Some(parts[0].to_string());
                }
                attachment.declared_size = bytes_from(&parts[1]);
            } else if parts.len() == 1 && parts[0].contains('/') {
                attachment.declared_mime = Some(parts[0].to_string());
            }
        }
    }
    Some(attachment)
}

/// One attachment per path. The `📎` block is the richer spelling of a reference the line above
/// already gave, so the later copy fills the type and size instead of becoming a second row.
fn merge(next: Attachment, list: &mut Vec<Attachment>) {
    if let Some(existing) = list.iter_mut().find(|a| a.source == next.source) {
        if existing.declared_mime.is_none() {
            existing.declared_mime = next.declared_mime;
        }
        if existing.declared_size.is_none() {
            existing.declared_size = next.declared_size;
        }
        return;
    }
    list.push(next);
}

/// Build the attachment from a reference's marker and path text. The reference is kept whole
/// (marker and path, as written) — `load` resolves it through the daemon's own scope rules, never
/// by joining this string blindly.
fn from_reference(marker: &str, rest: &str) -> Attachment {
    let path = target(rest);
    let name = path
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(&path)
        .to_string();
    // The marker wins over the extension: `@image:` is the engine saying it is a picture, even if
    // the upload kept an extension this host does not know. A `@file:` of a `.jpg` is still a
    // picture, because that is what a picture is.
    let mime = image_mime(&name);
    Attachment {
        source: format!("{marker}{path}"),
        name,
        path: None,
        declared_mime: None,
        declared_size: None,
        is_image: marker == "@image:" || mime.is_some(),
    }
}

/// The path after a marker: backtick/quote wrapped when the name holds a space, otherwise up to
/// whitespace with a sentence's punctuation trimmed. Mirrors `MessageAttachments.target`.
fn target(rest: &str) -> String {
    let text = rest.trim();
    let Some(first) = text.chars().next() else {
        return String::new();
    };
    if first == '`' || first == '"' || first == '\'' {
        let inner = &text[first.len_utf8()..];
        let close = inner.find(first).unwrap_or(inner.len());
        return inner[..close].trim().to_string();
    }
    let end = text
        .char_indices()
        .find(|(_, c)| c.is_whitespace())
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    let bare = &text[..end];
    let trailing: &[char] = &['.', ',', ';', ':', '!', '?', ')', ']', '}'];
    let trimmed_len = bare.trim_end_matches(trailing);
    trimmed_len.to_string()
}


/// `20.8 KB` → bytes, the same humanising the engine writes (1000s; `KiB` reads as 1024s).
fn bytes_from(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let value: f64 = digits.parse().ok()?;
    let unit = trimmed[digits.len()..].trim().to_uppercase();
    let binary = unit.ends_with("IB");
    let scale = match unit.replace("IB", "B").as_str() {
        "B" | "" => 1.0,
        "KB" => {
            if binary {
                1024.0
            } else {
                1000.0
            }
        }
        "MB" => {
            if binary {
                1024.0 * 1024.0
            } else {
                1000.0 * 1000.0
            }
        }
        "GB" => {
            if binary {
                1024.0 * 1024.0 * 1024.0
            } else {
                1_000_000_000.0
            }
        }
        _ => return None,
    };
    let bytes = value * scale;
    if bytes > 0.0 && bytes < u64::MAX as f64 {
        Some(bytes.round() as u64)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------------
// The route decision
// ---------------------------------------------------------------------------------------------

/// Whether this turn may carry image content blocks, and why — recorded, never hidden.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageRoute {
    /// Send `{"type": "image", …}` blocks.
    pub send_blocks: bool,
    /// One sentence on what was consulted, for the `attachments` event.
    pub reason: String,
    /// The negotiated flag, for the event.
    pub negotiated: bool,
    /// The table's claim, for the event.
    pub claimed: bool,
}

impl ImageRoute {
    /// The negotiation decides; the table cannot overrule it (see the module header for why).
    pub fn decide(table_images: bool, negotiated_image: bool) -> ImageRoute {
        let reason = match (negotiated_image, table_images) {
            (true, true) => "the agent negotiated promptCapabilities.image=true and the driver table agrees".to_string(),
            (true, false) => {
                "the agent negotiated promptCapabilities.image=true; the table's images:false is stale and does not block it".to_string()
            }
            (false, true) => {
                "the agent negotiated promptCapabilities.image=false, so no image blocks are sent; the table's images:true is stale".to_string()
            }
            (false, false) => "neither the negotiation nor the driver table reports image support; attachments travel as text".to_string(),
        };
        ImageRoute {
            send_blocks: negotiated_image,
            reason,
            negotiated: negotiated_image,
            claimed: table_images,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Loading bytes
// ---------------------------------------------------------------------------------------------

/// Why an attachment's bytes could not be loaded. Each maps to one sentence in the prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadRefusal {
    Missing,
    NotAFile,
    Symlink,
    TooLarge(u64),
    Unreadable(String),
    UnsupportedType,
    NotAPicture(String),
    ContentMismatch { mime: String },
    OverImageCount(usize),
    OverBudget { used: u64, limit: u64 },
    Unresolvable(String),
}

impl LoadRefusal {
    /// The sentence the prompt (and the event) carries. Names the rule; the caller prefixes the
    /// attachment's name and path.
    pub fn reason(&self) -> String {
        match self {
            LoadRefusal::Missing => "missing: no such file".to_string(),
            LoadRefusal::NotAFile => "not a regular file".to_string(),
            LoadRefusal::Symlink => "a symlink is never followed".to_string(),
            LoadRefusal::TooLarge(bytes) => {
                format!("too large: {bytes} bytes, over the {MAX_IMAGE_BYTES}-byte cap")
            }
            LoadRefusal::Unreadable(what) => format!("could not be read: {what}"),
            LoadRefusal::UnsupportedType => format!(
                "not a picture type this gateway sends (only {})",
                IMAGE_MIME_TYPES.join(", ")
            ),
            LoadRefusal::NotAPicture(name) => {
                format!("not a picture ({name} is a document; it is exposed through fs_read instead)")
            }
            LoadRefusal::ContentMismatch { mime } => {
                format!("the bytes do not look like {mime}, so it is not sent as one")
            }
            LoadRefusal::OverImageCount(cap) => {
                format!("this turn already carries {cap} images")
            }
            LoadRefusal::OverBudget { used, limit } => {
                format!("this turn's images already use {used} of {limit} bytes")
            }
            LoadRefusal::Unresolvable(what) => format!("unresolvable: {what}"),
        }
    }
}

/// One attachment's bytes, loaded. The *classification* — picture, document, mislabelled — is the
/// plan's job, not the loader's: a document must still reach `fs_read`, so only failures that
/// leave nothing to read are `Err`s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub bytes: Vec<u8>,
    /// The mime the name (or the `📎` block) claims, when it names a whitelisted picture type.
    /// `None` for a document and for an untyped file.
    pub claimed_mime: Option<String>,
    /// Whether the bytes look like `claimed_mime`. `false` for a mislabelled file, which is a
    /// refusal *as an image* — and still a granted, readable file.
    pub sniff_ok: bool,
    pub path: PathBuf,
}

/// Load one attachment's bytes, by its shape:
///
///   * a reference line goes through `attachment_refs::resolve` + `open` — the exact scope rules
///     the daemon serves `GET /v1/attachments` by, reused rather than re-invented: the two
///     attachment folders, no traversal, no symlink, no escape;
///   * an explicit `--attach` path is opened directly (the operator named a host path), with the
///     same symlink and regular-file checks;
///   * the size cap is applied on the loaded bytes, after the reference layer's own (larger) ceiling.
///
/// `profile` is the bot's id: a reference is only ever resolved *into that bot's* profile folders.
pub fn load(
    attachment: &Attachment,
    profiles_root: &Path,
    profile: &str,
) -> Result<Loaded, LoadRefusal> {
    let (bytes, path) = if attachment.source.starts_with('@') {
        // A stored reference: the daemon's own rules, then the file it resolves to.
        let resolved = attachment_refs::resolve(profiles_root, profile, &attachment.source)
            .map_err(|refusal| LoadRefusal::Unresolvable(refusal.detail()))?;
        let bytes = attachment_refs::open(&resolved, profiles_root, profile)
            .map_err(|refusal| match refusal {
                attachment_refs::Refusal::NotFound => LoadRefusal::Missing,
                attachment_refs::Refusal::TooLarge(bytes) => LoadRefusal::TooLarge(bytes),
                attachment_refs::Refusal::Escape => LoadRefusal::Symlink,
                other => LoadRefusal::Unresolvable(other.detail()),
            })?;
        (bytes, resolved.path)
    } else {
        // An operator-named host path: symlink refusal, regular file, read.
        let Some(path) = &attachment.path else {
            return Err(LoadRefusal::Missing);
        };
        let meta = std::fs::symlink_metadata(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => LoadRefusal::Missing,
            _ => LoadRefusal::Unreadable(e.to_string()),
        })?;
        if meta.file_type().is_symlink() {
            return Err(LoadRefusal::Symlink);
        }
        if !meta.is_file() {
            return Err(LoadRefusal::NotAFile);
        }
        let bytes = std::fs::read(path).map_err(|e| LoadRefusal::Unreadable(e.to_string()))?;
        (bytes, path.clone())
    };
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(LoadRefusal::TooLarge(bytes.len() as u64));
    }
    // The mime the attachment claims: the `📎` block wins over the name, but only when it names a
    // type we send — a `(application/pdf, …)` block on a `.png` name is the block being right
    // about a document, and the name being wrong.
    let claimed = attachment
        .declared_mime
        .clone()
        .filter(|m| IMAGE_MIME_TYPES.contains(&m.as_str()))
        .or_else(|| image_mime(&attachment.name).map(str::to_string));
    let sniff_ok = claimed
        .as_deref()
        .map(|mime| sniff(&bytes, mime))
        .unwrap_or(false);
    Ok(Loaded {
        bytes,
        claimed_mime: claimed,
        sniff_ok,
        path: path.clone(),
    })
}

// ---------------------------------------------------------------------------------------------
// The plan: blocks, notices, decisions
// ---------------------------------------------------------------------------------------------

/// What one turn will do with its attachments.
#[derive(Debug, Default)]
pub struct Plan {
    /// `image_blocks` or `text_fallback` — the value the `attachments` event carries.
    pub route_name: &'static str,
    /// The route sentence, for the event.
    pub route_reason: String,
    /// Image content blocks, in attachment order.
    pub image_blocks: Vec<Value>,
    /// The fallback notice (the text fallback path's prepended block). `None` when not needed.
    pub notice: Option<String>,
    /// Image-route refusal sentences, one per refused attachment (appended after the images).
    pub refusals: Vec<String>,
    /// Per-attachment decisions, for the `attachments` event.
    pub items: Vec<Value>,
    /// Files the MCP `fs_read` tool may open this turn (base64 mode) — every attachment that
    /// resolved to a real file, whichever route was taken.
    pub granted_paths: Vec<PathBuf>,
}

/// Decide, load and lay out one turn's attachments.
pub fn plan(
    attachments: &[Attachment],
    route: &ImageRoute,
    profiles_root: &Path,
    profile: &str,
) -> Plan {
    let mut plan = Plan {
        route_name: if route.send_blocks {
            "image_blocks"
        } else {
            "text_fallback"
        },
        route_reason: route.reason.clone(),
        ..Plan::default()
    };
    if attachments.is_empty() {
        return plan;
    }

    let mut used_bytes: u64 = 0;
    let mut images: usize = 0;
    let mut fallback_lines: Vec<String> = Vec::new();

    for attachment in attachments {
        // The load happens whichever route is taken: the fallback path needs the file to exist to
        // grant it to fs_read, and the image path needs the bytes themselves.
        let outcome = match load(attachment, profiles_root, profile) {
            Ok(loaded) => {
                // Granted whichever route: the agent can reach the file through fs_read in
                // base64 mode even when it never becomes an image block.
                plan.granted_paths.push(loaded.path.clone());
                let mime = loaded.claimed_mime.clone().unwrap_or_else(|| "unknown type".into());
                if !route.send_blocks {
                    // The text fallback: name the file, its path, its type and size. A fake agent
                    // and a real one both learn the path from exactly this line.
                    let mut line = format!(
                        "- {} at {} ({}, {} bytes)",
                        attachment.name,
                        loaded.path.display(),
                        mime,
                        loaded.bytes.len()
                    );
                    if !loaded.sniff_ok {
                        if let Some(claimed) = &loaded.claimed_mime {
                            line.push_str(&format!(
                                ", and the bytes do not look like {claimed}"
                            ));
                        }
                    }
                    fallback_lines.push(line);
                    json!({
                        "name": attachment.name,
                        "path": loaded.path.to_string_lossy(),
                        "mime": loaded.claimed_mime,
                        "bytes": loaded.bytes.len(),
                        "outcome": "text_notice",
                    })
                } else if !attachment.is_image {
                    // Images may be supported, but this attachment is a document: it cannot be an
                    // image block, and pretending otherwise is exactly the dishonesty this module
                    // exists to avoid. It is exposed through fs_read instead.
                    let reason = LoadRefusal::NotAPicture(attachment.name.clone());
                    plan.refusals.push(refusal_line(attachment, loaded.path.as_path(), &reason));
                    json!({
                        "name": attachment.name,
                        "path": loaded.path.to_string_lossy(),
                        "mime": loaded.claimed_mime,
                        "bytes": loaded.bytes.len(),
                        "outcome": "refused",
                        "reason": reason.reason(),
                    })
                } else {
                    // Caps and content, applied in order: the mime the file claims, whether the
                    // bytes agree, the per-turn count, the total budget.
                    let refusal = match (&loaded.claimed_mime, loaded.sniff_ok) {
                        (None, _) => Some(LoadRefusal::UnsupportedType),
                        (Some(_), false) => loaded.claimed_mime.clone().map(|mime| {
                            LoadRefusal::ContentMismatch { mime }
                        }),
                        _ => {
                            if images >= MAX_IMAGES_PER_TURN {
                                Some(LoadRefusal::OverImageCount(MAX_IMAGES_PER_TURN))
                            } else if used_bytes + loaded.bytes.len() as u64
                                > MAX_TOTAL_IMAGE_BYTES
                            {
                                Some(LoadRefusal::OverBudget {
                                    used: used_bytes,
                                    limit: MAX_TOTAL_IMAGE_BYTES,
                                })
                            } else {
                                None
                            }
                        }
                    };
                    match refusal {
                        Some(reason) => {
                            plan.refusals.push(refusal_line(attachment, loaded.path.as_path(), &reason));
                            json!({
                                "name": attachment.name,
                                "path": loaded.path.to_string_lossy(),
                                "mime": loaded.claimed_mime,
                                "bytes": loaded.bytes.len(),
                                "outcome": "refused",
                                "reason": reason.reason(),
                            })
                        }
                        None => {
                            let mime = loaded.claimed_mime.expect("checked above");
                            images += 1;
                            used_bytes += loaded.bytes.len() as u64;
                            plan.image_blocks.push(json!({
                                "type": "image",
                                "data": base64::engine::general_purpose::STANDARD.encode(&loaded.bytes),
                                "mimeType": mime,
                            }));
                            json!({
                                "name": attachment.name,
                                "path": loaded.path.to_string_lossy(),
                                "mime": mime,
                                "bytes": loaded.bytes.len(),
                                "outcome": "image_block",
                            })
                        }
                    }
                }
            }
            Err(reason) => {
                // Never a crash, never a silent drop: the prompt names what was not sent and why.
                let shown_path = attachment
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| attachment.source.clone());
                if !route.send_blocks {
                    fallback_lines.push(format!(
                        "- {} at {} — not sent: {}",
                        attachment.name,
                        shown_path,
                        reason.reason()
                    ));
                } else {
                    plan.refusals
                        .push(refusal_line(attachment, Path::new(shown_path.as_str()), &reason));
                }
                json!({
                    "name": attachment.name,
                    "path": shown_path,
                    "mime": attachment.declared_mime,
                    "bytes": attachment.declared_size,
                    "outcome": "refused",
                    "reason": reason.reason(),
                })
            }
        };
        plan.items.push(outcome);
    }

    if route.send_blocks {
        // Nothing extra: the image blocks carry themselves, and the refusals (if any) are appended
        // by the caller as their own text block.
    } else {
        let mut notice = String::from(
            "[attached files, sent as text: this harness did not negotiate image blocks. \
             Read a file with the fs_read tool in \"base64\" mode:",
        );
        for line in &fallback_lines {
            notice.push_str("\n");
            notice.push_str(line);
        }
        notice.push(']');
        plan.notice = Some(notice);
    }
    plan
}

/// The sentence an image-route refusal appends to the prompt.
fn refusal_line(attachment: &Attachment, path: &Path, reason: &LoadRefusal) -> String {
    format!(
        "[attachment not sent: {} — {}; the file is at {}, readable with fs_read in \"base64\" mode]",
        attachment.name,
        reason.reason(),
        path.display()
    )
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-images-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    /// A minimal *real* PNG: the 8-byte signature, one IHDR chunk (length, type, 13 bytes of
    /// header, CRC) and one IEND. Small enough to inline, valid enough for `sniff`.
    const PNG_BYTES: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // signature
        0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, // IHDR, length 13
        0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15,
        0xC4, 0x89, // data + CRC
        0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82, // IEND
    ];

    fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        let mut file = std::fs::File::create(&path).expect("create");
        file.write_all(bytes).expect("write");
        path
    }

    // -- parsing ---------------------------------------------------------------------------

    #[test]
    fn both_stored_reference_shapes_parse_the_way_the_swift_parser_does() {
        let prompt = "what is in this chart?\n@image:/root/.hermes/profiles/cody/images/upload_1v5jm9lm.jpg\n📎 @image:/root/.hermes/profiles/cody/images/upload_1v5jm9lm.jpg (image/jpeg, 1.2 MB) — photo";
        let (cleaned, found) = parse_references(prompt);
        assert_eq!(cleaned, "what is in this chart?", "reference lines are host bookkeeping");
        assert_eq!(found.len(), 1, "the 📎 line fills the reference in instead of doubling it");
        let attachment = &found[0];
        assert_eq!(attachment.name, "upload_1v5jm9lm.jpg");
        assert_eq!(attachment.declared_mime.as_deref(), Some("image/jpeg"));
        assert_eq!(attachment.declared_size, Some(1_200_000));
        assert!(attachment.is_image);
    }

    #[test]
    fn the_relative_file_shape_and_wrapped_paths_parse() {
        let prompt = "@file:`.hermes/profiles/cody/attachments/my report.pdf`";
        let (_, found) = parse_references(prompt);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "my report.pdf");
        assert!(!found[0].is_image, "a .pdf is a document even wrapped");

        let plain = "@file:.hermes/profiles/cody/attachments/MICs.xlsx, and tell me why";
        let (_, found) = parse_references(plain);
        assert_eq!(found[0].name, "MICs.xlsx", "the sentence's comma is not part of the name");
    }

    #[test]
    fn a_mid_sentence_mention_is_prose_not_an_upload() {
        let prompt = "the old @image:upload_a.png was replaced; see the new one";
        let (cleaned, found) = parse_references(prompt);
        assert!(found.is_empty(), "a line does not start with the marker");
        assert_eq!(cleaned, prompt);
    }

    #[test]
    fn a_prompt_without_attachments_comes_back_byte_for_byte() {
        for prompt in ["do the thing", "", "line one\nline two\n"] {
            let (cleaned, found) = parse_references(prompt);
            assert_eq!(cleaned, prompt);
            assert!(found.is_empty());
        }
    }

    #[test]
    fn a_lone_marker_line_is_not_an_attachment() {
        // A `@image:` with nothing after it parses to nothing, so the line stays prose — exactly
        // the Swift parser's `return nil` (an empty target is not an upload). A `📎` line with no
        // reference inside is consumed either way: it is host bookkeeping by shape, and keeping
        // the shell's rule beats inventing a second one.
        let (cleaned, found) = parse_references("@image:\n📎 @file:\nstill here");
        assert!(found.is_empty());
        assert_eq!(cleaned, "@image:\nstill here");
    }

    // -- the route decision ------------------------------------------------------------------

    #[test]
    fn the_negotiated_capability_decides_and_the_table_cannot_overrule_it() {
        let both_true = ImageRoute::decide(true, true);
        assert!(both_true.send_blocks);

        let negotiation_only = ImageRoute::decide(false, true);
        assert!(negotiation_only.send_blocks, "a stale table must not stop a picture");
        assert!(negotiation_only.reason.contains("stale"));

        let table_only = ImageRoute::decide(true, false);
        assert!(!table_only.send_blocks, "an agent that said no gets text, whatever we believe");
        assert!(table_only.reason.contains("no image blocks"));

        let neither = ImageRoute::decide(false, false);
        assert!(!neither.send_blocks);
        assert!(neither.reason.contains("text"));
    }

    // -- loading -----------------------------------------------------------------------------

    #[test]
    fn an_explicit_png_loads_with_its_mime_and_round_trips() {
        let dir = scratch("explicit");
        let path = write_file(&dir, "chart.png", PNG_BYTES);
        let attachment = Attachment::from_path(path.to_string_lossy().as_ref());
        assert!(attachment.is_image);
        let loaded = load(&attachment, &dir, "cody").expect("a real png");
        assert_eq!(loaded.bytes, PNG_BYTES);
        assert_eq!(loaded.claimed_mime.as_deref(), Some("image/png"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_refusals_are_named_and_none_of_them_is_a_crash() {
        let dir = scratch("refusals");
        let profile = dir.join("profiles").join("cody");
        std::fs::create_dir_all(profile.join("images")).unwrap();

        let too_big = write_file(&dir, "big.png", PNG_BYTES);
        // Sparse: the length is what the cap reads.
        let file = std::fs::OpenOptions::new().append(true).open(&too_big).unwrap();
        file.set_len(MAX_IMAGE_BYTES + 1).unwrap();
        drop(file);
        let missing = Attachment::from_path(dir.join("absent.png").to_string_lossy().as_ref());
        let directory = Attachment::from_path(dir.to_string_lossy().as_ref());
        let not_a_picture = Attachment::from_path(dir.join("notes.txt").to_string_lossy().as_ref());
        std::fs::write(dir.join("notes.txt"), "text").unwrap();
        // A file named .png whose bytes are not a png: the magic check catches it later, at the plan.
        let mislabelled_path = write_file(&dir, "mislabeled.png", b"not a png at all");

        assert_eq!(
            load(&Attachment::from_path(too_big.to_string_lossy().as_ref()), &dir, "cody"),
            Err(LoadRefusal::TooLarge(MAX_IMAGE_BYTES + 1))
        );
        assert_eq!(load(&missing, &dir, "cody"), Err(LoadRefusal::Missing));
        assert_eq!(load(&directory, &dir, "cody"), Err(LoadRefusal::NotAFile));
        // A document loads: it is classified later, and it stays reachable through fs_read.
        let loaded = load(&not_a_picture, &dir, "cody").expect("a document loads");
        assert_eq!(loaded.claimed_mime, None, "no picture type is claimed");
        assert!(!loaded.sniff_ok);
        let mislabelled = load(
            &Attachment::from_path(mislabelled_path.to_string_lossy().as_ref()),
            &dir,
            "cody",
        )
        .expect("the bytes are readable");
        assert_eq!(mislabelled.claimed_mime.as_deref(), Some("image/png"));
        assert!(!mislabelled.sniff_ok, "the bytes do not look like a png");
        assert!(matches!(
            load(&missing, &dir, "cody").unwrap_err().reason(),
            s if s.contains("missing")
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_attachment_is_refused_rather_than_followed() {
        use std::os::unix::fs::symlink;
        let dir = scratch("symlink");
        let secret = write_file(&dir, "secret.png", PNG_BYTES);
        let link = dir.join("link.png");
        symlink(&secret, &link).unwrap();
        let error = load(&Attachment::from_path(link.to_string_lossy().as_ref()), &dir, "cody")
            .expect_err("symlink");
        assert_eq!(error, LoadRefusal::Symlink);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reference_resolves_through_the_daemons_own_scope_rules() {
        let dir = scratch("reference");
        let profile = dir.join("profiles").join("cody");
        std::fs::create_dir_all(profile.join("images")).unwrap();
        write_file(&profile.join("images"), "upload_a.png", PNG_BYTES);

        // The attachment as parse_references builds it: the path comes from resolve, not the string.
        let (_, parsed) = parse_references("@image:images/upload_a.png");
        let loaded = load(&parsed[0], &dir.join("profiles"), "cody").expect("resolvable");
        assert_eq!(loaded.claimed_mime.as_deref(), Some("image/png"));

        // Outside the two attachment folders it is a refusal with the rule named.
        let (_, escaped) = parse_references("@image:.hermes/profiles/cody/state.db");
        let error = load(&escaped[0], &dir.join("profiles"), "cody").expect_err("not an attachment folder");
        assert!(matches!(error, LoadRefusal::Unresolvable(_)), "{error:?}");
        assert!(error.reason().contains("only images/ and attachments/"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_sniffer_tells_a_real_picture_from_a_labelled_one() {
        assert!(sniff(PNG_BYTES, "image/png"));
        assert!(sniff(b"\xff\xd8\xff\xe0rest", "image/jpeg"));
        assert!(sniff(b"RIFF1234WEBPVP8 ", "image/webp"));
        let mut heic = vec![0u8; 16];
        heic[4..8].copy_from_slice(b"ftyp");
        heic[8..12].copy_from_slice(b"heic");
        assert!(sniff(&heic, "image/heic"));
        assert!(!sniff(PNG_BYTES, "image/jpeg"), "a png is not a jpeg");
        assert!(!sniff(b"hello", "image/png"));
        assert!(!sniff(&[], "image/png"));
    }

    // -- the plan ----------------------------------------------------------------------------

    #[test]
    fn the_image_route_turns_a_file_into_an_acp_image_block() {
        let dir = scratch("plan-image");
        let path = write_file(&dir, "chart.png", PNG_BYTES);
        let attachments = vec![Attachment::from_path(path.to_string_lossy().as_ref())];
        let route = ImageRoute::decide(true, true);
        let plan = plan(&attachments, &route, &dir, "cody");

        assert_eq!(plan.route_name, "image_blocks");
        assert!(plan.notice.is_none(), "the image route does not need the fallback notice");
        assert_eq!(plan.image_blocks.len(), 1);
        let block = &plan.image_blocks[0];
        assert_eq!(block["type"], "image");
        assert_eq!(block["mimeType"], "image/png");
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(block["data"].as_str().expect("data"))
            .expect("base64");
        assert_eq!(decoded, PNG_BYTES, "the block carries the exact bytes");
        assert_eq!(plan.items[0]["outcome"], "image_block");
        assert_eq!(plan.granted_paths.len(), 1, "the file is also readable through fs_read");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_text_fallback_prepends_a_notice_that_names_the_attachment_and_its_path() {
        let dir = scratch("plan-fallback");
        let path = write_file(&dir, "chart.png", PNG_BYTES);
        let attachments = vec![Attachment::from_path(path.to_string_lossy().as_ref())];
        let route = ImageRoute::decide(false, false);
        let plan = plan(&attachments, &route, &dir, "cody");

        assert_eq!(plan.route_name, "text_fallback");
        assert!(plan.image_blocks.is_empty(), "no pretending");
        let notice = plan.notice.expect("a notice");
        assert!(notice.contains("did not negotiate image blocks"), "{notice}");
        assert!(notice.contains(&format!("- chart.png at {}", path.display())), "{notice}");
        assert!(notice.contains("image/png") && notice.contains("base64"), "{notice}");
        assert_eq!(plan.granted_paths.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversize_unsupported_and_missing_files_refuse_with_a_reason_in_both_routes() {
        let dir = scratch("plan-refusals");
        let profile = dir.join("profiles").join("cody");
        std::fs::create_dir_all(profile.join("images")).unwrap();

        // Too big.
        let big = write_file(&dir, "big.png", PNG_BYTES);
        let file = std::fs::OpenOptions::new().append(true).open(&big).unwrap();
        file.set_len(MAX_IMAGE_BYTES + 1).unwrap();
        drop(file);
        // Wrong type.
        let gif = write_file(&dir, "animated.gif", b"GIF89a");
        // Not there.
        let absent = dir.join("absent.png");

        let attachments = vec![
            Attachment::from_path(big.to_string_lossy().as_ref()),
            Attachment::from_path(gif.to_string_lossy().as_ref()),
            Attachment::from_path(absent.to_string_lossy().as_ref()),
        ];

        let image_route = plan(&attachments, &ImageRoute::decide(true, true), &dir, "cody");
        assert!(image_route.image_blocks.is_empty(), "nothing qualifies");
        assert_eq!(image_route.refusals.len(), 3, "{image_route:?}");
        assert!(image_route.refusals[0].contains("too large"), "{}", image_route.refusals[0]);
        assert!(
            image_route.refusals[1].contains("not a picture"),
            "a .gif is a document to this gateway: {}",
            image_route.refusals[1]
        );
        assert!(image_route.refusals[2].contains("missing"), "{}", image_route.refusals[2]);
        for refusal in &image_route.refusals {
            assert!(refusal.contains("fs_read"), "every refusal says what the agent can do: {refusal}");
        }
        // Only the gif loaded: the oversize and missing files left nothing to grant.
        assert_eq!(image_route.granted_paths.len(), 1);

        let fallback = plan(&attachments, &ImageRoute::decide(false, false), &dir, "cody");
        let notice = fallback.notice.expect("fallback notice");
        assert!(notice.contains("big.png") && notice.contains("too large"), "{notice}");
        assert!(
            notice.contains("animated.gif") && notice.contains("unknown type"),
            "{notice}"
        );
        assert!(notice.contains("absent.png") && notice.contains("missing"), "{notice}");
        assert!(fallback.image_blocks.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_per_turn_image_cap_and_the_total_budget_bite() {
        let dir = scratch("plan-caps");
        let mut attachments = Vec::new();
        for index in 0..MAX_IMAGES_PER_TURN + 1 {
            let path = write_file(&dir, &format!("pic{index}.png"), PNG_BYTES);
            attachments.push(Attachment::from_path(path.to_string_lossy().as_ref()));
        }
        let capped = plan(&attachments, &ImageRoute::decide(true, true), &dir, "cody");
        assert_eq!(capped.image_blocks.len(), MAX_IMAGES_PER_TURN);
        assert_eq!(capped.refusals.len(), 1);
        assert!(
            capped.refusals[0]
                .contains(&format!("already carries {MAX_IMAGES_PER_TURN} images")),
            "{}",
            capped.refusals[0]
        );
        let _ = std::fs::remove_dir_all(&dir);

        // The total budget: four files just under the per-image cap — the count cap would allow
        // all four, the byte budget refuses the fourth.
        let dir = scratch("plan-budget");
        let per_file = 7 * 1024 * 1024;
        let mut attachments = Vec::new();
        for index in 0..4 {
            let path = write_file(&dir, &format!("big{index}.png"), PNG_BYTES);
            let file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
            file.set_len(per_file).unwrap();
            drop(file);
            attachments.push(Attachment::from_path(path.to_string_lossy().as_ref()));
        }
        let budget_plan = plan(&attachments, &ImageRoute::decide(true, true), &dir, "cody");
        assert_eq!(
            budget_plan.image_blocks.len(),
            3,
            "7+7+7 fits in 24 MiB, the fourth does not"
        );
        assert!(
            budget_plan.refusals[0].contains("already use"),
            "{}",
            budget_plan.refusals[0]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_document_is_never_sent_as_an_image_block_even_when_images_are_supported() {
        let dir = scratch("plan-document");
        let path = write_file(&dir, "notes.txt", b"plain text");
        let attachments = vec![Attachment::from_path(path.to_string_lossy().as_ref())];
        let plan = plan(&attachments, &ImageRoute::decide(true, true), &dir, "cody");
        assert!(plan.image_blocks.is_empty());
        assert!(plan.refusals[0].contains("not a picture"), "{}", plan.refusals[0]);
        assert_eq!(plan.granted_paths.len(), 1, "it is still reachable through fs_read");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_attachments_means_no_notice_and_no_event_shape_to_fabricate() {
        let dir = scratch("plan-empty");
        for route in [ImageRoute::decide(true, true), ImageRoute::decide(false, false)] {
            let plan = plan(&[], &route, &dir, "cody");
            assert!(plan.image_blocks.is_empty());
            assert!(plan.notice.is_none());
            assert!(plan.refusals.is_empty());
            assert!(plan.items.is_empty());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
