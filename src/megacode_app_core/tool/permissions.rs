//! Declarative harness permissions and session `Build` / `Plan` execution modes.

use super::ToolContext;
use anyhow::Result;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentMode {
    #[default]
    Build,
    Plan,
}

impl AgentMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Plan => "plan",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "build" | "default" | "edit" | "write" => Some(Self::Build),
            "plan" | "readonly" | "read-only" => Some(Self::Plan),
            _ => None,
        }
    }
}

static SESSION_AGENT_MODES: LazyLock<RwLock<HashMap<String, AgentMode>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

pub fn parse_agent_mode(raw: &str) -> Option<AgentMode> {
    AgentMode::parse(raw)
}

pub fn default_agent_mode_from_env() -> AgentMode {
    std::env::var("MEGACODE_AGENT_MODE")
        .ok()
        .and_then(|v| AgentMode::parse(&v))
        .unwrap_or_default()
}

pub fn session_agent_mode(session_id: &str) -> AgentMode {
    let map = SESSION_AGENT_MODES
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.get(session_id)
        .copied()
        .unwrap_or_else(default_agent_mode_from_env)
}

pub fn set_session_agent_mode(session_id: &str, mode: AgentMode) {
    let mut map = SESSION_AGENT_MODES
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.insert(session_id.to_string(), mode);
}

#[derive(Debug, Default, Deserialize)]
struct SettingsRoot {
    #[serde(default)]
    permissions: PermissionRules,
}

#[derive(Debug, Default, Deserialize)]
struct PermissionRules {
    #[serde(default)]
    allow: Vec<String>,
    #[serde(default)]
    deny: Vec<String>,
    #[serde(default)]
    ask: Vec<String>,
}

impl PermissionRules {
    fn merge(&mut self, other: Self) {
        self.allow.extend(other.allow);
        self.deny.extend(other.deny);
        self.ask.extend(other.ask);
    }
}

fn load_rules(working_dir: Option<&Path>) -> PermissionRules {
    let mut combined = PermissionRules::default();

    if let Ok(home_megacode) = crate::storage::user_home_path(".megacode/settings.json")
        && let Ok(text) = std::fs::read_to_string(home_megacode)
        && let Ok(parsed) = serde_json::from_str::<SettingsRoot>(&text)
    {
        combined.merge(parsed.permissions);
    }

    if let Some(dir) = working_dir {
        for folder in [".megacode", ".claude"] {
            let candidate = dir.join(folder).join("settings.json");
            if let Ok(text) = std::fs::read_to_string(candidate)
                && let Ok(parsed) = serde_json::from_str::<SettingsRoot>(&text)
            {
                combined.merge(parsed.permissions);
            }
        }
    }

    combined
}

/// Wildcard matcher supporting `*`, `?`, and `**`, case-insensitive on Windows
/// and normalizing `\` -> `/`.
fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let pat_norm = pattern.trim().replace('\\', "/").replace(":*", "*");
    let txt_norm = text.trim().replace('\\', "/");
    #[cfg(windows)]
    let (pat_s, txt_s) = (pat_norm.to_ascii_lowercase(), txt_norm.to_ascii_lowercase());
    #[cfg(not(windows))]
    let (pat_s, txt_s) = (pat_norm, txt_norm);

    let p: Vec<char> = pat_s.chars().collect();
    let t: Vec<char> = txt_s.chars().collect();
    let mut dp = vec![vec![false; t.len() + 1]; p.len() + 1];
    dp[0][0] = true;
    for i in 1..=p.len() {
        if p[i - 1] == '*' {
            dp[i][0] = dp[i - 1][0];
        }
    }
    for i in 1..=p.len() {
        for j in 1..=t.len() {
            if p[i - 1] == '*' {
                dp[i][j] = dp[i - 1][j] || dp[i][j - 1];
            } else if p[i - 1] == '?' || p[i - 1] == t[j - 1] {
                dp[i][j] = dp[i - 1][j - 1];
            }
        }
    }
    dp[p.len()][t.len()]
}

fn rule_matches(rule: &str, tool_name: &str, input: &Value, working_dir: Option<&Path>) -> bool {
    let rule = rule.trim();
    if rule.is_empty() {
        return false;
    }

    let (rule_tool, rule_arg) = if let Some(open) = rule.find('(')
        && rule.ends_with(')')
    {
        (&rule[..open], Some(&rule[open + 1..rule.len() - 1]))
    } else {
        (rule, None)
    };

    if !rule_tool.eq_ignore_ascii_case(tool_name) && !wildcard_matches(rule_tool, tool_name) {
        return false;
    }

    let Some(pattern) = rule_arg else {
        return true;
    };

    let candidate_owned;
    let candidate = if let Some(cmd) = input.get("command").and_then(Value::as_str) {
        cmd
    } else if let Some(raw_path) = input
        .get("file_path")
        .or_else(|| input.get("path"))
        .and_then(Value::as_str)
    {
        let normalized_raw = raw_path.replace('\\', "/");
        if let Some(wd) = working_dir {
            let p = Path::new(raw_path);
            let rel = p.strip_prefix(wd).unwrap_or(p);
            candidate_owned = rel.to_string_lossy().replace('\\', "/");
            if wildcard_matches(pattern, &normalized_raw) {
                return true;
            }
            candidate_owned.as_str()
        } else {
            candidate_owned = normalized_raw;
            candidate_owned.as_str()
        }
    } else if let Some(url) = input.get("url").and_then(Value::as_str) {
        url
    } else {
        candidate_owned = input.to_string();
        candidate_owned.as_str()
    };

    wildcard_matches(pattern, candidate)
}

fn is_mutating_file_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "write" | "edit" | "apply_patch" | "multiedit" | "patch"
    )
}

