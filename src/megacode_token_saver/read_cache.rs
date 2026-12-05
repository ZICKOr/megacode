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
}
