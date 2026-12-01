//! One-time import of the browser's old conversation log.
//!
//! Until Phase 0 of `docs/WEB_PARITY.md` the page kept its own history in
//! `web/conversations/<bot>.jsonl` — a file only it wrote — so the same bot showed two different
//! conversations depending on the screen you looked at. The page now reads and writes the harness
//! transcript, and this module is what happens to the history the browser already had:
//!
//! * **first use of the bot's page**, if the file exists and holds rows, every row is written into the
//!   harness transcript in the order the browser showed it — the owner's rows as `user`, the bot's as
//!   `assistant`, a failed turn as `error` — through the **same writer a turn uses**
//!   (`Store::append_harness_message_to`). Nothing here writes a message itself;
//! * the file is then **renamed** to `<bot>.jsonl.imported` (not deleted: the words are in the
//!   transcript, and the file they came from is still on disk). The rename is the once-only marker,
//!   and it happens **before** the rows are written, so a re-run can never duplicate a message;
//! * a bot whose file is empty, unparseable or absent imports nothing and says so in one log line.
//!
//! It runs from the page render, so it must be cheap: after the first time the file is gone and this
//! is one `stat`. It is also serialised by a process-wide lock — two tabs opening the same bot at once
//! must not both decide to import.
//!
//! The log line is a fact, not decoration: `/app` has no way to tell an owner "your old messages were
//! imported", and the daemon's log is where that sentence belongs.

use crate::store::Store;
use std::path::Path;
use std::sync::Mutex;

use super::store::{Legacy, MAX_TEXT_BYTES};

/// Serialises the import across the process: two page loads for one bot can arrive at once, and the
/// rename is only a once-only marker if one of them loses the race to the `stat`.
static IMPORT_LOCK: Mutex<()> = Mutex::new(());

/// What one attempt did. Returned rather than logged by the caller, so a test can say exactly what
/// happened instead of grepping a log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Import {
    /// No `<bot>.jsonl` — a bot that never used the browser app, or one already imported.
    Absent,
    /// The file was there and held no row this host can read. Nothing was imported.
    Empty,
    /// These rows were written into the harness transcript, oldest first.
    Imported(usize),
    /// The file could not be moved aside, so **nothing** was written: importing without the rename is
    /// how a second page load would duplicate the whole conversation.
    Stalled(String),
}

