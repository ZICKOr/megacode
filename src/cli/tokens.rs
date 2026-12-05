//! `megacode tokens` CLI commands: token-saver telemetry, output style level, and reset.

use anyhow::{Result, bail};
use clap::Subcommand;

use crate::alphacode_token_saver::telemetry::{format_detailed_report, reset};
use crate::config::Config;

#[derive(Subcommand, Debug)]
pub enum TokensCommand {
    /// Show detailed Token Saver savings breakdown and configuration
    Status,
    /// Set default terse output discipline (`off`, `lite`, `full`, `ultra`)
    Style {
        /// Output style level
        level: String,
    },
    /// Reset in-memory session token-savings counters
    Reset,
}

pub(crate) fn parse_style_level(raw: &str) -> Result<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "none" | "disabled" => Ok("off"),
        "lite" => Ok("lite"),
        "full" | "medium" | "standard" => Ok("full"),
        "ultra" | "max" | "extreme" => Ok("ultra"),
        _ => bail!("Invalid style '{raw}'. Valid options: off, lite, full, ultra"),
    }
}

pub(crate) fn run_tokens_command(action: Option<TokensCommand>) -> Result<()> {
    match action {
        None | Some(TokensCommand::Status) => {
            println!("{}", format_detailed_report());
        }
        Some(TokensCommand::Style { level }) => {
            let normalized = parse_style_level(&level)?;
            Config::mutate_config(|cfg| {
                cfg.token_saver.output_style = normalized.to_string();
            })?;
            println!("Token Saver output style set to '{normalized}'.");
        }
        Some(TokensCommand::Reset) => {
            reset();
            println!("Token Saver telemetry counters reset.");
        }
    }
    Ok(())
}
