use anyhow::{Context, Result};
use serde::Serialize;
use std::io::Read;
use std::path::PathBuf;

use crate::cli::args::ProviderAuthArg;
use crate::config::{
    Config, NamedProviderAuth, NamedProviderConfig, NamedProviderModelConfig, NamedProviderType,
};
use crate::megacode_base::provider_catalog::{
    api_base_uses_localhost, is_safe_env_file_name, is_safe_env_key_name, normalize_api_base,
    resolve_login_provider, save_env_value_to_env_file,
};

#[derive(Default)]
pub(crate) struct ProviderAddOptions {
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub discover: bool,
    pub context_window: Option<usize>,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub api_key_stdin: bool,
    pub no_api_key: bool,
    pub auth: Option<ProviderAuthArg>,
    pub auth_header: Option<String>,
    pub env_file: Option<String>,
    pub set_default: bool,
    pub overwrite: bool,
    pub provider_routing: bool,
    pub model_catalog: bool,
    pub json: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct ProviderSetupReport {
    status: &'static str,
    profile: String,
    config_path: String,
    api_base: String,
    model: String,
    models: Vec<String>,
    api_key_env: Option<String>,
    env_file: Option<String>,
    env_file_path: Option<String>,
    api_key_stored: bool,
    auth: String,
    default_set: bool,
    run_command: String,
    auth_test_command: String,
}

pub(crate) async fn run_provider_add_command(mut options: ProviderAddOptions) -> Result<()> {
    let emit_json = options.json;
    let models = if options.discover || options.model.is_empty() {
        options.api_key = read_api_key(&options)?;
        options.api_key_stdin = false;
        let models = discover_models(&options).await?;
        if options.model.is_empty() {
            options.model = models[0].clone();
        }
        models
    } else {
        Vec::new()
    };
    let report = configure_provider_profile(options, models)?;

    if emit_json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("Added provider profile '{}'", report.profile);
        println!("  config: {}", report.config_path);
        println!("  base:   {}", report.api_base);
        println!("  model:  {}", report.model);
        if report.models.len() > 1 {
            println!("  available: {}", report.models.join(", "));
        }
        println!("  auth:   {}", report.auth);
        if let Some(env_file_path) = &report.env_file_path {
            if report.api_key_stored {
                println!(
                    "  key:    {} in {}",
                    report.api_key_env.as_deref().unwrap_or("API key"),
                    env_file_path
                );
            } else {
                println!(
                    "  key:    {} (also reads {})",
                    report.api_key_env.as_deref().unwrap_or("API key"),
                    env_file_path
                );
            }
        } else if let Some(api_key_env) = &report.api_key_env {
            println!("  key:    environment variable {}", api_key_env);
        }
        if report.default_set {
            println!("  default: yes");
        }
        println!();
        println!("Run:       {}", report.run_command);
        println!("Validate:  {}", report.auth_test_command);
    }

    Ok(())
}

fn checked_base(raw: &str) -> Result<String> {
    let base = normalize_api_base(raw).context("Use an HTTPS base URL or a local HTTP endpoint")?;
    let url = url::Url::parse(&base)?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        anyhow::bail!(
            "Use a base URL without credentials, query, or fragment; enter the API key separately"
        );
    }
    Ok(base)
}

fn valid_model(id: &str) -> bool {
    id.len() <= 256
        && !id.chars().any(char::is_control)
        && crate::megacode_provider_core::is_listable_model_name(id)
}

