//! FreeLLMAPI active model scanner & verified-free-pool cache.
//!
//! Probes every configured free-tier and custom OpenAI-compatible provider,
//! discovers live chat/coding/thinking models, runs a minimal completion ping,
//! and persists verified working `(provider, model)` pairs to
//! `<app_config_dir>/verified-free-models.json`. Never stores or logs raw keys.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

use crate::alphacode_provider_env::load_api_key_from_env_or_config;

use super::free_router::{configured_free_candidates, record_failure, record_success};

const VERIFIED_FREE_POOL_FILE: &str = "verified-free-models.json";
const SCAN_CONCURRENCY: usize = 10;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifiedFreeModel {
    pub provider_id: String,
    pub display_name: String,
    pub api_base: String,
    pub api_key_env: String,
    pub env_file: String,
    pub model: String,
    pub latency_ms: u64,
    #[serde(default)]
    pub custom: bool,
    #[serde(default = "default_tier")]
    pub speed_tier: u8,
    #[serde(default = "default_tier")]
    pub intelligence_tier: u8,
    #[serde(default)]
    pub reasoning_capable: bool,
}

fn default_tier() -> u8 {
    3
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifiedFreePool {
    pub scanned_at_unix: u64,
    pub entries: Vec<VerifiedFreeModel>,
}

static VERIFIED_POOL_CACHE: LazyLock<RwLock<Option<VerifiedFreePool>>> =
    LazyLock::new(|| RwLock::new(None));

fn verified_pool_path() -> Result<PathBuf> {
    Ok(crate::alphacode_storage::app_config_dir()?.join(VERIFIED_FREE_POOL_FILE))
}

pub fn load_verified_free_pool() -> VerifiedFreePool {
    if let Ok(guard) = VERIFIED_POOL_CACHE.read()
        && let Some(cached) = guard.as_ref()
    {
        return cached.clone();
    }

    let loaded = verified_pool_path()
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|raw| serde_json::from_str::<VerifiedFreePool>(&raw).ok())
        .unwrap_or_default();

    if let Ok(mut guard) = VERIFIED_POOL_CACHE.write() {
        *guard = Some(loaded.clone());
    }
    loaded
}

pub fn save_verified_free_pool(pool: &VerifiedFreePool) -> Result<()> {
    let config_dir = crate::alphacode_storage::app_config_dir()?;
    crate::alphacode_storage::ensure_dir(&config_dir)?;
    let path = config_dir.join(VERIFIED_FREE_POOL_FILE);
    crate::alphacode_storage::write_json(&path, pool)?;
    if let Ok(mut guard) = VERIFIED_POOL_CACHE.write() {
        *guard = Some(pool.clone());
    }
    Ok(())
}

pub fn reset_cache_for_tests() {
    if let Ok(mut guard) = VERIFIED_POOL_CACHE.write() {
        *guard = None;
    }
}

pub fn is_reasoning_capable_model(model_id: &str) -> bool {
    let lower = model_id.trim().to_ascii_lowercase();
    const MARKERS: &[&str] = &[
        "r1",
        "reason",
        "thinking",
        "qwq",
        "qwen3",
        "glm-5",
        "glm-4.7",
        "kimi-k",
        "mimo-v",
        "mistral-large",
        "deepseek-v",
        "gpt-oss",
        "o3",
        "o4-mini",
        "codestral",
        "gemini-2.5",
        "claude",
    ];
    MARKERS.iter().any(|m| lower.contains(m))
}

pub fn model_is_chat_candidate(provider_id: &str, model_id: &str) -> bool {
    let trimmed = model_id.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if provider_id.eq_ignore_ascii_case("openrouter")
        && lower != "openrouter/free"
        && !lower.ends_with(":free")
    {
        return false;
    }

    const NON_CHAT_SUBSTRINGS: &[&str] = &[
        "embed",
        "embedding",
        "whisper",
        "tts",
        "stt",
        "audio",
        "speech",
        "transcribe",
        "image",
        "diffusion",
        "flux",
        "sdxl",
        "dall-e",
        "rerank",
        "moderation",
        "guard",
        "ocr",
        "clip",
        "vits",
        "gliner",
        "pii",
        "detector",
        "synthetic-video",
        "orpheus",
        "voxtral",
        "bge-",
        "gte-",
        "e5-",
        "nemoretriever",
        "riva-translate",
        "absolutereality",
        "albedobase",
        "amponyxl",
        "realtime",
        "veo",
        "imagen",
        "sora",
    ];
    !NON_CHAT_SUBSTRINGS.iter().any(|bad| lower.contains(bad))
}

