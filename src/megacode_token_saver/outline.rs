//! Structural file outline extractor for surgical reads (~90% smaller than full reads).

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lang {
    Rust,
    TypeScriptJs,
    Python,
    Go,
    CStyle,
    Markdown,
    Config,
    Generic,
}

fn detect_lang(path: &Path) -> Lang {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "rs" => Lang::Rust,
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => Lang::TypeScriptJs,
        "py" | "pyi" => Lang::Python,
        "go" => Lang::Go,
        "c" | "h" | "cc" | "cpp" | "hpp" | "java" | "cs" | "kt" | "swift" => Lang::CStyle,
        "md" | "markdown" | "mdx" => Lang::Markdown,
        "toml" | "yaml" | "yml" | "json" => Lang::Config,
        _ => Lang::Generic,
    }
}

fn is_outline_line(lang: Lang, line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    match lang {
        Lang::Rust => {
            let s = trimmed
                .strip_prefix("pub(crate) ")
                .or_else(|| trimmed.strip_prefix("pub(super) "))
                .or_else(|| trimmed.strip_prefix("pub "))
                .unwrap_or(trimmed);
            let s = s.strip_prefix("async ").unwrap_or(s);
            let s = s.strip_prefix("unsafe ").unwrap_or(s);
            s.starts_with("fn ")
                || s.starts_with("struct ")
                || s.starts_with("enum ")
                || s.starts_with("trait ")
                || s.starts_with("impl ")
                || s.starts_with("impl<")
                || s.starts_with("mod ")
                || s.starts_with("type ")
                || s.starts_with("const ")
                || s.starts_with("static ")
                || s.starts_with("macro_rules!")
        }
        Lang::TypeScriptJs => {
            let s = trimmed
                .strip_prefix("export default ")
                .or_else(|| trimmed.strip_prefix("export "))
                .unwrap_or(trimmed);
            let s = s.strip_prefix("async ").unwrap_or(s);
            s.starts_with("function ")
                || s.starts_with("class ")
                || s.starts_with("interface ")
                || s.starts_with("type ")
                || s.starts_with("enum ")
                || ((s.starts_with("const ") || s.starts_with("let "))
                    && (s.contains("=>") || s.contains("function(")))
        }
        Lang::Python => {
            !line.starts_with(' ')
                && !line.starts_with('\t')
                && (trimmed.starts_with("def ")
                    || trimmed.starts_with("async def ")
                    || trimmed.starts_with("class "))
                || (line.starts_with("    ")
                    && !line.starts_with("        ")
                    && (trimmed.starts_with("def ") || trimmed.starts_with("async def ")))
        }
        Lang::Go => {
            trimmed.starts_with("func ")
                || trimmed.starts_with("type ")
                || trimmed.starts_with("const ")
                || trimmed.starts_with("var ")
        }
        Lang::CStyle => {
            !line.starts_with("        ")
                && (trimmed.starts_with("class ")
                    || trimmed.starts_with("struct ")
                    || trimmed.starts_with("enum ")
                    || trimmed.starts_with("interface ")
                    || trimmed.starts_with("namespace ")
                    || (trimmed.contains('(')
                        && (trimmed.ends_with('{') || trimmed.ends_with(')'))
                        && !trimmed.starts_with("if ")
                        && !trimmed.starts_with("for ")
                        && !trimmed.starts_with("while ")
                        && !trimmed.starts_with("switch ")))
        }
        Lang::Markdown => trimmed.starts_with('#'),
        Lang::Config => {
            let indent = line.len().saturating_sub(line.trim_start().len());
            trimmed.starts_with('[')
                || (indent <= 2
                    && !trimmed.starts_with('#')
                    && !trimmed.starts_with("//")
                    && (trimmed.contains(':') || trimmed.contains('=')))
        }
        Lang::Generic => {
            let indent = line.len().saturating_sub(line.trim_start().len());
            indent == 0
                && trimmed.len() >= 3
                && !trimmed.starts_with("//")
                && !trimmed.starts_with('#')
        }
    }
}

pub fn extract_outline(path: &Path, display_path: &str, content: &str) -> String {
    let lang = detect_lang(path);
    let lines: Vec<&str> = content.lines().collect();
    let total_lines = lines.len();
    let mut symbols = Vec::new();
    const MAX_OUTLINE_SYMBOLS: usize = 250;

    for (idx, line) in lines.iter().enumerate() {
        if is_outline_line(lang, line) {
            let trimmed = line.trim_end();
            let preview = if trimmed.len() > 120 {
                let prefix: String = trimmed.chars().take(120).collect();
                format!("{prefix}...")
            } else {
                trimmed.to_string()
            };
            symbols.push(format!("L{:<5} {}", idx + 1, preview));
            if symbols.len() >= MAX_OUTLINE_SYMBOLS {
                break;
            }
        }
    }

    if symbols.is_empty() {
        let head: Vec<String> = lines
            .iter()
            .take(40)
            .enumerate()
            .map(|(idx, line)| format!("L{:<5} {}", idx + 1, line))
            .collect();
        return format!(
            "Outline of {display_path} ({total_lines} lines; no declarations matched, showing first {} lines):\n{}",
            head.len(),
            head.join("\n")
        );
    }

    format!(
        "Outline of {display_path} ({total_lines} lines, {} symbols — use `read` with `start_line`/`end_line` to inspect bodies):\n{}",
        symbols.len(),
        symbols.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_rust_symbols_with_line_numbers() {
        let src = "use std::io;\n\npub struct Foo {\n    a: i32,\n}\n\nimpl Foo {\n    pub async fn bar(&self) -> usize {\n        42\n    }\n}\n";
        let out = extract_outline(Path::new("foo.rs"), "src/foo.rs", src);
        assert!(out.contains("L3"));
        assert!(out.contains("pub struct Foo"));
        assert!(out.contains("L8"));
        assert!(out.contains("pub async fn bar"));
        assert!(!out.contains("42"));
    }

    #[test]
    fn extracts_markdown_headings() {
        let md = "# Title\ntext\n## Section\nmore text\n";
        let out = extract_outline(Path::new("README.md"), "README.md", md);
        assert!(out.contains("L1"));
        assert!(out.contains("# Title"));
        assert!(out.contains("## Section"));
        assert!(!out.contains("more text"));
    }
}