pub(crate) async fn discover_models(options: &ProviderAddOptions) -> Result<Vec<String>> {
    let name = validate_profile_name(&options.name)?;
    ensure_profile_name_not_reserved(&name)?;
    let base = checked_base(&options.base_url)?;
    let url = crate::megacode_provider_metadata::openai_compat_models_url(&base)
        .context("Invalid model catalog URL")?;
    let key = options
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let auth = resolve_auth_mode(options, key, &base)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(12))
        .build()?;
    let mut request = client.get(url);
    if !matches!(auth, NamedProviderAuth::None) {
        // Only consult a key source the user explicitly selected for this URL.
        let key = if let Some(key) = key {
            key.to_owned()
        } else if options.api_key_env.is_some() || options.env_file.is_some() {
            let env = resolve_api_key_env(&name, options.api_key_env.as_deref())?;
            let from_env = options
                .api_key_env
                .as_ref()
                .and_then(|_| std::env::var(&env).ok())
                .filter(|value| !value.trim().is_empty());
            let from_file = options
                .env_file
                .as_deref()
                .map(|file| resolve_env_file(&name, Some(file)))
                .transpose()?;
            from_env
                .or_else(|| {
                    from_file.as_deref().and_then(|file| {
                        crate::megacode_provider_env::load_env_value_from_config_file(&env, file)
                    })
                })
                .context("No API key found in the selected key source")?
        } else {
            anyhow::bail!("Enter an API key for this provider");
        };
        request = if matches!(auth, NamedProviderAuth::Header) {
            request.header(options.auth_header.as_deref().unwrap_or("api-key"), key)
        } else {
            request.bearer_auth(key)
        };
    }
    let response = request.send().await.map_err(|err| {
        if err.is_timeout() {
            anyhow::anyhow!("Model discovery timed out")
        } else {
            anyhow::anyhow!("Cannot reach /models. Check the endpoint and authentication settings")
        }
    })?;
    if !response.status().is_success() {
        anyhow::bail!(
            "GET /models returned HTTP {}. Check the base URL and API key, or enter a model ID manually.",
            response.status().as_u16()
        );
    }
    let body = crate::megacode_provider_core::read_body_capped_text(response, 8 * 1024 * 1024)
        .await
        .map_err(|_| anyhow::anyhow!("Could not read the model catalog"))?;
    let catalog =
        crate::megacode_provider_openrouter_runtime::parse_openai_compatible_models_response(&body)
            .map_err(|_| anyhow::anyhow!("No models found. Enter a model ID manually."))?;
    let mut seen = std::collections::HashSet::new();
    let models: Vec<_> = catalog
        .into_iter()
        .map(|m| m.id)
        .filter(|id| valid_model(id) && seen.insert(id.clone()))
        .collect();
    if models.is_empty() || models.len() > 4096 {
        anyhow::bail!("Expected 1–4096 valid model IDs. Enter a model ID manually.");
    }
    Ok(models)
}

