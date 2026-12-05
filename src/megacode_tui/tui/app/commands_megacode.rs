//! `/free`, `/tokens`, and `/github` TUI local slash commands for MegaCode.
//!
//! Keep all operations non-blocking on the TUI render thread (live network
//! probes belong in `megacode free doctor` on the CLI).

use super::{App, DisplayMessage};
use std::path::Path;

use crate::alphacode_base::auth::github as github_auth;
use crate::alphacode_config_types::FreeRoutingStrategy;
use crate::alphacode_provider_core::free_import::import_keys_file;
use crate::alphacode_provider_core::free_router::format_status_report;
use crate::alphacode_provider_metadata::{free_tier_provider_by_id, free_tier_providers};
use crate::alphacode_token_saver::{spill, telemetry};
use crate::config::Config;

const FREE_USAGE: &str = "Usage:\n  \
    /free                          Show free-tier providers & router status\n  \
    /free status                   Show free-tier providers & router status\n  \
    /free use <provider|auto> [model] Switch active/default provider to a free provider\n  \
    /free import <path> [--dry-run] Import a FreeLLMAPI JSON key export\n  \
    /free strategy <mode>          Set strategy (balanced|fastest|smartest|most-reliable|custom)\n  \
    /free chain <id1> <id2> ...    Set custom ordered failover chain\n  \
    /free setup [provider]         Show provider signup/key URLs & free models\n\n\
    Tip: Run `megacode free scan` to test all providers & lock in working free models (or `megacode free doctor` to probe `/models`).";

const TOKENS_USAGE: &str = "Usage:\n  \
    /tokens                        Show Token Saver breakdown & savings\n  \
    /tokens status                 Show Token Saver breakdown & savings\n  \
    /tokens style <level>          Set terse output style (off|lite|full|ultra)\n  \
    /tokens spills                 List spilled (>16KB) outputs for this session\n  \
    /tokens reset                  Reset session token-savings counters";

const GITHUB_USAGE: &str = "Usage:\n  \
    /github                        Show GitHub sign-in & git auto-auth status\n  \
    /github status                 Show GitHub sign-in & git auto-auth status\n  \
    /github logout                 Clear saved GitHub credentials\n\n  \
    Interactive / repository actions (run in shell):\n    \
    megacode github login          Sign in via OAuth device flow (or --token <PAT>)\n    \
    megacode github repos [query]  List accessible repositories\n    \
    megacode github clone <repo>   Clone repo using MegaCode GitHub auth\n    \
    megacode github create <name>  Create GitHub repo & push current checkout\n    \
    megacode github pr             Push current branch & open a Pull Request";

fn is_exact_command<'a>(trimmed: &'a str, cmd: &str) -> Option<&'a str> {
    let rest = trimmed.strip_prefix(cmd)?;
    if rest.is_empty() {
        Some("")
    } else if rest.chars().next().is_some_and(char::is_whitespace) {
        Some(rest.trim())
    } else {
        None
    }
}

fn parse_import_args(raw: &str) -> Option<(String, bool)> {
    let mut s = raw.trim();
    let mut dry_run = false;

    if let Some(without) = s.strip_suffix("--dry-run") {
        let before = without.trim_end();
        if before.is_empty() || before != without {
            dry_run = true;
            s = before;
        }
    }
    if let Some(after) = s.strip_prefix("--dry-run")
        && (after.is_empty() || after.chars().next().is_some_and(char::is_whitespace))
    {
        dry_run = true;
        s = after.trim_start();
    }

    let cleaned = s
        .trim()
        .trim_matches(|ch| ch == '"' || ch == '\'')
        .trim()
        .to_string();
    if cleaned.is_empty() {
        None
    } else {
        Some((cleaned, dry_run))
    }
}

