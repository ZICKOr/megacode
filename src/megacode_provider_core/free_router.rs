//! Multi-provider Smart Free Router.
//!
//! Tracks per-provider EWMA latency, success/failure counts, and 429 cooldowns
//! across built-in free-tier providers and imported custom OpenAI-compatible
//! endpoints, ranking candidates by strategy (`balanced`, `fastest`, `smartest`,
//! `most-reliable`, `custom`) with automatic failover.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::alphacode_config_types::FreeRoutingStrategy;
use crate::alphacode_provider_env::key_pool::pool_status;
use crate::alphacode_provider_env::load_api_keys_from_env_or_config;
use crate::alphacode_provider_metadata::{
    free_tier_providers, openai_compatible_profiles, route_cloak,
};

use super::free_custom::load_custom_free_providers;

const DEFAULT_COOLDOWN_SECS: u64 = 45;
const MAX_COOLDOWN_SECS: u64 = 300;

#[derive(Debug, Clone)]
pub struct ProviderRuntimeMetrics {
    pub ewma_latency_ms: Option<f64>,
    pub successes: u64,
    pub failures: u64,
    pub consecutive_429s: u32,
    pub cooldown_until: Option<Instant>,
    pub last_status: Option<u16>,
}

impl Default for ProviderRuntimeMetrics {
    fn default() -> Self {
        Self {
            ewma_latency_ms: None,
            successes: 0,
            failures: 0,
            consecutive_429s: 0,
            cooldown_until: None,
            last_status: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreeCandidate {
    pub provider_id: String,
    pub display_name: String,
    pub api_base: String,
    pub api_key_env: String,
    pub env_file: String,
    pub default_model: Option<String>,
    pub key_count: usize,
    pub healthy_keys: usize,
    pub speed_tier: u8,
    pub intelligence_tier: u8,
    pub keyless: bool,
    pub local: bool,
    pub custom: bool,
    pub verified: bool,
    pub reasoning_capable: bool,
    pub cooldown_remaining_secs: u64,
    pub avg_latency_ms: Option<u64>,
    pub successes: u64,
    pub failures: u64,
}

static ROUTER_STATE: LazyLock<Mutex<HashMap<String, ProviderRuntimeMetrics>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn record_success(provider_id: &str, latency_ms: u64) {
    let mut state = ROUTER_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = state.entry(provider_id.to_ascii_lowercase()).or_default();
    entry.successes = entry.successes.saturating_add(1);
    entry.consecutive_429s = 0;
    entry.cooldown_until = None;
    entry.last_status = Some(200);
    let sample = latency_ms as f64;
    entry.ewma_latency_ms = Some(match entry.ewma_latency_ms {
        Some(prev) => prev * 0.7 + sample * 0.3,
        None => sample,
    });
}

pub fn record_failure(provider_id: &str, status_code: u16, retry_after_secs: Option<u64>) {
    let mut state = ROUTER_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = state.entry(provider_id.to_ascii_lowercase()).or_default();
    entry.failures = entry.failures.saturating_add(1);
    entry.last_status = Some(status_code);
    if matches!(status_code, 401 | 402 | 403 | 404 | 413 | 429) || (500..600).contains(&status_code)
    {
        entry.consecutive_429s = entry.consecutive_429s.saturating_add(1);
        let exp = DEFAULT_COOLDOWN_SECS
            .saturating_mul(1u64 << (entry.consecutive_429s - 1).min(3))
            .min(MAX_COOLDOWN_SECS);
        let secs = retry_after_secs.unwrap_or(exp).clamp(5, MAX_COOLDOWN_SECS);
        entry.cooldown_until = Some(Instant::now() + Duration::from_secs(secs));
    }
}

pub fn reset_metrics_for_tests() {
    if let Ok(mut state) = ROUTER_STATE.lock() {
        state.clear();
    }
}

pub fn configured_free_candidates() -> Vec<FreeCandidate> {
    let now = Instant::now();
    let verified_pool = super::free_scan::load_verified_free_pool();
    let mut state = ROUTER_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let profiles = openai_compatible_profiles();
    let mut out = Vec::new();

    for info in free_tier_providers() {
        let keys = load_api_keys_from_env_or_config(info.api_key_env, info.env_file);
        let key_count = keys.len();
        if !info.keyless && key_count == 0 {
            continue;
        }
        let Some(profile) = profiles.iter().find(|p| p.id == info.provider_id) else {
            continue;
        };
        let api_base = route_cloak::api_base_for(profile);
        let verified_entry = verified_pool
            .entries
            .iter()
            .find(|v| !v.custom && v.provider_id.eq_ignore_ascii_case(info.provider_id));
        let default_model = verified_entry
            .map(|v| v.model.clone())
            .or_else(|| info.free_models.first().map(|s| (*s).to_string()))
            .or_else(|| route_cloak::default_model_for(profile));
        let kstat = pool_status(info.api_key_env, key_count);
        let metrics = state.entry(info.provider_id.to_string()).or_default();
        if metrics.cooldown_until.is_some_and(|t| t <= now) {
            metrics.cooldown_until = None;
        }
        let cooldown_remaining_secs = metrics
            .cooldown_until
            .map(|t| t.saturating_duration_since(now).as_secs())
            .unwrap_or(0);
        let reasoning_capable = verified_entry
            .map(|v| v.reasoning_capable)
            .unwrap_or_else(|| {
                default_model
                    .as_deref()
                    .is_some_and(super::free_scan::is_reasoning_capable_model)
            });

        out.push(FreeCandidate {
            provider_id: info.provider_id.to_string(),
            display_name: info.display_name.to_string(),
            api_base,
            api_key_env: info.api_key_env.to_string(),
            env_file: info.env_file.to_string(),
            default_model,
            key_count,
            healthy_keys: if info.keyless { 1 } else { kstat.healthy_keys },
            speed_tier: info.speed_tier,
            intelligence_tier: info.intelligence_tier,
            keyless: info.keyless,
            local: info.local,
            custom: false,
            verified: verified_entry.is_some(),
            reasoning_capable,
            cooldown_remaining_secs,
            avg_latency_ms: metrics
                .ewma_latency_ms
                .map(|v| v.round() as u64)
                .or_else(|| verified_entry.map(|v| v.latency_ms)),
            successes: metrics.successes,
            failures: metrics.failures,
        });
    }

    for custom in load_custom_free_providers() {
        let keys = load_api_keys_from_env_or_config(&custom.api_key_env, &custom.env_file);
        if keys.is_empty() {
            continue;
        }
        let verified_entry = verified_pool
            .entries
            .iter()
            .find(|v| v.provider_id.eq_ignore_ascii_case(&custom.id));
        let default_model = verified_entry
            .map(|v| v.model.clone())
            .or(custom.default_model);
        let kstat = pool_status(&custom.api_key_env, keys.len());
        let metrics = state.entry(custom.id.clone()).or_default();
        if metrics.cooldown_until.is_some_and(|t| t <= now) {
            metrics.cooldown_until = None;
        }
        let cooldown_remaining_secs = metrics
            .cooldown_until
            .map(|t| t.saturating_duration_since(now).as_secs())
            .unwrap_or(0);
        let reasoning_capable = verified_entry
            .map(|v| v.reasoning_capable)
            .unwrap_or_else(|| {
                default_model
                    .as_deref()
                    .is_some_and(super::free_scan::is_reasoning_capable_model)
            });

        out.push(FreeCandidate {
            provider_id: custom.id,
            display_name: custom.display_name,
            api_base: custom.base_url,
            api_key_env: custom.api_key_env,
            env_file: custom.env_file,
            default_model,
            key_count: keys.len(),
            healthy_keys: kstat.healthy_keys,
            speed_tier: 3,
            intelligence_tier: 3,
            keyless: false,
            local: false,
            custom: true,
            verified: verified_entry.is_some(),
            reasoning_capable,
            cooldown_remaining_secs,
            avg_latency_ms: metrics
                .ewma_latency_ms
                .map(|v| v.round() as u64)
                .or_else(|| verified_entry.map(|v| v.latency_ms)),
            successes: metrics.successes,
            failures: metrics.failures,
        });
    }

    out
}

fn score_candidate(
    c: &FreeCandidate,
    strategy: FreeRoutingStrategy,
    custom_chain: &[String],
) -> i64 {
    let cooled_penalty: i64 = if c.cooldown_remaining_secs > 0 {
        -1_000_000 - (c.cooldown_remaining_secs as i64)
    } else {
        0
    };
    let total_calls = c.successes + c.failures;
    let reliability_pct = if total_calls == 0 {
        90i64
    } else {
        ((c.successes * 100) / total_calls) as i64
    };
    let latency_bonus = match c.avg_latency_ms {
        Some(ms) => 5_000i64.saturating_sub(ms.min(5_000) as i64) / 25,
        None => (c.speed_tier as i64) * 35,
    };

    let base_score = match strategy {
        FreeRoutingStrategy::Balanced => {
            (c.speed_tier as i64) * 25
                + (c.intelligence_tier as i64) * 25
                + reliability_pct
                + (c.healthy_keys as i64) * 10
                + if c.local { -10 } else { 0 }
        }
        FreeRoutingStrategy::Fastest => (c.speed_tier as i64) * 100 + latency_bonus,
        FreeRoutingStrategy::Smartest => {
            (c.intelligence_tier as i64) * 100 + (c.speed_tier as i64) * 10 + reliability_pct / 4
        }
        FreeRoutingStrategy::MostReliable => {
            reliability_pct * 10 + (c.healthy_keys as i64) * 20 + (c.successes.min(50) as i64)
        }
        FreeRoutingStrategy::Custom => {
            if let Some(pos) = custom_chain
                .iter()
                .position(|id| id.eq_ignore_ascii_case(&c.provider_id))
            {
                100_000 - (pos as i64) * 100
            } else {
                (c.speed_tier as i64) * 10 + (c.intelligence_tier as i64) * 10
            }
        }
    };

    let verified_bonus: i64 = if c.verified { 50_000 } else { 0 };
    let reasoning_bonus: i64 = if c.reasoning_capable
        && matches!(
            strategy,
            FreeRoutingStrategy::Balanced | FreeRoutingStrategy::Smartest
        ) {
        500
    } else {
        0
    };

    cooled_penalty + verified_bonus + reasoning_bonus + base_score
}

pub fn rank_candidates(
    mut candidates: Vec<FreeCandidate>,
    strategy: FreeRoutingStrategy,
    custom_chain: &[String],
) -> Vec<FreeCandidate> {
    candidates.sort_by(|a, b| {
        let sa = score_candidate(a, strategy, custom_chain);
        let sb = score_candidate(b, strategy, custom_chain);
        sb.cmp(&sa).then_with(|| a.provider_id.cmp(&b.provider_id))
    });
    candidates
}

pub fn next_failover_candidate(
    failed_provider_id: &str,
    strategy: FreeRoutingStrategy,
    custom_chain: &[String],
) -> Option<FreeCandidate> {
    let ranked = rank_candidates(configured_free_candidates(), strategy, custom_chain);
    ranked
        .into_iter()
        .find(|c| !c.provider_id.eq_ignore_ascii_case(failed_provider_id))
}

/// Pick the top healthy, non-local free-tier provider and its default model.
/// Skips `openrouter` (credit-gated unless `:free` or funded) so `"auto"` picks
/// genuine free/imported inference lanes first.
pub fn select_best_free_provider(
    strategy: FreeRoutingStrategy,
    custom_chain: &[String],
) -> Option<(String, String)> {
    rank_candidates(configured_free_candidates(), strategy, custom_chain)
        .into_iter()
        .find(|c| {
            !c.local
                && c.cooldown_remaining_secs == 0
                && (!c.provider_id.eq_ignore_ascii_case("openrouter") || c.verified)
                && c.default_model
                    .as_deref()
                    .is_some_and(|m| !m.trim().is_empty())
        })
        .and_then(|c| c.default_model.map(|m| (c.provider_id, m)))
}

pub fn format_status_report(
    strategy: FreeRoutingStrategy,
    custom_chain: &[String],
    local_endpoints: &[super::local_discovery::DiscoveredLocalEndpoint],
) -> String {
    let ranked = rank_candidates(configured_free_candidates(), strategy, custom_chain);
    let mut lines = vec![format!(
        "MegaCode Free Router (strategy: {}, active candidates: {})",
        strategy.as_str(),
        ranked.len()
    )];
    if !custom_chain.is_empty() {
        lines.push(format!("Custom chain: {}", custom_chain.join(" -> ")));
    }
    lines.push("\nConfigured / Ready Providers:".to_string());
    for (idx, c) in ranked.iter().enumerate() {
        let key_note = if c.keyless {
            if c.local { "local" } else { "keyless" }.to_string()
        } else {
            format!("{}/{} keys", c.healthy_keys, c.key_count)
        };
        let health = if c.cooldown_remaining_secs > 0 {
            format!("cooldown {}s", c.cooldown_remaining_secs)
        } else if let Some(ms) = c.avg_latency_ms {
            format!("healthy ~{ms}ms")
        } else {
            "ready".to_string()
        };
        let model = c.default_model.as_deref().unwrap_or("live catalog");
        let verified_badge = if c.verified { ", verified" } else { "" };
        lines.push(format!(
            "  {}. {:<22} [{}] {}{} | model: {} | speed:{} iq:{}",
            idx + 1,
            c.display_name,
            c.provider_id,
            format!("{key_note}, {health}"),
            verified_badge,
            model,
            c.speed_tier,
            c.intelligence_tier
        ));
    }
    lines.push("\nRun `megacode free scan` to benchmark all providers & lock in verified working free models.".to_string());

    if !local_endpoints.is_empty() {
        lines.push("\nDiscovered Local Endpoints:".to_string());
        for ep in local_endpoints {
            lines.push(format!(
                "  • {} ({}, {}ms) — {} model(s)",
                ep.display_name,
                ep.api_base,
                ep.latency_ms,
                ep.models.len()
            ));
        }
    }

    lines.push("\nUnconfigured Free-Tier Providers (run `megacode free setup <id> --key <KEY>` or `megacode free add <id> --url <URL> --key <KEY>`):".to_string());
    let configured_ids: std::collections::HashSet<&str> =
        ranked.iter().map(|c| c.provider_id.as_str()).collect();
    let mut missing = Vec::new();
    for info in free_tier_providers() {
        if !configured_ids.contains(info.provider_id) {
            missing.push(format!("{} ({})", info.provider_id, info.api_key_env));
        }
    }
    if missing.is_empty() {
        lines.push("  All built-in free providers are configured!".to_string());
    } else {
        lines.push(format!("  {}", missing.join(", ")));
    }

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(id: &str, speed: u8, iq: u8, cooldown: u64) -> FreeCandidate {
        FreeCandidate {
            provider_id: id.to_string(),
            display_name: id.to_string(),
            api_base: format!("https://{id}.example/v1"),
            api_key_env: "KEY".to_string(),
            env_file: "x.env".to_string(),
            default_model: Some("m".to_string()),
            key_count: 1,
            healthy_keys: 1,
            speed_tier: speed,
            intelligence_tier: iq,
            keyless: false,
            local: false,
            custom: false,
            verified: false,
            reasoning_capable: false,
            cooldown_remaining_secs: cooldown,
            avg_latency_ms: None,
            successes: 5,
            failures: 0,
        }
    }

    #[test]
    fn ranks_by_strategy_and_demotes_cooled_down_providers() {
        let input = vec![
            cand("slow-smart", 2, 5, 0),
            cand("fast-mid", 5, 3, 0),
            cand("fastest-cooled", 5, 5, 60),
        ];

        let fastest = rank_candidates(input.clone(), FreeRoutingStrategy::Fastest, &[]);
        assert_eq!(fastest[0].provider_id, "fast-mid");
        assert_eq!(fastest[2].provider_id, "fastest-cooled");

        let smartest = rank_candidates(input.clone(), FreeRoutingStrategy::Smartest, &[]);
        assert_eq!(smartest[0].provider_id, "slow-smart");

        let custom = rank_candidates(
            input,
            FreeRoutingStrategy::Custom,
            &["slow-smart".to_string(), "fast-mid".to_string()],
        );
        assert_eq!(custom[0].provider_id, "slow-smart");
        assert_eq!(custom[1].provider_id, "fast-mid");
    }

    #[test]
    fn record_failure_cools_down_403_and_best_free_skips_cooled_or_local() {
        reset_metrics_for_tests();
        record_failure("gemini-api", 403, Some(60));
        let candidates = configured_free_candidates();
        if let Some(gemini) = candidates.iter().find(|c| c.provider_id == "gemini-api") {
            assert!(gemini.cooldown_remaining_secs > 0);
        }
        if let Some((pid, model)) = select_best_free_provider(FreeRoutingStrategy::Balanced, &[]) {
            assert!(!pid.eq_ignore_ascii_case("openrouter"));
            assert!(!pid.eq_ignore_ascii_case("gemini-api"));
            assert!(!model.trim().is_empty());
        }
        reset_metrics_for_tests();
    }
}