pub(crate) fn configure_provider_profile(
    options: ProviderAddOptions,
    models: Vec<String>,
) -> Result<ProviderSetupReport> {
    let name = validate_profile_name(&options.name)?;
    ensure_profile_name_not_reserved(&name)?;
    let api_base = checked_base(&options.base_url)?;
    let model = options.model.trim().to_string();
    if !valid_model(&model) || models.len() > 4096 || models.iter().any(|id| !valid_model(id)) {
        anyhow::bail!("Invalid model ID or catalog size");
    }
    if matches!(options.context_window, Some(0)) {
        anyhow::bail!("--context-window must be greater than 0");
    }

    let api_key = read_api_key(&options)?;
    let auth = resolve_auth_mode(&options, api_key.as_deref(), &api_base)?;
    let uses_auth = !matches!(auth, NamedProviderAuth::None);

    if !uses_auth && options.auth_header.is_some() {
        anyhow::bail!("--auth-header can only be used with --auth api-key");
    }
    if !matches!(auth, NamedProviderAuth::Header) && options.auth_header.is_some() {
        anyhow::bail!("--auth-header requires --auth api-key");
    }

    let api_key_env = if uses_auth {
        Some(resolve_api_key_env(&name, options.api_key_env.as_deref())?)
    } else {
        None
    };

    let env_file = if uses_auth && (api_key.is_some() || options.env_file.is_some()) {
        Some(resolve_env_file(&name, options.env_file.as_deref())?)
    } else {
        None
    };

    if uses_auth
        && api_key.is_none()
        && options.api_key_env.is_none()
        && options.env_file.is_none()
        && !api_base_uses_localhost(&api_base)
    {
        anyhow::bail!(
            "Remote provider '{}' needs an API key source. Use --api-key-env NAME, --api-key-stdin, --api-key VALUE, or --auth none if this endpoint truly needs no auth.",
            name
        );
    }

    if api_key
        .as_deref()
        .is_some_and(|key| key.chars().any(char::is_control))
    {
        anyhow::bail!("An API key must be a single line");
    }
    let api_key_stored = api_key.is_some() && env_file.is_some();
    let mut seen = std::collections::HashSet::new();
    let models: Vec<_> = std::iter::once(model.clone())
        .chain(models)
        .filter(|id| seen.insert(id.clone()))
        .collect();

    let profile = NamedProviderConfig {
        provider_type: NamedProviderType::OpenAiCompatible,
        base_url: api_base.clone(),
        api: None,
        auth: auth.clone(),
        auth_header: match auth {
            NamedProviderAuth::Header => options
                .auth_header
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToString::to_string),
            _ => None,
        },
        api_key_env: api_key_env.clone(),
        api_key: None,
        env_file: env_file.clone(),
        default_model: Some(model.clone()),
        requires_api_key: Some(uses_auth),
        provider_routing: options.provider_routing,
        model_catalog: options.model_catalog,
        allow_provider_pinning: options.provider_routing,
        models: models
            .iter()
            .map(|id| NamedProviderModelConfig {
                id: id.clone(),
                context_window: if id == &model {
                    options.context_window
                } else {
                    None
                },
                input: Vec::new(),
            })
            .collect(),
        extra_body: None,
        supports_reasoning_effort: None,
    };

    let _guard = Config::write_lock();
    let config_path = Config::path().ok_or_else(|| anyhow::anyhow!("No config path"))?;
    let content = match std::fs::read_to_string(&config_path) {
        Ok(content) => content,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let existing = parse_config_or_default(&content).with_context(|| {
        format!(
            "failed to parse existing config at {}",
            config_path.display()
        )
    })?;
    if existing.providers.contains_key(&name) && !options.overwrite {
        anyhow::bail!(
            "Provider profile '{}' already exists. Re-run with --overwrite to replace it.",
            name
        );
    }
    for (other, saved) in &existing.providers {
        if other != &name
            && (other.eq_ignore_ascii_case(&name)
                || api_key_env
                    .as_ref()
                    .is_some_and(|key| saved.api_key_env.as_ref() == Some(key)))
        {
            anyhow::bail!(
                "Profile or key name conflicts with '{other}'. Choose a distinct profile name and API key variable."
            );
        }
    }

    let mut updated = if options.overwrite {
        remove_named_provider_sections(&content, &name)
    } else {
        content
    };
    if options.set_default {
        updated = upsert_provider_defaults(updated, &name, &model);
    }
    updated = append_profile_section(updated, &name, &profile);

    toml::from_str::<Config>(&updated).with_context(|| {
        format!(
            "generated provider config for '{}' was not valid TOML",
            name
        )
    })?;

    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Validate the entire config before touching the private key file: a
    // rejected duplicate must never change the working provider's key.
    if let (Some(key), Some(env_key), Some(file_name)) = (
        api_key.as_deref(),
        api_key_env.as_deref(),
        env_file.as_deref(),
    ) {
        save_env_value_to_env_file(env_key, file_name, Some(key))?;
    }
    crate::megacode_storage::write_bytes(&config_path, updated.as_bytes())?;
    Config::invalidate_cache();

    let env_file_path = env_file
        .as_deref()
        .map(|file| crate::storage::app_config_dir().map(|dir| dir.join(file)))
        .transpose()?
        .map(path_to_string);

    Ok(ProviderSetupReport {
        status: "ok",
        profile: name.clone(),
        config_path: path_to_string(config_path),
        api_base,
        model: model.clone(),
        models,
        api_key_env,
        env_file,
        env_file_path,
        api_key_stored,
        auth: auth_label(&auth).to_string(),
        default_set: options.set_default,
        run_command: format!(
            "megacode --provider-profile {} --model {} run 'hello'",
            shell_quote(&name),
            shell_quote(&model)
        ),
        auth_test_command: format!(
            "megacode --provider-profile {} auth-test --prompt {}",
            shell_quote(&name),
            shell_quote("Reply exactly MEGACODE_PROVIDER_SETUP_OK")
        ),
    })
}

