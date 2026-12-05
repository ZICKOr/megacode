//! Per-provider multi-key rotation and 429 cooldown tracker.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const DEFAULT_COOLDOWN_SECS: u64 = 30;
const MAX_COOLDOWN_SECS: u64 = 300;

#[derive(Debug, Clone, Default)]
struct ProviderKeyPoolState {
    next_index: usize,
    cooldowns: HashMap<usize, Instant>,
    strikes: HashMap<usize, u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPoolStatus {
    pub total_keys: usize,
    pub healthy_keys: usize,
    pub cooled_down_keys: usize,
}

static KEY_POOLS: LazyLock<Mutex<HashMap<String, ProviderKeyPoolState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn next_healthy_key(provider_id: &str, keys: &[String]) -> Option<(usize, String)> {
    if keys.is_empty() {
        return None;
    }
    if keys.len() == 1 {
        return Some((0, keys[0].clone()));
    }

    let now = Instant::now();
    let mut pools = KEY_POOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = pools.entry(provider_id.to_ascii_lowercase()).or_default();
    state.cooldowns.retain(|_, until| *until > now);

    let len = keys.len();
    let start = state.next_index % len;
    for offset in 0..len {
        let idx = (start + offset) % len;
        if !state.cooldowns.contains_key(&idx) {
            state.next_index = (idx + 1) % len;
            return Some((idx, keys[idx].clone()));
        }
    }

    // All keys are in cooldown: pick the one whose cooldown expires soonest.
    let soonest_idx = (0..len)
        .min_by_key(|idx| state.cooldowns.get(idx).copied().unwrap_or(now))
        .unwrap_or(0);
    state.next_index = (soonest_idx + 1) % len;
    Some((soonest_idx, keys[soonest_idx].clone()))
}

pub fn mark_key_rate_limited(provider_id: &str, key_index: usize, retry_after_secs: Option<u64>) {
    let mut pools = KEY_POOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = pools.entry(provider_id.to_ascii_lowercase()).or_default();
    let strike = state.strikes.entry(key_index).or_insert(0);
    *strike = strike.saturating_add(1);
    let backoff = DEFAULT_COOLDOWN_SECS
        .saturating_mul(1u64 << (*strike - 1).min(4))
        .min(MAX_COOLDOWN_SECS);
    let secs = retry_after_secs
        .unwrap_or(backoff)
        .clamp(5, MAX_COOLDOWN_SECS);
    state
        .cooldowns
        .insert(key_index, Instant::now() + Duration::from_secs(secs));
}

pub fn mark_key_success(provider_id: &str, key_index: usize) {
    let mut pools = KEY_POOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = pools.get_mut(&provider_id.to_ascii_lowercase()) {
        state.cooldowns.remove(&key_index);
        state.strikes.remove(&key_index);
    }
}

pub fn pool_status(provider_id: &str, total_keys: usize) -> KeyPoolStatus {
    if total_keys == 0 {
        return KeyPoolStatus {
            total_keys: 0,
            healthy_keys: 0,
            cooled_down_keys: 0,
        };
    }
    let now = Instant::now();
    let mut pools = KEY_POOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cooled = pools
        .get_mut(&provider_id.to_ascii_lowercase())
        .map(|state| {
            state
                .cooldowns
                .retain(|idx, until| *idx < total_keys && *until > now);
            state.cooldowns.len()
        })
        .unwrap_or(0);
    KeyPoolStatus {
        total_keys,
        healthy_keys: total_keys.saturating_sub(cooled),
        cooled_down_keys: cooled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_and_skips_cooled_down_keys() {
        let provider = "test_key_pool_provider";
        let keys = vec!["k0".to_string(), "k1".to_string(), "k2".to_string()];

        let (i0, v0) = next_healthy_key(provider, &keys).expect("first");
        assert_eq!((i0, v0.as_str()), (0, "k0"));
        mark_key_rate_limited(provider, 1, Some(60));

        let (i1, v1) = next_healthy_key(provider, &keys).expect("second skips k1");
        assert_eq!((i1, v1.as_str()), (2, "k2"));

        let status = pool_status(provider, keys.len());
        assert_eq!(status.total_keys, 3);
        assert_eq!(status.healthy_keys, 2);
        assert_eq!(status.cooled_down_keys, 1);

        mark_key_success(provider, 1);
        assert_eq!(pool_status(provider, keys.len()).healthy_keys, 3);
    }
}
