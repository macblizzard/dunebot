//! The web app's own conversation log and attachment shelf.
//!
//! This slice does not read the engine's transcript tables: a harness turn is a child process the
//! host spawned, not an engine session, so there is nothing in `<engine>/…` to page through. What
//! the web app shows is what it recorded, one JSON object per line, in
//! `$DUNE_HOME/web/conversations/<bot>.jsonl`. That is stated as a parity gap in
//! `docs/WEB-APP.md` — the native apps' history and this one are two different conversations until
//! the harness path grows a shared session store.
//!
//! Attachments are bytes on disk plus a line in a manifest, never a blob in SQLite: the file is what
//! a request serves, and the manifest is only what the page draws.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// How many messages one page of the conversation shows. Older pages are reached by `?before=<seq>`.
pub const PAGE: usize = 40;
/// A message is text. The composer enforces a smaller cap; this is the file's own ceiling so a
/// hand-edited transcript cannot make the page allocate without bound.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
/// One attachment's ceiling — the same 25 MiB the app-facing upload uses, for the same reason.
pub const MAX_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub seq: u64,
    /// `user`, `assistant`, `reasoning`, `tool`, `system` or `error` — the same six rows the
    /// Mac's transcript draws. An error is a turn that failed: it is kept as a row so the reason
    /// survives a reload instead of existing only in a stream nobody was watching.
    pub role: String,
    pub text: String,
    pub at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    /// A tool row's status (`running`, `done`, `failed`) — the same three words the Mac's
    /// `ToolCard` uses. `None` on every other role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// Everything the web app keeps about a bot's conversation that is not a message: the title the
/// reader gave it, how far they had read, and what a compaction folded away.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Meta {
    #[serde(default)]
    pub title: Option<String>,
    /// Epoch seconds when this conversation was last open in a browser. What the roster's unread
    /// dot counts from — one reading per host, not per device, which is stated in `WEB-APP.md`.
    #[serde(default)]
    pub last_read: f64,
    /// The newest `seq` a compaction folded into the archive. Rows at or below it are not in the
    /// live file any more.
    #[serde(default)]
    pub compacted_through: u64,
}

/// One archived conversation: a full history moved aside by a reset or a compaction.
#[derive(Debug, Clone)]
pub struct Archive {
    pub id: String,
    pub at: f64,
    pub messages: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone)]
pub struct Page {
    pub items: Vec<Message>,
    /// `Some(seq)` when older messages exist; the value is the `before` to ask for.
    pub older_before: Option<u64>,
}

pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Serialises appends across the process. Turns are one-at-a-time per bot anyway; this covers two
/// different bots (one file each) and the seq read-then-write window within a bot.
static APPEND_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub struct Transcript {
    dir: PathBuf,
}

impl Transcript {
    pub fn in_home(home: &Path) -> Self {
        Self { dir: home.join("web").join("conversations") }
    }

    fn path(&self, bot: &str) -> PathBuf {
        self.dir.join(format!("{bot}.jsonl"))
    }

    /// Append one message, assigning its `seq`. The caller supplies everything else.
    pub fn append(
        &self,
        bot: &str,
        role: &str,
        text: &str,
        turn: Option<&str>,
        attachments: Vec<String>,
    ) -> std::io::Result<Message> {
        self.append_full(bot, role, text, turn, attachments, None)
    }