fn parse_config_or_default(content: &str) -> Result<Config> {
    if content.trim().is_empty() {
        Ok(Config::default())
    } else {
        Ok(toml::from_str::<Config>(content)?)
    }
}

fn validate_profile_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() {
        anyhow::bail!("provider profile name cannot be empty");
    }
    if name.len() > 64 {
        anyhow::bail!("provider profile name must be at most 64 characters");
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        anyhow::bail!("provider profile name cannot be empty");
    };
    if !first.is_ascii_alphanumeric() {
        anyhow::bail!("provider profile name must start with a letter or number");
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        anyhow::bail!("provider profile name may only contain ASCII letters, numbers, '-' and '_'");
    }
    Ok(name.to_string())
}

fn ensure_profile_name_not_reserved(name: &str) -> Result<()> {
    const RESERVED_PROVIDER_NAMES: &[&str] = &[
        "auto",
        "claude-subprocess",
        "compat",
        "custom",
        "azure-openai",
        "aoai",
    ];
    if resolve_login_provider(name).is_some()
        || crate::provider_catalog::openai_compatible_profile_by_id(name).is_some()
        || RESERVED_PROVIDER_NAMES
            .iter()
            .any(|reserved| name.eq_ignore_ascii_case(reserved))
    {
        anyhow::bail!(
            "'{}' is a built-in provider id or alias. Choose a non-reserved profile name such as '{}-api'.",
            name,
            name
        );
    }
    Ok(())
}

fn read_api_key(options: &ProviderAddOptions) -> Result<Option<String>> {
    if options.api_key_stdin {
        let mut input = String::new();
        std::io::stdin().read_to_string(&mut input)?;
        let key = input.trim().to_string();
        if key.is_empty() {
            anyhow::bail!("--api-key-stdin was set, but stdin was empty");
        }
        Ok(Some(key))
    } else {
        Ok(options
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(ToString::to_string))
    }
}

fn resolve_auth_mode(
    options: &ProviderAddOptions,
    api_key: Option<&str>,
    api_base: &str,
) -> Result<NamedProviderAuth> {
    if options.no_api_key {
        return Ok(NamedProviderAuth::None);
    }
    if matches!(options.auth, Some(ProviderAuthArg::None)) {
        if api_key.is_some() || options.api_key_env.is_some() || options.env_file.is_some() {
            anyhow::bail!("--auth none cannot be combined with API key options");
        }
        return Ok(NamedProviderAuth::None);
    }
    if options.auth.is_none()
        && api_key.is_none()
        && options.api_key_env.is_none()
        && options.env_file.is_none()
        && api_base_uses_localhost(api_base)
    {
        return Ok(NamedProviderAuth::None);
    }

    Ok(match options.auth.unwrap_or(ProviderAuthArg::Bearer) {
        ProviderAuthArg::Bearer => NamedProviderAuth::Bearer,
        ProviderAuthArg::ApiKey => NamedProviderAuth::Header,
        ProviderAuthArg::None => NamedProviderAuth::None,
    })
}

fn resolve_api_key_env(name: &str, configured: Option<&str>) -> Result<String> {
    let env_name = configured
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| derived_api_key_env(name));
    if !is_safe_env_key_name(&env_name) {
        anyhow::bail!(
            "Invalid --api-key-env '{}'. Use uppercase letters, numbers, and underscores only.",
            env_name
        );
    }
    Ok(env_name)
}

fn resolve_env_file(name: &str, configured: Option<&str>) -> Result<String> {
    let file = configured
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("provider-{}.env", name));
    if !is_safe_env_file_name(&file) {
        anyhow::bail!(
            "Invalid --env-file '{}'. Use a file name only, with letters, numbers, '.', '_' or '-'.",
            file
        );
    }
    Ok(file)
}

fn derived_api_key_env(name: &str) -> String {
    let suffix = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect::<String>();
    format!("MEGACODE_PROVIDER_{}_API_KEY", suffix)
}