fn is_plan_safe_bash_command(cmd: &str) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return true;
    }
    // Reject obvious output redirection, command chaining mutations, or destructive verbs.
    let lower = trimmed.to_ascii_lowercase();
    for forbidden in [
        " > ",
        ">>",
        "| tee",
        "rm ",
        "mv ",
        "cp ",
        "mkdir ",
        "touch ",
        "chmod ",
        "chown ",
        "git add",
        "git commit",
        "git push",
        "git reset",
        "git checkout",
        "git clean",
        "npm install",
        "cargo install",
        "set-content",
        "out-file",
        "remove-item",
    ] {
        if lower.contains(forbidden) {
            return false;
        }
    }
    let first = lower
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_start_matches("./");
    matches!(
        first,
        "ls" | "dir"
            | "pwd"
            | "cat"
            | "head"
            | "tail"
            | "wc"
            | "find"
            | "rg"
            | "grep"
            | "git"
            | "which"
            | "where"
            | "cargo"
            | "rustc"
            | "npm"
            | "node"
            | "python"
            | "pytest"
            | "go"
    )
}

/// Enforce harness mode (`Build` vs `Plan`) and `.megacode/settings.json`
/// `permissions.{allow, deny, ask}` rules before executing a tool.
pub(crate) fn enforce_tool_policy(ctx: &ToolContext, tool_name: &str, input: &Value) -> Result<()> {
    let working_dir = ctx.working_dir.as_deref();
    let mode = session_agent_mode(&ctx.session_id);

    if mode == AgentMode::Plan {
        if is_mutating_file_tool(tool_name) {
            anyhow::bail!(
                "Plan mode is read-only: `{tool_name}` cannot modify files. Switch to Build mode (/mode build) before applying edits."
            );
        }
        if tool_name == "bash" {
            let cmd = input
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !is_plan_safe_bash_command(cmd) {
                anyhow::bail!(
                    "Plan mode is read-only: mutating shell command `{}` is blocked. Switch to Build mode (/mode build) or run a read-only inspection command.",
                    cmd.trim()
                );
            }
        }
    }

    let rules = load_rules(working_dir);
    for rule in &rules.deny {
        if rule_matches(rule, tool_name, input, working_dir) {
            anyhow::bail!(
                "Blocked by harness permission deny rule `{rule}` in settings.json for `{tool_name}`."
            );
        }
    }

    let explicitly_allowed = rules
        .allow
        .iter()
        .any(|rule| rule_matches(rule, tool_name, input, working_dir));
    if !explicitly_allowed {
        for rule in &rules.ask {
            if rule_matches(rule, tool_name, input, working_dir) {
                let approved = input
                    .get("approved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || std::env::var("MEGACODE_PERMISSION_ALLOW_ALL")
                        .ok()
                        .is_some_and(|v| v == "1");
                if !approved {
                    anyhow::bail!(
                        "Permission required by rule `{rule}` before running `{tool_name}`. Ask the user to confirm or allow this rule in .megacode/settings.json."
                    );
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alphacode_tool_core::ToolExecutionMode;

    fn test_ctx(session_id: &str, dir: &Path) -> ToolContext {
        ToolContext {
            session_id: session_id.to_string(),
            message_id: "m1".to_string(),
            tool_call_id: "t1".to_string(),
            working_dir: Some(dir.to_path_buf()),
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: ToolExecutionMode::AgentTurn,
        }
    }

    #[test]
    fn plan_mode_blocks_edits_and_allows_reads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sid = "plan_mode_test_session";
        set_session_agent_mode(sid, AgentMode::Plan);
        let ctx = test_ctx(sid, dir.path());

        assert!(
            enforce_tool_policy(&ctx, "read", &serde_json::json!({"file_path": "a.rs"})).is_ok()
        );
        assert!(
            enforce_tool_policy(
                &ctx,
                "edit",
                &serde_json::json!({"file_path": "a.rs", "old_string": "a", "new_string": "b"})
            )
            .is_err()
        );
        assert!(
            enforce_tool_policy(&ctx, "bash", &serde_json::json!({"command": "git status"}))
                .is_ok()
        );
        assert!(
            enforce_tool_policy(&ctx, "bash", &serde_json::json!({"command": "rm -rf src"}))
                .is_err()
        );
        set_session_agent_mode(sid, AgentMode::Build);
    }

    #[test]
    fn settings_json_deny_and_ask_rules_match_globs() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join(".megacode")).expect("mkdir");
        std::fs::write(
            dir.path().join(".megacode").join("settings.json"),
            r#"{
              "permissions": {
                "allow": ["Bash(git status:*)"],
                "deny": ["Write(.env*)", "Bash(rm -rf:*)"],
                "ask": ["Bash(git push:*)"]
              }
            }"#,
        )
        .expect("write settings");

        let sid = "settings_rules_test_session";
        set_session_agent_mode(sid, AgentMode::Build);
        let ctx = test_ctx(sid, dir.path());

        assert!(
            enforce_tool_policy(
                &ctx,
                "bash",
                &serde_json::json!({"command": "git status -s"})
            )
            .is_ok()
        );
        assert!(
            enforce_tool_policy(
                &ctx,
                "write",
                &serde_json::json!({"file_path": ".env.local"})
            )
            .is_err()
        );
        assert!(
            enforce_tool_policy(
                &ctx,
                "bash",
                &serde_json::json!({"command": "rm -rf /tmp/x"})
            )
            .is_err()
        );
        let push_err = enforce_tool_policy(
            &ctx,
            "bash",
            &serde_json::json!({"command": "git push origin main"}),
        )
        .unwrap_err()
        .to_string();
        assert!(push_err.contains("Permission required"));
    }
}
