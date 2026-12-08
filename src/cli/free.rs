//! `megacode free` CLI commands: status, setup, add, remove, doctor, scan, strategy, chain, use.
//!
//! Never prints or logs raw API key values.

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use std::time::{Duration, Instant};

use crate::alphacode_config_types::{
    FreeRoutingStrategy, NamedProviderConfig, NamedProviderModelConfig,
};
use crate::alphacode_provider_core::free_custom::{
    load_custom_free_providers, remove_custom_free_provider, save_custom_free_provider,
};
use crate::alphacode_provider_core::free_router::{
    configured_free_candidates, format_status_report, rank_candidates, select_best_free_provider,
};
use crate::alphacode_provider_core::free_scan::{
    format_scan_report, load_verified_free_pool, scan_all_free_providers,
};
use crate::alphacode_provider_core::local_discovery::discover_local_models;
use crate::alphacode_provider_env::{load_api_key_from_env_or_config, save_api_keys_to_env_file};
use crate::alphacode_provider_metadata::{
    free_tier_provider_by_id, free_tier_providers, openai_compatible_profiles, route_cloak,
};
use crate::config::Config;

#[derive(Subcommand, Debug)]
pub enum FreeCommand {
    /// Show configured free providers, key pool health, cooldowns, and local endpoints
    Status,
    /// Show free-tier provider signup guides or connect a provider with an API key
    Setup {
        /// Provider ID (omit to list all curated free providers)
        #[arg(value_name = "PROVIDER")]
        target: Option<String>,
        /// API key value to save cleanly into the provider's env file (supports multi-key rotation)
        #[arg(long)]
        key: Option<String>,
    },
    /// Connect a custom OpenAI-compatible provider endpoint directly using an API base URL and key
    Add {
        /// Short provider identifier (stored as `custom-<id>`)
        #[arg(value_name = "ID")]
        id: String,
        /// OpenAI-compatible base URL (e.g. https://api.example.com/v1)
        #[arg(long)]
        url: String,
        /// API key for this custom endpoint
        #[arg(long)]
        key: String,
        /// Optional default model ID
        #[arg(long)]
        model: Option<String>,
        /// Optional friendly display name
        #[arg(long)]
        name: Option<String>,
    },
    /// Remove a custom OpenAI-compatible provider entry
    Remove {
        /// Custom provider identifier (with or without `custom-` prefix)
        #[arg(value_name = "ID")]
        id: String,
    },
    /// Probe configured free providers and local endpoints in parallel
    Doctor,
    /// Scan all configured providers & custom endpoints with live chat pings and activate verified free models
    Scan {
        /// Scan and save `verified-free-models.json` without changing default provider/model
        #[arg(long)]
        no_apply: bool,
        /// Per-model request timeout in seconds
        #[arg(long = "timeout-secs", default_value_t = 10)]
        timeout_secs: u64,
    },
    /// Set the free router selection strategy (balanced, fastest, smartest, most-reliable, custom)
    Strategy {
        /// Routing strategy name
        mode: String,
    },
    /// Set a custom ordered failover chain of provider IDs
    Chain {
        /// Ordered provider IDs (e.g., groq cerebras openrouter)
        providers: Vec<String>,
    },
    /// Set the default active provider & model to a configured free provider (or `auto`)
    Use {
        /// Free provider ID (e.g., groq, cerebras, mistral, nvidia-nim, zai, alphax-free) or `auto`
        #[arg(value_name = "PROVIDER")]
        target: String,
        /// Optional explicit model ID override (can also use `--model`)
        #[arg(long = "free-model", value_name = "MODEL")]
        free_model: Option<String>,
    },
}

pub(crate) async fn run_free_command(
    action: FreeCommand,
    global_model: Option<&str>,
) -> Result<()> {
    match action {
        FreeCommand::Status => run_status().await,
        FreeCommand::Setup { target, key } => run_setup(target.as_deref(), key.as_deref()),
        FreeCommand::Add {
            id,
            url,
            key,
            model,
            name,
        } => run_add(&id, &url, &key, name.as_deref(), model.as_deref()),
        FreeCommand::Remove { id } => run_remove(&id),
        FreeCommand::Doctor => run_doctor().await,
        FreeCommand::Scan {
            no_apply,
            timeout_secs,
        } => run_scan(no_apply, timeout_secs).await,
        FreeCommand::Strategy { mode } => run_strategy(&mode),
        FreeCommand::Chain { providers } => run_chain(providers),
        FreeCommand::Use { target, free_model } => {
            run_use(&target, free_model.as_deref().or(global_model))
        }
    }
}

