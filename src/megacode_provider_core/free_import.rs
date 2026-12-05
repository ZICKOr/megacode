//! Importer for FreeLLMAPI-style JSON key exports (`freellmapi-keys.json`)
//! and generic provider key maps.
//!
//! Never prints or logs raw API key values.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::alphacode_provider_env::save_api_keys_to_env_file;
use crate::alphacode_provider_metadata::{normalize_api_base, openai_compatible_profiles};

const CUSTOM_PROVIDERS_FILE: &str = "free-custom-providers.json";
const UNMAPPED_KEYS_FILE: &str = "freellmapi-unmapped.json";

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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct UnmappedImportedKey {
    pub platform: String,
    #[serde(default)]
    pub label: String,
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub dry_run: bool,
    pub total_entries: usize,
    pub valid_entries: usize,
    pub skipped_empty: usize,
    pub invalid_urls: usize,
    pub builtin_providers: BTreeMap<String, usize>,
    pub custom_endpoints: Vec<(String, String, usize)>,
    pub unmapped_platforms: BTreeMap<String, usize>,
}

impl ImportReport {
    pub fn format_summary(&self) -> String {
        let mode = if self.dry_run { " (dry-run)" } else { "" };
        let mut lines = vec![format!(
            "FreeLLMAPI Key Import{mode}: {} entries scanned, {} valid keys, {} empty skipped, {} invalid URLs",
            self.total_entries, self.valid_entries, self.skipped_empty, self.invalid_urls
        )];

        if !self.builtin_providers.is_empty() {
            lines.push(format!(
                "\nBuilt-in providers ({} matched):",
                self.builtin_providers.len()
            ));
            for (id, count) in &self.builtin_providers {
                lines.push(format!("  • {id}: {count} key(s)"));
            }
        }

        if !self.custom_endpoints.is_empty() {
            lines.push(format!(
                "\nCustom OpenAI-compatible endpoints ({}):",
                self.custom_endpoints.len()
            ));
            for (id, url, count) in &self.custom_endpoints {
                lines.push(format!("  • {id} ({url}): {count} key(s)"));
            }
        }

        if !self.unmapped_platforms.is_empty() {
            lines.push(format!(
                "\nUnmapped platforms without baseUrl ({} stored in {UNMAPPED_KEYS_FILE}):",
                self.unmapped_platforms.len()
            ));
            let names: Vec<String> = self
                .unmapped_platforms
                .iter()
                .map(|(p, c)| format!("{p}({c})"))
                .collect();
            lines.push(format!("  {}", names.join(", ")));
        }

        lines.join("\n")
    }
}

#[derive(Debug, Clone)]
struct ParsedKeyEntry {
    platform: String,
    key: String,
    label: String,
    base_url: Option<String>,
}

pub fn map_freellmapi_platform(raw: &str) -> Option<&'static str> {
    let norm = raw.trim().to_ascii_lowercase();
    let candidate = match norm.as_str() {
        "google" | "google-ai-studio" | "aistudio" | "gemini" | "gemini-api" => "gemini-api",
        "groq" => "groq",
        "cerebras" => "cerebras",
        "nvidia" | "nvidia-nim" | "nim" => "nvidia-nim",
        "mistral" | "mistralai" => "mistral",
        "openrouter" => "openrouter",
        "huggingface" | "hf" | "hugging-face" => "huggingface",
        "cohere" | "cohere-ai" => "cohere",
        "cloudflare" | "cloudflare-ai" | "workers-ai" => "cloudflare-ai",
        "github" | "github-models" | "gh-models" => "github-models",
        "sambanova" | "sambanova-cloud" => "sambanova",
        "hyperbolic" => "hyperbolic",
        "siliconflow" | "silicon-flow" => "siliconflow",
        "novita" | "novita-ai" => "novita",
        "llm7" | "llm7.io" => "llm7",
        "pollinations" | "pollinations-ai" => "pollinations",
        "requesty" | "requesty-ai" => "requesty",
        "routeway" | "routeway-ai" => "routeway",
        "electronhub" | "electron-hub" => "electronhub",
        "airforce" | "api-airforce" => "airforce",
        "sealion" | "sea-lion" => "sealion",
        "typhoon" | "opentyphoon" => "typhoon",
        "unorouter" | "uno-router" => "unorouter",
        "zhipu" | "zai" | "z.ai" => "zai",
        "ollama" => "ollama",
        "lmstudio" | "lm-studio" => "lmstudio",
        "deepseek" => "deepseek",
        "together" | "togetherai" => "togetherai",
        "fireworks" => "fireworks",
        "deepinfra" => "deepinfra",
        "xai" | "grok" => "xai",
        "minimax" => "minimax",
        "moonshot" | "moonshotai" => "moonshotai",
        "nebius" => "nebius",
        "baseten" => "baseten",
        "chutes" => "chutes",
        "tokenharbor" | "token-harbor" => "tokenharbor",
        "tokenrouter" => "tokenrouter",
        "opencode" | "opencode-zen" => "opencode",
        "opencode-go" => "opencode-go",
        "302ai" | "302.ai" => "302ai",
        "scaleway" => "scaleway",
        "perplexity" | "pplx" => "perplexity",
        "atria" => "atria",
        _ => norm.as_str(),
    };

    openai_compatible_profiles()
        .iter()
        .find(|p| p.id == candidate)
        .map(|p| p.id)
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