fn candidate_priority(model_id: &str) -> i64 {
    let lower = model_id.to_ascii_lowercase();
    let mut score = 0i64;
    if is_reasoning_capable_model(&lower) {
        score += 100;
    }
    if lower.contains(":free") || lower == "openrouter/free" {
        score += 60;
    }
    if lower.contains("mistral-large")
        || lower.contains("deepseek")
        || lower.contains("kimi")
        || lower.contains("gpt-oss-120b")
        || lower.contains("gemini-2.5-pro")
        || lower.contains("claude")
    {
        score += 50;
    }
    if lower.contains("qwen3")
        || lower.contains("glm-5")
        || lower.contains("codestral")
        || lower.contains("mimo-v")
        || lower.contains("llama-3.3")
    {
        score += 35;
    }
    if lower.contains("flash") || lower.contains("mini") || lower.contains("instant") {
        score += 10;
    }
    if lower.contains("small") || lower.contains("1b") || lower.contains("3b") {
        score -= 10;
    }
    score
}

pub fn pick_candidate_models_for_probe(
    provider_id: &str,
    live_models: &[String],
    curated_default: Option<&str>,
) -> Vec<String> {
    let mut eligible: Vec<String> = live_models
        .iter()
        .map(|s| s.trim())
        .filter(|s| model_is_chat_candidate(provider_id, s))
        .map(str::to_string)
        .collect();

    eligible.sort_by(|a, b| {
        candidate_priority(b)
            .cmp(&candidate_priority(a))
            .then_with(|| a.cmp(b))
    });
    eligible.dedup();

    let mut chosen: Vec<String> = eligible.into_iter().take(2).collect();
    if chosen.is_empty()
        && let Some(def) = curated_default.map(str::trim).filter(|s| !s.is_empty())
        && model_is_chat_candidate(provider_id, def)
    {
        chosen.push(def.to_string());
    } else if chosen.len() < 2
        && let Some(def) = curated_default.map(str::trim).filter(|s| !s.is_empty())
        && model_is_chat_candidate(provider_id, def)
        && !chosen.iter().any(|c| c == def)
    {
        chosen.push(def.to_string());
    }
    chosen
}

async fn fetch_live_models(
    client: &reqwest::Client,
    api_base: &str,
    api_key: Option<&str>,
) -> Vec<String> {
    let url = format!("{}/models", api_base.trim_end_matches('/'));
    let mut req = client.get(&url).timeout(Duration::from_secs(5));
    if let Some(key) = api_key {
        req = req.bearer_auth(key);
    }
    let Ok(resp) = req.send().await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(body) = resp.text().await else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&body) else {
        return Vec::new();
    };
    let Some(arr) = val.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|row| row.get("id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect()
}

fn response_has_valid_choice(body: &str) -> bool {
    let Ok(val) = serde_json::from_str::<Value>(body) else {
        return false;
    };
    if val.get("error").is_some_and(|e| !e.is_null()) {
        return false;
    }
    val.get("choices")
        .and_then(Value::as_array)
        .is_some_and(|choices| !choices.is_empty())
}

