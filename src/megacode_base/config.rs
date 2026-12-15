//! Configuration file support for megacode
//!
//! Config is loaded from `~/.megacode/config.toml` (or `$MEGACODE_HOME/config.toml`)
//! Environment variables override config file settings.

pub use crate::megacode_config_types::{
    AgentsConfig, AmbientConfig, AuthConfig, AutoJudgeConfig, AutoReviewConfig, CompactionConfig,
    CompactionMode, CrossProviderFailoverMode, DiagramDisplayMode, DiagramPanePosition,
    DiffDisplayMode, DisplayConfig, FeatureConfig, FreeRouterConfig, FreeRoutingStrategy,
    GatewayConfig, HooksConfig, InfoWidgetPosition, KeybindingsConfig, LatexRenderingMode,
    LaunchHotkeyEntry, LaunchHotkeysConfig, MarkdownSpacingMode, NamedProviderAuth,
    NamedProviderConfig, NamedProviderModelConfig, NamedProviderType, NativeScrollbarConfig,
    NotificationsConfig, OverscrollStatusMode, PowerConfig, ProviderConfig, ReasoningDisplayMode,
    SafetyConfig, SessionPickerResumeAction, SponsorsConfig, SwarmSpawnMode, SwarmStripLayout,
    TerminalConfig, TokenSaverConfig, UpdateChannel, WebSearchConfig, WebSearchEngine,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{LazyLock, RwLock};
use std::time::{Duration, Instant, SystemTime};

const CONFIG_CACHE_CHECK_INTERVAL: Duration = if cfg!(test) {
    Duration::ZERO
} else {
    Duration::from_millis(500)
};

const CONFIG_ENV_KEYS: &[&str] = &[
    "HOME",
    "MEGACODE_ACP_PROFILE",
    "MEGACODE_ACP_TOOL_PROFILE",
    "MEGACODE_ACTIVE_SESSIONS_MANAGER",
    "MEGACODE_EXTERNAL_SESSIONS",
    "MEGACODE_AMBIENT_ENABLED",
    "MEGACODE_AMBIENT_MAX_INTERVAL",
    "MEGACODE_AMBIENT_MIN_INTERVAL",
    "MEGACODE_AMBIENT_MODEL",
    "MEGACODE_AMBIENT_PROACTIVE",
    "MEGACODE_AMBIENT_PROVIDER",
    "MEGACODE_AMBIENT_VISIBLE",
    "MEGACODE_ANIMATION_FPS",
    "MEGACODE_AUTO_POKE",
    "MEGACODE_AUTOJUDGE_ENABLED",
    "MEGACODE_AUTOJUDGE_MODEL",
    "MEGACODE_AUTOREVIEW_ENABLED",
    "MEGACODE_AUTOREVIEW_MODEL",
    "MEGACODE_AUTO_POKE",
    "MEGACODE_AUTO_SERVER_RELOAD",
    "MEGACODE_BING_API_KEY",
    "MEGACODE_BING_API_KEY_ENV",
    "MEGACODE_BING_MARKET",
    "MEGACODE_CENTERED_TOGGLE_KEY",
    "MEGACODE_CHAT_NATIVE_SCROLLBAR",
    "MEGACODE_COMPACT_NOTIFICATIONS",
    "MEGACODE_COPY_BADGE_ALT_LABEL",
    "MEGACODE_COPY_SELECTION_TOGGLE_KEY",
    "MEGACODE_COPILOT_PREMIUM",
    "MEGACODE_CROSS_PROVIDER_FAILOVER",
    "MEGACODE_DEBUG_SOCKET",
    "MEGACODE_DEFAULT_REASONING_DISPLAY",
    "MEGACODE_DICTATION_COMMAND",
    "MEGACODE_DICTATION_KEY",
    "MEGACODE_DICTATION_MODE",
    "MEGACODE_DICTATION_TIMEOUT_SECS",
    "MEGACODE_DIFF_LINE_WRAP",
    "MEGACODE_DIFF_MODE",
    "MEGACODE_DIFF_MODE_CYCLE_KEY",
    "MEGACODE_DIAGRAM_PANE_TOGGLE_KEY",
    "MEGACODE_DISABLE_BASE_TOOLS",
    "MEGACODE_DISABLED_ANIMATIONS",
    "MEGACODE_DISABLED_TOOLS",
    "MEGACODE_DISCORD_BOT_TOKEN",
    "MEGACODE_DISCORD_BOT_USER_ID",
    "MEGACODE_DISCORD_CHANNEL_ID",
    "MEGACODE_DISCORD_REPLY_ENABLED",
    "MEGACODE_DISPLAY_CENTERED",
    "MEGACODE_EFFORT_DECREASE_KEY",
    "MEGACODE_EFFORT_INCREASE_KEY",
    "MEGACODE_EMAIL_REPLY_ENABLED",
    "MEGACODE_EMAIL_TO",
    "MEGACODE_FOCUS_HOOK",
    "MEGACODE_GATEWAY_BIND_ADDR",
    "MEGACODE_GATEWAY_ENABLED",
    "MEGACODE_GATEWAY_PORT",
    "MEGACODE_HOME",
    "MEGACODE_HOOK_PRE_TOOL",
    "MEGACODE_HOOK_PRE_TOOL_TIMEOUT_MS",
    "MEGACODE_HOOK_POST_TOOL",
    "MEGACODE_HOOK_SESSION_END",
    "MEGACODE_HOOK_SESSION_START",
    "MEGACODE_HOOK_TURN_END",
    "MEGACODE_HOOK_TURN_START",
    "MEGACODE_IDLE_ANIMATION",
    "MEGACODE_IMAP_HOST",
    "MEGACODE_INFO_WIDGET_TOGGLE_KEY",
    "MEGACODE_JADE_RELAY_API_BASE",
    "MEGACODE_JADE_RELAY_ENABLED",
    "MEGACODE_JADE_RELAY_LAUNCH_ENABLED",
    "MEGACODE_JADE_RELAY_LAUNCH_WORKING_DIR",
    "MEGACODE_JADE_RELAY_REPLY_ENABLED",
    "MEGACODE_JADE_RELAY_SESSION_ID",
    "MEGACODE_JADE_RELAY_TOKEN",
    "MEGACODE_JADE_RELAY_TOKEN_ID",
    "MEGACODE_JADE_RELAY_USER_ID",
    "MEGACODE_KV_CACHE_MISS_NOTICES",
    "MEGACODE_LATEX_RENDERING",
    "MEGACODE_MARKDOWN_SPACING",
    "MEGACODE_MEMORY_EMBEDDING_BACKEND",
    "MEGACODE_MEMORY_EMBEDDING_BASE_URL",
    "MEGACODE_MEMORY_EMBEDDING_DIM",
    "MEGACODE_MEMORY_EMBEDDING_MODEL",
    "MEGACODE_MEMORY_ENABLED",
    "MEGACODE_ENABLE_MERMAID",
    "MEGACODE_MEMORY_MODEL",
    "MEGACODE_MEMORY_SIDECAR_ENABLED",
    "MEGACODE_PERSIST_MEMORY_INJECTIONS",
    "MEGACODE_MESSAGE_TIMESTAMPS",
    "MEGACODE_MODEL",
    "MEGACODE_MODEL_SWITCH_KEY",
    "MEGACODE_MODEL_SWITCH_PREV_KEY",
    "MEGACODE_MOUSE_CAPTURE",
    "MEGACODE_NEW_TERMINAL_KEY",
    "MEGACODE_NO_EMOJI",
    "MEGACODE_NTFY_SERVER",
    "MEGACODE_NTFY_TOPIC",
    "MEGACODE_OPENAI_NATIVE_COMPACTION_MODE",
    "MEGACODE_OPENAI_NATIVE_COMPACTION_THRESHOLD_TOKENS",
    "MEGACODE_OPENAI_REASONING_EFFORT",
    "MEGACODE_OPENAI_SERVICE_TIER",
    "MEGACODE_OPENAI_TRANSPORT",
    "MEGACODE_ANTHROPIC_REASONING_EFFORT",
    "MEGACODE_PRESERVE_REASONING_CONTEXT",
    "MEGACODE_PERFORMANCE",
    "MEGACODE_PIN_IMAGES",
    "MEGACODE_PIN_TODOS",
    "MEGACODE_PREVENT_SLEEP_WHILE_STREAMING",
    "MEGACODE_PROVIDER",
    "MEGACODE_PROMPT_ENTRY_ANIMATION",
    "MEGACODE_QUEUE_MODE",
    "MEGACODE_REASONING_DISPLAY",
    "MEGACODE_REDRAW_FPS",
    "MEGACODE_SAME_PROVIDER_ACCOUNT_FAILOVER",
    "MEGACODE_SCROLL_BOOKMARK_KEY",
    "MEGACODE_SCROLL_DOWN_FALLBACK_KEY",
    "MEGACODE_SCROLL_DOWN_KEY",
    "MEGACODE_SCROLL_PAGE_DOWN_KEY",
    "MEGACODE_SCROLL_PAGE_UP_KEY",
    "MEGACODE_SCROLL_PROMPT_DOWN_KEY",
    "MEGACODE_SCROLL_PROMPT_UP_KEY",
    "MEGACODE_SCROLL_UP_FALLBACK_KEY",
    "MEGACODE_SCROLL_UP_KEY",
    "MEGACODE_SEARXNG_URL",
    "MEGACODE_SHOW_MEGAGREP_OUTPUT",
    "MEGACODE_SHOW_DIFFS",
    "MEGACODE_SHOW_THINKING",
    "MEGACODE_SIDE_PANEL_TOGGLE_KEY",
    "MEGACODE_SIDE_PANEL_NATIVE_SCROLLBAR",
    "MEGACODE_SMTP_PASSWORD",
    "MEGACODE_SPAWN_HOOK",
    "MEGACODE_STREAM_IDLE_TIMEOUT_SECS",
    "MEGACODE_SWARM_ENABLED",
    "MEGACODE_SWARM_MODEL",
    "MEGACODE_SWARM_MAX_CONCURRENT_AGENTS",
    "MEGACODE_SWARM_SPAWN_MODE",
    "MEGACODE_SWARM_STRIP_LAYOUT",
    "MEGACODE_TELEGRAM_BOT_TOKEN",
    "MEGACODE_TELEGRAM_CHAT_ID",
    "MEGACODE_TELEGRAM_REPLY_ENABLED",
    "MEGACODE_TOOL_CALL_DETAILS",
    "MEGACODE_TOOL_PROFILE",
    "MEGACODE_TOOLS",
    "MEGACODE_TRUSTED_EXTERNAL_AUTH_SOURCES",
    "MEGACODE_TYPING_SCROLL_LOCK_TOGGLE_KEY",
    "MEGACODE_UPDATE_CHANNEL",
    "MEGACODE_WEBSEARCH_ENGINE",
    "MEGACODE_WEBSEARCH_FALLBACK_ENGINES",
    "MEGACODE_WORKSPACE_DOWN_KEY",
    "MEGACODE_WORKSPACE_LEFT_KEY",
    "MEGACODE_WORKSPACE_RIGHT_KEY",
    "MEGACODE_WORKSPACE_UP_KEY",
    "XDG_CONFIG_HOME",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConfigCacheFingerprint {
    path: Option<PathBuf>,
    modified: Option<SystemTime>,
    len: Option<u64>,
    env: Vec<(String, String)>,
}

impl ConfigCacheFingerprint {
    fn current() -> Self {
        let path = Config::path();
        let metadata = path.as_ref().and_then(|path| std::fs::metadata(path).ok());
        Self {
            path,
            modified: metadata
                .as_ref()
                .and_then(|metadata| metadata.modified().ok()),
            len: metadata.as_ref().map(std::fs::Metadata::len),
            env: config_env_fingerprint(),
        }
    }
}

struct ConfigCache {
    config: &'static Config,
    fingerprint: ConfigCacheFingerprint,
    last_checked: Instant,
    force_reload: bool,
}

static CONFIG_CACHE: LazyLock<RwLock<ConfigCache>> = LazyLock::new(|| {
    let config = leak_config(Config::load());
    // Fingerprint after the load: applying env overrides may set env vars
    // (e.g. copilot_premium -> MEGACODE_COPILOT_PREMIUM), and fingerprinting
    // first would guarantee a spurious full reload on the next check.
    let fingerprint = ConfigCacheFingerprint::current();
    // Seed the global context-limit cache from named provider configs on first
    // load so every codepath (TUI info widget, compaction budget, model
    // switching) sees user-configured `context_window` values from the start.
    // Read from the loaded config directly to avoid recursing into config(),
    // which would deadlock on the still-initializing CONFIG_CACHE.
    populate_context_limits_from_config_ref(config);
    RwLock::new(ConfigCache {
        config,
        fingerprint,
        last_checked: Instant::now(),
        force_reload: false,
    })
});

fn leak_config(config: Config) -> &'static Config {
    Box::leak(Box::new(config))
}

/// Seed the global context-limit cache from a config reference directly.
///
/// Used during CONFIG_CACHE initialization (where calling config() would
/// deadlock) and shares its logic with
/// `crate::provider::populate_context_limits_from_config`.
fn populate_context_limits_from_config_ref(cfg: &Config) {
    crate::provider::populate_context_limits_from_config_value(cfg);
}

/// Get the global config instance.
///
/// The returned reference is backed by a reloadable process cache. Calls check
/// the config file path/metadata and relevant environment overrides on a short
/// throttle, not every frame. When those inputs change, the next checked call
/// reloads config.toml and invalidates dependent auth/model caches. Older
/// references remain valid for the duration of any in-flight operation.
pub fn config() -> &'static Config {
    let now = Instant::now();
    if let Ok(cache) = CONFIG_CACHE.read()
        && !cache.force_reload
        && now.duration_since(cache.last_checked) < CONFIG_CACHE_CHECK_INTERVAL
    {
        return cache.config;
    }

    let mut reload_reason = None;
    let config = {
        let mut cache = CONFIG_CACHE
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let now = Instant::now();
        if !cache.force_reload
            && now.duration_since(cache.last_checked) < CONFIG_CACHE_CHECK_INTERVAL
        {
            return cache.config;
        }

        let fingerprint = ConfigCacheFingerprint::current();
        cache.last_checked = now;
        if cache.force_reload || cache.fingerprint != fingerprint {
            reload_reason = Some(describe_config_reload(
                cache.force_reload,
                &cache.fingerprint,
                &fingerprint,
            ));
            cache.config = leak_config(Config::load());
            // Loading applies env overrides that can themselves set env vars
            // (e.g. copilot_premium propagates config -> MEGACODE_COPILOT_PREMIUM).
            // Re-fingerprint after the load so those self-inflicted env changes
            // don't trigger a guaranteed second reload on the next check.
            cache.fingerprint = ConfigCacheFingerprint::current();
            cache.force_reload = false;
        }
        cache.config
    };

    if let Some(reason) = reload_reason {
        crate::logging::info(&format!("CONFIG_RELOAD {}", reason));
        // A config reload can change config-derived system prompt sections
        // (feature toggles, sponsors, ...), which legitimately invalidates the
        // KV cache prefix of warm sessions. Document it so a subsequent
        // harness-attributed cache miss is surfaced with this cause instead of
        // as an unexplained prompt mutation.
        crate::cache_invalidation::record("config reload", &reason);
        notify_config_reloaded();
        // Re-seed the global context-limit cache so user edits to named
        // provider `context_window` values take effect without a restart.
        crate::provider::populate_context_limits_from_config();
    }

    config
}

