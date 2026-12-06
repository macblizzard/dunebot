//! Where a host keeps the files its bots share: `profiles/`, `skills/`, `cards/`.
//!
//! This used to be the Hermes engine's home — the directory an installed engine answered from, with
//! its per-boot token and its `state.db` beside it. Dunebot no longer talks to an engine, so the
//! directory is just this host's data: `$DUNE_HOME/data`, or `DUNED_DATA_HOME` when an operator
//! keeps it elsewhere.
//!
//! **An upgrade moves it, once.** Builds before this one stored the same files under
//! `$DUNE_HOME/engine` (or in an engine home an earlier build guessed). [`resolve`] copies that tree
//! into the new location the first time this build boots, and leaves the old directory untouched:
//! a copy is reversible, a rename is not, and the old files are somebody's cards and images until
//! the operator deletes them. A target that already holds `profiles/` is never overwritten.

use std::path::{Path, PathBuf};

/// The environment variable an operator may set instead of using the default.
pub const ENV: &str = "DUNED_DATA_HOME";

/// The default: one directory beside `bridge.db`, named for what it holds.
pub fn default(home: &Path) -> PathBuf {
    home.join("data")
}

/// Where the data root is, without touching the filesystem: `status` and `harness` use this so a
/// shell command never creates a directory.
pub fn path(home: &Path) -> PathBuf {
    std::env::var(ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| default(home))
}

/// Resolve the data root and, on the first boot after an upgrade, carry the old tree over.
pub fn resolve(home: &Path) -> PathBuf {
    let target = path(home);
    migrate_legacy(home, &target);
    let _ = std::fs::create_dir_all(&target);
    target
}

/// The directories earlier builds used, newest first. Nothing here is read at runtime after the
/// copy; the list exists so the move finds the data wherever that build put it.
fn legacy_candidates(home: &Path) -> Vec<PathBuf> {
    let mut candidates = vec![home.join("engine")];
    if let Some(parent) = home.parent() {
        candidates.push(parent.join("dune").join("engine"));
    }
    if let Some(user_home) = std::env::var_os("HOME").map(PathBuf::from) {
        candidates.push(user_home.join(".hermes"));
    }
    candidates
}

fn migrate_legacy(home: &Path, target: &Path) {
    if target.join("profiles").is_dir() {
        return;
    }
    for candidate in legacy_candidates(home) {
        if candidate == target || !candidate.join("profiles").is_dir() {
            continue;
        }
        match copy_tree(&candidate, target) {
            Ok(copied) => {
                eprintln!(
                    "data: moved {copied} file(s) from {} to {} — the old directory is untouched",
                    candidate.display(),
                    target.display()
                );
            }
            Err(error) => {
                eprintln!(
                    "data: could not carry {} over to {}: {error} — set {ENV} to the directory \
                     holding profiles/",
                    candidate.display(),
                    target.display()
                );
            }
        }
        return;
    }
}

/// Copy a directory tree, creating parents as needed. Returns how many files were written.
/// Symlinks are skipped rather than followed: a link out of the home is not this function's to read.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<usize> {
    let mut copied = 0;
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let destination = to.join(entry.file_name());
        if kind.is_dir() {
            copied += copy_tree(&entry.path(), &destination)?;
        } else if kind.is_file() && !destination.exists() {
            std::fs::copy(entry.path(), &destination)?;
            copied += 1;
        }
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("duned-data-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_upgrade_copies_the_old_tree_and_keeps_it() {
        let home = scratch("upgrade");
        let legacy = home.join("engine");
        std::fs::create_dir_all(legacy.join("profiles/cody/cards")).unwrap();
        std::fs::write(legacy.join("profiles/cody/cards/one.json"), "{}").unwrap();
        let target = default(&home);
        migrate_legacy(&home, &target);
        assert!(target.join("profiles/cody/cards/one.json").is_file());
        assert!(legacy.join("profiles/cody/cards/one.json").is_file(), "the old tree stays");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn an_existing_data_root_is_never_overwritten() {
        let home = scratch("keep");
        std::fs::create_dir_all(home.join("data/profiles/cody")).unwrap();
        std::fs::write(home.join("data/profiles/cody/current"), "now").unwrap();
        std::fs::create_dir_all(home.join("engine/profiles/cody")).unwrap();
        std::fs::write(home.join("engine/profiles/cody/old"), "then").unwrap();
        let target = default(&home);
        migrate_legacy(&home, &target);
        assert!(!target.join("profiles/cody/old").exists());
        assert_eq!(
            std::fs::read_to_string(target.join("profiles/cody/current")).unwrap(),
            "now"
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}