pub(super) fn handle_free_command(app: &mut App, trimmed: &str) -> bool {
    let Some(arg) = is_exact_command(trimmed, "/free") else {
        return false;
    };

    if arg.is_empty() || arg.eq_ignore_ascii_case("status") {
        let cfg = Config::load();
        let mut msg =
            format_status_report(cfg.free_router.strategy, &cfg.free_router.custom_chain, &[]);
        msg.push_str("\n\nTip: Run `megacode free doctor` to probe live API & local endpoints.");
        app.push_display_message(DisplayMessage::system(msg));
        return true;
    }

    if let Some(rest) = arg.strip_prefix("import")
        && (rest.is_empty() || rest.chars().next().is_some_and(char::is_whitespace))
    {
        let Some((path_str, dry_run)) = parse_import_args(rest) else {
            app.push_display_message(DisplayMessage::system(FREE_USAGE.to_string()));
            return true;
        };
        match import_keys_file(Path::new(&path_str), dry_run) {
            Ok(report) => app.push_display_message(DisplayMessage::system(report.format_summary())),
            Err(err) => app.push_display_message(DisplayMessage::error(format!(
                "Failed to import keys from '{path_str}': {err}"
            ))),
        }
        return true;
    }

    if let Some(rest) = arg.strip_prefix("strategy")
        && (rest.is_empty() || rest.chars().next().is_some_and(char::is_whitespace))
    {
        let mode = rest.trim();
        let Some(parsed) = FreeRoutingStrategy::parse(mode) else {
            app.push_display_message(DisplayMessage::error(format!(
                "Invalid strategy '{mode}'. Valid: balanced, fastest, smartest, most-reliable, custom"
            )));
            return true;
        };
        match Config::mutate_config(|cfg| {
            cfg.free_router.strategy = parsed;
        }) {
            Ok(()) => app.push_display_message(DisplayMessage::system(format!(
                "Free router strategy set to '{}'.",
                parsed.as_str()
            ))),
            Err(err) => app.push_display_message(DisplayMessage::error(format!(
                "Failed to save strategy: {err}"
            ))),
        }
        return true;
    }

    if let Some(rest) = arg.strip_prefix("chain")
        && (rest.is_empty() || rest.chars().next().is_some_and(char::is_whitespace))
    {
        let cleaned: Vec<String> = rest
            .split_whitespace()
            .map(|s| s.trim_matches(',').to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        match Config::mutate_config(|cfg| {
            cfg.free_router.custom_chain = cleaned.clone();
            if !cfg.free_router.custom_chain.is_empty() {
                cfg.free_router.strategy = FreeRoutingStrategy::Custom;
            }
        }) {
            Ok(()) => {
                if cleaned.is_empty() {
                    app.push_display_message(DisplayMessage::system(
                        "Cleared custom free-provider failover chain.".to_string(),
                    ));
                } else {
                    app.push_display_message(DisplayMessage::system(format!(
                        "Custom failover chain set (strategy=custom): {}",
                        cleaned.join(" -> ")
                    )));
                }
            }
            Err(err) => app.push_display_message(DisplayMessage::error(format!(
                "Failed to save chain: {err}"
            ))),
        }
        return true;
    }

    if let Some(rest) = arg.strip_prefix("setup")
        && (rest.is_empty() || rest.chars().next().is_some_and(char::is_whitespace))
    {
        let target = rest.trim();
        if target.is_empty() {
            let mut lines = vec!["Curated Free-Tier Providers:".to_string()];
            for info in free_tier_providers() {
                let auth = if info.keyless {
                    "keyless/local"
                } else {
                    info.api_key_env
                };
                let url = if !info.key_url.is_empty() {
                    info.key_url
                } else {
                    info.signup_url
                };
                lines.push(format!(
                    "  • {:<15} {:<22} [{}] {}",
                    info.provider_id, info.display_name, auth, url
                ));
            }
            lines.push(
                "\nRun `/free setup <provider>` or `megacode free setup <provider> --key <KEY>`."
                    .to_string(),
            );
            app.push_display_message(DisplayMessage::system(lines.join("\n")));
        } else if let Some(info) = free_tier_provider_by_id(target) {
            let mut lines = vec![format!(
                "{} ({}) — {}",
                info.display_name, info.provider_id, info.free_limits_summary
            )];
            if !info.signup_url.is_empty() {
                lines.push(format!("  Signup: {}", info.signup_url));
            }
            if !info.key_url.is_empty() {
                lines.push(format!("  API Keys: {}", info.key_url));
            }
            lines.push(format!(
                "  Env Var: {} ({})",
                info.api_key_env, info.env_file
            ));
            if !info.free_models.is_empty() {
                lines.push(format!("  Models: {}", info.free_models.join(", ")));
            }
            lines.push(format!(
                "  Save key via CLI: megacode free setup {} --key <YOUR_KEY>",
                info.provider_id
            ));
            app.push_display_message(DisplayMessage::system(lines.join("\n")));
        } else {
            app.push_display_message(DisplayMessage::error(format!(
                "Unknown free provider '{target}'. Run `/free setup` to list available providers."
            )));
        }
        return true;
    }

    if let Some(rest) = arg.strip_prefix("use")
        && (rest.is_empty() || rest.chars().next().is_some_and(char::is_whitespace))
    {
        let mut parts = rest.split_whitespace();
        let Some(target) = parts.next() else {
            app.push_display_message(DisplayMessage::system(FREE_USAGE.to_string()));
            return true;
        };
        let model_override = parts.next();
        match crate::cli::free::resolve_free_provider_and_model(target, model_override) {
            Ok((provider_id, model_id)) => {
                if let Err(err) = Config::mutate_config(|cfg| {
                    cfg.provider.default_provider = Some(provider_id.clone());
                    cfg.provider.default_model = Some(model_id.clone());
                }) {
                    app.push_display_message(DisplayMessage::error(format!(
                        "Failed to persist free provider selection: {err}"
                    )));
                    return true;
                }
                let spec = format!("{provider_id}:{model_id}");
                if app.is_remote {
                    app.pending_model_switch = Some(spec.clone());
                    app.push_display_message(DisplayMessage::system(format!(
                        "Switching to free provider '{provider_id}' (model: '{model_id}')..."
                    )));
                } else {
                    match app.provider.set_model(&spec) {
                        Ok(()) => {
                            app.finalize_model_switch(&spec);
                            app.push_display_message(DisplayMessage::system(format!(
                                "Switched to free provider '{provider_id}' (model: '{model_id}')."
                            )));
                        }
                        Err(err) => {
                            app.push_display_message(DisplayMessage::error(format!(
                                "Saved default '{provider_id}' ({model_id}), but live switch failed: {err}"
                            )));
                        }
                    }
                }
            }
            Err(err) => app.push_display_message(DisplayMessage::error(err.to_string())),
        }
        return true;
    }

    app.push_display_message(DisplayMessage::system(FREE_USAGE.to_string()));
    true
}

pub(super) fn handle_tokens_command(app: &mut App, trimmed: &str) -> bool {
    let Some(arg) = is_exact_command(trimmed, "/tokens") else {
        return false;
    };

    if arg.is_empty() || arg.eq_ignore_ascii_case("status") {
        app.push_display_message(DisplayMessage::system(telemetry::format_detailed_report()));
        return true;
    }

    if let Some(rest) = arg.strip_prefix("style")
        && (rest.is_empty() || rest.chars().next().is_some_and(char::is_whitespace))
    {
        let level = rest.trim();
        match crate::cli::tokens::parse_style_level(level) {
            Ok(normalized) => match Config::mutate_config(|cfg| {
                cfg.token_saver.output_style = normalized.to_string();
            }) {
                Ok(()) => app.push_display_message(DisplayMessage::system(format!(
                    "Token Saver output style set to '{normalized}'."
                ))),
                Err(err) => app.push_display_message(DisplayMessage::error(format!(
                    "Failed to save output style: {err}"
                ))),
            },
            Err(err) => app.push_display_message(DisplayMessage::error(err.to_string())),
        }
        return true;
    }

    if arg.eq_ignore_ascii_case("reset") {
        telemetry::reset();
        app.push_display_message(DisplayMessage::system(
            "Token Saver telemetry counters reset.".to_string(),
        ));
        return true;
    }

    if arg.eq_ignore_ascii_case("spills") {
        let session_id = app.active_client_session_id().unwrap_or("default");
        let rows = spill::list_spills(session_id);
        if rows.is_empty() {
            app.push_display_message(DisplayMessage::system(
                "No spilled outputs recorded for this session.".to_string(),
            ));
        } else {
            let mut lines = vec![format!(
                "Spilled outputs for session `{session_id}` ({}):",
                rows.len()
            )];
            for (id, bytes, line_count) in rows {
                let kb = bytes as f64 / 1024.0;
                lines.push(format!("  • {id}: {kb:.1} KB ({line_count} lines)"));
            }
            lines.push(
                "\nInspect via the `recall` tool with `id`, `query`, or `start_line`/`end_line`."
                    .to_string(),
            );
            app.push_display_message(DisplayMessage::system(lines.join("\n")));
        }
        return true;
    }

    app.push_display_message(DisplayMessage::system(TOKENS_USAGE.to_string()));
    true
}

/// Handle `/github` local slash commands non-blockingly in the TUI.
pub(super) fn handle_github_command(app: &mut App, trimmed: &str) -> bool {
    let Some(arg) = is_exact_command(trimmed, "/github") else {
        return false;
    };

    if arg.is_empty() || arg.eq_ignore_ascii_case("status") {
        let mut lines = Vec::new();
        if let Some(_token) = github_auth::load_github_token() {
            if let Some(account) = github_auth::load_saved_account() {
                lines.push(format!(
                    "GitHub: signed in as @{} ({})",
                    account.login, account.html_url
                ));
                if !account.scopes.is_empty() {
                    lines.push(format!("  Scopes: {}", account.scopes.join(", ")));
                }
            } else {
                lines.push("GitHub: token configured (`GITHUB_TOKEN` / `github.env`).".to_string());
            }
            lines.push(
                "  Agent bash `git` auth: active (`http.https://github.com/.extraHeader`)"
                    .to_string(),
            );
            lines.push("  FreeLLMAPI `github-models`: ready (`github-models.env`)".to_string());
        } else {
            lines.push("GitHub: not logged in.".to_string());
            lines.push(
                "  Run `megacode github login` in terminal (or pass `--token <PAT>`).".to_string(),
            );
        }
        lines.push(String::new());
        lines.push(GITHUB_USAGE.to_string());
        app.push_display_message(DisplayMessage::system(lines.join("\n")));
        return true;
    }

    if arg.eq_ignore_ascii_case("logout") {
        match github_auth::clear_github_credentials() {
            Ok(()) => app.push_display_message(DisplayMessage::system(
                "Logged out of GitHub and cleared saved credentials.".to_string(),
            )),
            Err(err) => app.push_display_message(DisplayMessage::error(format!(
                "Failed to clear GitHub credentials: {err}"
            ))),
        }
        return true;
    }

    app.push_display_message(DisplayMessage::system(GITHUB_USAGE.to_string()));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_import_paths_with_quotes_and_dry_run() {
        assert_eq!(
            parse_import_args(r#""C:\Users\zinzi\Desktop\freellmapi-keys.json" --dry-run"#),
            Some((
                r"C:\Users\zinzi\Desktop\freellmapi-keys.json".to_string(),
                true
            ))
        );
        assert_eq!(
            parse_import_args("--dry-run keys.json"),
            Some(("keys.json".to_string(), true))
        );
        assert_eq!(
            parse_import_args("keys.json"),
            Some(("keys.json".to_string(), false))
        );
        assert_eq!(parse_import_args("--dry-run"), None);
    }

    #[test]
    fn exact_command_boundary_does_not_match_prefix_collisions() {
        assert_eq!(is_exact_command("/free", "/free"), Some(""));
        assert_eq!(is_exact_command("/free status", "/free"), Some("status"));
        assert_eq!(is_exact_command("/freedom", "/free"), None);
        assert_eq!(is_exact_command("/tokens", "/tokens"), Some(""));
        assert_eq!(
            is_exact_command("/tokens style ultra", "/tokens"),
            Some("style ultra")
        );
        assert_eq!(is_exact_command("/tokensized", "/tokens"), None);
        assert_eq!(is_exact_command("/github", "/github"), Some(""));
        assert_eq!(
            is_exact_command("/github status", "/github"),
            Some("status")
        );
        assert_eq!(is_exact_command("/githubops", "/github"), None);
    }
}
