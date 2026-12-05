//! Always-on terse output discipline (Caveman / Ponytail) with context escalation.

use crate::alphacode_base::config::TokenSaverConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OutputStyleLevel {
    Off,
    Lite,
    Full,
    Ultra,
}

impl OutputStyleLevel {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "disabled" | "false" | "0" => Self::Off,
            "full" | "medium" | "standard" => Self::Full,
            "ultra" | "max" | "extreme" => Self::Ultra,
            _ => Self::Lite,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Lite => "lite",
            Self::Full => "full",
            Self::Ultra => "ultra",
        }
    }
}

pub fn resolve_style_level(
    cfg: &TokenSaverConfig,
    estimated_context_tokens: usize,
) -> OutputStyleLevel {
    if !cfg.enabled {
        return OutputStyleLevel::Off;
    }
    if let Ok(env_style) =
        std::env::var("MEGACODE_OUTPUT_STYLE").or_else(|_| std::env::var("NOBLEED_OUTPUT_STYLE"))
    {
        return OutputStyleLevel::parse(&env_style);
    }

    let base = OutputStyleLevel::parse(&cfg.output_style);
    if base == OutputStyleLevel::Off {
        return OutputStyleLevel::Off;
    }

    let env_escalate_off = std::env::var("MEGACODE_OUTPUT_STYLE_ESCALATE")
        .or_else(|_| std::env::var("NOBLEED_OUTPUT_STYLE_ESCALATE"))
        .is_ok_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "off" | "0" | "false"
            )
        });

    if !cfg.output_style_escalate || env_escalate_off {
        return base;
    }

    if estimated_context_tokens >= cfg.escalate_ultra_tokens {
        OutputStyleLevel::Ultra
    } else if estimated_context_tokens >= cfg.escalate_full_tokens {
        base.max(OutputStyleLevel::Full)
    } else {
        base
    }
}

pub fn prompt_directive(level: OutputStyleLevel) -> &'static str {
    match level {
        OutputStyleLevel::Off => "",
        OutputStyleLevel::Lite => {
            "\n\n# Token Saver (Lite)\n\
             - Drop filler, hedging, pleasantries, and tool narration (never say \"I will now...\").\n\
             - Orient once with `project_map`; read large files via `read(mode=\"outline\")` first, then exact `start_line`/`end_line` slices; inspect spilled >16KB outputs via `recall`.\n\
             - Prefer stdlib/existing helpers and smallest working diffs.\n\
             - Auto-clarity: switch to clear full sentences for security warnings, irreversible confirmations, or ambiguous multi-step sequences."
        }
        OutputStyleLevel::Full => {
            "\n\n# Token Saver (Full)\n\
             - Zero fluff, zero filler, zero tool narration. Answer with direct facts, exact symbols, file paths, and concise bullets.\n\
             - Use `project_map`, `read(mode=\"outline\")`, and `recall` instead of broad reads or repeated commands.\n\
             - Minimal diff only. Escalate to clear full sentences only for security warnings or irreversible actions."
        }
        OutputStyleLevel::Ultra => {
            "\n\n# Token Saver (Ultra)\n\
             - Context is heavy: ultra-terse replies only (fragments/bullets, exact paths/symbols/errors, no prose padding).\n\
             - Never re-read unchanged files or dump large outputs; use `read(mode=\"outline\")` + line slices + `recall`.\n\
             - Full sentences ONLY for security warnings or destructive confirmations."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_escalates_with_context_tokens() {
        let cfg = TokenSaverConfig::default();
        assert_eq!(resolve_style_level(&cfg, 1_000), OutputStyleLevel::Lite);
        assert_eq!(resolve_style_level(&cfg, 25_000), OutputStyleLevel::Full);
        assert_eq!(resolve_style_level(&cfg, 70_000), OutputStyleLevel::Ultra);
    }
}
