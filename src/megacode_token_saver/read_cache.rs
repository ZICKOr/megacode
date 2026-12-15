//! Per-session repeat-read deduplication cache.
//!
//! Tracks `(session_id, canonical_path, range_key)` -> `(mtime_nanos, byte_len)`
//! so reading the exact unchanged file range twice in one session returns a
//! compact 1-line pointer instead of re-spending context tokens.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::UNIX_EPOCH;

const MAX_ENTRIES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    session_id: String,
    path: PathBuf,
    range_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    mtime_nanos: u128,
    byte_len: u64,
    output_chars: usize,
}

#[derive(Default)]
struct ReadCacheState {
    entries: HashMap<CacheKey, FileStamp>,
    order: VecDeque<CacheKey>,
}

static READ_CACHE: LazyLock<Mutex<ReadCacheState>> =
    LazyLock::new(|| Mutex::new(ReadCacheState::default()));

/// Always-on FileTime tracking: remembers `(mtime_nanos, byte_len)` for each
/// file read in a session so external edits on disk never get silently overwritten.
type FileTimeStampMap = HashMap<(String, PathBuf), (u128, u64)>;

static FILE_TIME_STAMPS: LazyLock<Mutex<FileTimeStampMap>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn record_file_read(session_id: &str, path: &Path, metadata: &std::fs::Metadata) {
    let key = (session_id.to_string(), canonical_or_owned(path));
    let stamp = stamp_for_metadata(metadata, 0);
    let mut guard = FILE_TIME_STAMPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.insert(key, (stamp.mtime_nanos, stamp.byte_len));
}

pub fn record_file_written(session_id: &str, path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        record_file_read(session_id, path, &meta);
    }
}

pub fn verify_not_stale_for_edit(session_id: &str, path: &Path) -> anyhow::Result<()> {
    let key = (session_id.to_string(), canonical_or_owned(path));
    let recorded = {
        let guard = FILE_TIME_STAMPS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.get(&key).copied()
    };
    let Some((prev_mtime, prev_len)) = recorded else {
        return Ok(());
    };
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(());
    };
    let current = stamp_for_metadata(&meta, 0);
    if current.mtime_nanos != prev_mtime || current.byte_len != prev_len {
        anyhow::bail!(
            "File `{}` was modified on disk since you last read it (expected {} bytes, found {} bytes). Run `read` on it again before editing so you don't overwrite newer changes.",
            path.display(),
            prev_len,
            current.byte_len
        );
    }
    Ok(())
}

fn stamp_for_metadata(meta: &std::fs::Metadata, output_chars: usize) -> FileStamp {
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    FileStamp {
        mtime_nanos,
        byte_len: meta.len(),
        output_chars,
    }
}

fn canonical_or_owned(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn check_unchanged_or_record(
    session_id: &str,
    path: &Path,
    display_path: &str,
    range_key: &str,
    metadata: &std::fs::Metadata,
    output_chars_if_recorded: Option<usize>,
) -> Option<String> {
    let key = CacheKey {
        session_id: session_id.to_string(),
        path: canonical_or_owned(path),
        range_key: range_key.to_string(),
    };
    let current = stamp_for_metadata(metadata, output_chars_if_recorded.unwrap_or(0));

    let mut guard = READ_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    if let Some(output_chars) = output_chars_if_recorded {
        let stamp = FileStamp {
            output_chars,
            ..current
        };
        if !guard.entries.contains_key(&key) {
            if guard.order.len() >= MAX_ENTRIES
                && let Some(evicted) = guard.order.pop_front()
            {
                guard.entries.remove(&evicted);
            }
            guard.order.push_back(key.clone());
        }
        guard.entries.insert(key, stamp);
        return None;
    }

    if let Some(prev) = guard.entries.get(&key)
        && prev.mtime_nanos == current.mtime_nanos
        && prev.byte_len == current.byte_len
        && prev.output_chars > 256
    {
        let stub = format!(
            "[Unchanged since earlier read in this session: {display_path} ({range_key}, {} bytes). Reuse earlier context or pass `force: true` to re-read.]",
            current.byte_len
        );
        super::telemetry::record_dedup_savings(prev.output_chars, stub.len());
        return Some(stub);
    }

    None
}

pub fn invalidate_path(session_id: &str, path: &Path) {
    let canon = canonical_or_owned(path);
    let mut guard = READ_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .entries
        .retain(|k, _| !(k.session_id == session_id && (k.path == canon || k.path == path)));
    guard
        .order
        .retain(|k| !(k.session_id == session_id && (k.path == canon || k.path == path)));
}

pub fn clear_session(session_id: &str) {
    let mut guard = READ_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.entries.retain(|k, _| k.session_id != session_id);
    guard.order.retain(|k| k.session_id != session_id);
    let mut time_guard = FILE_TIME_STAMPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    time_guard.retain(|(sid, _), _| sid != session_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_hits_unchanged_and_invalidates_on_write() {
        let temp = tempfile::tempdir().expect("tempdir");
        let file = temp.path().join("sample.rs");
        std::fs::write(&file, "fn main() {}\n".repeat(40)).expect("write");
        let meta = std::fs::metadata(&file).expect("meta");
        let sid = "test_dedup_session";
        clear_session(sid);

        assert!(check_unchanged_or_record(sid, &file, "sample.rs", "L1-40", &meta, None).is_none());
        check_unchanged_or_record(sid, &file, "sample.rs", "L1-40", &meta, Some(520));
        let hit = check_unchanged_or_record(sid, &file, "sample.rs", "L1-40", &meta, None);
        assert!(hit.is_some());
        assert!(hit.unwrap_or_default().contains("Unchanged"));

        invalidate_path(sid, &file);
        assert!(check_unchanged_or_record(sid, &file, "sample.rs", "L1-40", &meta, None).is_none());
    }

    #[test]
    fn file_time_guard_blocks_stale_edits_until_refreshed() {
        let temp = tempfile::tempdir().expect("tempdir");
        let file = temp.path().join("tracked.rs");
        std::fs::write(&file, "let x = 1;").expect("write");
        let meta = std::fs::metadata(&file).expect("meta");
        let sid = "filetime_test_session";
        clear_session(sid);

        record_file_read(sid, &file, &meta);
        assert!(verify_not_stale_for_edit(sid, &file).is_ok());

        std::fs::write(&file, "let x = 2222;").expect("external write");
        assert!(verify_not_stale_for_edit(sid, &file).is_err());

        record_file_written(sid, &file);
        assert!(verify_not_stale_for_edit(sid, &file).is_ok());
    }
}
