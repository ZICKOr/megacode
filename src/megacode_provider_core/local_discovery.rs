//! Non-blocking local LLM server auto-discovery (Ollama, LM Studio, llama.cpp).

use serde_json::Value;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const DISCOVERY_CACHE_TTL: Duration = Duration::from_secs(60);
const LOCAL_PROBE_TIMEOUT_MS: u64 = 400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredLocalEndpoint {
    pub provider_id: &'static str,
    pub display_name: &'static str,
    pub api_base: &'static str,
    pub models: Vec<String>,
    pub latency_ms: u64,
}

struct DiscoveryCache {
    checked_at: Instant,
    endpoints: Vec<DiscoveredLocalEndpoint>,
}

static LOCAL_DISCOVERY_CACHE: LazyLock<Mutex<Option<DiscoveryCache>>> =
    LazyLock::new(|| Mutex::new(None));

const LOCAL_TARGETS: &[(&str, &str, &str)] = &[
    ("ollama", "Ollama (Local)", "http://127.0.0.1:11434/v1"),
    ("lmstudio", "LM Studio (Local)", "http://127.0.0.1:1234/v1"),
    (
        "dragonmeta",
        "llama.cpp / Dragonmeta (Local)",
        "http://127.0.0.1:8080/v1",
    ),
];

/// Parse model IDs from an OpenAI-compatible `/v1/models` JSON response.
pub fn parse_models_payload(body: &str) -> Vec<String> {
    let Ok(val) = serde_json::from_str::<Value>(body) else {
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

pub async fn discover_local_models(
    timeout_ms: Option<u64>,
    force_refresh: bool,
) -> Vec<DiscoveredLocalEndpoint> {
    if !force_refresh
        && let Ok(guard) = LOCAL_DISCOVERY_CACHE.lock()
        && let Some(cache) = guard.as_ref()
        && cache.checked_at.elapsed() < DISCOVERY_CACHE_TTL
    {
        return cache.endpoints.clone();
    }

    let timeout = Duration::from_millis(timeout_ms.unwrap_or(LOCAL_PROBE_TIMEOUT_MS));
    let Ok(client) = reqwest::Client::builder()
        .connect_timeout(timeout)
        .timeout(timeout)
        .build()
    else {
        return Vec::new();
    };

    let mut handles = Vec::with_capacity(LOCAL_TARGETS.len());
    for &(provider_id, display_name, api_base) in LOCAL_TARGETS {
        let client = client.clone();
        handles.push(tokio::spawn(async move {
            let url = format!("{}/models", api_base.trim_end_matches('/'));
            let started = Instant::now();
            let resp = client.get(&url).send().await.ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let body = resp.text().await.ok()?;
            let models = parse_models_payload(&body);
            Some(DiscoveredLocalEndpoint {
                provider_id,
                display_name,
                api_base,
                models,
                latency_ms: started.elapsed().as_millis() as u64,
            })
        }));
    }

    let mut found = Vec::new();
    for handle in handles {
        if let Ok(Some(ep)) = handle.await {
            found.push(ep);
        }
    }

    if let Ok(mut guard) = LOCAL_DISCOVERY_CACHE.lock() {
        *guard = Some(DiscoveryCache {
            checked_at: Instant::now(),
            endpoints: found.clone(),
        });
    }

    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openai_compat_models_payload() {
        let payload = r#"{
            "object": "list",
            "data": [
                {"id": "qwen2.5-coder:7b", "object": "model"},
                {"id": "llama3.2:latest", "object": "model"}
            ]
        }"#;
        let models = parse_models_payload(payload);
        assert_eq!(models, vec!["qwen2.5-coder:7b", "llama3.2:latest"]);
        assert!(parse_models_payload("not json").is_empty());
    }
}
