//! Per-session file mutation snapshots for instant `/undo` and `/redo`.

use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

const MAX_SNAPSHOT_BYTES: u64 = 5 * 1024 * 1024;
const MAX_SNAPSHOTS_PER_SESSION: usize = 40;

#[derive(Debug, Clone)]
struct FileSnapshot {
    path: PathBuf,
    /// `None` means the file did not exist before the edit (undo deletes it).
    before: Option<Vec<u8>>,
    /// Captured on `undo` for clean `redo`.
    after: Option<Vec<u8>>,
}

#[derive(Default)]
struct SessionStacks {
    undo: Vec<FileSnapshot>,
    redo: Vec<FileSnapshot>,
}

static SNAPSHOTS: LazyLock<Mutex<HashMap<String, SessionStacks>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Record a file's pre-mutation bytes before `write`/`edit`/`apply_patch` modifies it.
pub fn capture_before_mutation(session_id: &str, path: &Path) {
    let before = match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_SNAPSHOT_BYTES => std::fs::read(path).ok(),
        Ok(_) => return,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return,
    };

    let mut guard = SNAPSHOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let stacks = guard.entry(session_id.to_string()).or_default();
    if stacks.undo.len() >= MAX_SNAPSHOTS_PER_SESSION {
        stacks.undo.remove(0);
    }
    stacks.undo.push(FileSnapshot {
        path: path.to_path_buf(),
        before,
        after: None,
    });
    stacks.redo.clear();
}

/// Revert the most recent file edit recorded in `session_id`.
pub fn undo_last_edit(session_id: &str) -> Result<String> {
    let mut entry = {
        let mut guard = SNAPSHOTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let stacks = guard
            .get_mut(session_id)
            .context("No file edits recorded in this session to undo.")?;
        stacks
            .undo
            .pop()
            .context("No file edits recorded in this session to undo.")?
    };

    entry.after = std::fs::read(&entry.path).ok();
    match &entry.before {
        Some(bytes) => {
            if let Some(parent) = entry.path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&entry.path, bytes)
                .with_context(|| format!("Failed to restore {}", entry.path.display()))?;
        }
        None => {
            if entry.path.exists() {
                std::fs::remove_file(&entry.path)
                    .with_context(|| format!("Failed to remove {}", entry.path.display()))?;
            }
        }
    }

    let summary = match &entry.before {
        Some(_) => format!("Reverted {}", entry.path.display()),
        None => format!("Removed newly created file {}", entry.path.display()),
    };

    let mut guard = SNAPSHOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard
        .entry(session_id.to_string())
        .or_default()
        .redo
        .push(entry);
    Ok(summary)
}

/// Re-apply the most recently undone file edit in `session_id`.
pub fn redo_last_edit(session_id: &str) -> Result<String> {
    let entry = {
        let mut guard = SNAPSHOTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let stacks = guard
            .get_mut(session_id)
            .context("Nothing to redo in this session.")?;
        stacks
            .redo
            .pop()
            .context("Nothing to redo in this session.")?
    };

    match &entry.after {
        Some(bytes) => {
            if let Some(parent) = entry.path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&entry.path, bytes)
                .with_context(|| format!("Failed to redo {}", entry.path.display()))?;
        }
        None => {
            if entry.path.exists() {
                std::fs::remove_file(&entry.path)
                    .with_context(|| format!("Failed to remove {}", entry.path.display()))?;
            }
        }
    }

    let summary = format!("Re-applied edit to {}", entry.path.display());
    let mut guard = SNAPSHOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard
        .entry(session_id.to_string())
        .or_default()
        .undo
        .push(entry);
    Ok(summary)
}

pub fn undo_count(session_id: &str) -> usize {
    SNAPSHOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(session_id)
        .map_or(0, |s| s.undo.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_and_redo_restore_modified_and_created_files() {
        let temp = tempfile::tempdir().expect("tempdir");
        let existing = temp.path().join("a.txt");
        std::fs::write(&existing, "before").expect("write");

        let sid = "snap_test_session";
        capture_before_mutation(sid, &existing);
        std::fs::write(&existing, "after").expect("overwrite");

        let created = temp.path().join("new.txt");
        capture_before_mutation(sid, &created);
        std::fs::write(&created, "hello").expect("create");

        assert!(undo_last_edit(sid).is_ok());
        assert!(!created.exists());

        assert!(undo_last_edit(sid).is_ok());
        assert_eq!(std::fs::read_to_string(&existing).expect("read"), "before");

        assert!(redo_last_edit(sid).is_ok());
        assert_eq!(std::fs::read_to_string(&existing).expect("read"), "after");
    }
}