fn append_profile_section(
    mut content: String,
    name: &str,
    profile: &NamedProviderConfig,
) -> String {
    if !content.trim().is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    if !content.is_empty() && !content.ends_with("\n\n") {
        content.push('\n');
    }

    content.push_str(&format!("[providers.{name}]\n"));
    content.push_str("type = \"openai-compatible\"\n");
    content.push_str(&format!("base_url = {}\n", toml_quote(&profile.base_url)));
    content.push_str(&format!(
        "auth = {}\n",
        toml_quote(auth_label(&profile.auth))
    ));
    if let Some(header) = profile.auth_header.as_deref() {
        content.push_str(&format!("auth_header = {}\n", toml_quote(header)));
    }
    if let Some(api_key_env) = profile.api_key_env.as_deref() {
        content.push_str(&format!("api_key_env = {}\n", toml_quote(api_key_env)));
    }
    if let Some(env_file) = profile.env_file.as_deref() {
        content.push_str(&format!("env_file = {}\n", toml_quote(env_file)));
    }
    if let Some(default_model) = profile.default_model.as_deref() {
        content.push_str(&format!("default_model = {}\n", toml_quote(default_model)));
    }
    if let Some(requires_api_key) = profile.requires_api_key {
        content.push_str(&format!("requires_api_key = {requires_api_key}\n"));
    }
    if profile.provider_routing {
        content.push_str("provider_routing = true\nallow_provider_pinning = true\n");
    }
    if profile.model_catalog {
        content.push_str("model_catalog = true\n");
    }

    for model in &profile.models {
        content.push_str(&format!("\n[[providers.{name}.models]]\n"));
        content.push_str(&format!("id = {}\n", toml_quote(&model.id)));
        if let Some(limit) = model.context_window {
            content.push_str(&format!("context_window = {limit}\n"));
        }
    }

    content
}

fn upsert_provider_defaults(content: String, profile: &str, model: &str) -> String {
    let mut lines = split_lines_lossy(&content);
    let provider_idx = lines.iter().position(|line| line.trim() == "[provider]");

    let Some(idx) = provider_idx else {
        let mut prefix = String::from("[provider]\n");
        prefix.push_str(&format!("default_provider = {}\n", toml_quote(profile)));
        prefix.push_str(&format!("default_model = {}\n\n", toml_quote(model)));
        if content.trim().is_empty() {
            return prefix;
        }
        return format!("{prefix}{}", content.trim_start_matches('\n'));
    };

    let end = lines
        .iter()
        .enumerate()
        .skip(idx + 1)
        .find(|(_, line)| is_toml_header(line))
        .map(|(line_idx, _)| line_idx)
        .unwrap_or(lines.len());

    upsert_key_in_range(
        &mut lines,
        idx + 1,
        end,
        "default_provider",
        &toml_quote(profile),
    );
    let end = lines
        .iter()
        .enumerate()
        .skip(idx + 1)
        .find(|(_, line)| is_toml_header(line))
        .map(|(line_idx, _)| line_idx)
        .unwrap_or(lines.len());
    upsert_key_in_range(
        &mut lines,
        idx + 1,
        end,
        "default_model",
        &toml_quote(model),
    );

    join_lines(lines)
}

fn upsert_key_in_range(lines: &mut Vec<String>, start: usize, end: usize, key: &str, value: &str) {
    for line in lines.iter_mut().take(end).skip(start) {
        if line_has_toml_key(line, key) {
            *line = format!("{key} = {value}");
            return;
        }
    }
    lines.insert(end, format!("{key} = {value}"));
}

fn remove_named_provider_sections(content: &str, name: &str) -> String {
    let lines = split_lines_lossy(content);
    let mut kept = Vec::with_capacity(lines.len());
    let mut skip = false;

    for line in lines {
        if is_toml_header(&line) {
            skip = is_named_provider_header(&line, name);
        }
        if !skip {
            kept.push(line);
        }
    }

    join_lines(kept)
}

fn is_named_provider_header(line: &str, name: &str) -> bool {
    let trimmed = line.trim();
    let inner = if trimmed.starts_with("[[") && trimmed.ends_with("]]") {
        &trimmed[2..trimmed.len() - 2]
    } else if trimmed.starts_with('[') && trimmed.ends_with(']') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        return false;
    };
    let inner = inner.trim();
    let plain = format!("providers.{name}");
    let double_quoted = format!("providers.{}", toml_quote(name));
    let single_quoted = format!("providers.'{name}'");
    inner == plain
        || inner == format!("{plain}.models")
        || inner == double_quoted
        || inner == format!("{double_quoted}.models")
        || inner == single_quoted
        || inner == format!("{single_quoted}.models")
}

