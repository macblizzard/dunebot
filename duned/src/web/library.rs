//! The bot's library, in the browser: its files in its harness home, read-only.
//!
//! The home is the one `harness::binding` derives and nothing else — `$DUNE_HOME/bots/BOT/harness`,
//! the directory every harness process for this bot gets as `HOME` — so this page lists exactly what
//! the bot itself sees when it writes a file, and no second notion of "the bot's files" exists.
//!
//! **Read-only.** This pass lists, navigates and shows. It has no upload, no rename and no delete:
//! a page that can delete a running bot's session file is a page that can break a bot from a tab,
//! and the owner asked for the listing first.
//!
//! **A path is a list of plain names, checked one at a time.** `..` is refused with a sentence
//! rather than normalised away, an absolute path is refused, an empty component is refused, and a
//! symlink anywhere on the way in stops the walk — the home carries links (the harness login is one)
//! and a link is how a listing turns into a file browser for the whole host. Both the root and the
//! target are canonicalised and compared as a last check, so a link this walk did not see cannot
//! hand out anything outside the home.

use super::{find_bot, gate, Gate, Section, Web};
use crate::harness::binding;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{html, Markup};
use serde::Deserialize;
use std::io::Read;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

/// The most entries one directory draws. A harness home can hold a whole `node_modules`; the page
/// says when it stopped rather than pretending the list is complete.
const MAX_ENTRIES: usize = 500;

/// The largest file this page shows the text of. Bigger than any prompt, note or config a bot
/// writes, small enough that one look cannot hold the request for a second.
const PREVIEW_CAP: u64 = 256 * 1024;

/// The largest PDF this page will hand to the browser's own viewer. The apps use the same 24 MB
/// ceiling (`HostFileViewer.previewLimit`): looking is worth a few seconds, not a minute, and the
/// page never reads a larger file just to discover it cannot draw it.
const PDF_PREVIEW_CAP: u64 = 24 * 1024 * 1024;

/// How much of a PDF's head is read to prove it is one. The signature is in the first line, but
/// PDFs are allowed leading whitespace and a UTF-8 BOM; a kilobyte is generous and bounded.
const PDF_HEAD: usize = 1024;

