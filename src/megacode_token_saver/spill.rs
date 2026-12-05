//! Disk spill store for large tool outputs (>16KB) and targeted recall.

use anyhow::{Context, Result};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

pub const DEFAULT_SPILL_THRESHOLD_BYTES: usize = 16 * 1024;
const PREVIEW_HEAD_BYTES: usize = 2048;
const PREVIEW_TAIL_BYTES: usize = 1536;
const MAX_SPILL_FILES_PER_SESSION: usize = 64;

static SPILL_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct SpillResult {
    pub id: String,
    pub path: PathBuf,
    pub preview: String,
    pub raw_bytes: usize,
    pub total_lines: usize,
}

fn sanitize_component(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "default".to_string()
    } else {
        cleaned
    }
}

pub fn session_spills_dir(session_id: &str) -> PathBuf {
    crate::alphacode_storage::durable_state_dir()
        .join("spills")
        .join(sanitize_component(session_id))
}

fn short_hash(text: &str) -> String {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:06x}", hasher.finish() & 0xff_ffff)
}

fn slice_utf8_prefix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    &s[..idx]
}

fn slice_utf8_suffix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = s.len().saturating_sub(max_bytes);
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    &s[idx..]
}

fn prune_old_spills(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|s| s.to_str()) != Some("txt") {
                return None;
            }
            let modified = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= MAX_SPILL_FILES_PER_SESSION {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let remove_count = files.len().saturating_sub(MAX_SPILL_FILES_PER_SESSION);
    for (_, path) in files.into_iter().take(remove_count) {
        let _ = std::fs::remove_file(path);
    }
}

pub fn spill_if_needed(
    session_id: &str,
    tool_name: &str,
    raw: &str,
    threshold_bytes: usize,
) -> Option<SpillResult> {
    if raw.len() <= threshold_bytes {
        return None;
    }
    let dir = session_spills_dir(session_id);
    if std::fs::create_dir_all(&dir).is_err() {
        return None;
    }

    let seq = SPILL_COUNTER.fetch_add(1, Ordering::Relaxed);
    let id = format!("sp_{seq:04}_{}", short_hash(raw));
    let path = dir.join(format!("{id}.txt"));
    if std::fs::write(&path, raw.as_bytes()).is_err() {
        return None;
    }
    prune_old_spills(&dir);

    let total_lines = raw.lines().count();
    let head = slice_utf8_prefix(raw, PREVIEW_HEAD_BYTES).trim_end();
    let tail = slice_utf8_suffix(raw, PREVIEW_TAIL_BYTES).trim_start();
    let kb = raw.len() as f64 / 1024.0;
    let preview = format!(
        "{head}\n\n\
         [Output from `{tool_name}` spilled to `{id}` ({total_lines} lines, {kb:.1} KB). \
         Use `recall` with `id=\"{id}\"` and `query` or `start_line`/`end_line` to inspect.]\n\n\
         {tail}"
    );

    Some(SpillResult {
        id,
        path,
        preview,
        raw_bytes: raw.len(),
        total_lines,
    })
}

pub fn list_spills(session_id: &str) -> Vec<(String, u64, usize)> {
    let dir = session_spills_dir(session_id);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("txt") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        let lines = std::fs::read_to_string(&path)
            .map(|c| c.lines().count())
            .unwrap_or(0);
        out.push((stem.to_string(), bytes, lines));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

pub fn recall_spill(
    session_id: &str,
    id: &str,
    query: Option<&str>,
    start_line: Option<usize>,
    end_line: Option<usize>,
    max_lines: usize,
) -> Result<String> {
    let clean_id = id.trim().trim_end_matches(".txt");
    if clean_id.is_empty()
        || clean_id.contains('/')
        || clean_id.contains('\\')
        || clean_id.contains("..")
    {
        anyhow::bail!("Invalid spill id '{id}'.");
    }
    let path = session_spills_dir(session_id).join(format!("{clean_id}.txt"));
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Spill '{clean_id}' not found for this session"))?;
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    let limit = max_lines.clamp(1, 500);

    if let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) {
        let needle = q.to_ascii_lowercase();
        let mut hits = Vec::new();
        for (idx, line) in lines.iter().enumerate() {
            if line.to_ascii_lowercase().contains(&needle) {
                hits.push(format!("{:>5}\t{}", idx + 1, line));
                if hits.len() >= limit {
                    break;
                }
            }
        }
        if hits.is_empty() {
            return Ok(format!(
                "No matches for '{q}' in spill `{clean_id}` ({total} lines)."
            ));
        }
        return Ok(format!(
            "Spill `{clean_id}` matches for '{q}' ({} shown / {total} total lines):\n{}",
            hits.len(),
            hits.join("\n")
        ));
    }

    let start = start_line.unwrap_or(1).max(1);
    let start_idx = start.saturating_sub(1).min(total);
    let end_idx = match end_line {
        Some(end) => end.max(start).min(total),
        None => start_idx.saturating_add(limit).min(total),
    };
    let mut out = Vec::with_capacity(end_idx.saturating_sub(start_idx));
    for (idx, line) in lines[start_idx..end_idx].iter().enumerate() {
        out.push(format!("{:>5}\t{}", start_idx + idx + 1, line));
    }
    Ok(format!(
        "Spill `{clean_id}` lines {}-{} of {total}:\n{}",
        start_idx + 1,
        end_idx,
        out.join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spill_and_recall_roundtrip() {
        let _lock = crate::alphacode_base::storage::lock_test_env();
        let session = format!("test_spill_{}", std::process::id());
        let mut raw = String::new();
        for i in 1..=600 {
            if i == 333 {
                raw.push_str("line 333: TARGET_NEEDLE_FOUND\n");
            } else {
                raw.push_str(&format!(
                    "line {i}: filler content padding 0123456789abcdef\n"
                ));
            }
        }
        let spilled = spill_if_needed(&session, "bash", &raw, 4096).expect("should spill");
        assert!(spilled.preview.contains(&spilled.id));
        let by_query = recall_spill(&session, &spilled.id, Some("TARGET_NEEDLE"), None, None, 20)
            .expect("recall query");
        assert!(by_query.contains("333"));
        assert!(by_query.contains("TARGET_NEEDLE_FOUND"));

        let by_range = recall_spill(&session, &spilled.id, None, Some(10), Some(12), 20)
            .expect("recall range");
        assert!(by_range.contains("   10\tline 10:"));
        assert!(by_range.contains("   12\tline 12:"));

        let _ = std::fs::remove_dir_all(session_spills_dir(&session));
    }
}
