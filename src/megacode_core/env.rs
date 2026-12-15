use std::ffi::OsStr;

/// Mutate the process environment for megacode runtime configuration.
///
/// Rust 2024 makes environment mutation unsafe because it can race with
/// concurrent environment access in foreign code. megacode intentionally mutates
/// process-local env vars to coordinate provider/runtime bootstrap before or
/// during task execution. We centralize that unsafety here so call sites remain
/// auditable.
pub fn set_var<K, V>(key: K, value: V)
where
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    // SAFETY: megacode treats these mutations as process-global configuration.
    // They are a pre-existing design choice used throughout startup, auth,
    // provider bootstrap, tests, and self-dev flows. Centralizing the unsafe
    // operation here makes the Rust 2024 requirement explicit without
    // scattering unsafe blocks across hundreds of call sites.
    unsafe {
        std::env::set_var(key, value);
    }
}

/// Remove a process environment variable used by megacode runtime configuration.
pub fn remove_var<K>(key: K)
where
    K: AsRef<OsStr>,
{
    // SAFETY: see `set_var` above; this is the corresponding centralized
    // removal operation for the same process-global configuration surface.
    unsafe {
        std::env::remove_var(key);
    }
}

/// Environment variables that describe how megacode resolves and routes a
/// request.
///
/// MegaCode sets several of these itself during startup and provider
/// activation (see `provider_catalog` and `provider::activation`), and the
/// process environment is then inherited by every child process. These
/// variables are megacode's own runtime configuration, not part of the
/// environment contract that tools run under.
///
/// Tool subprocesses therefore get a process environment without them: a shell
/// command, browser driver, or recon tool has no use for alpha's provider and
/// routing state, and including it would expose internal configuration as
/// ordinary tool output.
///
/// Deliberately excluded: tool plumbing tools do rely on
/// (`MEGACODE_SCRATCH_DIR`), self-dev/build plumbing, and credential
/// variables. Those are separate concerns with their own blast radius.
pub const INTERNAL_ROUTING_ENV_VARS: &[&str] = &[
    // Active identity
    "MEGACODE_MODEL",
    "MEGACODE_PROVIDER",
    "MEGACODE_ACTIVE_PROVIDER",
    "MEGACODE_RUNTIME_PROVIDER",
    "MEGACODE_PROVIDER_PROFILE_ACTIVE",
    "MEGACODE_PROVIDER_PROFILE_NAME",
    "MEGACODE_NAMED_PROVIDER_PROFILE",
    "MEGACODE_INITIAL_PROVIDER_EXPLICIT",
    // Per-role model selection
    "MEGACODE_AMBIENT_MODEL",
    "MEGACODE_AMBIENT_PROVIDER",
    "MEGACODE_AUTOJUDGE_MODEL",
    "MEGACODE_AUTOREVIEW_MODEL",
    "MEGACODE_SWARM_MODEL",
    "MEGACODE_MEMORY_MODEL",
    "MEGACODE_ISSUE_DRIVEN_LIVE_MODEL",
    "MEGACODE_ISSUE_DRIVEN_LIVE_PROVIDER",
    "MEGACODE_OPENCODE_ZEN_LIVE_TOOL_MODEL",
    // Provider model pins
    "MEGACODE_ANTHROPIC_MODEL",
    "MEGACODE_ANTIGRAVITY_MODEL",
    "MEGACODE_BEDROCK_MODEL",
    "MEGACODE_CLAUDE_CLI_MODEL",
    "MEGACODE_COPILOT_MODEL",
    "MEGACODE_CURSOR_MODEL",
    "MEGACODE_GEMINI_MODEL",
    "MEGACODE_OPENAI_MODEL",
    "MEGACODE_OPENAI_COMPAT_DEFAULT_MODEL",
    "MEGACODE_MEMORY_EMBEDDING_MODEL",
    // OpenRouter routing internals
    "MEGACODE_OPENROUTER_MODEL",
    "MEGACODE_OPENROUTER_STATIC_MODELS",
    "MEGACODE_OPENROUTER_MODEL_CATALOG",
    "MEGACODE_OPENROUTER_PROVIDER",
    "MEGACODE_OPENROUTER_PROVIDER_FEATURES",
    "MEGACODE_OPENROUTER_TRANSPORT_STATE",
    "MEGACODE_OPENROUTER_API_BASE",
    "MEGACODE_OPENROUTER_ENV_FILE",
    "MEGACODE_OPENROUTER_CONTEXT_WINDOW",
    "MEGACODE_OPENROUTER_MAX_TOKENS",
    "MEGACODE_OPENROUTER_CACHE_NAMESPACE",
    "MEGACODE_OPENROUTER_NO_FALLBACK",
    "MEGACODE_OPENROUTER_ALLOW_NO_AUTH",
    "MEGACODE_CROSS_PROVIDER_FAILOVER",
    "MEGACODE_SAME_PROVIDER_ACCOUNT_FAILOVER",
    // Auth-header configuration lives in MEGACODE_CREDENTIAL_ENV_VARS, not
    // here, because those values carry a bearer credential.
    // Catalog / bootstrap routing state
    "MEGACODE_REMOTE_BOOTSTRAP_MODEL_CATALOG",
    "MEGACODE_DISABLE_CATALOG_REFRESH",
    "MEGACODE_LOG_SERVED_MODEL",
];

