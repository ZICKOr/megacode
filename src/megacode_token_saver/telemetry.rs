//! Token savings telemetry ledger for MegaCode's built-in NoBleed Token Saver.

use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenSavingsSnapshot {
    pub raw_chars: u64,
    pub compressed_chars: u64,
    pub rtk_saved_tokens: u64,
    pub spill_saved_tokens: u64,
    pub outline_saved_tokens: u64,
    pub dedup_saved_tokens: u64,
    pub schema_saved_tokens: u64,
    pub compressions_count: u64,
    pub spills_count: u64,
    pub outline_hits: u64,
    pub dedup_hits: u64,
}

impl TokenSavingsSnapshot {
    pub fn total_saved_tokens(&self) -> u64 {
        self.rtk_saved_tokens
            .saturating_add(self.spill_saved_tokens)
            .saturating_add(self.outline_saved_tokens)
            .saturating_add(self.dedup_saved_tokens)
            .saturating_add(self.schema_saved_tokens)
    }
}

struct AtomicLedger {
    raw_chars: AtomicU64,
    compressed_chars: AtomicU64,
    rtk_saved_tokens: AtomicU64,
    spill_saved_tokens: AtomicU64,
    outline_saved_tokens: AtomicU64,
    dedup_saved_tokens: AtomicU64,
    schema_saved_tokens: AtomicU64,
    compressions_count: AtomicU64,
    spills_count: AtomicU64,
    outline_hits: AtomicU64,
    dedup_hits: AtomicU64,
}

impl AtomicLedger {
    const fn new() -> Self {
        Self {
            raw_chars: AtomicU64::new(0),
            compressed_chars: AtomicU64::new(0),
            rtk_saved_tokens: AtomicU64::new(0),
            spill_saved_tokens: AtomicU64::new(0),
            outline_saved_tokens: AtomicU64::new(0),
            dedup_saved_tokens: AtomicU64::new(0),
            schema_saved_tokens: AtomicU64::new(0),
            compressions_count: AtomicU64::new(0),
            spills_count: AtomicU64::new(0),
            outline_hits: AtomicU64::new(0),
            dedup_hits: AtomicU64::new(0),
        }
    }
}

static LEDGER: AtomicLedger = AtomicLedger::new();

pub fn estimate_tokens(chars: usize) -> u64 {
    (chars as u64).div_ceil(4)
}

pub fn record_rtk_savings(raw_chars: usize, compressed_chars: usize) {
    if compressed_chars >= raw_chars {
        return;
    }
    let saved_tokens = estimate_tokens(raw_chars.saturating_sub(compressed_chars));
    LEDGER
        .raw_chars
        .fetch_add(raw_chars as u64, Ordering::Relaxed);
    LEDGER
        .compressed_chars
        .fetch_add(compressed_chars as u64, Ordering::Relaxed);
    LEDGER
        .rtk_saved_tokens
        .fetch_add(saved_tokens, Ordering::Relaxed);
    LEDGER.compressions_count.fetch_add(1, Ordering::Relaxed);
}

pub fn record_spill_savings(raw_chars: usize, preview_chars: usize) {
    if preview_chars >= raw_chars {
        return;
    }
    let saved_tokens = estimate_tokens(raw_chars.saturating_sub(preview_chars));
    LEDGER
        .raw_chars
        .fetch_add(raw_chars as u64, Ordering::Relaxed);
    LEDGER
        .compressed_chars
        .fetch_add(preview_chars as u64, Ordering::Relaxed);
    LEDGER
        .spill_saved_tokens
        .fetch_add(saved_tokens, Ordering::Relaxed);
    LEDGER.spills_count.fetch_add(1, Ordering::Relaxed);
}

pub fn record_outline_savings(full_chars: usize, outline_chars: usize) {
    if outline_chars >= full_chars {
        return;
    }
    let saved_tokens = estimate_tokens(full_chars.saturating_sub(outline_chars));
    LEDGER
        .raw_chars
        .fetch_add(full_chars as u64, Ordering::Relaxed);
    LEDGER
        .compressed_chars
        .fetch_add(outline_chars as u64, Ordering::Relaxed);
    LEDGER
        .outline_saved_tokens
        .fetch_add(saved_tokens, Ordering::Relaxed);
    LEDGER.outline_hits.fetch_add(1, Ordering::Relaxed);
}

pub fn record_dedup_savings(full_chars: usize, stub_chars: usize) {
    if stub_chars >= full_chars {
        return;
    }
    let saved_tokens = estimate_tokens(full_chars.saturating_sub(stub_chars));
    LEDGER
        .raw_chars
        .fetch_add(full_chars as u64, Ordering::Relaxed);
    LEDGER
        .compressed_chars
        .fetch_add(stub_chars as u64, Ordering::Relaxed);
    LEDGER
        .dedup_saved_tokens
        .fetch_add(saved_tokens, Ordering::Relaxed);
    LEDGER.dedup_hits.fetch_add(1, Ordering::Relaxed);
}