fn is_toml_header(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with('[') && trimmed.ends_with(']')
}

fn line_has_toml_key(line: &str, key: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix(key) else {
        return false;
    };
    rest.trim_start().starts_with('=')
}

fn split_lines_lossy(content: &str) -> Vec<String> {
    content.lines().map(ToString::to_string).collect()
}

fn join_lines(lines: Vec<String>) -> String {
    let mut joined = lines.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

fn auth_label(auth: &NamedProviderAuth) -> &'static str {
    match auth {
        NamedProviderAuth::Bearer => "bearer",
        NamedProviderAuth::Header => "header",
        NamedProviderAuth::None => "none",
    }
}

fn toml_quote(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|error| {
        crate::logging::warn(&format!(
            "failed to quote provider config string with serde_json: {error}"
        ));
        format!("\"{}\"", value.escape_default())
    })
}

fn shell_quote(value: &str) -> String {
    if value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '/' | ':'))
    {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

fn path_to_string(path: PathBuf) -> String {
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    struct EnvVarGuard {
        key: &'static str,
        previous: Option<OsString>,
    }

    impl EnvVarGuard {
        fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
            let previous = std::env::var_os(key);
            crate::megacode_core::env::set_var(key, value);
            Self { key, previous }
        }

        fn remove(key: &'static str) -> Self {
            let previous = std::env::var_os(key);
            crate::megacode_core::env::remove_var(key);
            Self { key, previous }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            if let Some(previous) = &self.previous {
                crate::megacode_core::env::set_var(self.key, previous);
            } else {
                crate::megacode_core::env::remove_var(self.key);
            }
        }
    }

    fn base_options() -> ProviderAddOptions {
        ProviderAddOptions {
            name: "my-api".to_string(),
            base_url: "https://llm.example.com/v1".to_string(),
            model: "model-a".to_string(),
            discover: false,
            context_window: Some(128_000),
            api_key_env: None,
            api_key: Some("secret-test-key".to_string()),
            api_key_stdin: false,
            no_api_key: false,
            auth: None,
            auth_header: None,
            env_file: None,
            set_default: true,
            overwrite: false,
            provider_routing: false,
            model_catalog: false,
            json: false,
        }
    }

    #[test]
    fn compatible_profiles_keep_separate_catalogs_and_keys_on_duplicate_add() {
        let _lock = crate::storage::lock_test_env();
        let temp = tempfile::TempDir::new().unwrap();
        let _home = EnvVarGuard::set("MEGACODE_HOME", temp.path());
        let _key = EnvVarGuard::remove("MEGACODE_PROVIDER_MY_API_API_KEY");
        let _second = EnvVarGuard::remove("MEGACODE_PROVIDER_OTHER_API_API_KEY");
        let first =
            configure_provider_profile(base_options(), vec!["model-a".into(), "org/second".into()])
                .unwrap();
        let mut second = base_options();
        second.name = "other-api".into();
        second.base_url = "https://second.example.com/v1".into();
        second.api_key = Some("other-test-key".into());
        second.set_default = false;
        let other = configure_provider_profile(second, vec!["shared".into()]).unwrap();
        let mut duplicate = base_options();
        duplicate.api_key = Some("should-never-be-saved".into());
        assert!(configure_provider_profile(duplicate, vec![]).is_err());
        let raw = std::fs::read_to_string(first.config_path).unwrap();
        assert!(!raw.contains("test-key"));
        let config: Config = toml::from_str(&raw).unwrap();
        assert_eq!(config.providers.len(), 2);
        assert_eq!(config.providers["my-api"].models[1].id, "org/second");
        assert_eq!(config.providers["other-api"].models[1].id, "shared");
        assert_eq!(config.provider.default_provider.as_deref(), Some("my-api"));
        assert!(
            std::fs::read_to_string(first.env_file_path.unwrap())
                .unwrap()
                .contains("secret-test-key")
        );
        assert!(
            std::fs::read_to_string(other.env_file_path.unwrap())
                .unwrap()
                .contains("other-test-key")
        );
    }

    #[tokio::test]
    async fn compatible_discovery_queries_only_the_requested_base_and_deduplicates() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut options = base_options();
        options.base_url = format!("http://{}/gateway/v1/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await.unwrap());
            }
            let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
            assert!(request.starts_with("get /gateway/v1/models "));
            assert!(request.contains("authorization: bearer secret-test-key\r\n"));
            let body = r#"{"data":[{"id":"org/a"},{"id":"org/a"},{"name":"b"},{"id":" "}]}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        let models = discover_models(&options).await.unwrap();
        server.await.unwrap();
        assert_eq!(models, ["org/a", "b"]);
        assert!(checked_base("https://user:password@example.com/v1").is_err());
        assert!(checked_base("https://example.com/v1?key=secret").is_err());
    }

    #[test]
    fn provider_add_writes_named_profile_env_file_and_default() {
        let _lock = crate::storage::lock_test_env();
        let temp = tempfile::TempDir::new().expect("temp dir");
        let _home = EnvVarGuard::set("MEGACODE_HOME", temp.path());
        let _key = EnvVarGuard::remove("MEGACODE_PROVIDER_MY_API_API_KEY");
        let config_path = temp.path().join("config.toml");
        std::fs::write(
            &config_path,
            "# keep this comment\n[provider]\nopenai_reasoning_effort = \"low\"\n",
        )
        .expect("write config");

        let report =
            configure_provider_profile(base_options(), vec![]).expect("configure provider");

        assert_eq!(report.profile, "my-api");
        let config = std::fs::read_to_string(&config_path).expect("read config");
        assert!(config.contains("# keep this comment"));
        assert!(config.contains("default_provider = \"my-api\""));
        assert!(config.contains("default_model = \"model-a\""));
        assert!(config.contains("[providers.my-api]"));
        assert!(!config.contains("secret-test-key"));

        let parsed: Config = toml::from_str(&config).expect("valid config");
        assert_eq!(parsed.provider.default_provider.as_deref(), Some("my-api"));
        assert_eq!(parsed.provider.default_model.as_deref(), Some("model-a"));
        let profile = parsed.providers.get("my-api").expect("profile");
        assert_eq!(profile.base_url, "https://llm.example.com/v1");
        assert_eq!(profile.default_model.as_deref(), Some("model-a"));
        assert_eq!(
            profile.api_key_env.as_deref(),
            Some("MEGACODE_PROVIDER_MY_API_API_KEY")
        );
        assert_eq!(profile.env_file.as_deref(), Some("provider-my-api.env"));
        assert_eq!(profile.models[0].context_window, Some(128_000));

        let env_file = temp
            .path()
            .join("config")
            .join("megacode")
            .join("provider-my-api.env");
        let env_content = std::fs::read_to_string(env_file).expect("env file");
        assert!(env_content.contains("MEGACODE_PROVIDER_MY_API_API_KEY=secret-test-key"));
    }

    #[test]
    fn provider_add_rejects_remote_without_api_key_source() {
        let _lock = crate::storage::lock_test_env();
        let temp = tempfile::TempDir::new().expect("temp dir");
        let _home = EnvVarGuard::set("MEGACODE_HOME", temp.path());
        let mut options = base_options();
        options.api_key = None;
        options.set_default = false;

        let err =
            configure_provider_profile(options, vec![]).expect_err("should require key source");
        assert!(err.to_string().contains("needs an API key source"));
    }

    #[test]
    fn provider_add_allows_localhost_without_api_key() {
        let _lock = crate::storage::lock_test_env();
        let temp = tempfile::TempDir::new().expect("temp dir");
        let _home = EnvVarGuard::set("MEGACODE_HOME", temp.path());
        let mut options = base_options();
        options.base_url = "http://localhost:8000/v1".to_string();
        options.api_key = None;
        options.set_default = false;

        configure_provider_profile(options, vec![]).expect("localhost no-auth should work");
        let config = std::fs::read_to_string(temp.path().join("config.toml")).expect("config");
        assert!(config.contains("auth = \"none\""));
        assert!(config.contains("requires_api_key = false"));
    }
}