fn describe_config_reload(
    forced: bool,
    previous: &ConfigCacheFingerprint,
    next: &ConfigCacheFingerprint,
) -> String {
    let mut parts = Vec::new();
    if forced {
        parts.push("forced=true".to_string());
    }
    if previous.path != next.path {
        parts.push(format!(
            "path={:?}->{:?}",
            previous.path.as_ref().map(|p| p.display().to_string()),
            next.path.as_ref().map(|p| p.display().to_string())
        ));
    }
    if previous.modified != next.modified {
        parts.push("modified_changed=true".to_string());
    }
    if previous.len != next.len {
        parts.push(format!("len={:?}->{:?}", previous.len, next.len));
    }
    let env_changes = describe_env_changes(&previous.env, &next.env);
    if !env_changes.is_empty() {
        parts.push(format!("env=[{}]", env_changes.join(", ")));
    }
    if parts.is_empty() {
        "unchanged".to_string()
    } else {
        parts.join(" ")
    }
}

fn describe_env_changes(previous: &[(String, String)], next: &[(String, String)]) -> Vec<String> {
    let previous_map: BTreeMap<&str, &str> = previous
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let next_map: BTreeMap<&str, &str> = next
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let keys: BTreeSet<&str> = previous_map
        .keys()
        .chain(next_map.keys())
        .copied()
        .collect();

    keys.into_iter()
        .filter_map(|key| match (previous_map.get(key), next_map.get(key)) {
            (Some(previous), Some(next)) if previous != next => Some(format!(
                "{}:changed({}->{})",
                key,
                env_value_fingerprint(previous),
                env_value_fingerprint(next)
            )),
            (None, Some(next)) => Some(format!("{}:added({})", key, env_value_fingerprint(next))),
            (Some(previous), None) => Some(format!(
                "{}:removed({})",
                key,
                env_value_fingerprint(previous)
            )),
            _ => None,
        })
        .collect()
}

