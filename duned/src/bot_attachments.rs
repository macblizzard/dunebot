//! `POST /v1/bots/{bot}/attachments` — put a device's file where a harness turn can read it.
//!
//! A harness prompt carries **references**, not bytes: `@image:<path>` and `@file:<path>` on their
//! own lines, exactly what `Sources/DuneKit/MessageAttachments.swift` parses on the way out and
//! `duned/src/harness/images.rs` parses on the way in. A reference only means anything if the bytes
//! are already on the host, and until this route existed the only thing that put them there was the
//! engine's `session.attach` — so a bot with no engine could not receive a picture at all: the app
//! called the relay's attach RPC and got "bad response from the server" for its trouble.
//!
//! This is the host's own half of that contract, and it is deliberately narrow:
//!
//! * the bytes land in **this bot's** profile folders — `profiles/<bot>/images/` for a picture and
//!   `profiles/<bot>/attachments/` for everything else — because those are the only two places
//!   `harness::images::load` resolves a reference into (`attachment_refs::resolve`), and the same
//!   two folders `GET /v1/attachments?profile=&path=` serves a second device from;
//! * the name is rebuilt, never trusted: a random token plus the extension-bearing base name, so two
//!   uploads cannot overwrite each other and a name with a separator cannot become a path;
//! * only a **bound** bot accepts one. An engine bot's attachments are the engine's, and answering
//!   here would leave a file on this host that its transcript never names;
//! * a picture over [`harness::images::MAX_IMAGE_BYTES`] is refused with the sentence the turn would
//!   otherwise have written into the prompt — refusing at upload is cheaper and lands where the
//!   person can fix it.
//!
//! The answer is the reference itself, so the client has nothing to compose:
//!
//! ```text
//! POST /v1/bots/aria/attachments
//! x-dune-filename: holiday.jpg
//! <raw bytes>
//! → {"bot":"aria","kind":"image","name":"upload_1f3c9a2b_holiday.jpg",
//!    "reference":"@image:profiles/aria/images/upload_1f3c9a2b_holiday.jpg",
//!    "size":184320,"mime":"image/jpeg"}
//! ```

use crate::harness::{binding, images};
use crate::routes::{require_device, AppState};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

/// The document ceiling, the same 25 MiB the app-facing upload route accepts. A picture is held to
/// the smaller cap the harness will actually send (`images::MAX_IMAGE_BYTES`).
const MAX_DOCUMENT_BYTES: usize = crate::routes::MAX_ATTACHMENT_BYTES;

/// A name the reference parser and the filesystem can both trust: one component, no separators, and
/// only characters an upload could legitimately carry.
fn safe_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        // Whitespace becomes `-`, never a space: the reference this name is written into is
        // *whitespace-delimited* (`@image:profiles/<bot>/images/<name>` on its own line, parsed by
        // splitting on spaces), so a stored name with a space in it can never be read back — the
        // parser takes the name up to the first space, the app asks the host for that truncated
        // name, and every screenshot from a Mac (whose default name is `Screenshot <date> at
        // <time>.jpg`) drew as "Unavailable — not on the host". The bytes were always fine.
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else if c.is_whitespace() {
                '-'
            } else {
                '_'
            }
        })
        .collect();
    // Runs of the replacement are collapsed, so a name that was double-spaced does not become a
    // chain of dashes, and a leading or trailing one is trimmed away with the dots.
    let mut collapsed = String::with_capacity(cleaned.len());
    for c in cleaned.chars() {
        if c == '-' && collapsed.ends_with('-') {
            continue;
        }
        collapsed.push(c);
    }
    let cleaned = collapsed.trim_matches(|c| c == '.' || c == '-' || c == ' ').to_string();
    if cleaned.is_empty() {
        "file".to_string()
    } else {
        cleaned.chars().take(120).collect()
    }
}