fn parse_entries_from_value(value: &Value) -> Result<Vec<ParsedKeyEntry>> {
    let mut entries = Vec::new();

    if let Some(arr) = value
        .get("keys")
        .and_then(Value::as_array)
        .or_else(|| value.as_array())
    {
        for item in arr {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let platform = obj
                .get("platform")
                .or_else(|| obj.get("provider"))
                .and_then(Value::as_str)
                .unwrap_or("custom")
                .trim()
                .to_string();
            let key = obj
                .get("key")
                .or_else(|| obj.get("apiKey"))
                .or_else(|| obj.get("api_key"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let label = obj
                .get("label")
                .or_else(|| obj.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let base_url = obj
                .get("baseUrl")
                .or_else(|| obj.get("base_url"))
                .or_else(|| obj.get("api_base"))
                .or_else(|| obj.get("url"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            entries.push(ParsedKeyEntry {
                platform,
                key,
                label,
                base_url,
            });
        }
        return Ok(entries);
    }

    if let Some(obj) = value.as_object() {
        for (platform, val) in obj {
            match val {
                Value::String(s) => entries.push(ParsedKeyEntry {
                    platform: platform.clone(),
                    key: s.trim().to_string(),
                    label: String::new(),
                    base_url: None,
                }),
                Value::Array(arr) => {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            entries.push(ParsedKeyEntry {
                                platform: platform.clone(),
                                key: s.trim().to_string(),
                                label: String::new(),
                                base_url: None,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        return Ok(entries);
    }

    anyhow::bail!(
        "Unsupported key file JSON shape; expected object with `keys` array, array, or provider map."
    )
}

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

pub fn import_keys_file(path: &Path, dry_run: bool) -> Result<ImportReport> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read key import file {}", path.display()))?;
    import_keys_json_str(&raw, dry_run)
}

pub fn import_keys_json_str(raw: &str, dry_run: bool) -> Result<ImportReport> {
    let value: Value = serde_json::from_str(raw).context("Invalid JSON in key import file")?;
    let parsed = parse_entries_from_value(&value)?;

    let mut report = ImportReport {
        dry_run,
        total_entries: parsed.len(),
        ..Default::default()
    };

    let mut builtin_buckets: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    // slug -> (display_name, normalized_base_url, keys)
    let mut custom_buckets: BTreeMap<String, (String, String, Vec<String>)> = BTreeMap::new();
    let mut unmapped_buckets: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();

    for entry in parsed {
        if entry.key.is_empty() {
            report.skipped_empty += 1;
            continue;
        }
        report.valid_entries += 1;

        if let Some(canonical_id) = map_freellmapi_platform(&entry.platform) {
            builtin_buckets
                .entry(canonical_id)
                .or_default()
                .push(entry.key);
            continue;
        }

        if let Some(raw_url) = entry.base_url.as_deref() {
            if let Some(normalized) = normalize_api_base(raw_url) {
                let host_hint = url::Url::parse(&normalized)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_string))
                    .unwrap_or_else(|| "custom".to_string());
                let raw_name = if !entry.label.is_empty() {
                    entry.label.clone()
                } else if !entry.platform.eq_ignore_ascii_case("custom")
                    && !entry.platform.is_empty()
                {
                    entry.platform.clone()
                } else {
                    host_hint
                };
                let slug = sanitize_slug(&raw_name);
                let bucket = custom_buckets
                    .entry(slug)
                    .or_insert_with(|| (raw_name, normalized, Vec::new()));
                bucket.2.push(entry.key);
            } else {
                report.invalid_urls += 1;
            }
            continue;
        }

        let plat = if entry.platform.is_empty() {
            "unknown".to_string()
        } else {
            entry.platform.to_ascii_lowercase()
        };
        let bucket = unmapped_buckets
            .entry(plat)
            .or_insert_with(|| (entry.label, Vec::new()));
        bucket.1.push(entry.key);
    }

    for (provider_id, keys) in builtin_buckets {
        let mut deduped = BTreeSet::new();
        let unique_keys: Vec<String> = keys
            .into_iter()
            .filter(|k| deduped.insert(k.clone()))
            .collect();
        let count = unique_keys.len();
        report
            .builtin_providers
            .insert(provider_id.to_string(), count);

        if !dry_run
            && let Some(profile) = openai_compatible_profiles()
                .iter()
                .find(|p| p.id == provider_id)
        {
            save_api_keys_to_env_file(profile.api_key_env, profile.env_file, &unique_keys)?;
        }
    }

    let mut custom_list = if !dry_run {
        load_custom_free_providers()
    } else {
        Vec::new()
    };

    for (slug, (display_name, base_url, keys)) in custom_buckets {
        let mut deduped = BTreeSet::new();
        let unique_keys: Vec<String> = keys
            .into_iter()
            .filter(|k| deduped.insert(k.clone()))
            .collect();
        let count = unique_keys.len();
        let id = format!("custom-{slug}");
        report
            .custom_endpoints
            .push((id.clone(), base_url.clone(), count));

        if !dry_run {
            let env_file = format!("{id}.env");
            let api_key_env = custom_env_key_for_slug(&slug);
            save_api_keys_to_env_file(&api_key_env, &env_file, &unique_keys)?;

            let item = CustomFreeProvider {
                id: id.clone(),
                display_name,
                base_url,
                env_file,
                api_key_env,
                default_model: None,
            };
            if let Some(existing) = custom_list.iter_mut().find(|c| c.id == id) {
                *existing = item;
            } else {
                custom_list.push(item);
            }
        }
    }

    if !dry_run && !custom_list.is_empty() {
        let config_dir = crate::alphacode_storage::app_config_dir()?;
        crate::alphacode_storage::ensure_dir(&config_dir)?;
        let path = config_dir.join(CUSTOM_PROVIDERS_FILE);
        crate::alphacode_storage::write_json(&path, &custom_list)?;
        crate::alphacode_storage::harden_secret_file_permissions(&path);
    }

    for (platform, (_, keys)) in &unmapped_buckets {
        report
            .unmapped_platforms
            .insert(platform.clone(), keys.len());
    }

    if !dry_run && !unmapped_buckets.is_empty() {
        let config_dir = crate::alphacode_storage::app_config_dir()?;
        crate::alphacode_storage::ensure_dir(&config_dir)?;
        let path = config_dir.join(UNMAPPED_KEYS_FILE);
        let mut stored: Vec<UnmappedImportedKey> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        for (platform, (label, keys)) in unmapped_buckets {
            if let Some(existing) = stored.iter_mut().find(|u| u.platform == platform) {
                for k in keys {
                    if !existing.keys.contains(&k) {
                        existing.keys.push(k);
                    }
                }
            } else {
                stored.push(UnmappedImportedKey {
                    platform,
                    label,
                    keys,
                });
            }
        }
        crate::alphacode_storage::write_json(&path, &stored)?;
        crate::alphacode_storage::harden_secret_file_permissions(&path);
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alphacode_base::storage::lock_test_env;

    #[test]
    fn imports_freellmapi_json_with_builtin_multi_keys_custom_and_unmapped() {
        let _lock = lock_test_env();
        let temp = tempfile::tempdir().expect("tempdir");
        let prev = std::env::var_os("MEGACODE_HOME");
        crate::alphacode_core::env::set_var("MEGACODE_HOME", temp.path());

        let payload = serde_json::json!({
            "version": 1,
            "source": "freellmapi",
            "keys": [
                { "platform": "google", "key": "secret-google-1", "label": "g1" },
                { "platform": "google", "key": "secret-google-2", "label": "g2" },
                { "platform": "nvidia", "key": "secret-nv-1", "label": "nv" },
                { "platform": "custom", "key": "secret-c-1", "label": "api.beatapi.io", "baseUrl": "https://api.beatapi.io/v1" },
                { "platform": "some_future_provider", "key": "secret-u-1", "label": "u" }
            ]
        })
        .to_string();

        let report = import_keys_json_str(&payload, false).expect("import");
        assert_eq!(report.total_entries, 5);
        assert_eq!(report.valid_entries, 5);
        assert_eq!(report.builtin_providers.get("gemini-api"), Some(&2));
        assert_eq!(report.builtin_providers.get("nvidia-nim"), Some(&1));
        assert_eq!(report.custom_endpoints.len(), 1);
        assert_eq!(report.custom_endpoints[0].0, "custom-api-beatapi-io");
        assert_eq!(
            report.unmapped_platforms.get("some_future_provider"),
            Some(&1)
        );

        // Summary must never leak secret values!
        let summary = report.format_summary();
        assert!(!summary.contains("secret-google-1"));
        assert!(!summary.contains("secret-c-1"));
        assert!(!summary.contains("secret-u-1"));

        let loaded_google = crate::alphacode_provider_env::load_api_keys_from_env_or_config(
            "GEMINI_API_KEY",
            "gemini.env",
        );
        assert_eq!(loaded_google.len(), 2);

        let customs = load_custom_free_providers();
        assert_eq!(customs.len(), 1);
        assert_eq!(customs[0].base_url, "https://api.beatapi.io/v1");

        if let Some(v) = prev {
            crate::alphacode_core::env::set_var("MEGACODE_HOME", v);
        } else {
            crate::alphacode_core::env::remove_var("MEGACODE_HOME");
        }
    }
}
