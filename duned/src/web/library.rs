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
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{html, Markup};
use serde::Deserialize;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

/// The most entries one directory draws. A harness home can hold a whole `node_modules`; the page
/// says when it stopped rather than pretending the list is complete.
const MAX_ENTRIES: usize = 500;

/// The largest file this page shows the text of. Bigger than any prompt, note or config a bot
/// writes, small enough that one look cannot hold the request for a second.
const PREVIEW_CAP: u64 = 256 * 1024;

#[derive(Deserialize)]
pub(super) struct LibraryQuery {
    /// A directory or a file inside the bot's home, `/`-separated. Absent or empty is the root.
    #[serde(default)]
    path: Option<String>,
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

/// A file's text, when it is text and small enough to show.
enum Preview {
    Text(String),
    /// Why it is not shown, and the size, so the sentence can name what the owner is not seeing.
    Not { reason: String },
}

fn preview(path: &FsPath, size: u64) -> Preview {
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
        Ok(text) => Preview::Text(text),
        Err(_) => Preview::Not {
            reason: "This is not text — it is not valid UTF-8, so it is listed and not shown \
                     (download it from the app)."
                .to_string(),
        },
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
    let session = match gate(&web, &headers) {
        Gate::Ok(_, session) => session,
        Gate::Unset => return Redirect::to("/setup").into_response(),
        Gate::Anonymous => {
            return Redirect::to(&format!(
                "/app/login?next={}",
                urlencoding::encode(&format!("/app/bots/{bot}/library"))
            ))
            .into_response()
        }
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
    Html(super::shell(
        &web,
        &session,
        &roster,
        "Library",
        Some(&bot),
        Section::Library,
        markup(&bot, &parts, &rows, truncated, shown_file.as_deref(), &crumbs),
    ))
    .into_response()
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
    parts: &[String],
    rows: &[Entry],
    truncated: bool,
    file: Option<&FsPath>,
    crumbs: &[(String, String)],
) -> Markup {
    html! {
        div class="topbar" {
            a class="button ghost" href={ "/app/bots/" (bot) } { "Chat" }
            a class="button ghost" href={ "/app/bots/" (bot) "/panel" } { "Panel" }
            h1 { "Library" }
            span class="spacer" {}
        }
        div class="page" {
            section class="card" {
                h2 { "This bot's files" }
                p class="meta" {
                    "The bot's harness home: what it writes, and what it is configured with. \
                     Read-only here — this page lists, opens and shows. It cannot upload, rename or \
                     delete anything; those are the apps' Library."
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
                (file_card(file, &parts.join("/")))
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

/// The card above the listing: the file's own name, its size, and its text when it has one.
fn file_card(path: &FsPath, relative: &str) -> Markup {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let size = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    let shown = preview(path, size);
    html! {
        section class="card" {
            h2 { (name) }
            p class="meta" { (super::human_bytes(size)) " · " (relative) }
            @match shown {
                Preview::Text(text) => {
                    pre class="file-preview" { (text) }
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

    #[test]
    fn text_is_shown_and_binary_or_large_files_are_named_instead() {
        let dir = scratch("preview");
        std::fs::write(dir.join("notes.md"), b"# notes\n").unwrap();
        std::fs::write(dir.join("blob.bin"), b"\x00\x01\x02").unwrap();
        let large = dir.join("big.log");
        std::fs::write(&large, vec![b'a'; (PREVIEW_CAP + 1) as usize]).unwrap();

        match preview(&dir.join("notes.md"), 8) {
            Preview::Text(text) => assert_eq!(text, "# notes\n"),
            _ => panic!("text must be shown"),
        }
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
}