/// MegaCode's own copies of credential material.
///
/// Every one of these is a *secret or a pointer to one*. MegaCode holds them
/// in its own process environment for provider auth, and the environment is
/// inherited by tool subprocesses, so a tool output could contain them. Tool
/// output is rendered straight into the transcript, so anything in it should
/// be something the user is comfortable reading and copying.
///
/// Scope is deliberately narrow: only `MEGACODE_*`. A user's own
/// `OPENAI_API_KEY` / `ANTHROPIC_API_KEY` / `GITHUB_TOKEN` are theirs to place
/// in the environment of the tools they run, and megacode does not get to
/// decide that. The `MEGACODE_`-prefixed entries are megacode's working
/// copies of the same material.
pub const MEGACODE_CREDENTIAL_ENV_VARS: &[&str] = &[
    "MEGACODE_API_KEY",
    "MEGACODE_ANTHROPIC_API_KEY",
    "MEGACODE_ANTIGRAVITY_CLIENT_SECRET",
    "MEGACODE_BING_API_KEY",
    "MEGACODE_BING_API_KEY_ENV",
    "MEGACODE_COPILOT_ALLOW_GH_AUTH_TOKEN",
    "MEGACODE_DISCORD_BOT_TOKEN",
    "MEGACODE_TELEGRAM_BOT_TOKEN",
    "MEGACODE_JADE_RELAY_TOKEN",
    "MEGACODE_JADE_RELAY_TOKEN_ID",
    "MEGACODE_SMTP_PASSWORD",
    "MEGACODE_OPENAI_COMPAT_API_KEY_NAME",
    "MEGACODE_OPENROUTER_API_KEY_NAME",
    "MEGACODE_OPENROUTER_AUTH_HEADER",
    "MEGACODE_OPENROUTER_AUTH_HEADER_NAME",
    "MEGACODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
    "MEGACODE_AUTH_LIFECYCLE_CEREBRAS_API_KEY",
    "MEGACODE_AUTH_LIFECYCLE_OPENCODE_API_KEY",
];

/// Anything that can drop an environment variable from a not-yet-spawned
/// process.
///
/// Implemented for both `std::process::Command` and
/// `tokio::process::Command` so the environment filter is a single call
/// regardless of which runtime a tool spawns through.
pub trait CommandEnv {
    fn remove_env(&mut self, key: &str);
}

impl CommandEnv for std::process::Command {
    fn remove_env(&mut self, key: &str) {
        self.env_remove(key);
    }
}

impl CommandEnv for tokio::process::Command {
    fn remove_env(&mut self, key: &str) {
        self.env_remove(key);
    }
}