pub fn record_schema_savings(saved_chars: usize) {
    if saved_chars == 0 {
        return;
    }
    let saved_tokens = estimate_tokens(saved_chars);
    LEDGER
        .schema_saved_tokens
        .fetch_add(saved_tokens, Ordering::Relaxed);
}

pub fn snapshot() -> TokenSavingsSnapshot {
    TokenSavingsSnapshot {
        raw_chars: LEDGER.raw_chars.load(Ordering::Relaxed),
        compressed_chars: LEDGER.compressed_chars.load(Ordering::Relaxed),
        rtk_saved_tokens: LEDGER.rtk_saved_tokens.load(Ordering::Relaxed),
        spill_saved_tokens: LEDGER.spill_saved_tokens.load(Ordering::Relaxed),
        outline_saved_tokens: LEDGER.outline_saved_tokens.load(Ordering::Relaxed),
        dedup_saved_tokens: LEDGER.dedup_saved_tokens.load(Ordering::Relaxed),
        schema_saved_tokens: LEDGER.schema_saved_tokens.load(Ordering::Relaxed),
        compressions_count: LEDGER.compressions_count.load(Ordering::Relaxed),
        spills_count: LEDGER.spills_count.load(Ordering::Relaxed),
        outline_hits: LEDGER.outline_hits.load(Ordering::Relaxed),
        dedup_hits: LEDGER.dedup_hits.load(Ordering::Relaxed),
    }
}

pub fn reset() {
    LEDGER.raw_chars.store(0, Ordering::Relaxed);
    LEDGER.compressed_chars.store(0, Ordering::Relaxed);
    LEDGER.rtk_saved_tokens.store(0, Ordering::Relaxed);
    LEDGER.spill_saved_tokens.store(0, Ordering::Relaxed);
    LEDGER.outline_saved_tokens.store(0, Ordering::Relaxed);
    LEDGER.dedup_saved_tokens.store(0, Ordering::Relaxed);
    LEDGER.schema_saved_tokens.store(0, Ordering::Relaxed);
    LEDGER.compressions_count.store(0, Ordering::Relaxed);
    LEDGER.spills_count.store(0, Ordering::Relaxed);
    LEDGER.outline_hits.store(0, Ordering::Relaxed);
    LEDGER.dedup_hits.store(0, Ordering::Relaxed);
}

pub fn format_compact_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

/// Compact badge for the TUI status strip (empty when nothing saved yet).
pub fn format_hud_badge() -> String {
    let total = snapshot().total_saved_tokens();
    if total == 0 {
        return String::new();
    }
    format!("saved={} tok", format_compact_tokens(total))
}

pub fn format_detailed_report() -> String {
    let snap = snapshot();
    let total = snap.total_saved_tokens();
    let cfg = &crate::config::config().token_saver;
    format!(
        "MegaCode Token Saver (NoBleed Engine)\n\
         - Status: {} | RTK: {} | Dedup: {} | Auto-Map: {} | Compact Schemas: {}\n\
         - Output Style: {} (escalate={})\n\
         - Thresholds: prune={}B, spill={}B\n\
         - Total Estimated Savings: {} tokens\n\
           • RTK compression:  {} tok ({} ops)\n\
           • Disk spills:      {} tok ({} spills)\n\
           • File outlines:    {} tok ({} reads)\n\
           • Repeat-read dedup:{} tok ({} hits)\n\
           • Schema trimming:  {} tok",
        if cfg.enabled { "enabled" } else { "disabled" },
        if cfg.rtk_compression { "on" } else { "off" },
        if cfg.read_dedup { "on" } else { "off" },
        if cfg.auto_project_map { "on" } else { "off" },
        if cfg.compact_tool_schemas {
            "on"
        } else {
            "off"
        },
        cfg.output_style,
        if cfg.output_style_escalate {
            "on"
        } else {
            "off"
        },
        cfg.prune_threshold_bytes,
        cfg.spill_threshold_bytes,
        format_compact_tokens(total),
        format_compact_tokens(snap.rtk_saved_tokens),
        snap.compressions_count,
        format_compact_tokens(snap.spill_saved_tokens),
        snap.spills_count,
        format_compact_tokens(snap.outline_saved_tokens),
        snap.outline_hits,
        format_compact_tokens(snap.dedup_saved_tokens),
        snap.dedup_hits,
        format_compact_tokens(snap.schema_saved_tokens),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_badge_formats_and_resets() {
        reset();
        assert_eq!(format_hud_badge(), "");
        record_rtk_savings(10_000, 2_000);
        assert_eq!(snapshot().rtk_saved_tokens, 2_000);
        assert_eq!(format_hud_badge(), "saved=2.0k tok");
        reset();
        assert_eq!(snapshot().total_saved_tokens(), 0);
    }
}
