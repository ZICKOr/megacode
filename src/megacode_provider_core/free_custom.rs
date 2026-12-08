//! Custom OpenAI-compatible free-tier provider registry (`free-custom-providers.json`).
//!
//! Stores user-configured custom OpenAI-compatible hosts connected directly via
//! CLI/TUI commands without external JSON key exports. Never prints or logs raw
//! API key values.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::alphacode_provider_env::save_api_keys_to_env_file;
use crate::alphacode_provider_metadata::normalize_api_base;

const CUSTOM_PROVIDERS_FILE: &str = "free-custom-providers.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CustomFreeProvider {
    pub id: String,
    pub display_name: String,
    pub base_url: String,
    pub env_file: String,
    pub api_key_env: String,
    #[serde(default)]
    pub default_model: Option<String>,
}

fn sanitize_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "custom-endpoint".to_string()
    } else {
        trimmed
    }
}

fn canonical_custom_id(raw: &str) -> (String, String) {
    let slug = sanitize_slug(raw);
    let clean_slug = slug.strip_prefix("custom-").unwrap_or(&slug).to_string();
    let clean_slug = if clean_slug.is_empty() {
        "endpoint".to_string()
    } else {
        clean_slug
    };
    (format!("custom-{clean_slug}"), clean_slug)
}

fn custom_env_key_for_slug(slug: &str) -> String {
    let upper: String = slug
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("CUSTOM_{upper}_API_KEY")
}

/// Load all directly connected custom OpenAI-compatible providers.
pub fn load_custom_free_providers() -> Vec<CustomFreeProvider> {
    let Ok(dir) = crate::alphacode_storage::app_config_dir() else {
        return Vec::new();
    };
    let path = dir.join(CUSTOM_PROVIDERS_FILE);
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn write_custom_free_providers(list: &[CustomFreeProvider]) -> Result<()> {
    let config_dir = crate::alphacode_storage::app_config_dir()?;
    crate::alphacode_storage::ensure_dir(&config_dir)?;
    let path = config_dir.join(CUSTOM_PROVIDERS_FILE);
    crate::alphacode_storage::write_json(&path, list)?;
    crate::alphacode_storage::harden_secret_file_permissions(&path);
    Ok(())
}

/// Connect (or update) a custom OpenAI-compatible provider directly from CLI/TUI inputs.
/// Saves the API key into its dedicated `.env` pool (supporting multi-key rotation)
/// and upserts its metadata in `free-custom-providers.json`.
pub fn save_custom_free_provider(
    id: &str,
    base_url: &str,
    api_key: &str,
    display_name: Option<&str>,
    default_model: Option<&str>,
) -> Result<(CustomFreeProvider, usize)> {
    let trimmed_id = id.trim();
    if trimmed_id.is_empty() {
        bail!("Provider id cannot be empty.");
    }
    let key = api_key.trim();
    if key.is_empty() {
        bail!("API key cannot be empty.");
    }
    let Some(normalized_url) = normalize_api_base(base_url.trim()) else {
        bail!(
            "Invalid base URL '{base_url}'. Expected an http:// or https:// OpenAI-compatible endpoint."
        );
    };
    if !(normalized_url.starts_with("https://") || normalized_url.starts_with("http://")) {
        bail!(
            "Invalid base URL '{base_url}'. Expected an http:// or https:// OpenAI-compatible endpoint."
        );
    }

    let (canonical_id, clean_slug) = canonical_custom_id(trimmed_id);
    let env_file = format!("{canonical_id}.env");
    let api_key_env = custom_env_key_for_slug(&clean_slug);
    let total_keys = save_api_keys_to_env_file(&api_key_env, &env_file, &[key.to_string()])?;

    let display_name = display_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed_id)
        .to_string();
    let default_model = default_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut custom_list = load_custom_free_providers();
    let item = CustomFreeProvider {
        id: canonical_id.clone(),
        display_name,
        base_url: normalized_url,
        env_file,
        api_key_env,
        default_model,
    };
    if let Some(existing) = custom_list.iter_mut().find(|c| c.id == canonical_id) {
        if item.default_model.is_none() && existing.default_model.is_some() {
            let preserved = existing.default_model.clone();
            *existing = CustomFreeProvider {
                default_model: preserved,
                ..item.clone()
            };
        } else {
            *existing = item.clone();
        }
    } else {
        custom_list.push(item.clone());
    }
    write_custom_free_providers(&custom_list)?;

    Ok((item, total_keys))
}

/// Remove a custom OpenAI-compatible provider entry by exact id or slug.
pub fn remove_custom_free_provider(id: &str) -> Result<bool> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }
    let (canonical_id, _) = canonical_custom_id(trimmed);
    let mut custom_list = load_custom_free_providers();
    let before = custom_list.len();
    custom_list.retain(|entry| {
        !entry.id.eq_ignore_ascii_case(trimmed) && !entry.id.eq_ignore_ascii_case(&canonical_id)
    });
    if custom_list.len() == before {
        return Ok(false);
    }
    write_custom_free_providers(&custom_list)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alphacode_base::storage::lock_test_env;

    struct HomeGuard(Option<std::ffi::OsString>);

    impl Drop for HomeGuard {
        fn drop(&mut self) {
            if let Some(prev) = self.0.take() {
                crate::alphacode_core::env::set_var("MEGACODE_HOME", prev);
            } else {
                crate::alphacode_core::env::remove_var("MEGACODE_HOME");
            }
        }
    }

    #[test]
    fn saves_loads_and_removes_custom_free_provider() {
        let _lock = lock_test_env();
        let temp = tempfile::tempdir().expect("tempdir");
        let _guard = HomeGuard(std::env::var_os("MEGACODE_HOME"));
        crate::alphacode_core::env::set_var("MEGACODE_HOME", temp.path());

        let (saved, total_keys) = save_custom_free_provider(
            "beatapi",
            "https://api.beatapi.io/v1",
            "secret-custom-key-1",
            Some("BeatAPI"),
            Some("llama-3.3-70b"),
        )
        .expect("save custom provider");
        assert_eq!(saved.id, "custom-beatapi");
        assert_eq!(saved.display_name, "BeatAPI");
        assert_eq!(saved.base_url, "https://api.beatapi.io/v1");
        assert_eq!(saved.default_model.as_deref(), Some("llama-3.3-70b"));
        assert_eq!(total_keys, 1);

        let loaded = load_custom_free_providers();
        assert_eq!(loaded, vec![saved]);

        let loaded_keys = crate::alphacode_provider_env::load_api_keys_from_env_or_config(
            "CUSTOM_BEATAPI_API_KEY",
            "custom-beatapi.env",
        );
        assert_eq!(loaded_keys, vec!["secret-custom-key-1".to_string()]);

        assert!(remove_custom_free_provider("beatapi").expect("remove by slug"));
        assert!(load_custom_free_providers().is_empty());
        assert!(!remove_custom_free_provider("beatapi").expect("remove missing"));
    }

    #[test]
    fn rejects_invalid_base_url_or_empty_key() {
        let _lock = lock_test_env();
        let temp = tempfile::tempdir().expect("tempdir");
        let _guard = HomeGuard(std::env::var_os("MEGACODE_HOME"));
        crate::alphacode_core::env::set_var("MEGACODE_HOME", temp.path());

        assert!(
            save_custom_free_provider("bad", "ftp://invalid.example", "k1", None, None).is_err()
        );
        assert!(
            save_custom_free_provider("bad", "https://api.example.com/v1", "   ", None, None)
                .is_err()
        );
    }
}
