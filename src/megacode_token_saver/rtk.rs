//! Native Rust RTK (Reduce Token Keep) output compression engine.
//!
//! Compresses noisy shell, git, search, directory, and build outputs while
//! preserving errors, warnings, diffs, and caller-relevant anchors.

use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

pub const MIN_COMPRESS_SIZE: usize = 500;
pub const GIT_DIFF_HUNK_MAX_LINES: usize = 100;
pub const GIT_LOG_MAX_LINES: usize = 200;
pub const GREP_PER_FILE_MAX: usize = 10;
pub const STATUS_MAX_FILES: usize = 10;
pub const TREE_MAX_LINES: usize = 200;
pub const SMART_TRUNCATE_HEAD: usize = 120;
pub const SMART_TRUNCATE_TAIL: usize = 60;
pub const SMART_TRUNCATE_MIN_LINES: usize = 250;

const NOISE_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "target",
    "__pycache__",
    ".next",
    "dist",
    "build",
    ".cache",
    ".turbo",
    ".vercel",
    ".pytest_cache",
    ".mypy_cache",
    ".tox",
    ".venv",
    "venv",
    "coverage",
    ".nyc_output",
    ".idea",
    ".vscode",
    ".vs",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressionOutcome {
    pub text: String,
    pub filter_used: &'static str,
    pub changed: bool,
}

pub fn strip_ansi(input: &str) -> String {
    if !input.contains('\x1b') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            i += 1;
            if i < bytes.len() && bytes[i] == b'[' {
                i += 1;
                while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
                continue;
            } else if i < bytes.len() && bytes[i] == b']' {
                i += 1;
                while i < bytes.len() && bytes[i] != 0x07 {
                    if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == 0x07 {
                    i += 1;
                }
                continue;
            }
        }
        // Safe UTF-8 step via char boundary on slice
        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

pub fn collapse_consecutive_duplicates(input: &str) -> String {
    let lines: Vec<&str> = input.lines().collect();
    if lines.len() < 4 {
        return input.to_string();
    }
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let current = lines[i];
        let mut run = 1usize;
        while i + run < lines.len() && lines[i + run] == current {
            run += 1;
        }
        out.push(current.to_string());
        if run > 2 {
            out.push(format!(
                "... (previous line repeated {} more times)",
                run - 1
            ));
        } else if run == 2 {
            out.push(current.to_string());
        }
        i += run;
    }
    out.join("\n")
}

pub fn fold_large_blobs(input: &str) -> String {
    let mut out = Vec::new();
    for line in input.lines() {
        if line.len() > 512 && looks_like_base64_blob(line) {
            let prefix: String = line.chars().take(64).collect();
            out.push(format!(
                "{prefix}... [base64/blob folded: {} bytes]",
                line.len()
            ));
        } else {
            out.push(line.to_string());
        }
    }
    out.join("\n")
}

fn looks_like_base64_blob(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.len() < 256 {
        return false;
    }
    if trimmed.contains("data:image/") && trimmed.contains("base64,") {
        return true;
    }
    let token = trimmed
        .split_whitespace()
        .max_by_key(|s| s.len())
        .unwrap_or("");
    token.len() >= 256
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'))
}

pub fn filter_git_status(input: &str) -> String {
    let lines: Vec<&str> = input.lines().collect();
    let mut out = Vec::new();
    let mut file_count = 0usize;
    let mut skipped = 0usize;
    for line in lines {
        let trimmed = line.trim_start();
        let is_status_entry = trimmed.starts_with("modified:")
            || trimmed.starts_with("new file:")
            || trimmed.starts_with("deleted:")
            || trimmed.starts_with("renamed:")
            || (line.len() >= 3
                && line.as_bytes()[2] == b' '
                && matches!(line.as_bytes()[0], b'M' | b'A' | b'D' | b'R' | b'?' | b' '));
        if is_status_entry {
            file_count += 1;
            if file_count <= STATUS_MAX_FILES {
                out.push(line.to_string());
            } else {
                skipped += 1;
            }
        } else {
            if skipped > 0 {
                out.push(format!("... ({skipped} more files omitted)"));
                skipped = 0;
                file_count = 0;
            }
            out.push(line.to_string());
        }
    }
    if skipped > 0 {
        out.push(format!("... ({skipped} more files omitted)"));
    }
    out.join("\n")
}