#[derive(Deserialize)]
pub(super) struct LibraryQuery {
    /// A directory or a file inside the bot's home, `/`-separated. Absent or empty is the root.
    #[serde(default)]
    path: Option<String>,
    /// What a delete on this page said, from the redirect back here.
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// One row: a directory, a file, or a link the page will not follow.
struct Entry {
    name: String,
    kind: Kind,
    size: u64,
    at: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Dir,
    File,
    /// A symlink. Listed, never followed and never opened: the home's own login link points at a
    /// host-level file, and a listing that resolves it would read outside the bot's home.
    Link,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Dir => "directory",
            Kind::File => "file",
            Kind::Link => "link, not followed",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The path rule
// ---------------------------------------------------------------------------------------------

/// The components of a `path` query, or the sentence that refuses it.
///
/// Every component is checked on its own and the first bad one is named, so `a/../../etc` is refused
/// for the `..` it contains rather than being folded into `../etc` and refused for looking odd. A
/// trailing `/` leaves an empty component and is refused too: silently trimming it would mean the
/// page accepted a path it did not draw.
fn components(path: &str) -> Result<Vec<String>, String> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    if path.starts_with('/') {
        return Err(
            "That path starts at `/`. A path here is a list of names inside this bot's home, and \
             nothing above it is reachable."
                .to_string(),
        );
    }
    if path.contains('\\') || path.contains('\0') {
        return Err(format!(
            "That path contains `\\` or a null byte, which is not a name in this bot's home: \
             `{path}` was refused rather than cleaned up."
        ));
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        if part.is_empty() {
            return Err(format!(
                "That path has an empty component (`//` or a trailing `/`), so `{path}` is not a \
                 path this page will open. Nothing was normalised away."
            ));
        }
        if part == "." || part == ".." {
            return Err(format!(
                "That path contains `{part}`, which would climb out of this bot's home. A path is \
                 a list of plain names inside it — `{path}` was refused, not folded into some other \
                 directory."
            ));
        }
        if part.len() > 255 {
            return Err(format!(
                "One component of that path is longer than 255 bytes, which is not a file name this \
                 host can hold: `{path}` was refused."
            ));
        }
        parts.push(part.to_string());
    }
    Ok(parts)
}

/// What the walk found: a directory to list, or a file to show beside its directory.
#[derive(Debug)]
enum Target {
    Dir(PathBuf),
    File { parent: PathBuf, path: PathBuf },
}

/// Walk `parts` from `root`, refusing anything that is not a plain name inside it.
///
/// `Err((status, sentence))` is the page's refusal: a 400 for a path this page will not accept, a
/// 404 for one that is not there, a 403 for a link.
fn resolve(root: &FsPath, parts: &[String]) -> Result<Target, (StatusCode, String)> {
    let real_root = root.canonicalize().map_err(|_| {
        (
            StatusCode::NOT_FOUND,
            "This bot has no home directory on this host yet — nothing has run for it, so there is \
             nothing to list."
                .to_string(),
        )
    })?;
    let mut here = real_root.clone();
    for (index, part) in parts.iter().enumerate() {
        let next = here.join(part);
        let meta = std::fs::symlink_metadata(&next).map_err(|_| {
            (
                StatusCode::NOT_FOUND,
                format!("There is nothing called `{part}` here."),
            )
        })?;
        if meta.file_type().is_symlink() {
            return Err((
                StatusCode::FORBIDDEN,
                format!(
                    "`{part}` is a link, and this page does not follow links: the home's own links \
                     point at host-level files (the harness login is one), and following them would \
                     read outside this bot's home."
                ),
            ));
        }
        let last = index + 1 == parts.len();
        if !last {
            if !meta.is_dir() {
                return Err((
                    StatusCode::NOT_FOUND,
                    format!("`{part}` is a file, so nothing can be inside it."),
                ));
            }
            here = next;
            continue;
        }
        if meta.is_dir() {
            return Ok(Target::Dir(next));
        }
        // Belt and braces: the walk never follows a link, and this proves the result is still inside
        // the home even if the home itself is reached through one.
        let resolved = next.canonicalize().map_err(|_| {
            (
                StatusCode::NOT_FOUND,
                format!("`{part}` could not be read."),
            )
        })?;
        if !resolved.starts_with(&real_root) {
            return Err((
                StatusCode::FORBIDDEN,
                format!("`{part}` resolves outside this bot's home, so it is not shown."),
            ));
        }
        return Ok(Target::File { parent: here, path: next });
    }
    Ok(Target::Dir(real_root))
}

// ---------------------------------------------------------------------------------------------
// The listing
// ---------------------------------------------------------------------------------------------

/// One directory's rows: directories first, then files, then the links this page will not follow,
/// each group in the host's own alphabetical order.
fn list(dir: &FsPath) -> (Vec<Entry>, bool) {
    let Ok(reading) = std::fs::read_dir(dir) else {
        return (Vec::new(), false);
    };
    // Not `rows`: `Tests/test_web_nav.py` keeps bot-row ordering in `roster.rs` alone, and a
    // directory listing is not a bot list.
    let mut entries: Vec<Entry> = reading
        .flatten()
        .filter_map(|entry| {
            let meta = std::fs::symlink_metadata(entry.path()).ok()?;
            let kind = if meta.file_type().is_symlink() {
                Kind::Link
            } else if meta.is_dir() {
                Kind::Dir
            } else if meta.is_file() {
                Kind::File
            } else {
                // A socket, a fifo or a device node: listed with what the host says it is, under
                // the file row, because it is still something in the home.
                Kind::File
            };
            Some(Entry {
                name: entry.file_name().to_string_lossy().to_string(),
                kind,
                size: meta.len(),
                at: meta
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|since| since.as_secs_f64()),
            })
        })
        .collect();
    let rank = |kind: Kind| match kind {
        Kind::Dir => 0,
        Kind::File => 1,
        Kind::Link => 2,
    };
    entries.sort_by(|a, b| {
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    let truncated = entries.len() > MAX_ENTRIES;
    entries.truncate(MAX_ENTRIES);
    (entries, truncated)
}

/// A file's preview: formatted Markdown, monospaced text, an inline PDF, or the reason for none.
enum Preview {
    Markdown(String),
    Text(String),
    Pdf,
    /// Why it is not shown, and the size, so the sentence can name what the owner is not seeing.
    Not { reason: String },
}

/// The name's extension, lowercased, without its dot. `None` when the name has no extension.
fn extension(path: &FsPath) -> Option<String> {
    path.extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
}

fn is_markdown(path: &FsPath) -> bool {
    matches!(extension(path).as_deref(), Some("md") | Some("markdown"))
}

fn is_pdf(path: &FsPath) -> bool {
    extension(path).as_deref() == Some("pdf")
}

/// Does this look like a PDF? Only the signature is checked here, deliberately: a malformed file
/// with a `%PDF-` head is the browser viewer's problem to report, while an HTML page renamed `.pdf`
/// must never be served as a PDF. A full parser on every look would be a denial of service dressed
/// as validation.
fn looks_like_pdf(bytes: &[u8]) -> bool {
    // Permit only leading PDF whitespace before the signature. Finding the marker anywhere in the
    // head would accept an HTML document with a comment containing that marker.
    let first = bytes.iter().position(|byte| !byte.is_ascii_whitespace()).unwrap_or(bytes.len());
    bytes.get(first..).is_some_and(|rest| rest.starts_with(b"%PDF-"))
}

fn preview(path: &FsPath, size: u64) -> Preview {
    if is_pdf(path) {
        if size > PDF_PREVIEW_CAP {
            return Preview::Not {
                reason: format!(
                    "Too large to preview here — {} bytes, and this page shows PDFs up to {} MiB.",
                    size,
                    PDF_PREVIEW_CAP / (1024 * 1024)
                ),
            };
        }
        return if pdf_head_looks_right(path) {
            Preview::Pdf
        } else {
            Preview::Not {
                reason: "This file is named .pdf but does not look like a PDF, so it is listed and \
                         not opened (download it from the app)."
                    .to_string(),
            }
        };
    }
    if size > PREVIEW_CAP {
        return Preview::Not {
            reason: format!(
                "Too large to show here — {} bytes, and this page shows up to {} KiB.",
                size,
                PREVIEW_CAP / 1024
            ),
        };
    }
    let Ok(bytes) = std::fs::read(path) else {
        return Preview::Not {
            reason: "This file could not be read.".to_string(),
        };
    };
    if bytes.iter().any(|byte| *byte == 0) {
        return Preview::Not {
            reason: "This is not text — it holds null bytes, so it is listed and not shown \
                     (download it from the app)."
                .to_string(),
        };
    }
    match String::from_utf8(bytes) {
        Ok(text) if is_markdown(path) => Preview::Markdown(text),
        Ok(text) => Preview::Text(text),
        Err(_) => Preview::Not {
            reason: "This is not text — it is not valid UTF-8, so it is listed and not shown \
                     (download it from the app)."
                .to_string(),
        },
    }
}

/// The first kilobyte of a PDF, read without pulling a large file into the page.
fn pdf_head_looks_right(path: &FsPath) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = vec![0u8; PDF_HEAD];
    let read = match file.read(&mut head) {
        Ok(read) => read,
        Err(_) => return false,
    };
    looks_like_pdf(&head[..read])
}

/// The Library's two reads share one gate: a browser session, a known bot, and a sign-in route that
/// comes back to the Library rather than to a file.
fn session_or_redirect(
    web: &Web,
    headers: &HeaderMap,
    next: &str,
) -> Result<super::Session, Response> {
    match gate(web, headers) {
        Gate::Ok(_, session) => Ok(session),
        Gate::Unset => Err(Redirect::to("/setup").into_response()),
        Gate::Anonymous => Err(Redirect::to(&format!(
            "/app/login?next={}",
            urlencoding::encode(next)
        ))
        .into_response()),
    }
}

// ---------------------------------------------------------------------------------------------
// GET /app/bots/{bot}/library
// ---------------------------------------------------------------------------------------------

pub(super) async fn page(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    Query(query): Query<LibraryQuery>,
    headers: HeaderMap,
) -> Response {
    let session = match session_or_redirect(
        &web,
        &headers,
        &format!("/app/bots/{bot}/library"),
    ) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if find_bot(&web, &bot).is_none() {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let requested = query.path.as_deref().unwrap_or("");
    // A `..`, an absolute path or an empty component is a refusal with a sentence — never a silent
    // climb to somewhere else.
    let parts = match components(requested) {
        Ok(parts) => parts,
        Err(sentence) => return super::problem(&sentence),
    };
    let root = binding::harness_home(&web.home, &bot);
    let target = match resolve(&root, &parts) {
        Ok(target) => target,
        Err((status, sentence)) => return super::fail(status, &sentence),
    };

    let (rows, truncated, shown_file) = match &target {
        Target::Dir(dir) => {
            let (rows, truncated) = list(dir);
            (rows, truncated, None)
        }
        Target::File { parent, path } => {
            let (rows, truncated) = list(parent);
            (rows, truncated, Some(path.clone()))
        }
    };
    // The trail is the path that reached this listing — the same names the walk checked, so a
    // breadcrumb cannot name a directory the page would refuse.
    let crumbs = parts_to_crumbs(&parts);

    let roster = super::roster::read(&web).await;
    // The host's shared store, for this bot only: the same rows `GET /v1/files?bot=` serves the
    // apps. A failed read is one line on the page, never a row with a guessed link.
    let shared = super::files::rows(&web, &headers, Some(&bot));
    Html(super::shell(
        &web,
        &session,
        &roster,
        "Library",
        Some(&bot),
        Section::Library,
        markup(&bot, &query, &parts, &rows, truncated, shown_file.as_deref(), &crumbs, &shared),
    ))
    .into_response()
}

#[derive(Deserialize)]
pub(super) struct PdfQuery {
    /// The bot-relative path the Library validated. The route never takes an absolute filesystem
    /// path: the same walk that guards the listing builds the file it reads.
    #[serde(default)]
    path: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// GET /app/bots/{bot}/library/pdf — the bytes the page's viewer embeds
// ---------------------------------------------------------------------------------------------

/// A PDF, inline, for the browser's own viewer.
///
/// The route is behind the same browser session as the Library, resolves through the same
/// component walk (`components` then `resolve`), and answers only for a name that ends in `.pdf`
/// and whose bytes start like one. Content-Type is fixed and `nosniff` is set, so a `.pdf` that is
/// really an HTML page is a refusal rather than an active document on this origin. The page decides
/// size before drawing the viewer; this handler checks it again because a URL can be opened alone.
pub(super) async fn pdf(
    State(web): State<Arc<Web>>,
    Path(bot): Path<String>,
    Query(query): Query<PdfQuery>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = session_or_redirect(
        &web,
        &headers,
        &format!("/app/bots/{bot}/library"),
    ) {
        return response;
    }
    if find_bot(&web, &bot).is_none() {
        return super::not_found(&format!("There is no bot called `{bot}` on this host."));
    }
    let requested = query.path.as_deref().unwrap_or("");
    if requested.is_empty() {
        return super::problem("No file was named, so there is nothing to preview.");
    }
    let parts = match components(requested) {
        Ok(parts) => parts,
        Err(sentence) => return super::problem(&sentence),
    };
    let root = binding::harness_home(&web.home, &bot);
    let target = match resolve(&root, &parts) {
        Ok(target) => target,
        Err((status, sentence)) => return super::fail(status, &sentence),
    };
    let Target::File { path, .. } = target else {
        return super::problem("A directory has no bytes to preview.");
    };
    if !is_pdf(&path) {
        return super::fail(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Only a file that ends in `.pdf` is served inline; every other kind is listed and \
             downloaded from the app.",
        );
    }
    let size = match std::fs::metadata(&path) {
        Ok(meta) => meta.len(),
        Err(_) => return super::not_found("That file could not be read."),
    };
    if size > PDF_PREVIEW_CAP {
        return super::fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            &format!(
                "That PDF is {} bytes; this page previews up to {} MiB. Download it from the app \
                 to read it.",
                size,
                PDF_PREVIEW_CAP / (1024 * 1024)
            ),
        );
    }
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(_) => return super::not_found("That file could not be read."),
    };
    let head = &bytes[..bytes.len().min(PDF_HEAD)];
    if !looks_like_pdf(head) {
        return super::fail(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "That file is named `.pdf` but does not look like a PDF, so it is not opened here.",
        );
    }

    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "file.pdf".to_string());
    // A header value is ASCII and cannot carry a quote or a line break. The name is only a display
    // hint here; the bytes are addressed by the validated path in the URL.
    let ascii_name: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();

