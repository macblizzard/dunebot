//! Which standing block an ACP session already holds.
//!
//! The standing block — identity, fleet rules, response format, platform, role, documents, memory,
//! owner portrait — is 10–15k characters. It used to ride **every** turn as part of that turn's own
//! prompt text, and prompt text is conversation history: a five-message conversation carried five
//! copies, and the provider re-read all of them for every later turn. Measured 2026-12-08 on the app
//! turn that asked for a prompt example: 303,853 input tokens in a single turn, of which ~45k
//! characters were repeated instructions. It also changed the prompt prefix every turn, so the
//! provider's prompt cache could never hit.
//!
//! So a block is delivered to a session **when that session does not hold it**, and not otherwise:
//!
//! * a new session gets it as `context` (the harness's first-prompt path), and the delivery is
//!   recorded here so the next turn does not repeat it;
//! * a document the owner edited produces a different block, which is stale by hash and travels on
//!   the next turn — the promise "a PUT is what the next message sees" still holds;
//! * every [`REANCHOR_TURNS`] turns the block is re-sent anyway. That is the safety net for what this
//!   host cannot see: an agent may compact its own history and drop the block, and a bot that lost
//!   its rules for the life of a session would be far worse than one extra copy every dozen turns.
//!
//! The record is this host's own, beside the binding:
//!
//! ```text
//! $DUNE_HOME/bots/{bot}/harness/prompt-delivery.json   (0600)
//! {"sessions": [{"session": "<acp id>", "hash": "<sha256>", "turns": 3, "at": 1796723722}]}
//! ```
//!
//! It names sessions and counts turns; it holds no prompt text, no memory and no owner words. An
//! unreadable or corrupt record is treated as "nothing delivered yet": one extra copy of the block,
//! never a turn that fails because a bookkeeping file is missing.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::auth::sha256_hex;

/// The file this record lives in, inside the bot's harness home.
pub const FILE: &str = "prompt-delivery.json";

/// How many turns a session may go without the block before it is re-sent.
///
/// Twelve is a floor, not a measurement: it bounds the cost of the re-anchor (~1/12 of the block per
/// turn) while keeping a session that compacted its own history from running rules-free for long.
pub const REANCHOR_TURNS: u64 = 12;

/// How many sessions the record keeps. A bot has one live session plus the retries and cold starts of
/// the last hour; older ids are dead and their entries are dropped oldest-first.
pub const KEEP_SESSIONS: usize = 8;

fn path(home: &Path) -> PathBuf {
    home.join(FILE)
}

fn hash(block: &str) -> String {
    sha256_hex(block.trim().as_bytes())
}

fn load(home: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path(home)) else {
        return Vec::new();
    };
    let parsed: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(_) => return Vec::new(),
    };
    parsed
        .get("sessions")
        .and_then(Value::as_array)
        .map(|rows| rows.to_vec())
        .unwrap_or_default()
}

fn entry<'a>(rows: &'a [Value], session: &str) -> Option<&'a Value> {
    rows.iter().find(|row| row.get("session").and_then(Value::as_str) == Some(session))
}

/// Does this session need the block on the turn about to start?
///
/// `true` when nothing is recorded for it, when the documents changed since the copy it holds, or
/// when it has gone [`REANCHOR_TURNS`] turns without one. An empty block is never stale: there is
/// nothing to deliver, and recording a turn for it would only churn the file.
pub fn stale(home: &Path, session: &str, block: &str) -> bool {
    if block.trim().is_empty() {
        return false;
    }
    let rows = load(home);
    match entry(&rows, session) {
        Some(row) => {
            let same = row.get("hash").and_then(Value::as_str) == Some(hash(block).as_str());
            let turns = row.get("turns").and_then(Value::as_u64).unwrap_or(0);
            !same || turns >= REANCHOR_TURNS
        }
        None => true,
    }
}

