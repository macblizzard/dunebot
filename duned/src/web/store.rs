//! What the browser keeps for itself — and the log it used to keep.
//!
//! The conversation is **not** here. The page reads and writes the harness transcript
//! (`harness_messages`, `duned/src/store.rs`): the same rows `GET /v1/bots/{bot}/messages` serves the
//! Mac and iOS apps and the same ones a turn writes. One bot, one history, whichever screen you open
//! it on (`docs/WEB-APP.md`, "One conversation").
//!
//! What is left in this module is the part that belongs to a browser and to nothing else:
//!
//! * the **shelf** — attachment bytes on disk plus a manifest line, because a file is what a request
//!   serves and the manifest is only what the page draws;
//! * the **marks** — which attachment was sent with which transcript row. The shared transcript has no
//!   attachment column on purpose (rows are the words that were said), so the label a pending message
//!   carried is kept beside the row id, here, for this browser's page to draw;
//! * the **legacy log reader** — `web/conversations/<bot>.jsonl`, the browser's old private history.
//!   It is read exactly once by [`crate::web::migrate`] and moved aside; nothing in this file appends
//!   to it, and there is no message-writing function here to reappear. The test
//!   `no_message_writer_lives_here` and `Tests/test_web_one_conversation.py` keep it that way.
//!
//! Attachments are bytes on disk plus a line in a manifest, never a blob in SQLite: the file is what
//! a request serves, and the manifest is only what the page draws.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// How many messages one page of the conversation shows. Older pages are reached by `?before=<id>`.
pub const PAGE: usize = 40;
/// A message's ceiling. The composer enforces a smaller cap; this is the ceiling the **import** of a
/// legacy log applies, so a hand-edited `.jsonl` cannot make the page allocate without bound.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
/// One attachment's ceiling — the same 25 MiB the app-facing upload uses, for the same reason.
pub const MAX_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;

pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// One row of the **old** browser log. Not a message this app shows: a record this app may import.
///
/// The field names and the `seq` numbering are the file's own, exactly as the writer that is now gone
/// left them, so an owner's upgrade reads what they actually had.
#[derive(Debug, Clone, Deserialize)]
pub struct LegacyRow {
    #[serde(default)]
    pub seq: u64,
    /// `user`, `assistant` or `error`. Kept verbatim on import: the page draws a failed turn as a
    /// failure rule, and an imported one must still read as a failure rather than as a reply.
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub at: f64,
    #[serde(default)]
    pub turn: Option<String>,
    #[serde(default)]
    pub attachments: Vec<String>,
}

/// The browser's old conversation file, in `$DUNE_HOME/web/conversations/`.
///
/// A reader only. It exists for the one-time import and for deleting a deleted bot's leftovers; the
/// writer it used to have is gone, because the conversation now lives in the harness transcript.
pub struct Legacy {
    dir: PathBuf,
}

impl Legacy {
    pub fn in_home(home: &Path) -> Self {
        Self { dir: home.join("web").join("conversations") }
    }

    /// `web/conversations/<bot>.jsonl` — the file, not a directory, and never built from anything but
    /// a validated bot id (the caller's own check; `forget` re-applies it).
    pub fn path(&self, bot: &str) -> PathBuf {
        self.dir.join(format!("{bot}.jsonl"))
    }

    /// Where an imported file is moved: the same name plus `.imported`. Renaming rather than deleting
    /// is the whole migration contract — the words are in the transcript now, and the file they came
    /// from is still on disk if anyone needs to check.
    pub fn imported_path(&self, bot: &str) -> PathBuf {
        self.dir.join(format!("{bot}.jsonl.imported"))
    }

    /// Every record, oldest first. A line that does not parse is skipped, not fatal: a truncated
    /// last line from a crash must not make the rest of the history unimportable.
    pub fn read(&self, bot: &str) -> Vec<LegacyRow> {
        let path = self.path(bot);
        let Ok(file) = std::fs::File::open(&path) else {
            return Vec::new();
        };
        let mut rows: Vec<LegacyRow> = BufReader::new(file)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str::<LegacyRow>(&line).ok())
            .collect();
        // The file was written in order, but an import must not depend on that: `seq` is the order the
        // browser showed them in, and it is stable when a line was appended twice.
        rows.sort_by_key(|row| row.seq);
        rows
    }

    /// Remove one bot's legacy log, imported or not. Called when the bot itself is deleted: both
    /// files are keyed by the bot's name, so leaving one would hand a re-created bot the previous
    /// conversation — which is exactly the confusion this module is being retired from.
    pub fn forget(&self, bot: &str) {
        if !crate::harness::binding::valid_bot_id(bot) {
            return;
        }
        // `remove_file` drops the link itself rather than what it points at.
        let _ = std::fs::remove_file(self.path(bot));
        let _ = std::fs::remove_file(self.imported_path(bot));
    }
}