/// `POST /v1/bots/{profile}/attachments` — raw bytes in the body, filename in `x-dune-filename`.
pub async fn upload(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !binding::valid_bot_id(&bot) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot"));
    }
    if !binding::has_binding_file(&st.home, &bot) {
        return Err(bad(
            StatusCode::NOT_FOUND,
            "that bot runs on the engine; attach through the socket",
        ));
    }
    if body.is_empty() {
        return Err(bad(StatusCode::BAD_REQUEST, "empty body"));
    }

    let declared = headers
        .get("x-dune-filename")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("file");
    let name = safe_name(declared);
    let image = images::image_mime(&name).is_some();
    if image && body.len() as u64 > images::MAX_IMAGE_BYTES {
        return Err(bad(
            StatusCode::PAYLOAD_TOO_LARGE,
            &format!(
                "that picture is larger than the {}-byte cap a harness turn sends",
                images::MAX_IMAGE_BYTES
            ),
        ));
    }
    if body.len() > MAX_DOCUMENT_BYTES {
        return Err(bad(
            StatusCode::PAYLOAD_TOO_LARGE,
            &format!("that file is larger than the {MAX_DOCUMENT_BYTES}-byte cap"),
        ));
    }
    // A picture whose bytes are not the type its name claims is refused here rather than at the
    // model, where the failing sentence is the harness's and arrives after the send.
    if let Some(mime) = images::image_mime(&name) {
        if !images::sniff(&body, mime) {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                &format!("those bytes do not look like {mime}"),
            ));
        }
    }

    let folder = if image { "images" } else { "attachments" };
    let stored = format!("upload_{}_{}", crate::auth::random_token(8), name);
    let directory = st.engine_home.join("profiles").join(&bot).join(folder);
    std::fs::create_dir_all(&directory).map_err(|error| {
        bad(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("cannot create {}: {error}", directory.display()),
        )
    })?;
    let path = directory.join(&stored);
    std::fs::write(&path, &body).map_err(|error| {
        bad(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("cannot store the attachment: {error}"),
        )
    })?;

    // The reference the turn parses. Profile-relative on purpose: the transcript keeps what the app
    // sent, and a device's log should not have to carry this host's home path to know the file.
    let marker = if image { "@image:" } else { "@file:" };
    let reference = format!("{marker}profiles/{bot}/{folder}/{stored}");
    Ok(Json(json!({
        "bot": bot,
        "kind": if image { "image" } else { "file" },
        "name": stored,
        "path": path.to_string_lossy(),
        "reference": reference,
        "size": body.len(),
        "mime": images::image_mime(&name).unwrap_or("application/octet-stream"),
    })))
}

fn bad(status: StatusCode, detail: &str) -> Fail {
    (status, Json(json!({ "detail": detail })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_component() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("a/b/c.pdf"), "c.pdf");
        assert_eq!(safe_name("holiday.JPG"), "holiday.JPG");
        assert_eq!(safe_name(""), "file");
        assert_eq!(safe_name(".."), "file");
        assert!(!safe_name("x/y").contains('/'));
    }

    /// The reference a name is written into is whitespace-delimited, so a stored name with a space
    /// can never be read back. A Mac's own screenshot name is the case that matters:
    /// `Screenshot 2026-12-04 at 18.05.19.jpg` used to be stored verbatim and drew as
    /// "Unavailable — not on the host" in a transcript that had the bytes on disk the whole time.
    #[test]
    fn a_name_never_carries_whitespace() {
        assert_eq!(safe_name("Screenshot 2026-12-04 at 18.05.19.jpg"),
                   "Screenshot-2026-12-04-at-18.05.19.jpg");
        assert_eq!(safe_name("two  spaces.pdf"), "two-spaces.pdf");
        assert_eq!(safe_name("\\ttab\\tand\\ttab.png"), "tab-and-tab.png");
        for name in ["Screenshot 2026-12-04 at 18.05.19.jpg", "a b/c d.pdf", " lead.pdf", "trail "] {
            let stored = safe_name(name);
            assert!(
                !stored.chars().any(char::is_whitespace),
                "{name:?} stored as {stored:?}, which the reference parser would cut in half"
            );
        }
    }

    #[test]
    fn an_unknown_extension_is_a_document_not_a_picture() {
        assert!(images::image_mime("notes.txt").is_none());
        assert_eq!(images::image_mime("shot.png"), Some("image/png"));
    }
}
