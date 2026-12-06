//! Cached repository brief (`project_map`) to orient once instead of running `ls`/`tree`/`find` chains.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(120);
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "__pycache__",
    ".next",
    "dist",
    "build",
    ".cache",
    ".venv",
    "venv",
    "coverage",
    ".idea",
    ".vscode",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectMapLevel {
    Lite,
    Standard,
    Full,
}

impl ProjectMapLevel {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw
            .unwrap_or("standard")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "lite" | "compact" | "brief" => Self::Lite,
            "full" | "deep" => Self::Full,
            _ => Self::Standard,
        }
    }

    fn max_depth(self) -> usize {
        match self {
            Self::Lite => 2,
            Self::Standard => 3,
            Self::Full => 4,
        }
    }

    fn max_entries(self) -> usize {
        match self {
            Self::Lite => 45,
            Self::Standard => 110,
            Self::Full => 220,
        }
    }
}

#[derive(Clone)]
struct CachedMap {
    generated_at: Instant,
    text: String,
}

static MAP_CACHE: LazyLock<Mutex<HashMap<(PathBuf, ProjectMapLevel), CachedMap>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn generate_project_map(dir: &Path, level: ProjectMapLevel, refresh: bool) -> String {
    let canonical = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let key = (canonical.clone(), level);

    if !refresh {
        let guard = MAP_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cached) = guard.get(&key)
            && cached.generated_at.elapsed() < CACHE_TTL
        {
            return cached.text.clone();
        }
    }

    let rendered = build_map_uncached(&canonical, level);
    let mut guard = MAP_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.len() >= 32 {
        guard.clear();
    }
    guard.insert(
        key,
        CachedMap {
            generated_at: Instant::now(),
            text: rendered.clone(),
        },
    );
    rendered
}

fn build_map_uncached(root: &Path, level: ProjectMapLevel) -> String {
    let mut stacks = Vec::new();
    let mut commands = Vec::new();
    let mut entry_files = Vec::new();

    if root.join("Cargo.toml").is_file() {
        stacks.push("Rust (Cargo)");
        commands.push("cargo check / cargo test");
    }
    if root.join("package.json").is_file() {
        stacks.push("Node.js / JS / TS");
        commands.push("npm test / npm run build");
    }
    if root.join("pyproject.toml").is_file() || root.join("requirements.txt").is_file() {
        stacks.push("Python");
        commands.push("pytest");
    }
    if root.join("go.mod").is_file() {
        stacks.push("Go");
        commands.push("go test ./...");
    }

    for candidate in [
        "Cargo.toml",
        "package.json",
        "pyproject.toml",
        "go.mod",
        "Makefile",
        "README.md",
        "AGENTS.md",
        "src/lib.rs",
        "src/main.rs",
        "src/index.ts",
    ] {
        if root.join(candidate).is_file() {
            entry_files.push(candidate);
        }
    }

    let mut tree_lines = Vec::new();
    collect_tree(
        root,
        root,
        0,
        level.max_depth(),
        level.max_entries(),
        &mut tree_lines,
    );

    let mut out = format!("# Project Map ({})\n", root.display());
    if !stacks.is_empty() {
        out.push_str(&format!("Stack: {}\n", stacks.join(", ")));
    }
    if !commands.is_empty() {
        out.push_str(&format!("Commands: {}\n", commands.join(" | ")));
    }
    if !entry_files.is_empty() {
        out.push_str(&format!("Key files: {}\n", entry_files.join(", ")));
    }
    out.push_str("Tree:\n");
    if tree_lines.is_empty() {
        out.push_str("(empty directory)");
    } else {
        out.push_str(&tree_lines.join("\n"));
    }
    out
}

fn collect_tree(
    root: &Path,
    dir: &Path,
    depth: usize,
    max_depth: usize,
    max_entries: usize,
    out: &mut Vec<String>,
) {
    if depth >= max_depth || out.len() >= max_entries {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<(bool, String, PathBuf)> = read_dir
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if SKIP_DIRS.contains(&name.as_str()) {
                return None;
            }
            let is_dir = e.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
            Some((!is_dir, name, e.path()))
        })
        .collect();
    children.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let indent = "  ".repeat(depth);
    let mut omitted = 0usize;
    for (is_file, name, path) in children {
        if out.len() >= max_entries {
            omitted += 1;
            continue;
        }
        if is_file {
            out.push(format!("{indent}{name}"));
        } else {
            out.push(format!("{indent}{name}/"));
            collect_tree(root, &path, depth + 1, max_depth, max_entries, out);
        }
    }
    if omitted > 0 {
        let rel = dir.strip_prefix(root).unwrap_or(dir);
        out.push(format!(
            "{indent}... (+{omitted} more in {})",
            if rel.as_os_str().is_empty() {
                "."
            } else {
                rel.to_str().unwrap_or(".")
            }
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_compact_map_skipping_noise() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(temp.path().join("Cargo.toml"), "[package]\nname=\"x\"\n").expect("write");
        std::fs::create_dir_all(temp.path().join("src")).expect("mkdir");
        std::fs::write(temp.path().join("src/main.rs"), "fn main() {}\n").expect("write");
        std::fs::create_dir_all(temp.path().join("target/debug")).expect("mkdir");
        std::fs::write(temp.path().join("target/debug/x"), "bin").expect("write");

        let map = generate_project_map(temp.path(), ProjectMapLevel::Lite, true);
        assert!(map.contains("Rust (Cargo)"));
        assert!(map.contains("src/"));
        assert!(!map.contains("target/"));
    }
}