/// One attachment's manifest line.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub bytes: u64,
    pub mime: String,
    pub at: f64,
}

/// One row's attachment labels: the line the browser appends when it sends a message carrying shelf
/// files. `message` is the harness transcript row's id, so a reload draws the same chips it drew when
/// the message was typed.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Mark {
    message: i64,
    names: Vec<String>,
}

pub struct Shelf {
    dir: PathBuf,
}

/// A display name: the last path segment, no control characters, no bidi overrides, capped. The bytes
/// are stored under the attachment's own id, so the name is a label and never a path.
pub fn safe_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    let capped: String = trimmed.chars().take(120).collect();
    if capped.is_empty() { "attachment".to_string() } else { capped }
}

impl Shelf {
    pub fn in_home(home: &Path) -> Self {
        Self { dir: home.join("web").join("attachments") }
    }

    fn bot_dir(&self, bot: &str) -> PathBuf {
        self.dir.join(bot)
    }

    fn index(&self, bot: &str) -> PathBuf {
        self.bot_dir(bot).join("index.jsonl")
    }

    fn marks(&self, bot: &str) -> PathBuf {
        self.bot_dir(bot).join("marks.jsonl")
    }

    /// Store the bytes and record them. The file is written first and the manifest line second, so a
    /// manifest entry always names a file that exists.
    pub fn add(&self, bot: &str, name: &str, mime: &str, bytes: &[u8]) -> std::io::Result<Attachment> {
        let dir = self.bot_dir(bot);
        std::fs::create_dir_all(&dir)?;
        let id = crate::auth::random_token(12);
        std::fs::write(dir.join(&id), bytes)?;
        let record = Attachment {
            id,
            name: safe_name(name),
            bytes: bytes.len() as u64,
            mime: if mime.trim().is_empty() { "application/octet-stream".into() } else { mime.trim().to_string() },
            at: now(),
        };
        if let Ok(line) = serde_json::to_string(&record) {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.index(bot))?;
            file.write_all(format!("{line}\n").as_bytes())?;
            file.flush()?;
        }
        Ok(record)
    }

    pub fn list(&self, bot: &str) -> Vec<Attachment> {
        let Ok(file) = std::fs::File::open(self.index(bot)) else {
            return Vec::new();
        };
        let mut items: Vec<Attachment> = BufReader::new(file)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str::<Attachment>(&line).ok())
            .collect();
        // Newest first: the file the owner just added is the one they are looking at.
        items.reverse();
        items
    }

    pub fn get(&self, bot: &str, id: &str) -> Option<(PathBuf, Attachment)> {
        if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return None;
        }
        let record = self.list(bot).into_iter().find(|a| a.id == id)?;
        let path = self.bot_dir(bot).join(id);
        path.is_file().then_some((path, record))
    }

    /// Say that `message` (a transcript row this browser just wrote) carried these files. Appended
    /// after the row exists, so the manifest always names a row that is in the transcript.
    pub fn mark(&self, bot: &str, message: i64, names: &[String]) {
        if names.is_empty() {
            return;
        }
        let dir = self.bot_dir(bot);
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let mark = Mark { message, names: names.to_vec() };
        if let Ok(line) = serde_json::to_string(&mark) {
            // Best effort: a missing chip on one bubble must not fail the send that carried it.
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.marks(bot))
            {
                let _ = file.write_all(format!("{line}\n").as_bytes());
                let _ = file.flush();
            }
        }
    }

    /// Every recorded label, newest write winning for a row id.
    pub fn labels(&self, bot: &str) -> HashMap<i64, Vec<String>> {
        let Ok(file) = std::fs::File::open(self.marks(bot)) else {
            return HashMap::new();
        };
        let mut marks: HashMap<i64, Vec<String>> = HashMap::new();
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if let Ok(mark) = serde_json::from_str::<Mark>(&line) {
                marks.insert(mark.message, mark.names);
            }
        }
        marks
    }

    /// Remove one bot's whole shelf: its manifests, its marks and every file it stored. Same reason as
    /// [`Legacy::forget`] — the directory is keyed by the bot's name. A symlink is unlinked, never
    /// followed.
    pub fn forget(&self, bot: &str) {
        if !crate::harness::binding::valid_bot_id(bot) {
            return;
        }
        let dir = self.bot_dir(bot);
        let Ok(meta) = std::fs::symlink_metadata(&dir) else { return };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            let _ = std::fs::remove_file(&dir);
            return;
        }
        let _ = std::fs::remove_dir_all(&dir);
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
        let dir = std::env::temp_dir().join(format!("dune-web-store-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    /// The contract of this file, checked against the file: it reads a legacy log, and it never writes
    /// one. A second message store is how the browser and the apps came apart the first time.
    #[test]
    fn no_message_writer_lives_here() {
        const SOURCE: &str = include_str!("store.rs");
        // Assembled from pieces so this test's own text does not contain what it forbids: a guard whose
        // pattern matches itself would fail forever, and a guard nobody can satisfy gets deleted.
        let forbidden = [
            concat!("fn ", "append("),
            concat!("INSERT ", "INTO"),
            concat!("UPDATE ", "harness"),
            concat!("pub struct ", "Transcript"),
            concat!("\"harness_", "messages\""),
        ];
        for token in forbidden {
            assert!(
                !SOURCE.contains(token),
                "duned/src/web/store.rs contains `{token}` — the conversation belongs to \
                 `harness_messages`, written by `duned/src/store.rs` and nowhere else. See \
                 docs/WEB-APP.md, \"One conversation\"."
            );
        }
        // …and it does keep the reader the migration uses.
        assert!(SOURCE.contains("pub struct Legacy"), "the legacy reader is what an upgrade reads");
        assert!(SOURCE.contains("imported_path"), "an imported log must be kept, not deleted");
    }

    #[test]
    fn a_truncated_line_does_not_lose_the_rest_of_the_legacy_history() {
        let home = scratch("torn");
        let legacy = Legacy::in_home(&home);
        std::fs::create_dir_all(home.join("web/conversations")).expect("dir");
        let mut text = String::new();
        text.push_str("{\"seq\":1,\"role\":\"user\",\"text\":\"first\",\"at\":1.0}\n");
        text.push_str("{\"seq\":2,\"role\":\"assistant\",\"text\":\"hal");
        std::fs::write(legacy.path("aria"), text).expect("write");
        let rows = legacy.read("aria");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "first");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn legacy_rows_come_back_in_the_order_the_browser_showed_them() {
        let home = scratch("order");
        let legacy = Legacy::in_home(&home);
        std::fs::create_dir_all(home.join("web/conversations")).expect("dir");
        std::fs::write(
            legacy.path("aria"),
            "{\"seq\":3,\"role\":\"assistant\",\"text\":\"c\",\"at\":3.0}\n\
             {\"seq\":1,\"role\":\"user\",\"text\":\"a\",\"at\":1.0}\n\
             {\"seq\":2,\"role\":\"assistant\",\"text\":\"b\",\"at\":2.0}\n",
        )
        .expect("write");
        let texts: Vec<String> = legacy.read("aria").into_iter().map(|row| row.text).collect();
        assert_eq!(texts, ["a", "b", "c"]);
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_name_cannot_become_a_path_and_an_id_cannot_escape_the_directory() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name(".."), "attachment");
        assert_eq!(safe_name("a\u{202e}b.txt"), "ab.txt");
        let home = scratch("shelf");
        let shelf = Shelf::in_home(&home);
        let a = shelf.add("aria", "notes.txt", "text/plain", b"hello").expect("add");
        assert_eq!(a.name, "notes.txt");
        assert!(shelf.get("aria", &a.id).is_some());
        assert!(shelf.get("aria", "../../etc/passwd").is_none());
        assert!(shelf.get("aria", "not-an-id").is_none());
        assert_eq!(shelf.list("aria").len(), 1);
        std::fs::remove_dir_all(&home).ok();
    }

    /// The attachment label a sent message carried: written beside the row id, read back by that id,
    /// and absent for a row that carried nothing.
    #[test]
    fn a_mark_names_the_row_and_the_files_that_went_with_it() {
        let home = scratch("marks");
        let shelf = Shelf::in_home(&home);
        shelf.mark("aria", 41, &["notes.txt".to_string()]);
        shelf.mark("aria", 42, &[]);
        let labels = shelf.labels("aria");
        assert_eq!(labels.get(&41), Some(&vec!["notes.txt".to_string()]));
        assert!(labels.get(&42).is_none(), "an empty list is not a mark");
        assert!(shelf.labels("other").is_empty());
        std::fs::remove_dir_all(&home).ok();
    }
}