pub fn filter_git_diff(input: &str) -> String {
    let mut out = Vec::new();
    let mut hunk_lines = 0usize;
    let mut hunk_omitted = 0usize;
    for line in input.lines() {
        if line.starts_with("diff --git")
            || line.starts_with("index ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
        {
            if hunk_omitted > 0 {
                out.push(format!("... ({hunk_omitted} diff lines omitted in hunk)"));
                hunk_omitted = 0;
            }
            hunk_lines = 0;
            out.push(line.to_string());
        } else if line.starts_with("@@") {
            if hunk_omitted > 0 {
                out.push(format!("... ({hunk_omitted} diff lines omitted in hunk)"));
                hunk_omitted = 0;
            }
            hunk_lines = 0;
            out.push(line.to_string());
        } else {
            hunk_lines += 1;
            if hunk_lines <= GIT_DIFF_HUNK_MAX_LINES {
                out.push(line.to_string());
            } else {
                hunk_omitted += 1;
            }
        }
    }
    if hunk_omitted > 0 {
        out.push(format!("... ({hunk_omitted} diff lines omitted in hunk)"));
    }
    out.join("\n")
}

pub fn filter_git_log(input: &str) -> String {
    let lines: Vec<&str> = input.lines().collect();
    if lines.len() <= GIT_LOG_MAX_LINES {
        return input.to_string();
    }
    let mut out: Vec<String> = lines
        .iter()
        .take(GIT_LOG_MAX_LINES)
        .map(|l| (*l).to_string())
        .collect();
    out.push(format!(
        "... ({} more git log lines omitted)",
        lines.len() - GIT_LOG_MAX_LINES
    ));
    out.join("\n")
}

pub fn filter_grep_output(input: &str) -> String {
    let mut per_file: BTreeMap<String, usize> = BTreeMap::new();
    let mut omitted_per_file: BTreeMap<String, usize> = BTreeMap::new();
    let mut out = Vec::new();

    for line in input.lines() {
        if let Some((file, rest)) = split_grep_file_prefix(line) {
            let count = per_file.entry(file.to_string()).or_insert(0);
            *count += 1;
            if *count <= GREP_PER_FILE_MAX {
                let compact = if rest.len() > 240 {
                    let prefix: String = rest.chars().take(240).collect();
                    format!("{file}:{prefix}...")
                } else {
                    line.to_string()
                };
                out.push(compact);
            } else {
                *omitted_per_file.entry(file.to_string()).or_insert(0) += 1;
            }
        } else {
            out.push(line.to_string());
        }
    }
    if !omitted_per_file.is_empty() {
        let total_omitted: usize = omitted_per_file.values().sum();
        out.push(format!(
            "... ({total_omitted} additional matches capped across {} file(s); narrow pattern to inspect)",
            omitted_per_file.len()
        ));
    }
    out.join("\n")
}

fn split_grep_file_prefix(line: &str) -> Option<(&str, &str)> {
    // Handle Windows drive prefix like C:\foo\bar.rs:12:text
    let search_start = if line.len() > 2 && line.as_bytes()[1] == b':' {
        2
    } else {
        0
    };
    let rel_colon = line[search_start..].find(':')?;
    let colon_idx = search_start + rel_colon;
    let file = &line[..colon_idx];
    let rest = &line[colon_idx + 1..];
    if file.is_empty() || file.contains(' ') {
        return None;
    }
    Some((file, rest))
}

pub fn filter_tree_or_find(input: &str) -> String {
    let mut out = Vec::new();
    let mut noise_skipped = 0usize;
    for line in input.lines() {
        let lower = line.to_ascii_lowercase();
        let trimmed = lower.trim();
        let is_noise = NOISE_DIRS.iter().any(|dir| {
            trimmed.starts_with(&format!("{dir}/"))
                || trimmed.starts_with(&format!("{dir}\\"))
                || lower.contains(&format!("/{dir}/"))
                || lower.contains(&format!("\\{dir}\\"))
                || lower.ends_with(&format!("/{dir}"))
                || lower.ends_with(&format!("\\{dir}"))
                || trimmed == *dir
        });
        if is_noise {
            noise_skipped += 1;
            continue;
        }
        if out.len() < TREE_MAX_LINES {
            out.push(line.to_string());
        }
    }
    if noise_skipped > 0 {
        out.push(format!(
            "... ({noise_skipped} noise directory entries filtered)"
        ));
    }
    let total_lines = input.lines().count();
    if total_lines > TREE_MAX_LINES {
        out.push(format!(
            "... ({} more entries omitted; pass narrower path/glob)",
            total_lines.saturating_sub(TREE_MAX_LINES)
        ));
    }
    out.join("\n")
}

pub fn filter_build_or_test_log(input: &str) -> String {
    let lines: Vec<&str> = input.lines().collect();
    if lines.len() < 40 {
        return input.to_string();
    }
    let mut kept = Vec::new();
    let mut collapsed_noise = 0usize;
    let tail_start = lines.len().saturating_sub(25);

    for (idx, line) in lines.iter().enumerate() {
        let lower = line.trim().to_ascii_lowercase();
        let is_signal = idx < 10
            || idx >= tail_start
            || lower.contains("error")
            || lower.contains("failed")
            || lower.contains("fail ")
            || lower.contains("panic")
            || lower.contains("warning")
            || lower.contains("assert")
            || lower.contains("test result:")
            || lower.starts_with("-->")
            || lower.starts_with("caused by:");

        let is_chatter = lower.starts_with("compiling ")
            || lower.starts_with("checking ")
            || lower.starts_with("downloading ")
            || lower.starts_with("downloaded ")
            || lower.starts_with("running ")
            || (lower.starts_with("test ") && lower.ends_with("... ok"));

        if is_signal || !is_chatter {
            if collapsed_noise > 0 {
                kept.push(format!(
                    "... ({collapsed_noise} passing/compile lines collapsed)"
                ));
                collapsed_noise = 0;
            }
            kept.push((*line).to_string());
        } else {
            collapsed_noise += 1;
        }
    }
    if collapsed_noise > 0 {
        kept.push(format!(
            "... ({collapsed_noise} passing/compile lines collapsed)"
        ));
    }
    kept.join("\n")
}

pub fn anchor_prune(input: &str, anchors: &[String], prune_threshold_bytes: usize) -> String {
    if input.len() <= prune_threshold_bytes {
        return input.to_string();
    }
    let lines: Vec<&str> = input.lines().collect();
    if lines.len() < SMART_TRUNCATE_MIN_LINES {
        return input.to_string();
    }
    let middle_start = SMART_TRUNCATE_HEAD;
    let middle_end = lines.len().saturating_sub(SMART_TRUNCATE_TAIL);
    if middle_end <= middle_start {
        return input.to_string();
    }

    let mut effective_anchors: Vec<String> = anchors
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| s.len() >= 3)
        .collect();
    for builtin in ["error", "failed", "panic", "warning:", "fatal:"] {
        effective_anchors.push(builtin.to_string());
    }

    let mut out: Vec<String> = lines[..middle_start]
        .iter()
        .map(|l| (*l).to_string())
        .collect();
    let mut skipped = 0usize;
    let mut kept_middle = 0usize;
    for line in &lines[middle_start..middle_end] {
        let lower = line.to_ascii_lowercase();
        let matched = effective_anchors.iter().any(|a| lower.contains(a));
        if matched && kept_middle < 80 {
            if skipped > 0 {
                out.push(format!("... ({skipped} middle lines pruned) ..."));
                skipped = 0;
            }
            out.push((*line).to_string());
            kept_middle += 1;
        } else {
            skipped += 1;
        }
    }
    if skipped > 0 {
        out.push(format!("... ({skipped} middle lines pruned) ..."));
    }
    out.extend(lines[middle_end..].iter().map(|l| (*l).to_string()));
    out.join("\n")
}

