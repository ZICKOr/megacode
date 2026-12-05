//! Built-in always-on NoBleed Token Saver for MegaCode.
//!
//! Combines native Rust RTK output compression, >16KB automatic disk spill +
//! `recall`, structural file `outline` mode, per-session repeat-read
//! deduplication, cached `project_map`, terse output discipline with context
//! escalation, and live token-savings telemetry.

pub mod outline;
pub mod project_map;
pub mod read_cache;
pub mod rtk;
pub mod spill;
pub mod style;
pub mod telemetry;

pub fn is_enabled() -> bool {
    if let Ok(val) =
        std::env::var("MEGACODE_TOKEN_SAVER").or_else(|_| std::env::var("NOBLEED_HOOKS"))
        && matches!(
            val.trim().to_ascii_lowercase().as_str(),
            "off" | "0" | "false" | "no"
        )
    {
        return false;
    }
    crate::config::config().token_saver.enabled
}