    /// The same append, with the one field only a tool row has.
    pub fn append_full(
        &self,
        bot: &str,
        role: &str,
        text: &str,
        turn: Option<&str>,
        attachments: Vec<String>,
        status: Option<String>,
    ) -> std::io::Result<Message> {
        let text: String = text.chars().take(MAX_TEXT_BYTES).collect();
        let _guard = APPEND_LOCK.lock().unwrap();
        std::fs::create_dir_all(&self.dir)?;
        let seq = self.read(bot).last().map(|m| m.seq + 1).unwrap_or(1);
        let message = Message {
            seq,
            role: role.to_string(),
            text,
            at: now(),
            turn: turn.map(str::to_string),
            attachments,
            status,
        };
        if let Ok(line) = serde_json::to_string(&message) {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.path(bot))?;
            // One write of one line: a reader either sees the whole record or none of it. The newline
            // is appended in the same buffer so a half-written line is not a parseable one.
            file.write_all(format!("{line}\n").as_bytes())?;
            file.flush()?;
        }
        Ok(message)
    }

    /// Every record, oldest first. A line that does not parse is skipped, not fatal: a truncated
    /// last line from a crash must not make the whole conversation unreadable.
    pub fn read(&self, bot: &str) -> Vec<Message> {
        let path = self.path(bot);
        let Ok(file) = std::fs::File::open(&path) else {
            return Vec::new();
        };
        BufReader::new(file)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str::<Message>(&line).ok())
            .collect()
    }

    /// The newest page, or the page ending just before `before`.
    pub fn page(&self, bot: &str, before: Option<u64>, limit: usize) -> Page {
        let all = self.read(bot);
        let end = match before {
            Some(before) => all.iter().position(|m| m.seq >= before).unwrap_or(all.len()),
            None => all.len(),
        };
        let start = end.saturating_sub(limit);
        Page {
            items: all[start..end].to_vec(),
            older_before: if start > 0 { all.get(start).map(|m| m.seq) } else { None },
        }
    }

    /// Remove one bot's log. Called when the bot itself is deleted: the file is keyed by the bot's
    /// name, so leaving it would show a re-created bot the previous conversation.
    pub fn forget(&self, bot: &str) {
        if !crate::harness::binding::valid_bot_id(bot) {
            return;
        }
        // `remove_file` drops the link itself rather than what it points at.
        let _ = std::fs::remove_file(self.path(bot));
        let _ = std::fs::remove_file(self.meta_path(bot));
        for archive in self.archives(bot) {
            let _ = std::fs::remove_file(self.archive_path(bot, &archive.id));
        }
    }

    // -----------------------------------------------------------------------------------------
    // Meta: the title, the read marker, the compaction point
    // -----------------------------------------------------------------------------------------

    fn meta_path(&self, bot: &str) -> PathBuf {
        self.dir.join(format!("{bot}.meta.json"))
    }

    pub fn meta(&self, bot: &str) -> Meta {
        std::fs::read_to_string(self.meta_path(bot))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn write_meta(&self, bot: &str, meta: &Meta) {
        let _ = std::fs::create_dir_all(&self.dir);
        if let Ok(text) = serde_json::to_string_pretty(meta) {
            let _ = std::fs::write(self.meta_path(bot), text);
        }
    }

    /// The name the reader gave this conversation, if one was given.
    pub fn title(&self, bot: &str) -> Option<String> {
        self.meta(bot).title.filter(|t| !t.trim().is_empty())
    }

    /// Set (or clear, with an empty value) the conversation's title.
    pub fn set_title(&self, bot: &str, title: &str) {
        let mut meta = self.meta(bot);
        let title = title.trim();
        meta.title = if title.is_empty() {
            None
        } else {
            Some(title.chars().take(80).collect())
        };
        self.write_meta(bot, &meta);
    }

    /// The last thing said in this conversation: the roster's second line and its timestamp.
    pub fn preview(&self, bot: &str) -> Option<(String, f64)> {
        self.read(bot)
            .into_iter()
            .rev()
            .find(|m| m.role != "tool" && m.role != "reasoning")
            .map(|m| {
                let flat: String = m.text.split_whitespace().collect::<Vec<_>>().join(" ");
                (flat.chars().take(140).collect(), m.at)
            })
    }

    /// How many rows arrived since this conversation was last open. What the roster's dot counts.
    pub fn unread(&self, bot: &str) -> usize {
        let last_read = self.meta(bot).last_read;
        if last_read <= 0.0 {
            return 0;
        }
        self.read(bot).iter().filter(|m| m.at > last_read).count()
    }

    /// The reader has the conversation open: everything up to now is read.
    pub fn mark_read(&self, bot: &str) {
        let mut meta = self.meta(bot);
        meta.last_read = now();
        self.write_meta(bot, &meta);
    }

    // -----------------------------------------------------------------------------------------
    // Archives: reset and compaction
    // -----------------------------------------------------------------------------------------

    fn archive_dir(&self) -> PathBuf {
        self.dir.join("archive")
    }

    fn archive_path(&self, bot: &str, id: &str) -> PathBuf {
        self.archive_dir().join(format!("{bot}__{id}.jsonl"))
    }

    /// Move the live file aside under a timestamped id. The rows are kept; the conversation the
    /// reader is looking at starts empty. This is the Mac's "reset", which archives rather than
    /// destroys.
    pub fn archive(&self, bot: &str) -> std::io::Result<Option<String>> {
        let _guard = APPEND_LOCK.lock().unwrap();
        if !self.path(bot).is_file() {
            return Ok(None);
        }
        std::fs::create_dir_all(self.archive_dir())?;
        let id = format!("{:010}", (now() * 1000.0) as i64);
        std::fs::rename(self.path(bot), self.archive_path(bot, &id))?;
        Ok(Some(id))
    }

    /// Write a copy of the live file into the archive without touching the live one.
    fn copy_to_archive(&self, bot: &str) -> std::io::Result<Option<String>> {
        if !self.path(bot).is_file() {
            return Ok(None);
        }
        std::fs::create_dir_all(self.archive_dir())?;
        let id = format!("{:010}", (now() * 1000.0) as i64);
        std::fs::copy(self.path(bot), self.archive_path(bot, &id))?;
        Ok(Some(id))
    }

    /// Every archived history for this bot, newest first.
    pub fn archives(&self, bot: &str) -> Vec<Archive> {
        if !crate::harness::binding::valid_bot_id(bot) {
            return Vec::new();
        }
        let prefix = format!("{bot}__");
        let Ok(entries) = std::fs::read_dir(self.archive_dir()) else {
            return Vec::new();
        };
        let mut rows: Vec<Archive> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_string();
                let rest = name.strip_prefix(&prefix)?;
                let id = rest.strip_suffix(".jsonl")?.to_string();
                if !id.chars().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                let bytes = entry.metadata().ok()?.len();
                let messages = std::fs::read_to_string(entry.path())
                    .map(|text| text.lines().filter(|l| !l.trim().is_empty()).count())
                    .unwrap_or(0);
                // The id is milliseconds: that is the archive's own clock, not the file's mtime.
                let at = id.parse::<f64>().map(|ms| ms / 1000.0).unwrap_or(0.0);
                Some(Archive { id, at, messages, bytes })
            })
            .collect();
        rows.sort_by(|a, b| b.id.cmp(&a.id));
        rows
    }

    /// One archived history's rows.
    pub fn archive_read(&self, bot: &str, id: &str) -> Option<Vec<Message>> {
        if !id.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let text = std::fs::read_to_string(self.archive_path(bot, id)).ok()?;
        Some(
            text.lines()
                .filter_map(|line| serde_json::from_str::<Message>(line).ok())
                .collect(),
        )
    }

    /// The Mac's "compress context", as much of it as this slice can honestly offer.
    ///
    /// A harness turn on this path starts from nothing (no resume id, no injected history), so the
    /// only context a compaction can shrink is the conversation the reader and the next turn see.
    /// It copies the full history into the archive, then rewrites the live file as a summary row
    /// plus the newest `keep` messages, re-numbered from one. Returns `(folded, kept)`.
    pub fn compact(&self, bot: &str, keep: usize) -> std::io::Result<(usize, usize)> {
        let _guard = APPEND_LOCK.lock().unwrap();
        let all = self.read(bot);
        if all.len() <= keep {
            return Ok((0, all.len()));
        }
        self.copy_to_archive(bot)?;
        let keep = keep.max(1);
        let start = all.len() - keep;
        let folded = start;
        let cut = all[start].seq;
        let mut lines = String::new();
        let summary = Message {
            seq: 1,
            role: "system".to_string(),
            text: format!(
                "Earlier history compacted: {folded} messages folded into the archive. This is the \
                 conversation from here on."
            ),
            at: now(),
            turn: None,
            attachments: Vec::new(),
            status: None,
        };
        if let Ok(line) = serde_json::to_string(&summary) {
            lines.push_str(&line);
            lines.push('\n');
        }
        for (offset, message) in all[start..].iter().enumerate() {
            let mut message = message.clone();
            message.seq = (offset + 2) as u64;
            if let Ok(line) = serde_json::to_string(&message) {
                lines.push_str(&line);
                lines.push('\n');
            }
        }
        std::fs::write(self.path(bot), lines)?;
        let mut meta = self.meta(bot);
        meta.compacted_through = meta.compacted_through.max(cut);
        self.write_meta(bot, &meta);
        Ok((folded, keep))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub bytes: u64,
    pub mime: String,
    pub at: f64,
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

    /// Remove one bot's whole shelf: its manifest and every file it stored. Same reason as
    /// [`Transcript::forget`] — the directory is keyed by the bot's name. A symlink is unlinked,
    /// never followed.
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

    #[test]
    fn seq_numbers_are_dense_and_paging_walks_backwards() {
        let home = scratch("paging");
        let t = Transcript::in_home(&home);
        for i in 1..=95 {
            t.append("aria", "user", &format!("m{i}"), None, vec![]).expect("append");
        }
        let newest = t.page("aria", None, PAGE);
        assert_eq!(newest.items.len(), PAGE);
        assert_eq!(newest.items.last().unwrap().text, "m95");
        assert_eq!(newest.older_before, Some(56));

        let older = t.page("aria", newest.older_before, PAGE);
        assert_eq!(older.items.last().unwrap().text, "m55");
        assert_eq!(older.items.first().unwrap().text, "m16");
        assert_eq!(older.older_before, Some(16));

        let oldest = t.page("aria", Some(16), PAGE);
        assert_eq!(oldest.items.first().unwrap().text, "m1");
        assert_eq!(oldest.older_before, None);
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_truncated_line_does_not_lose_the_rest_of_the_conversation() {
        let home = scratch("torn");
        let t = Transcript::in_home(&home);
        t.append("aria", "user", "first", None, vec![]).expect("append");
        let path = home.join("web/conversations/aria.jsonl");
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).expect("open");
        file.write_all(b"{\"seq\":2,\"role\":\"assistant\",\"text\":\"hal").expect("torn write");
        let all = t.read("aria");
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].text, "first");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_reset_archives_and_a_compaction_folds_the_older_rows() {
        let home = scratch("archive");
        let t = Transcript::in_home(&home);
        for i in 1..=11 {
            t.append("aria", "user", &format!("m{i}"), None, vec![]).expect("append");
        }

        // The title and the read marker are the roster's own facts.
        t.set_title("aria", "  Deploy review  ");
        assert_eq!(t.title("aria").as_deref(), Some("Deploy review"));
        t.mark_read("aria");
        std::thread::sleep(std::time::Duration::from_millis(5));
        t.append("aria", "assistant", "m12", None, vec![]).expect("append");
        assert_eq!(t.unread("aria"), 1, "one row arrived after the read marker");
        assert_eq!(t.preview("aria").as_ref().map(|(text, _)| text.clone()).as_deref(), Some("m12"));

        // A compaction copies the history aside and keeps the newest rows, re-numbered, behind a
        // summary row.
        let (folded, kept) = t.compact("aria", 4).expect("compact");
        assert_eq!((folded, kept), (8, 4));
        let live = t.read("aria");
        assert_eq!(live.len(), 5, "a summary row plus the kept four");
        assert_eq!(live[0].role, "system");
        assert_eq!(live[1].seq, 2, "the kept rows are re-numbered from one, behind the summary");
        assert_eq!(live[1].text, "m9");
        assert_eq!(t.archives("aria").len(), 1, "the full history is in the archive");
        assert_eq!(t.archives("aria")[0].messages, 12);
        assert!(t.meta("aria").compacted_through > 0);

        // A reset moves the live file aside; the conversation starts empty and the history stays.
        let id = t.archive("aria").expect("archive").expect("a file to move");
        assert!(t.read("aria").is_empty(), "a reset starts fresh");
        let restored = t.archive_read("aria", &id).expect("the archived rows");
        assert_eq!(restored.len(), 5);
        assert_eq!(t.archives("aria").len(), 2);

        // Deleting the bot takes the meta and every archive with it.
        t.forget("aria");
        assert!(t.archives("aria").is_empty());
        assert!(t.title("aria").is_none());
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn an_archive_id_cannot_become_a_path() {
        let home = scratch("archive-id");
        let t = Transcript::in_home(&home);
        t.append("aria", "user", "hello", None, vec![]).expect("append");
        assert!(t.archive_read("aria", "../../etc/passwd").is_none());
        assert!(t.archive_read("aria", "abc").is_none());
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
}