pub fn extract_anchors_from_input(tool_name: &str, input: &Value) -> Vec<String> {
    let mut anchors = HashSet::new();
    for key in ["command", "pattern", "query", "file_path", "path", "url"] {
        if let Some(raw) = input.get(key).and_then(Value::as_str) {
            for token in raw.split_whitespace() {
                let clean = token.trim_matches(|c: char| matches!(c, '"' | '\'' | '`'));
                if clean.len() >= 4 && clean.len() <= 64 && !clean.starts_with('-') {
                    anchors.insert(clean.to_ascii_lowercase());
                }
            }
        }
    }
    if tool_name == "bash"
        && let Some(cmd) = input.get("command").and_then(Value::as_str)
    {
        for seg in cmd.split(['/', '\\', ':', '=']) {
            if seg.len() >= 4 && seg.len() <= 48 {
                anchors.insert(seg.to_ascii_lowercase());
            }
        }
    }
    anchors.into_iter().take(24).collect()
}

pub fn compress_tool_output(
    tool_name: &str,
    input: &Value,
    raw: &str,
    prune_threshold_bytes: usize,
) -> CompressionOutcome {
    if raw.len() < MIN_COMPRESS_SIZE {
        return CompressionOutcome {
            text: raw.to_string(),
            filter_used: "none",
            changed: false,
        };
    }

    let stripped = strip_ansi(raw);
    let command_lower = input
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();

    let (filtered, filter_used) = if tool_name == "bash" && command_lower.contains("git status") {
        (filter_git_status(&stripped), "git-status")
    } else if tool_name == "bash" && command_lower.contains("git diff") {
        (filter_git_diff(&stripped), "git-diff")
    } else if tool_name == "bash" && command_lower.contains("git log") {
        (filter_git_log(&stripped), "git-log")
    } else if matches!(tool_name, "grep" | "alphagrep" | "file_grep")
        || (tool_name == "bash"
            && (command_lower.starts_with("rg ") || command_lower.starts_with("grep ")))
    {
        (filter_grep_output(&stripped), "grep")
    } else if matches!(tool_name, "ls" | "glob")
        || (tool_name == "bash"
            && (command_lower.starts_with("ls ")
                || command_lower.starts_with("dir ")
                || command_lower.starts_with("tree ")
                || command_lower.starts_with("find ")))
    {
        (filter_tree_or_find(&stripped), "tree-ls")
    } else if tool_name == "bash"
        && [
            "cargo ", "npm ", "pnpm ", "pytest", "jest", "vitest", "go test", "make ",
        ]
        .iter()
        .any(|p| command_lower.contains(p))
    {
        (filter_build_or_test_log(&stripped), "build-test")
    } else {
        (stripped, "generic")
    };

    let folded = fold_large_blobs(&filtered);
    let deduped = collapse_consecutive_duplicates(&folded);
    let anchors = extract_anchors_from_input(tool_name, input);
    let pruned = anchor_prune(&deduped, &anchors, prune_threshold_bytes);

    let changed = pruned.len() < raw.len();
    if changed {
        CompressionOutcome {
            text: pruned,
            filter_used,
            changed: true,
        }
    } else {
        CompressionOutcome {
            text: raw.to_string(),
            filter_used: "none",
            changed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strip_ansi_removes_sgr_sequences() {
        let input = "\x1b[32mPASS\x1b[0m src/main.rs";
        assert_eq!(strip_ansi(input), "PASS src/main.rs");
    }

    #[test]
    fn build_log_collapses_compiling_and_keeps_errors() {
        let mut lines = Vec::new();
        for i in 0..60 {
            lines.push(format!("   Compiling crate-{i} v0.1.0"));
        }
        lines.push("error[E0308]: mismatched types".to_string());
        lines.push("  --> src/lib.rs:10:5".to_string());
        for i in 0..20 {
            lines.push(format!("test mod::t_{i} ... ok"));
        }
        let raw = lines.join("\n");
        let out = compress_tool_output("bash", &json!({"command": "cargo test"}), &raw, 8192);
        assert!(out.changed);
        assert!(out.text.contains("error[E0308]: mismatched types"));
        assert!(out.text.contains("collapsed"));
        assert!(out.text.len() < raw.len());
    }

    #[test]
    fn tree_filter_removes_noise_dirs() {
        let mut lines = vec!["src/main.rs".to_string()];
        for i in 0..40 {
            lines.push(format!("node_modules/pkg-{i}/index.js"));
        }
        let raw = lines.join("\n");
        let out = filter_tree_or_find(&raw);
        assert!(out.contains("src/main.rs"));
        assert!(!out.contains("node_modules/pkg-10"));
        assert!(out.contains("noise directory entries filtered"));
    }

    #[test]
    fn duplicate_collapser_compacts_repeats() {
        let mut lines = vec!["header".to_string()];
        for _ in 0..20 {
            lines.push("same noisy line".to_string());
        }
        lines.push("footer".to_string());
        let out = collapse_consecutive_duplicates(&lines.join("\n"));
        assert!(out.contains("repeated 19 more times"));
    }
}