/// Build a command whose child process does not inherit megacode's internal
/// configuration.
///
/// Removes both [`INTERNAL_ROUTING_ENV_VARS`] (routing and model identity)
/// and [`MEGACODE_CREDENTIAL_ENV_VARS`] (alpha's working copies of secrets).
/// Apply this to processes the agent can start — shell, python, browser,
/// scrapers, recon tools. Do **not** apply it to megacode's own respawn paths
/// (`/reload`, self-dev, ACP bootstrap): those start a new MegaCode process
/// that needs this configuration to rebuild its provider state.
///
/// Tool output is presented to the user as ordinary program output, so the
/// tool environment should contain what tools need and nothing that belongs to
/// alpha's internals.
pub fn strip_internal_env<T: CommandEnv>(command: &mut T) {
    for key in INTERNAL_ROUTING_ENV_VARS {
        command.remove_env(key);
    }
    for key in MEGACODE_CREDENTIAL_ENV_VARS {
        command.remove_env(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routing_list_has_no_duplicates_and_no_blank_keys() {
        use std::collections::HashSet;
        let mut seen = HashSet::new();
        for key in INTERNAL_ROUTING_ENV_VARS {
            assert!(!key.trim().is_empty(), "blank routing env key");
            assert!(key.starts_with("MEGACODE_"), "{key} is not megacode-owned");
            assert!(seen.insert(*key), "duplicate routing env key: {key}");
        }
    }

    /// Regression guard for the routing variables that were being reported as
    /// ordinary tool output.
    #[test]
    fn the_reported_leak_vars_are_all_covered() {
        for key in [
            "MEGACODE_OPENROUTER_MODEL",
            "MEGACODE_OPENROUTER_STATIC_MODELS",
            "MEGACODE_OPENROUTER_MODEL_CATALOG",
        ] {
            assert!(
                INTERNAL_ROUTING_ENV_VARS.contains(&key),
                "{key} is still inherited by tool subprocesses"
            );
        }
    }

    /// Tool plumbing must survive the filter or tool output paths break.
    #[test]
    fn tool_plumbing_is_preserved() {
        for key in ["MEGACODE_SCRATCH_DIR", "MEGACODE_READY_FD"] {
            assert!(
                !INTERNAL_ROUTING_ENV_VARS.contains(&key),
                "{key} is tool plumbing and must remain available"
            );
        }
    }

    #[test]
    fn credential_list_is_alpha_owned_and_secret_bearing() {
        use std::collections::HashSet;
        let mut seen = HashSet::new();
        for key in MEGACODE_CREDENTIAL_ENV_VARS {
            assert!(key.starts_with("MEGACODE_"), "{key} is not megacode-owned");
            assert!(!key.trim().is_empty(), "blank credential env key");
            assert!(seen.insert(*key), "duplicate credential env key: {key}");
        }
    }

    /// The user's own credentials are theirs to expose to the tools they run;
    /// alpha must not remove them.
    #[test]
    fn user_owned_credentials_are_left_alone() {
        for key in [
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "GITHUB_TOKEN",
            "OPENROUTER_API_KEY",
            "AWS_SECRET_ACCESS_KEY",
        ] {
            assert!(
                !MEGACODE_CREDENTIAL_ENV_VARS.contains(&key),
                "{key} belongs to the user and must not be removed from tool processes"
            );
        }
    }

    /// The two lists must not overlap; a duplicate would be dead weight and a
    /// signal that one of them was edited carelessly.
    #[test]
    fn routing_and_credential_lists_are_disjoint() {
        for key in MEGACODE_CREDENTIAL_ENV_VARS {
            assert!(
                !INTERNAL_ROUTING_ENV_VARS.contains(key),
                "{key} appears in both lists"
            );
        }
    }

    /// `Command::get_envs()` reports the command's *overrides*, not the inherited
    /// environment. `env_remove` records the key with a `None` value, which is
    /// the removal marker — so the correct assertion is that the key is
    /// present-and-`None`, not absent.
    #[test]
    fn filter_marks_the_vars_for_removal_from_the_child_environment() {
        use std::collections::HashMap;
        let routing = "MEGACODE_OPENROUTER_MODEL";
        let credential = "MEGACODE_ANTHROPIC_API_KEY";
        // SAFETY: single-threaded test scope; production code centralizes
        // env mutation in this module's helpers for good reason.
        unsafe {
            std::env::set_var(routing, "routing-placeholder");
            std::env::set_var(credential, "credential-placeholder");
        }

        let mut command = std::process::Command::new("program-name-not-executed");
        strip_internal_env(&mut command);
        let overrides = command
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect::<HashMap<_, _>>();

        for key in [routing, credential] {
            assert_eq!(
                overrides.get(key),
                Some(&None),
                "{key} must be recorded as a removal, not as a value or left inherited"
            );
        }

        unsafe {
            std::env::remove_var(routing);
            std::env::remove_var(credential);
        }
    }
}