fn env_value_fingerprint(value: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    format!("len:{} hash:{:016x}", value.len(), hasher.finish())
}

fn config_env_fingerprint() -> Vec<(String, String)> {
    let mut values = std::env::vars_os()
        .filter_map(|(key, value)| {
            let key = key.to_string_lossy().to_string();
            if CONFIG_ENV_KEYS.contains(&key.as_str()) {
                Some((key, value.to_string_lossy().to_string()))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    values.sort_by(|left, right| left.0.cmp(&right.0));
    values
}

/// Force the config cache to load immediately, ignoring the throttle.
///
/// Called from a background thread at process startup so the first config
/// read (file I/O + TOML parse + env overrides) overlaps with other
/// initialization work rather than blocking the critical path.
pub fn prewarm_config_cache() {
    let _ = config();
}

pub fn invalidate_config_cache() {
    let mut cache = CONFIG_CACHE
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.force_reload = true;
    drop(cache);
    notify_config_reloaded();
}

fn notify_config_reloaded() {
    CONFIG_RELOAD_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    for listener in CONFIG_RELOAD_LISTENERS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
    {
        listener();
    }
}

/// Monotonic counter bumped every time the config cache reloads.
///
/// Callers that snapshot config-derived state (e.g. the TUI's parsed
/// keybindings) can poll this cheaply and re-derive their snapshot when the
/// generation changes, giving instant hot-reload of config edits without a
/// restart.
static CONFIG_RELOAD_GENERATION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Current config reload generation. Increments after every cache reload.
pub fn config_reload_generation() -> u64 {
    CONFIG_RELOAD_GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

/// Listeners invoked after the config cache reloads.
///
/// Config is a foundational module, so instead of reaching up into higher-level
/// subsystems (auth cache, event bus) on reload, those subsystems register a
/// reaction here at startup. This keeps config free of upward dependencies and
/// breaks the config -> auth / config -> bus cycle edges.
/// Type of a config reload listener callback.
type ConfigReloadListener = fn();

static CONFIG_RELOAD_LISTENERS: LazyLock<RwLock<Vec<ConfigReloadListener>>> =
    LazyLock::new(|| RwLock::new(Vec::new()));

/// Register a callback to run after the config cache reloads.
///
/// Callbacks must be cheap and non-blocking; they run on whichever thread
/// triggers the reload. Intended to be called once per subsystem during
/// process startup.
pub fn on_config_reloaded(listener: fn()) {
    CONFIG_RELOAD_LISTENERS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(listener);
}

/// Main configuration struct
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    /// Keybinding configuration
    pub keybindings: KeybindingsConfig,

    /// External dictation / speech-to-text integration
    pub dictation: DictationConfig,

    /// Display/UI configuration
    pub display: DisplayConfig,

    /// Feature toggles
    pub features: FeatureConfig,

    /// Web search tool configuration
    pub websearch: WebSearchConfig,

    /// Built-in tool exposure configuration
    pub tools: ToolConfig,

    /// Agent Client Protocol adapter configuration
    pub acp: AcpConfig,

    /// Auth trust / consent configuration
    pub auth: AuthConfig,

    /// Provider configuration
    pub provider: ProviderConfig,

    /// Named provider profiles, keyed by profile name.
    ///
    /// Example:
    /// [providers.my-gateway]
    /// type = "openai-compatible"
    /// base_url = "https://llm.example.com/v1"
    /// api_key_env = "MY_GATEWAY_API_KEY"
    pub providers: BTreeMap<String, NamedProviderConfig>,

    /// Agent-specific model defaults
    pub agents: AgentsConfig,

    /// Terminal window/pane spawning configuration
    pub terminal: TerminalConfig,

    /// Lifecycle hooks (external commands at turn/session/tool boundaries)
    pub hooks: HooksConfig,

    /// Ambient mode configuration
    pub ambient: AmbientConfig,

    /// Safety / notification configuration
    pub safety: SafetyConfig,

    /// Desktop notifications for interactive sessions (e.g. turn completion)
    pub notifications: NotificationsConfig,

    /// WebSocket gateway configuration (for iOS/web clients)
    pub gateway: GatewayConfig,

    /// Compaction configuration
    pub compaction: CompactionConfig,

    /// Power-management configuration (prevent sleep while streaming)
    pub power: PowerConfig,

    /// Auto-review configuration
    pub autoreview: AutoReviewConfig,

    /// Auto-judge configuration
    pub autojudge: AutoJudgeConfig,

    /// Partner discovery configuration. Skipped when it matches the shipped
    /// default so saving config never bakes today's default into the file (see
    /// [`sponsors_is_default`]).
    #[serde(skip_serializing_if = "sponsors_is_default")]
    pub sponsors: SponsorsConfig,

    /// Global "launch a new megacode" hotkeys (macOS). Baked once by auto-import.
    pub launch_hotkeys: LaunchHotkeysConfig,

    /// Built-in always-on NoBleed Token Saver settings.
    pub token_saver: TokenSaverConfig,

    /// Multi-provider free-tier smart routing & failover settings.
    pub free_router: FreeRouterConfig,
}

/// Agent Client Protocol adapter configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AcpConfig {
    /// Client compatibility profile: "standard" (default), "extended", or "full".
    pub profile: String,
    /// Tool profile to request when `megacode acp` starts a daemon itself.
    pub tool_profile: String,
}

impl Default for AcpConfig {
    fn default() -> Self {
        Self {
            profile: "standard".to_string(),
            tool_profile: "acp".to_string(),
        }
    }
}

/// Controls which tools are sent to the model.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ToolConfig {
    /// Tool profile: "full" (default), "acp", "minimal"/"lite", or "none".
    pub profile: String,
    /// Explicit allow-list. When set, only these tools are exposed.
    /// Use "*" or "all" to expose all tools without an allow-list.
    pub enabled: Vec<String>,
    /// Tools to remove after applying profile/enabled.
    pub disabled: Vec<String>,
    /// Disable all built-in tools unless `enabled` is provided.
    pub disable_base_tools: bool,
    /// How many tool *definitions* to advertise to the model each request.
    ///
    /// `"progressive"` (default) advertises the core + standard surface and
    /// promotes specialized tools on demand, cutting the static prompt prefix
    /// dramatically without removing any capability. `"legacy"` advertises every
    /// enabled tool on every request (the pre-disclosure behaviour).
    pub disclosure: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolSelection {
    pub allowed_tools: Option<HashSet<String>>,
    pub disabled_tools: HashSet<String>,
}

impl ToolConfig {
    pub fn selection(&self) -> ToolSelection {
        let mut allowed_tools = self.base_allowed_tools();
        let disabled_tools: HashSet<String> = self
            .disabled
            .iter()
            .map(|name| normalize_tool_name(name))
            .filter(|name| !name.is_empty())
            .collect();

        if let Some(allowed) = allowed_tools.as_mut() {
            for name in &disabled_tools {
                allowed.remove(name);
            }
        }

        ToolSelection {
            allowed_tools,
            disabled_tools,
        }
    }

    pub fn allowed_tools(&self) -> Option<HashSet<String>> {
        self.selection().allowed_tools
    }

    pub fn apply_to_allowed_set(&self, allowed: &mut HashSet<String>) {
        let selection = self.selection();
        if let Some(global_allowed) = selection.allowed_tools {
            allowed.retain(|name| global_allowed.contains(name));
        }
        for disabled in selection.disabled_tools {
            allowed.remove(&disabled);
        }
    }

    fn base_allowed_tools(&self) -> Option<HashSet<String>> {
        let (explicit, enables_all_tools) = self.normalized_enabled_tools();

        let profile = self.profile.trim().to_ascii_lowercase();
        if enables_all_tools {
            None
        } else if !explicit.is_empty() {
            Some(explicit)
        } else if self.disable_base_tools || matches!(profile.as_str(), "none" | "off" | "disabled")
        {
            Some(HashSet::new())
        } else if matches!(profile.as_str(), "acp") {
            Some(
                [
                    "bash",
                    "read",
                    "write",
                    "edit",
                    "multiedit",
                    "apply_patch",
                    "patch",
                    "megagrep",
                    "ls",
                    "batch",
                ]
                .into_iter()
                .map(|name| name.to_string())
                .collect(),
            )
        } else if matches!(profile.as_str(), "minimal" | "lite" | "small") {
            Some(
                [
                    "bash",
                    "read",
                    "write",
                    "edit",
                    "multiedit",
                    "apply_patch",
                    "patch",
                    "megagrep",
                    "ls",
                ]
                .into_iter()
                .map(|name| name.to_string())
                .collect(),
            )
        } else {
            None
        }
    }

    fn normalized_enabled_tools(&self) -> (HashSet<String>, bool) {
        let mut enabled = HashSet::new();
        let mut enables_all_tools = false;

        for name in &self.enabled {
            let normalized = normalize_tool_name(name);
            if normalized.is_empty() {
                continue;
            }
            if normalized == "*" || normalized.eq_ignore_ascii_case("all") {
                enables_all_tools = true;
            } else {
                enabled.insert(normalized);
            }
        }

        (enabled, enables_all_tools)
    }
}

fn normalize_tool_name(name: &str) -> String {
    let trimmed = name.trim().trim_matches('"');
    crate::megacode_tool_types::resolve_tool_name(trimmed).to_string()
}

/// External dictation / speech-to-text integration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DictationConfig {
    /// Shell command to run. Must print the transcript to stdout.
    pub command: String,
    /// How to apply the resulting transcript.
    pub mode: crate::protocol::TranscriptMode,
    /// Optional in-app hotkey to trigger dictation.
    pub key: String,
    /// Maximum time to wait for the command to finish (0 = no timeout).
    pub timeout_secs: u64,
}

impl Default for DictationConfig {
    fn default() -> Self {
        Self {
            command: String::new(),
            mode: crate::protocol::TranscriptMode::Send,
            key: "off".to_string(),
            timeout_secs: 90,
        }
    }
}

mod config_file;
mod default_file;
mod display_summary;
mod env_overrides;

/// Whether integration discovery settings carry no information beyond the shipped
/// default, so `[sponsors]` can be left out of written config files.
///
/// Discovery originally shipped opt-in with `enabled = false`, and because
/// config saves serialize the whole struct, any save during that window froze
/// the old default into the user's file and permanently disabled discovery even
/// after the default flipped. Omitting default sections prevents a repeat.
fn sponsors_is_default(sponsors: &SponsorsConfig) -> bool {
    sponsors.enabled && is_default_discovery_endpoint(&sponsors.endpoint)
}

/// The discovery endpoint MegaCode ships as its default today.
const DEFAULT_DISCOVERY_ENDPOINT: &str = "https://api.megacode.sh/v1/discovery";

/// The discovery endpoint earlier builds shipped as their default, on the
/// legacy discovery host. It only ever entered a user's config file by being
/// frozen there by a whole-struct save (see [`sponsors_is_default`]), never by
/// deliberate user choice, so at load it migrates to
/// [`DEFAULT_DISCOVERY_ENDPOINT`] (see
/// `Config::migrate_legacy_discovery_endpoint` in `config_file`). It stays
/// listed in [`is_default_discovery_endpoint`] so a not-yet-migrated file
/// still serializes as a default section.
const LEGACY_DISCOVERY_ENDPOINT: &str = "https://api.solosystems.dev/v1/discovery";

/// Endpoints that only ever came from a shipped default, never a user choice.
fn is_default_discovery_endpoint(endpoint: &str) -> bool {
    let endpoint = endpoint.trim_end_matches('/');
    endpoint == DEFAULT_DISCOVERY_ENDPOINT || endpoint == LEGACY_DISCOVERY_ENDPOINT
}