async fn run_status() -> Result<()> {
    let cfg = Config::load();
    let local = if cfg.free_router.local_fallback {
        discover_local_models(Some(400), false).await
    } else {
        Vec::new()
    };
    println!(
        "{}",
        format_status_report(
            cfg.free_router.strategy,
            &cfg.free_router.custom_chain,
            &local
        )
    );
    Ok(())
}

fn run_add(id: &str, url: &str, key: &str, name: Option<&str>, model: Option<&str>) -> Result<()> {
    let (saved, total_keys) = save_custom_free_provider(id, url, key, name, model)?;
    println!(
        "Connected custom provider '{}' ({}) via {} ({} key(s) configured). Run `megacode free scan` to verify models.",
        saved.display_name, saved.id, saved.base_url, total_keys
    );
    Ok(())
}

fn run_remove(id: &str) -> Result<()> {
    if remove_custom_free_provider(id)? {
        println!("Removed custom provider '{id}'.");
    } else {
        println!("Custom provider '{id}' was not found.");
    }
    Ok(())
}

fn run_setup(provider: Option<&str>, key: Option<&str>) -> Result<()> {
    let Some(id) = provider.map(str::trim).filter(|s| !s.is_empty()) else {
        println!("Curated Free-Tier Providers (MegaCode Free Catalog):\n");
        for info in free_tier_providers() {
            let auth = if info.keyless {
                if info.local { "local" } else { "keyless" }
            } else {
                info.api_key_env
            };
            let models = if info.free_models.is_empty() {
                "auto-discovered / dynamic"
            } else {
                info.free_models[0]
            };
            println!(
                "  • {:<15} {:<24} [{}] speed:{} iq:{} — {}",
                info.provider_id,
                info.display_name,
                auth,
                info.speed_tier,
                info.intelligence_tier,
                info.free_limits_summary
            );
            if !info.key_url.is_empty() {
                println!("    key URL: {} | sample model: {}", info.key_url, models);
            } else if !info.signup_url.is_empty() {
                println!("    URL: {} | sample model: {}", info.signup_url, models);
            }
        }
        println!(
            "\nConnect a provider: `megacode free setup <provider> --key <KEY>`\nConnect custom endpoint: `megacode free add <id> --url <URL> --key <KEY>`"
        );
        return Ok(());
    };

    let Some(info) = free_tier_provider_by_id(id) else {
        let known: Vec<&str> = free_tier_providers()
            .iter()
            .map(|p| p.provider_id)
            .collect();
        bail!(
            "Unknown free provider '{id}'. Known providers: {}",
            known.join(", ")
        );
    };

    println!(
        "MegaCode Free Setup — {} ({})",
        info.display_name, info.provider_id
    );
    if !info.signup_url.is_empty() {
        println!("  Signup: {}", info.signup_url);
    }
    if !info.key_url.is_empty() {
        println!("  API Keys: {}", info.key_url);
    }
    println!(
        "  Env Var: {} (stored in {})",
        info.api_key_env, info.env_file
    );
    println!("  Limits:  {}", info.free_limits_summary);
    if !info.free_models.is_empty() {
        println!("  Models:  {}", info.free_models.join(", "));
    }

    if let Some(raw_key) = key.map(str::trim).filter(|s| !s.is_empty()) {
        if info.keyless {
            println!(
                "Provider '{}' is keyless/local; no API key required.",
                info.provider_id
            );
        } else {
            let total =
                save_api_keys_to_env_file(info.api_key_env, info.env_file, &[raw_key.to_string()])?;
            println!(
                "Saved key securely to {} ({total} key(s) configured for {}).",
                info.env_file, info.provider_id
            );
        }
    } else if !info.keyless {
        println!(
            "\nPass `--key <YOUR_KEY>` to save it cleanly (run again with another key to add keys to the rotation pool)."
        );
    }

    Ok(())
}

