use super::*;
use crate::cli::commands::provider_setup::{
    ProviderAddOptions, configure_provider_profile, discover_models,
};

fn options(request: BridgeRequest) -> ProviderAddOptions {
    ProviderAddOptions {
        name: request.provider.unwrap_or_default(),
        base_url: request.api_base.unwrap_or_default(),
        api_key: request.api_key,
        model: request.model.unwrap_or_default(),
        ..Default::default()
    }
}

pub(super) async fn discover(mut request: BridgeRequest) -> Value {
    let id = request.request_id.take();
    match discover_models(&options(request)).await {
        Ok(ids) => {
            json!({"ok": true, "action": "compatible_discover", "request_id": id, "catalog": ids})
        }
        Err(e) => {
            json!({"ok": false, "action": "compatible_discover", "request_id": id, "error": e.to_string()})
        }
    }
}

pub(super) fn add(mut request: BridgeRequest) -> Result<()> {
    let catalog: Vec<String> = serde_json::from_value(request.value.take().unwrap_or(json!([])))?;
    configure_provider_profile(options(request), catalog)?;
    Ok(())
}

pub(super) fn list() -> Value {
    // Whitelist response fields. Legacy profiles can have inline credentials.
    let mut profiles = Vec::new();
    for (name, profile) in &crate::config::config().providers {
        if profile.provider_type != crate::config::NamedProviderType::OpenAiCompatible {
            continue;
        }
        let host = url::Url::parse(&profile.base_url)
            .ok()
            .map(|url| url.origin().ascii_serialization())
            .unwrap_or_default();
        let mut seen = std::collections::HashSet::new();
        let mut ids: Vec<&str> = profile
            .default_model
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .into_iter()
            .chain(profile.models.iter().map(|model| model.id.trim()))
            .filter(|id| !id.is_empty() && seen.insert(*id))
            .collect();
        ids.shrink_to_fit();
        profiles.push(json!({"name": name, "origin": host, "ids": ids}));
    }
    json!({"ok": true, "action": "compatible_profiles", "profiles": profiles})
}