    let mut response = Response::new(axum::body::Body::from(bytes));
    let h = response.headers_mut();
    h.insert(header::CONTENT_TYPE, "application/pdf".parse().unwrap());
    h.insert(
        header::CONTENT_DISPOSITION,
        format!("inline; filename=\"{ascii_name}\"").parse().unwrap(),
    );
    h.insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    h.insert("X-Content-Type-Options", "nosniff".parse().unwrap());
    // The Library draws this response in an iframe. Every other page refuses a frame; this one
    // admits its own origin and nothing else, which is the narrowest permission that works.
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; frame-ancestors 'self'".parse().unwrap(),
    );
    h.insert("X-Frame-Options", "SAMEORIGIN".parse().unwrap());
    response
}

/// The breadcrumb trail: the bot's home, then one entry per path component.
fn parts_to_crumbs(parts: &[String]) -> Vec<(String, String)> {
    let mut trail = Vec::new();
    let mut prefix: Vec<String> = Vec::new();
    for part in parts {
        prefix.push(part.clone());
        trail.push((part.clone(), prefix.join("/")));
    }
    trail
}

/// The page, given what the host found. Separate from the handler so the refusal paths and the
/// listing can be tested as markup as well as through HTTP.
fn markup(
    bot: &str,
    query: &LibraryQuery,
    parts: &[String],
    rows: &[Entry],
    truncated: bool,
    file: Option<&FsPath>,
    crumbs: &[(String, String)],
    shared: &Result<Vec<super::files::Row>, String>,
) -> Markup {
    html! {
        div class="topbar" {
            a class="button ghost" href={ "/app/bots/" (bot) } { "Chat" }
            a class="button ghost" href={ "/app/bots/" (bot) "/panel" } { "Panel" }
            h1 { "Library" }
            span class="spacer" {}
        }
        div class="page" {
            @if let Some(notice) = &query.notice {
                div class="notice" { (notice) }
            }
            @if let Some(error) = &query.error {
                div class="notice bad" role="alert" { (error) }
            }
            // The files this bot shared with the owner, first: that is the reason the Library is
            // opened from the bot's panel. The harness home follows below, unchanged.
            section class="card" {
                h2 { "Files " (bot) " shared with you" }
                p class="meta" {
                    "A link downloads on your phone, Mac or this browser without a sign-in and "
                    "lasts seven days. Deleting one stops its link working."
                }
                @match shared {
                    Err(_) => {
                        div class="notice bad" role="alert" {
                            "The host did not answer the file list."
                        }
                    }
                    Ok(files) if files.is_empty() => {
                        div class="empty" { p { "No files yet." } }
                    }
                    Ok(files) => {
                        table {
                            thead {
                                tr {
                                    th { "File" }
                                    th { "Size" }
                                    th { "Added" }
                                    th { }
                                }
                            }
                            tbody {
                                @for file in files {
                                    tr {
                                        td { span class="settings-label" { (file.name) } }
                                        td class="meta" { (super::files::human_size(file.size)) }
                                        td class="meta" { (file.created) " UTC" }
                                        td {
                                            @match &file.url {
                                                Some(url) => {
                                                    a class="button small" href=(url) { "Download" }
                                                    button type="button" class="button small ghost"
                                                           data-copy-url=(url) { "Copy link" }
                                                }
                                                None => {
                                                    span class="meta" {
                                                        (file.reason.clone().unwrap_or_else(|| "The host answered no link".to_string()))
                                                    }
                                                }
                                            }
                                            a class="button small ghost"
                                              href=(format!(
                                                  "/app/files/delete?bot={}&name={}",
                                                  urlencoding::encode(&file.bot),
                                                  urlencoding::encode(&file.name)
                                              )) { "Delete" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            section class="card" {
                h2 { "This bot's files" }
                p class="meta" {
                    "Read-only here: this page lists, opens and shows."
                }
                nav class="crumbs" aria-label="Path" {
                    a href={ "/app/bots/" (bot) "/library" } { "home" }
                    @for (name, path) in crumbs {
                        span class="crumb-sep" { "/" }
                        a href={ "/app/bots/" (bot) "/library?path=" (urlencoding::encode(path)) } { (name) }
                    }
                }
            }
            @if let Some(file) = file {
                // The home-relative name, not the host path: where it sits in this bot's library is
                // what the reader can act on.
                (file_card(bot, file, &parts.join("/")))
            }
            section class="card" {
                @if rows.is_empty() {
                    div class="empty" {
                        p {
                            @if parts.is_empty() {
                                "This bot's home is empty — nothing has run for it yet, or it has \
                                 written nothing here."
                            } @else {
                                "This directory is empty."
                            }
                        }
                    }
                } @else {
                    table {
                        thead { tr { th { "Name" } th { "Size" } th { "Modified" } th { "Kind" } } }
                        tbody {
                            @for row in rows {
                                tr {
                                    td {
                                        @if row.kind == Kind::Dir {
                                            a href={ "/app/bots/" (bot) "/library?path=" (urlencoding::encode(&join(parts, &row.name))) } { (row.name) "/" }
                                        } @else if row.kind == Kind::File {
                                            a href={ "/app/bots/" (bot) "/library?path=" (urlencoding::encode(&join(parts, &row.name))) } { (row.name) }
                                        } @else {
                                            span { (row.name) }
                                        }
                                    }
                                    td class="meta" {
                                        @if row.kind == Kind::Dir { "—" } @else { (super::human_bytes(row.size)) }
                                    }
                                    td { @if let Some(at) = row.at { (super::stamp_markup(at)) } @else { span class="meta" { "—" } } }
                                    td class="meta" { (row.kind.label()) }
                                }
                            }
                        }
                    }
                    @if truncated {
                        p class="meta" {
                            "Showing the first " (MAX_ENTRIES) " entries of this directory."
                        }
                    }
                }
            }
        }
    }
}

fn join(parts: &[String], name: &str) -> String {
    if parts.is_empty() {
        name.to_string()
    } else {
        format!("{}/{name}", parts.join("/"))
    }
}

/// The card above the listing: the file's own name, its size, and its body when it has one.
fn file_card(bot: &str, path: &FsPath, relative: &str) -> Markup {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let size = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    let shown = preview(path, size);
    let pdf_src = format!(
        "/app/bots/{}/library/pdf?path={}",
        bot,
        urlencoding::encode(relative)
    );
    html! {
        section class="card" {
            h2 { (name) }
            p class="meta" { (super::human_bytes(size)) " · " (relative) }
            @match shown {
                Preview::Markdown(text) => {
                    // `markdown::render` escapes before it structures: a `<script>` in a README is
                    // drawn as those characters, never parsed.
                    div class="file-markdown" { (super::markdown::render(&text)) }
                }
                Preview::Text(text) => {
                    pre class="file-preview" { (text) }
                }
                Preview::Pdf => {
                    // The route is this origin's, behind the Library's session, and addressed by
                    // the bot-relative path the walk just validated — never a filesystem path.
                    iframe class="file-pdf" src=(pdf_src)
                           title=(format!("PDF preview of {name}"))
                           loading="lazy";
                    p class="meta file-pdf-link" {
                        a href=(pdf_src) target="_blank" rel="noopener noreferrer" { "Open the PDF in a new tab" }
                    }
                }
                Preview::Not { reason } => {
                    div class="screen-note" { (reason) }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("dune-library-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    #[test]
    fn a_plain_path_is_a_list_of_names() {
        assert_eq!(components("").unwrap(), Vec::<String>::new());
        assert_eq!(components("notes").unwrap(), vec!["notes".to_string()]);
        assert_eq!(
            components("reports/2026/q4.md").unwrap(),
            vec!["reports".to_string(), "2026".to_string(), "q4.md".to_string()]
        );
        // A name with a space or a dot that is not `.` is ordinary.
        assert_eq!(components("a file.txt").unwrap(), vec!["a file.txt".to_string()]);
    }

    /// The rule the page exists to keep: no climb, and no quiet folding of one.
    #[test]
    fn a_path_that_climbs_is_refused_with_a_sentence() {
        for path in ["..", "../etc/passwd", "a/../../etc", "a/..", "./a"] {
            let sentence = components(path).expect_err(path);
            assert!(sentence.contains("refused"), "{path}: {sentence}");
            assert!(
                sentence.contains("`..`") || sentence.contains("`.`"),
                "{path} names the component it refused: {sentence}"
            );
        }
        for path in ["/etc/passwd", "a//b", "a/", "a\\b"] {
            assert!(components(path).is_err(), "{path} must be refused, not normalised");
        }
    }

    /// A link on the way in, or at the leaf, stops the walk — and says why.
    #[cfg(unix)]
    #[test]
    fn a_symlink_is_listed_but_never_followed() {
        let dir = scratch("links");
        let root = dir.join("home");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(dir.join("secret.txt"), b"not yours").unwrap();
        std::os::unix::fs::symlink(dir.join("secret.txt"), root.join("shortcut.txt")).unwrap();
        std::os::unix::fs::symlink(&dir, root.join("out")).unwrap();

        let error = resolve(&root, &["shortcut.txt".to_string()]).unwrap_err();
        assert_eq!(error.0, StatusCode::FORBIDDEN);
        assert!(error.1.contains("does not follow links"), "{}", error.1);

        // The directory link is caught before anything inside it is read.
        let error = resolve(&root, &["out".to_string(), "secret.txt".to_string()]).unwrap_err();
        assert_eq!(error.0, StatusCode::FORBIDDEN);

        // …and it is still listed, so the page does not silently hide part of the home.
        let (rows, _) = list(&root);
        assert!(rows.iter().any(|row| row.name == "shortcut.txt" && row.kind == Kind::Link));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_directory_lists_directories_first_then_its_files() {
        let dir = scratch("order");
        let root = dir.join("home");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("b.txt"), b"b").unwrap();
        std::fs::write(root.join("A.txt"), b"aaa").unwrap();

        let (rows, truncated) = list(&root);
        assert!(!truncated);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, vec!["sub", "A.txt", "b.txt"]);
        assert_eq!(rows[0].kind, Kind::Dir);
        assert_eq!(rows[2].size, 1);
        assert!(rows[2].at.is_some(), "a modified time is drawn for a file");

        match resolve(&root, &["sub".to_string()]).unwrap() {
            Target::Dir(path) => assert_eq!(path, root.join("sub")),
            _ => panic!("a directory must resolve as a directory"),
        }
        match resolve(&root, &["b.txt".to_string()]).unwrap() {
            Target::File { path, .. } => assert_eq!(path, root.join("b.txt")),
            _ => panic!("a file must resolve as a file"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    fn pdf_bytes() -> Vec<u8> {
        b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\ntrailer\n<< >>\n%%EOF\n".to_vec()
    }

    #[test]
    fn markdown_is_formatted_and_ordinary_text_stays_source() {
        let dir = scratch("markdown");
        let markdown = dir.join("README.md");
        std::fs::write(
            &markdown,
            b"# Notes\n\n**bold** and [site](https://example.com)\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n<script>alert(1)</script>\n",
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), b"# notes\n").unwrap();
        std::fs::write(dir.join("blob.bin"), b"\x00\x01\x02").unwrap();
        let large = dir.join("big.log");
        std::fs::write(&large, vec![b'a'; (PREVIEW_CAP + 1) as usize]).unwrap();

        match preview(&markdown, std::fs::metadata(&markdown).unwrap().len()) {
            Preview::Markdown(text) => assert!(text.starts_with("# Notes")),
            _ => panic!("a Markdown file must be formatted"),
        }
        let card = file_card("aria", &markdown, "workspace/README.md").into_string();
        assert!(card.contains("class=\"file-markdown\""), "{card}");
        assert!(card.contains("<h1 class=\"md-heading\">Notes</h1>"), "{card}");
        assert!(card.contains("<strong>bold</strong>"), "{card}");
        assert!(card.contains("href=\"https://example.com\""), "{card}");
        assert!(card.contains("<table>"), "a pipe table is a real table: {card}");
        // The renderer escapes before it structures: a README cannot inject HTML.
        assert!(card.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{card}");
        assert!(!card.contains("<script>alert(1)</script>"), "{card}");

        match preview(&dir.join("notes.txt"), 8) {
            Preview::Text(text) => assert_eq!(text, "# notes\n"),
            _ => panic!("ordinary text must stay monospaced source"),
        }
        let plain = file_card("aria", &dir.join("notes.txt"), "notes.txt").into_string();
        assert!(plain.contains("class=\"file-preview\""), "{plain}");
        assert!(!plain.contains("class=\"file-markdown\""), "{plain}");

        match preview(&dir.join("blob.bin"), 3) {
            Preview::Not { reason } => assert!(reason.contains("not text"), "{reason}"),
            _ => panic!("binary must not be shown"),
        }
        match preview(&large, PREVIEW_CAP + 1) {
            Preview::Not { reason } => assert!(reason.contains("Too large"), "{reason}"),
            _ => panic!("an oversized file must not be read into the page"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn markdown_preview_preserves_leading_blank_lines_in_code() {
        let dir = scratch("markdown-code");
        let markdown = dir.join("README.md");
        std::fs::write(&markdown, b"```text\n\n\nfirst\n\nsecond\n```\n").unwrap();
        let card = file_card("aria", &markdown, "README.md").into_string();
        std::fs::remove_dir_all(&dir).ok();

        assert!(card.contains("<code>\n\nfirst\n\nsecond</code>"), "{card}");
    }

    #[test]
    fn markdown_preview_renders_crlf_like_lf() {
        let dir = scratch("markdown-crlf");
        let markdown = dir.join("README.md");
        let lf = "Before\n---\nAfter\n\n```text\n\nfirst\nsecond\n```\n";
        std::fs::write(&markdown, lf).unwrap();
        let lf_card = file_card("aria", &markdown, "README.md").into_string();
        std::fs::write(&markdown, lf.replace('\n', "\r\n")).unwrap();
        let crlf_card = file_card("aria", &markdown, "README.md").into_string();
        std::fs::remove_dir_all(&dir).ok();

        assert!(lf_card.contains("<hr class=\"md-rule\">"));
        assert!(lf_card.contains("<code>\nfirst\nsecond</code>"));
        assert!(crlf_card.contains("<hr class=\"md-rule\">"), "{crlf_card}");
        assert!(crlf_card.contains("<code>\nfirst\nsecond</code>"), "{crlf_card}");
    }

    #[test]
    fn markdown_preview_renders_tilde_fences() {
        let dir = scratch("markdown-tilde-fence");
        let markdown = dir.join("README.md");
        std::fs::write(
            &markdown,
            "Before\n  ~~~~text\n  first\n  ~~~\n  ````\n  last\n ~~~~\nAfter\n",
        )
        .unwrap();
        let card = file_card("aria", &markdown, "README.md").into_string();
        std::fs::remove_dir_all(&dir).ok();
        assert!(card.contains("<p class=\"md-p\">Before</p>"), "{card}");
        assert!(card.contains("<code>first\n~~~\n````\nlast</code>"), "{card}");
        assert!(card.contains("<p class=\"md-p\">After</p>"), "{card}");
    }

    #[test]
    fn markdown_preview_preserves_nested_fence_text() {
        let dir = scratch("markdown-nested-fence");
        let markdown = dir.join("README.md");
        std::fs::write(&markdown, "````markdown\n```rust\nfn main() {}\n```\n````\nAfter\n").unwrap();
        let card = file_card("aria", &markdown, "README.md").into_string();
        std::fs::remove_dir_all(&dir).ok();

        assert!(card.contains("<code>```rust\nfn main() {}\n```</code>"), "{card}");
        assert!(card.contains("<p class=\"md-p\">After</p>"), "{card}");
    }

    #[test]
    fn markdown_preview_closes_fences_indented_up_to_three_spaces() {
        let dir = scratch("markdown-indented-fence");
        let markdown = dir.join("README.md");
        for indent in ["", " ", "  ", "   "] {
            let input = format!("```text\nfirst\n    ```\n{indent}```\nAfter\n");
            std::fs::write(&markdown, input).unwrap();
            let card = file_card("aria", &markdown, "README.md").into_string();

            assert!(card.contains("<code>first\n    ```</code>"), "{card}");
            assert!(card.contains("<p class=\"md-p\">After</p>"), "{card}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn markdown_preview_opens_indented_fences_and_dedents_the_code() {
        let dir = scratch("markdown-indented-opening-fence");
        let markdown = dir.join("README.md");
        for indent in [" ", "  ", "   "] {
            let input = format!("Before\n{indent}```text\n{indent}first\n{indent}  second\nthird\n```\nAfter\n");
            std::fs::write(&markdown, input).unwrap();
            let card = file_card("aria", &markdown, "README.md").into_string();

            assert!(card.contains("<p class=\"md-p\">Before</p>"), "{card}");
            assert!(card.contains("<code>first\n  second\nthird</code>"), "{card}");
            assert!(card.contains("<p class=\"md-p\">After</p>"), "{card}");
        }
        for input in ["Before\n    ```text\nAfter\n", "Before\n  ```inline```\nAfter\n"] {
            std::fs::write(&markdown, input).unwrap();
            let card = file_card("aria", &markdown, "README.md").into_string();
            assert!(!card.contains("<pre"), "{card}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn markdown_preview_keeps_ordered_list_after_table() {
        let dir = scratch("markdown-list-after-table");
        let markdown = dir.join("README.md");
        std::fs::write(
            &markdown,
            "| Name | Value |\n| --- | --- |\n| Example | 1 |\n1. Choose left | right\n2. Continue\n",
        )
        .unwrap();
        let card = file_card("aria", &markdown, "README.md").into_string();

        assert!(card.contains("<td class=\"\">Example</td>"), "{card}");
        assert!(card.contains("<li>Choose left | right</li><li>Continue</li>"), "{card}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn markdown_preview_keeps_indented_ordered_list_after_table() {
        let dir = scratch("markdown-indented-list-after-table");
        let markdown = dir.join("README.md");
        std::fs::write(
            &markdown,
            "| Name | Value |\n| --- | --- |\n| Example | 1 |\n  1. Choose left | right\n  2. Continue\n",
        )
        .unwrap();
        let card = file_card("aria", &markdown, "README.md").into_string();

        assert!(card.contains("<td class=\"\">Example</td>"), "{card}");
        assert!(card.contains("<li>Choose left | right</li><li>Continue</li>"), "{card}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn markdown_preview_keeps_rules_with_trailing_spaces() {
        let dir = scratch("markdown-rule-spaces");
        let markdown = dir.join("README.md");
        std::fs::write(&markdown, "Before\n---  \nMiddle\n***\t\nAfter\n").unwrap();
        let card = file_card("aria", &markdown, "README.md").into_string();

        assert_eq!(card.matches("<hr class=\"md-rule\"").count(), 2, "{card}");
        assert!(card.contains("<p class=\"md-p\">Middle</p>"), "{card}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn markdown_preview_renders_plus_bullets() {
        let dir = scratch("markdown-plus-bullets");
        let markdown = dir.join("README.md");
        std::fs::write(&markdown, "Before\n+ First\n+ Second\n").unwrap();
        let card = file_card("aria", &markdown, "README.md").into_string();
        assert!(card.contains("<ul class=\"md-list\"><li>First</li><li>Second</li></ul>"), "{card}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn only_a_pdf_with_pdf_bytes_gets_the_inline_viewer() {
        let dir = scratch("pdf-preview");
        let good = dir.join("report.pdf");
        std::fs::write(&good, pdf_bytes()).unwrap();
        let fake = dir.join("fake.pdf");
        std::fs::write(&fake, b"<!doctype html><!-- %PDF-1.4 --><script>alert(1)</script>").unwrap();
        assert!(!looks_like_pdf(b"<!doctype html><!-- %PDF-1.4 -->"));
        assert!(looks_like_pdf(b"  \n%PDF-1.4"));
        let huge = dir.join("huge.pdf");
        {
            use std::io::Write as _;
            let mut file = std::fs::File::create(&huge).unwrap();
            file.write_all(b"%PDF-1.4\n").unwrap();
            file.set_len(PDF_PREVIEW_CAP + 1).unwrap();
        }

        match preview(&good, std::fs::metadata(&good).unwrap().len()) {
            Preview::Pdf => {}
            _ => panic!("a PDF is a PDF"),
        }
        let card = file_card("aria", &good, "workspace/report.pdf").into_string();
        assert!(card.contains("class=\"file-pdf\""), "{card}");
        assert!(
            card.contains("/app/bots/aria/library/pdf?path=workspace%2Freport.pdf"),
            "the viewer is addressed by the bot-relative path, not a filesystem path: {card}"
        );
        assert!(!card.contains(&dir.display().to_string()), "{card}");

        // A file named `.pdf` whose head is not one is listed but never embedded.
        match preview(&fake, std::fs::metadata(&fake).unwrap().len()) {
            Preview::Not { reason } => assert!(reason.contains("does not look like a PDF"), "{reason}"),
            _ => panic!("HTML renamed .pdf must not be served as a PDF"),
        }
        // Oversize is decided from metadata, so a 24 MB file is not pulled into the page.
        match preview(&huge, PDF_PREVIEW_CAP + 1) {
            Preview::Not { reason } => assert!(reason.contains("Too large to preview"), "{reason}"),
            _ => panic!("an oversized PDF must not be read into the page"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The shared store is the Library's first card: a link row, an honest row when the host
    /// answered none, one quiet line when the store is empty, and one line when the read failed.
    #[test]
    fn the_library_draws_the_shared_files_and_never_invents_a_link() {
        let query = LibraryQuery { path: None, notice: None, error: None };
        let row = crate::web::files::Row {
            bot: "aria".to_string(),
            name: "report.pdf".to_string(),
            size: 47_104,
            created: "2026-12-03 09:25".to_string(),
            url: Some("https://dune.example/files/aria/report.pdf?sig=ab&exp=1".to_string()),
            reason: None,
        };
        let page = markup("aria", &query, &[], &[], false, None, &[], &Ok(vec![row]))
            .into_string();
        assert!(page.contains("Files aria shared with you"), "{page}");
        assert!(page.contains("report.pdf"), "{page}");
        assert!(page.contains("46 KB"), "the size is human: {page}");
        assert!(page.contains("data-copy-url="), "there is a copy verb: {page}");
        assert!(page.contains(">Download<"), "there is a download verb: {page}");
        assert!(page.contains("/app/files/delete?bot=aria"), "{page}");

        let no_link = crate::web::files::Row {
            bot: "aria".to_string(),
            name: "kept.bin".to_string(),
            size: 12,
            created: "2026-12-03 09:25".to_string(),
            url: None,
            reason: None,
        };
        let page = markup("aria", &query, &[], &[], false, None, &[], &Ok(vec![no_link]))
            .into_string();
        assert!(page.contains("The host answered no link"), "{page}");
        assert!(!page.contains("data-copy-url="), "{page}");

        // When the host says *why* there is no link, its own sentence is drawn — never a second
        // paraphrase and never a link the phone cannot open.
        let refused = crate::web::files::Row {
            bot: "aria".to_string(),
            name: "kept.bin".to_string(),
            size: 12,
            created: "2026-12-03 09:25".to_string(),
            url: None,
            reason: Some("Set a public address in Settings to get a link.".to_string()),
        };
        let page = markup("aria", &query, &[], &[], false, None, &[], &Ok(vec![refused]))
            .into_string();
        assert!(page.contains("Set a public address in Settings to get a link."), "{page}");
        assert!(!page.contains("The host answered no link"), "the host's sentence, not the fallback: {page}");
        assert!(!page.contains("data-copy-url="), "{page}");

        let empty = markup("aria", &query, &[], &[], false, None, &[], &Ok(Vec::new()))
            .into_string();
        assert!(empty.contains("No files yet."), "{empty}");

        let failed = markup("aria", &query, &[], &[], false, None, &[],
                            &Err("the key could not be read".to_string()))
            .into_string();
        assert!(failed.contains("The host did not answer the file list."), "{failed}");
        assert!(!failed.contains("report.pdf"), "a failed read draws no rows: {failed}");
    }
}