pub async fn scan_all_free_providers(timeout_secs: u64) -> Result<(VerifiedFreePool, usize)> {
    let timeout = Duration::from_secs(timeout_secs.clamp(3, 30));
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .build()
        .context("Failed to initialize HTTP client for free scan")?;

    let candidates: Vec<_> = configured_free_candidates()
        .into_iter()
        .filter(|c| !c.local)
        .collect();
    let total_probed = candidates.len();
    let sem = Arc::new(Semaphore::new(SCAN_CONCURRENCY));
    let mut handles = Vec::with_capacity(candidates.len());

    for cand in candidates {
        let client = client.clone();
        let sem = Arc::clone(&sem);
        handles.push(tokio::spawn(async move {
            let Ok(_permit) = sem.acquire_owned().await else {
                return None;
            };
            let api_key = if cand.keyless {
                None
            } else {
                let key = load_api_key_from_env_or_config(&cand.api_key_env, &cand.env_file)?;
                Some(key)
            };

            let live_models = fetch_live_models(&client, &cand.api_base, api_key.as_deref()).await;
            let probe_models = pick_candidate_models_for_probe(
                &cand.provider_id,
                &live_models,
                cand.default_model.as_deref(),
            );
            if probe_models.is_empty() {
                return None;
            }

            let chat_url = format!("{}/chat/completions", cand.api_base.trim_end_matches('/'));
            for model in probe_models {
                let payload = json!({
                    "model": model,
                    "messages": [{"role": "user", "content": "Reply OK"}],
                    "max_tokens": 8,
                    "stream": false
                });
                let mut req = client.post(&chat_url).json(&payload).timeout(timeout);
                if let Some(ref key) = api_key {
                    req = req.bearer_auth(key);
                }
                let started = Instant::now();
                let Ok(resp) = req.send().await else {
                    continue;
                };
                let status = resp.status();
                let latency_ms = started.elapsed().as_millis() as u64;
                if !status.is_success() {
                    record_failure(&cand.provider_id, status.as_u16(), None);
                    continue;
                }
                let Ok(body) = resp.text().await else {
                    continue;
                };
                if response_has_valid_choice(&body) {
                    record_success(&cand.provider_id, latency_ms);
                    return Some(VerifiedFreeModel {
                        provider_id: cand.provider_id,
                        display_name: cand.display_name,
                        api_base: cand.api_base,
                        api_key_env: cand.api_key_env,
                        env_file: cand.env_file,
                        reasoning_capable: is_reasoning_capable_model(&model),
                        model,
                        latency_ms,
                        custom: cand.custom,
                        speed_tier: cand.speed_tier,
                        intelligence_tier: cand.intelligence_tier,
                    });
                }
            }
            None
        }));
    }

    let mut entries = Vec::new();
    for handle in handles {
        if let Ok(Some(verified)) = handle.await {
            entries.push(verified);
        }
    }

    entries.sort_by(|a, b| {
        (!a.reasoning_capable)
            .cmp(&(!b.reasoning_capable))
            .then_with(|| Reverse(a.intelligence_tier).cmp(&Reverse(b.intelligence_tier)))
            .then_with(|| a.latency_ms.cmp(&b.latency_ms))
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });

    let scanned_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let pool = VerifiedFreePool {
        scanned_at_unix,
        entries,
    };
    save_verified_free_pool(&pool)?;
    Ok((pool, total_probed))
}

pub fn format_scan_report(pool: &VerifiedFreePool, total_probed: usize) -> String {
    let mut lines = vec![format!(
        "MegaCode FreeLLMAPI Scan: {} verified working free model(s) out of {} probed provider(s)",
        pool.entries.len(),
        total_probed
    )];
    if pool.entries.is_empty() {
        lines.push("No responsive free chat models were verified in this pass.".to_string());
        return lines.join("\n");
    }
    lines.push(String::new());
    for (idx, e) in pool.entries.iter().enumerate() {
        let tags = match (e.custom, e.reasoning_capable) {
            (true, true) => "custom, thinking/coding",
            (true, false) => "custom",
            (false, true) => "thinking/coding",
            (false, false) => "chat",
        };
        lines.push(format!(
            "  {}. {:<24} [{}] model: {} | {}ms | {}",
            idx + 1,
            e.display_name,
            e.provider_id,
            e.model,
            e.latency_ms,
            tags
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_is_chat_candidate_filters_non_chat_and_openrouter_paid_models() {
        assert!(!model_is_chat_candidate(
            "nvidia-nim",
            "fastino/gliner2-pii"
        ));
        assert!(!model_is_chat_candidate("groq", "whisper-large-v3"));
        assert!(!model_is_chat_candidate(
            "groq",
            "canopylabs/orpheus-v1-english"
        ));
        assert!(!model_is_chat_candidate(
            "nvidia-nim",
            "nvidia/ai-synthetic-video-detector"
        ));
        assert!(model_is_chat_candidate(
            "nvidia-nim",
            "mistralai/mistral-large-4-1t-a52b"
        ));

        assert!(!model_is_chat_candidate(
            "openrouter",
            "deepseek/deepseek-v4.1-flash-1017"
        ));
        assert!(model_is_chat_candidate("openrouter", "openrouter/free"));
        assert!(model_is_chat_candidate(
            "openrouter",
            "deepseek/deepseek-r1:free"
        ));
    }

    #[test]
    fn pick_candidate_models_prefers_coding_reasoning_and_falls_back_to_curated() {
        let live = vec![
            "whisper-large-v3".to_string(),
            "openai/gpt-oss-20b".to_string(),
            "qwen/qwen3.8-27b".to_string(),
        ];
        let picked = pick_candidate_models_for_probe("groq", &live, None);
        assert_eq!(picked[0], "qwen/qwen3.8-27b");
        assert_eq!(picked.len(), 2);

        let fallback = pick_candidate_models_for_probe("custom-x", &[], Some("glm-5"));
        assert_eq!(fallback, vec!["glm-5".to_string()]);
    }
}