/// Import `bot`'s legacy log into the harness transcript, once.
///
/// Idempotent by construction: the rename to `.imported` happens before the first row is written, and a
/// missing `.jsonl` is [`Import::Absent`]. A test drives it twice and counts the transcript.
pub fn import_once(store: &Store, home: &Path, bot: &str) -> Import {
    if !crate::harness::binding::valid_bot_id(bot) {
        return Import::Absent;
    }
    let legacy = Legacy::in_home(home);
    let path = legacy.path(bot);
    if !path.is_file() {
        return Import::Absent;
    }
    let _guard = IMPORT_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

    // Re-checked inside the lock: the winner of the race may have moved the file while this thread
    // waited for the mutex.
    if !path.is_file() {
        return Import::Absent;
    }
    let rows = legacy.read(bot);

    // The marker first. If this fails, no row is written — a transcript with two copies of a
    // conversation is worse than one that still says "not imported yet".
    let imported = legacy.imported_path(bot);
    if let Err(error) = std::fs::rename(&path, &imported) {
        return Import::Stalled(format!("cannot move {} aside: {error}", path.display()));
    }

    if rows.is_empty() {
        eprintln!(
            "web: {} held no readable rows; nothing to import for {bot} (kept as {})",
            path.display(),
            imported.display()
        );
        return Import::Empty;
    }

    // The conversation the bot is having now, resolved by the store rather than guessed: the same row
    // `GET /v1/bots/{bot}/messages` reports as `session_id`, and the one a turn would write into.
    let conversation = store.conversation_ensure(bot);
    let session = conversation.id.clone();
    let mut written = 0usize;
    for row in &rows {
        let text: String = row.text.chars().take(MAX_TEXT_BYTES).collect();
        if text.trim().is_empty() {
            // A blank row draws an empty bubble and says nothing; the file may hold one from a turn
            // that died before its first delta. It is not history.
            continue;
        }
        store.append_harness_message_to(
            bot,
            &conversation.id,
            &session,
            row.turn.as_deref().unwrap_or(""),
            &row.role,
            &text,
        );
        written += 1;
    }
    eprintln!(
        "web: imported {written} message(s) for {bot} into the harness transcript \
         (web/conversations/{bot}.jsonl -> {})",
        imported.display()
    );
    Import::Imported(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "dune-web-migrate-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn write_log(home: &Path, bot: &str, body: &str) {
        let legacy = Legacy::in_home(home);
        std::fs::create_dir_all(home.join("web/conversations")).expect("dir");
        std::fs::write(legacy.path(bot), body).expect("write");
    }

    fn texts(store: &Store, bot: &str) -> Vec<(String, String)> {
        store
            .harness_page(bot, None, 200)
            .into_iter()
            .map(|row| (row.role, row.content))
            .collect()
    }

    #[test]
    fn rows_are_imported_in_order_once_and_the_file_is_moved_aside() {
        let home = scratch("once");
        let store = Store::open(&home.join("bridge.db")).expect("store");
        write_log(
            &home,
            "aria",
            "{\"seq\":1,\"role\":\"user\",\"text\":\"hello\",\"at\":1.0}\n\
             {\"seq\":2,\"role\":\"assistant\",\"text\":\"hi there\",\"at\":2.0}\n\
             {\"seq\":3,\"role\":\"error\",\"text\":\"the harness exited\",\"at\":3.0}\n",
        );

        assert_eq!(import_once(&store, &home, "aria"), Import::Imported(3));
        assert_eq!(
            texts(&store, "aria"),
            vec![
                ("user".to_string(), "hello".to_string()),
                ("assistant".to_string(), "hi there".to_string()),
                ("error".to_string(), "the harness exited".to_string()),
            ]
        );
        let legacy = Legacy::in_home(&home);
        assert!(!legacy.path("aria").exists(), "the imported log is gone from its old name");
        assert!(legacy.imported_path("aria").is_file(), "…and kept, not deleted");

        // A second render of the same page is not a second import.
        assert_eq!(import_once(&store, &home, "aria"), Import::Absent);
        assert_eq!(texts(&store, "aria").len(), 3, "no duplicate on a re-run");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_bot_with_no_log_and_a_bot_with_an_empty_one_import_nothing() {
        let home = scratch("empty");
        let store = Store::open(&home.join("bridge.db")).expect("store");
        assert_eq!(import_once(&store, &home, "aria"), Import::Absent);
        assert!(texts(&store, "aria").is_empty());

        write_log(&home, "aria", "");
        assert_eq!(import_once(&store, &home, "aria"), Import::Empty);
        assert!(texts(&store, "aria").is_empty());
        std::fs::remove_dir_all(&home).ok();
    }

    /// JSON that is not a row (a hand edit, a truncated write) must not stop the rows around it.
    #[test]
    fn an_unreadable_line_is_skipped_and_the_rows_beside_it_are_kept() {
        let home = scratch("bad-line");
        let store = Store::open(&home.join("bridge.db")).expect("store");
        write_log(
            &home,
            "aria",
            "{\"seq\":1,\"role\":\"user\",\"text\":\"first\",\"at\":1.0}\n\
             not json at all\n\
             {\"seq\":2,\"role\":\"assistant\",\"text\":\"second\",\"at\":2.0}\n",
        );
        assert_eq!(import_once(&store, &home, "aria"), Import::Imported(2));
        assert_eq!(texts(&store, "aria").len(), 2);
        std::fs::remove_dir_all(&home).ok();
    }

    /// A blank row is not history: it would draw an empty bubble, and the transcript the apps read must
    /// not gain one.
    #[test]
    fn a_blank_row_is_not_imported() {
        let home = scratch("blank");
        let store = Store::open(&home.join("bridge.db")).expect("store");
        write_log(
            &home,
            "aria",
            "{\"seq\":1,\"role\":\"user\",\"text\":\"  \",\"at\":1.0}\n\
             {\"seq\":2,\"role\":\"assistant\",\"text\":\"a reply\",\"at\":2.0}\n",
        );
        assert_eq!(import_once(&store, &home, "aria"), Import::Imported(1));
        assert_eq!(texts(&store, "aria"), vec![("assistant".to_string(), "a reply".to_string())]);
        std::fs::remove_dir_all(&home).ok();
    }

    /// The rows land in the conversation the bot is having now, not in one of its archived ones — which
    /// is the same resolution the app's `GET …/messages` reports.
    #[test]
    fn the_rows_join_the_conversation_the_bot_is_having_now() {
        let home = scratch("current");
        let store = Store::open(&home.join("bridge.db")).expect("store");
        let current = store.conversation_ensure("aria");
        write_log(&home, "aria", "{\"seq\":1,\"role\":\"user\",\"text\":\"hello\",\"at\":1.0}\n");
        import_once(&store, &home, "aria");
        let row = store.harness_page("aria", None, 10).remove(0);
        assert_eq!(row.session_id, current.id);
        assert_eq!(store.conversation_total("aria", &current.id), 1);
        std::fs::remove_dir_all(&home).ok();
    }
}