/// Record a turn against a session: `sent` says whether the block travelled with it.
///
/// Called once per turn, after the prompt was accepted, so the count is a count of turns the session
/// really saw. A send resets the count; a turn without one advances it, which is what makes the
/// re-anchor fire.
pub fn record(home: &Path, session: &str, block: &str, sent: bool) {
    if session.is_empty() {
        return;
    }
    let mut rows = load(home);
    let previous = entry(&rows, session).cloned();
    rows.retain(|row| row.get("session").and_then(Value::as_str) != Some(session));
    let turns = previous
        .as_ref()
        .and_then(|row| row.get("turns"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let held = previous
        .as_ref()
        .and_then(|row| row.get("hash"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let (hash, turns) = if sent || block.trim().is_empty() {
        (hash_or_empty(block), 0)
    } else {
        (held, turns.saturating_add(1))
    };
    rows.push(json!({
        "session": session,
        "hash": hash,
        "turns": turns,
        "at": unix_now(),
    }));
    // Newest last: sort by `at` so pruning keeps the sessions a turn can still reach.
    rows.sort_by_key(|row| row.get("at").and_then(Value::as_u64).unwrap_or(0));
    if rows.len() > KEEP_SESSIONS {
        let drop = rows.len() - KEEP_SESSIONS;
        rows.drain(0..drop);
    }
    if save(home, &rows).is_err() {
        // Bookkeeping only: the next turn repeats the block, which is the old, safe behaviour.
    }
}

fn hash_or_empty(block: &str) -> String {
    if block.trim().is_empty() {
        String::new()
    } else {
        hash(block)
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Publish the record in one step: temp file in the same directory, `0600`, then rename.
fn save(home: &Path, rows: &[Value]) -> Result<(), String> {
    let file = path(home);
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("the delivery record's directory could not be created: {}", err.kind()))?;
    let tmp = dir.join(format!(".prompt-delivery.{}.tmp", std::process::id()));
    let bytes = json!({"sessions": rows}).to_string();
    if let Err(err) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("the delivery record could not be written: {}", err.kind()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    if let Err(err) = std::fs::rename(&tmp, &file) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("the delivery record could not be replaced: {}", err.kind()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duned-prompt-delivery-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    #[test]
    fn a_session_with_no_record_is_stale_and_a_send_settles_it() {
        let home = scratch("first");
        assert!(stale(&home, "s1", "RULES"), "nothing recorded means nothing delivered");
        record(&home, "s1", "RULES", true);
        assert!(!stale(&home, "s1", "RULES"), "the copy is held: the next turn must not repeat it");
        // Another session is its own question.
        assert!(stale(&home, "s2", "RULES"));
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn an_edited_document_is_stale_again_and_a_turn_without_it_is_not() {
        let home = scratch("edited");
        record(&home, "s1", "RULES v1", true);
        assert!(stale(&home, "s1", "RULES v2"), "an edited document reaches the next turn");
        // A turn that carried nothing (the same block, which the session holds) counts as a turn
        // without delivering anything: the copy it holds is still the one the record names.
        record(&home, "s1", "RULES v1", false);
        assert!(!stale(&home, "s1", "RULES v1"), "the held copy is still current");
        assert!(stale(&home, "s1", "RULES v2"), "and the edit is still owed to the session");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn the_block_is_re_anchored_after_the_turn_budget() {
        let home = scratch("anchor");
        record(&home, "s1", "RULES", true);
        for turn in 0..REANCHOR_TURNS {
            assert!(!stale(&home, "s1", "RULES"), "not due on turn {turn}");
            record(&home, "s1", "RULES", false);
        }
        assert!(stale(&home, "s1", "RULES"), "the re-anchor is due after {REANCHOR_TURNS} turns");
        record(&home, "s1", "RULES", true);
        assert!(!stale(&home, "s1", "RULES"), "a send resets the count");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn an_empty_block_is_never_stale_and_a_corrupt_record_costs_one_copy() {
        let home = scratch("corrupt");
        assert!(!stale(&home, "s1", "   "), "there is nothing to deliver");
        record(&home, "s1", "RULES", true);
        std::fs::write(path(&home), "{not json").expect("corrupt");
        assert!(stale(&home, "s1", "RULES"), "a broken record is read as nothing delivered");
        record(&home, "s1", "RULES", true);
        assert!(!stale(&home, "s1", "RULES"), "and is rewritten rather than kept broken");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn only_the_newest_sessions_are_kept() {
        let home = scratch("prune");
        for i in 0..KEEP_SESSIONS + 4 {
            record(&home, &format!("s{i}"), "RULES", true);
        }
        let rows = load(&home);
        assert_eq!(rows.len(), KEEP_SESSIONS);
        assert!(
            entry(&rows, &format!("s{}", KEEP_SESSIONS + 3)).is_some(),
            "the newest session survives: {rows:?}"
        );
        assert!(entry(&rows, "s0").is_none(), "the oldest is dropped: {rows:?}");
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn the_record_is_owner_only() {
        let home = scratch("mode");
        record(&home, "s1", "RULES", true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(path(&home)).expect("record").permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "the record is 0600");
        }
        std::fs::remove_dir_all(&home).ok();
    }
}