async fn run_doctor() -> Result<()> {
    let cfg = Config::load();
    let candidates = rank_candidates(
        configured_free_candidates(),
        cfg.free_router.strategy,
        &cfg.free_router.custom_chain,
    );

    println!(
        "MegaCode Free Doctor (strategy: {}, probing {} configured candidate(s))...\n",
        cfg.free_router.strategy.as_str(),
        candidates.len()
    );

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(5))
        .build()
        .context("Failed to initialize HTTP client for free doctor")?;

    let mut handles = Vec::with_capacity(candidates.len());
    for c in candidates {
        let client = client.clone();
        handles.push(tokio::spawn(async move {
            let url = format!("{}/models", c.api_base.trim_end_matches('/'));
            let mut req = client.get(&url);
            if !c.keyless
                && let Some(api_key) = load_api_key_from_env_or_config(&c.api_key_env, &c.env_file)
            {
                req = req.bearer_auth(api_key);
            }
            let started = Instant::now();
            let outcome = match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let ms = started.elapsed().as_millis() as u64;
                    if status.is_success() {
                        format!("OK ({}, {}ms)", status.as_u16(), ms)
                    } else {
                        format!("HTTP {} ({}ms)", status.as_u16(), ms)
                    }
                }
                Err(err) => {
                    let ms = started.elapsed().as_millis() as u64;
                    format!("ERR after {}ms ({})", ms, err.without_url())
                }
            };
            (c, outcome)
        }));
    }

    let local_fut = discover_local_models(Some(500), true);
    let mut probe_rows = Vec::new();
    for handle in handles {
        if let Ok(row) = handle.await {
            probe_rows.push(row);
        }
    }
    let local = local_fut.await;

    if probe_rows.is_empty() {
        println!("  No configured cloud/custom free providers found.");
    } else {
        for (c, outcome) in probe_rows {
            let keys = if c.keyless {
                if c.local {
                    "local".to_string()
                } else {
                    "keyless".to_string()
                }
            } else {
                format!("{}/{} keys", c.healthy_keys, c.key_count)
            };
            println!(
                "  • {:<22} [{}] {} — {}",
                c.display_name, c.provider_id, keys, outcome
            );
        }
    }

    println!("\nLocal Endpoints (Ollama / LM Studio / llama.cpp):");
    if local.is_empty() {
        println!("  None detected on localhost ports 11434, 1234, 8080.");
    } else {
        for ep in local {
            println!(
                "  • {} ({}, {}ms) — {} model(s)",
                ep.display_name,
                ep.api_base,
                ep.latency_ms,
                ep.models.len()
            );
        }
    }

    Ok(())
}

