//! Reasoning-line markdown formatting.
//!
//! Pure string helpers shared by the server/streaming path and the TUI renderer
//! so the wrapping/escaping rules stay in lockstep with the renderer that
//! consumes them. These live in `megacode-render-core` (a backend-neutral, pure
//! crate) rather than in `megacode-tui-markdown` so the foundation/streaming layer
//! can format reasoning lines without depending on any `megacode-tui-*` crate.

/// Invisible separator placed just inside both ends of an emphasis run so the
/// flanking `*` are always adjacent to non-whitespace (see
/// [`reasoning_line_markup`]).
pub const REASONING_SENTINEL: &str = "\u{2063}";

/// Escape the characters that would otherwise be interpreted as inline markdown
/// inside a reasoning line, so the body renders literally inside the dim/italic
/// emphasis run.
fn push_escaped(out: &mut String, line: &str) {
    for ch in line.chars() {
        match ch {
            '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '&' | '~' | '|' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
}

/// Wrap a completed reasoning line as dim+italic markdown.
///
/// Empty lines become a bare newline (no empty emphasis run). The result always
/// ends in a CommonMark hard break (`"  \n"`).
///
/// The trailing two spaces are a CommonMark *hard break*: without them,
/// consecutive reasoning lines (each terminated by a single `\n`) collapse into
/// one paragraph where the line breaks render as spaces, so multi-line thinking
/// shows up as a single run-on line. The hard break keeps each reasoning line on
/// its own visual row, matching the model's line structure.
///
/// The sentinel must wrap both ends because CommonMark's emphasis flanking rules
/// require the opening `*` to not be followed by whitespace and the closing `*`
/// to not be preceded by whitespace. A reasoning line that starts or ends with
/// whitespace (or is whitespace-only) would otherwise leave the asterisks as
/// literal text and break the dim/italic styling. The zero-width sentinels
/// guarantee both asterisks are flanked by non-whitespace regardless of the body.
pub fn reasoning_line_markup(line: &str) -> String {
    if line.is_empty() {
        "\n".to_string()
    } else {
        let mut out = reasoning_partial_markup(line);
        out.push_str("  \n");
        out
    }
}

/// Wrap the in-progress (not yet newline-terminated) reasoning line as dim+italic
/// markdown, identical to [`reasoning_line_markup`] but *without* the trailing
/// newline so it renders as the live tail of the streaming buffer.
pub fn reasoning_partial_markup(line: &str) -> String {
    if line.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(line.len() + 12);
    out.push('*');
    out.push_str(REASONING_SENTINEL);
    push_escaped(&mut out, line);
    out.push_str(REASONING_SENTINEL);
    out.push('*');
    out
}

/// Extend a live single-line run by replacing only its closing delimiter.
/// A stale offset (e.g. after a snapshot) must fall back to rebuilding the line.
pub(crate) fn extend_reasoning_partial(out: &mut String, len: usize, delta: &str) -> Option<usize> {
    let start = out.len().checked_sub(len)?;
    let tail = out.get(start..)?;
    let body = tail.strip_prefix('*')?.strip_prefix(REASONING_SENTINEL)?;
    body.strip_suffix('*')?.strip_suffix(REASONING_SENTINEL)?;
    out.truncate(out.len() - REASONING_SENTINEL.len() - 1);
    push_escaped(out, delta);
    out.push_str(REASONING_SENTINEL);
    out.push('*');
    Some(out.len() - start)
}

/// One-line collapsed reasoning summary markup (e.g. `▸ thought (3 lines)`),
/// styled dim+italic like the live reasoning lines. Used to fold a persisted
/// reasoning block down to a single trace line when the transcript is
/// re-rendered from history in `current` reasoning-display mode (so reloaded /
/// resumed sessions match the live collapse instead of replaying every line).
///
/// Lives here (a backend-neutral, pure crate) rather than in `megacode-tui-markdown`
/// so the foundation/streaming layer can format the summary without depending on
/// any `megacode-tui-*` crate. Re-exported from `megacode-tui-markdown` for the
/// existing `crate::megacode_tui_markdown::reasoning_summary_line_markup` path.
pub fn reasoning_summary_line_markup(line_count: usize) -> String {
    let label = match line_count {
        0 | 1 => "▸ thought".to_string(),
        n => format!("▸ thought ({} lines)", n),
    };
    reasoning_line_markup(&label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_reasoning_preserves_prefix_and_rejects_stale_offsets() {
        let mut out = "answer\n\n".to_string();
        let mut source = String::from("界");
        let mut len = reasoning_partial_markup(&source).len();
        out.push_str(&reasoning_partial_markup(&source));
        for delta in ["**", " ", "[a]_", "\\", "`x`", "🦀", " $ | "] {
            len = extend_reasoning_partial(&mut out, len, delta).unwrap();
            source.push_str(delta);
            let expected = reasoning_partial_markup(&source);
            assert_eq!(out, format!("answer\n\n{expected}"));
            assert_eq!(len, expected.len());
        }
        let mut snapshot = String::from("🥭");
        assert_eq!(extend_reasoning_partial(&mut snapshot, len, "a"), None);
        assert_eq!(extend_reasoning_partial(&mut snapshot, 2, "a"), None);
        assert_eq!(snapshot, "🥭");
    }

    #[test]
    #[ignore = "explicit markup microbenchmark; run in release mode"]
    fn benchmark_reasoning_partial() {
        use std::{hint::black_box, time::Instant};
        let delta = "test*界";
        let mut source = String::from(delta);
        let start = Instant::now();
        for _ in 0..4096 {
            source.push_str(delta);
            black_box(reasoning_partial_markup(&source));
        }
        let rebuild = start.elapsed();
        let mut out = reasoning_partial_markup(delta);
        let mut len = out.len();
        let start = Instant::now();
        for _ in 0..4096 {
            len = extend_reasoning_partial(&mut out, len, black_box(delta)).unwrap();
        }
        let incremental = start.elapsed();
        assert_eq!(out, reasoning_partial_markup(&source));
        eprintln!("4096 deltas: rebuild={rebuild:?}, incremental={incremental:?}");
    }
}