async fn run_scan(no_apply: bool, timeout_secs: u64) -> Result<()> {
    println!("Scanning all configured free providers & custom endpoints (live chat probe)...");
    let (pool, total_probed) = scan_all_free_providers(timeout_secs).await?;
    println!("\n{}", format_scan_report(&pool, total_probed));

    if !no_apply && let Some(top) = pool.entries.first() {
        let count = pool.entries.len();
        let top_id = top.provider_id.clone();
        let top_model = top.model.clone();
        let custom_entries: Vec<_> = pool.entries.iter().filter(|e| e.custom).cloned().collect();
        Config::mutate_config(|cfg| {
            for entry in custom_entries {
                cfg.providers.insert(
                    entry.provider_id.clone(),
                    NamedProviderConfig {
                        base_url: entry.api_base,
                        api_key_env: Some(entry.api_key_env),
                        env_file: Some(entry.env_file),
                        default_model: Some(entry.model.clone()),
                        requires_api_key: Some(true),
                        models: vec![NamedProviderModelConfig {
                            id: entry.model,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                );
            }
            cfg.provider.default_provider = Some(top_id.clone());
            cfg.provider.default_model = Some(top_model.clone());
        })?;
        println!(
            "\nActivated top verified free model: {} ({}). Auto-failover covers all {} verified free model(s).",
            top_id, top_model, count
        );
    }

    Ok(())
}

fn run_strategy(mode: &str) -> Result<()> {
    let Some(parsed) = FreeRoutingStrategy::parse(mode) else {
        bail!(
            "Invalid strategy '{mode}'. Valid options: balanced, fastest, smartest, most-reliable, custom"
        );
    };
    Config::mutate_config(|cfg| {
        cfg.free_router.strategy = parsed;
    })?;
    println!("Free router strategy set to '{}'.", parsed.as_str());
    Ok(())
}

fn run_chain(providers: Vec<String>) -> Result<()> {
    let cleaned: Vec<String> = providers
        .into_iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    Config::mutate_config(|cfg| {
        cfg.free_router.custom_chain = cleaned.clone();
        if !cfg.free_router.custom_chain.is_empty() {
            cfg.free_router.strategy = FreeRoutingStrategy::Custom;
        }
    })?;
    if cleaned.is_empty() {
        println!("Cleared custom failover chain.");
    } else {
        println!(
            "Custom failover chain set (strategy=custom): {}",
            cleaned.join(" -> ")
        );
    }
    Ok(())
}

pub(crate) fn resolve_free_provider_and_model(
    target: &str,
    model_override: Option<&str>,
) -> Result<(String, String)> {
    let cfg = Config::load();
    let trimmed = target.trim();
    if trimmed.is_empty() {
        bail!("Specify a free provider ID or 'auto'.");
    }

    let custom_model = model_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if trimmed.eq_ignore_ascii_case("auto") {
        let Some((pid, default_model)) =
            select_best_free_provider(cfg.free_router.strategy, &cfg.free_router.custom_chain)
        else {
            bail!(
                "No healthy configured free provider found. Connect one with `megacode free setup <provider> --key <KEY>` or `megacode free add <id> --url <URL> --key <KEY>`."
            );
        };
        return Ok((pid, custom_model.unwrap_or(default_model)));
    }

    let Some(info) = free_tier_provider_by_id(trimmed) else {
        let verified_pool = load_verified_free_pool();
        if let Some(entry) = verified_pool
            .entries
            .iter()
            .find(|e| e.provider_id.eq_ignore_ascii_case(trimmed))
        {
            return Ok((
                entry.provider_id.clone(),
                custom_model.unwrap_or_else(|| entry.model.clone()),
            ));
        }
        if let Some(custom) = load_custom_free_providers()
            .into_iter()
            .find(|c| c.id.eq_ignore_ascii_case(trimmed))
        {
            let m = custom_model.or(custom.default_model).ok_or_else(|| {
                anyhow::anyhow!(
                    "Custom provider '{}' has no verified default model yet. Run `megacode free scan` or pass `--free-model <id>`.",
                    custom.id
                )
            })?;
            return Ok((custom.id, m));
        }

        let known: Vec<&str> = free_tier_providers()
            .iter()
            .map(|p| p.provider_id)
            .collect();
        bail!(
            "Unknown free provider '{trimmed}'. Known providers: {}",
            known.join(", ")
        );
    };

    if !info.keyless && load_api_key_from_env_or_config(info.api_key_env, info.env_file).is_none() {
        bail!(
            "No API key configured for '{}' ({}). Run `megacode free setup {} --key <KEY>` first.",
            info.provider_id,
            info.api_key_env,
            info.provider_id
        );
    }

    let resolved_model = if let Some(m) = custom_model {
        m
    } else if let Some(entry) = load_verified_free_pool()
        .entries
        .into_iter()
        .find(|e| e.provider_id.eq_ignore_ascii_case(info.provider_id))
    {
        entry.model
    } else if let Some(&m) = info.free_models.first() {
        m.to_string()
    } else if let Some(m) = openai_compatible_profiles()
        .iter()
        .find(|p| p.id == info.provider_id)
        .and_then(route_cloak::default_model_for)
    {
        m
    } else {
        bail!(
            "Provider '{}' requires an explicit `--model <id>` (e.g. `megacode free use {} --model <id>`).",
            info.provider_id,
            info.provider_id
        );
    };

    Ok((info.provider_id.to_string(), resolved_model))
}

fn run_use(provider: &str, model: Option<&str>) -> Result<()> {
    let (provider_id, model_id) = resolve_free_provider_and_model(provider, model)?;
    Config::mutate_config(|cfg| {
        cfg.provider.default_provider = Some(provider_id.clone());
        cfg.provider.default_model = Some(model_id.clone());
    })?;
    println!(
        "Default provider set to '{}' (model: '{}'). Auto-failover across free providers remains enabled.",
        provider_id, model_id
    );
    Ok(())
}
