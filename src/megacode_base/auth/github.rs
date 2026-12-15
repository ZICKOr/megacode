use crate::megacode_provider_core::request_audit::AuditedSend as _;
use anyhow::{Context, Result};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::process::Command as TokioCommand;

const GITHUB_API_BASE: &str = "https://api.github.com";
const GITHUB_DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
const GITHUB_ACCESS_TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
/// Public OAuth App client ID used for GitHub CLI device flow (`repo`, `read:user`, `workflow`).
/// Overridable via `MEGACODE_GITHUB_CLIENT_ID` for enterprise/custom OAuth apps.
const DEFAULT_GITHUB_CLIENT_ID: &str = "178c6fc778ccc68e1d6a";
const GITHUB_ENV_FILE: &str = "github.env";
const GITHUB_MODELS_ENV_FILE: &str = "github-models.env";
const GITHUB_ACCOUNT_FILE: &str = "github-account.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GithubAccount {
    pub login: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    pub html_url: String,
    #[serde(default)]
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GithubDeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubAccessTokenResponse {
    access_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubUserApiResponse {
    login: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    email: Option<String>,
    html_url: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubEmailApiEntry {
    email: String,
    primary: bool,
    verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GithubRepoSummary {
    pub full_name: String,
    pub clone_url: String,
    pub ssh_url: String,
    pub html_url: String,
    pub private: bool,
    pub default_branch: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GithubPullRequest {
    pub number: u64,
    pub html_url: String,
    pub title: String,
    pub state: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubDefaultBranchOnly {
    default_branch: String,
}

fn github_client_id() -> String {
    std::env::var("MEGACODE_GITHUB_CLIENT_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_GITHUB_CLIENT_ID.to_string())
}

pub fn github_env_path() -> Result<PathBuf> {
    Ok(crate::megacode_storage::app_config_dir()?.join(GITHUB_ENV_FILE))
}

pub fn github_models_env_path() -> Result<PathBuf> {
    Ok(crate::megacode_storage::app_config_dir()?.join(GITHUB_MODELS_ENV_FILE))
}

pub fn github_account_path() -> Result<PathBuf> {
    Ok(crate::megacode_storage::app_config_dir()?.join(GITHUB_ACCOUNT_FILE))
}

/// Load a GitHub token from process env or `~/.megacode/github.env` / `github-models.env`.
pub fn load_github_token() -> Option<String> {
    if let Some(tok) = crate::megacode_provider_env::load_env_value_from_env_or_config(
        "GITHUB_TOKEN",
        GITHUB_ENV_FILE,
    ) {
        return Some(tok);
    }
    if let Ok(tok) = std::env::var("GH_TOKEN") {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    crate::megacode_provider_env::load_env_value_from_env_or_config(
        "GITHUB_TOKEN",
        GITHUB_MODELS_ENV_FILE,
    )
}

pub fn load_saved_account() -> Option<GithubAccount> {
    let path = github_account_path().ok()?;
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Persist the GitHub token for both `github.env` and `github-models.env` (for free-tier routing)
/// and store basic account metadata in `github-account.json`.
pub fn save_github_credentials(token: &str, account: &GithubAccount) -> Result<()> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        anyhow::bail!("GitHub token cannot be empty");
    }

    let config_dir = crate::megacode_storage::app_config_dir()?;
    crate::megacode_storage::ensure_dir(&config_dir)?;

    let env_path = github_env_path()?;
    let models_path = github_models_env_path()?;
    let account_path = github_account_path()?;

    crate::megacode_storage::upsert_env_file_value(&env_path, "GITHUB_TOKEN", Some(trimmed))?;
    crate::megacode_storage::upsert_env_file_value(&models_path, "GITHUB_TOKEN", Some(trimmed))?;
    crate::megacode_storage::write_json(&account_path, account)?;

    crate::megacode_storage::harden_secret_file_permissions(&env_path);
    crate::megacode_storage::harden_secret_file_permissions(&models_path);
    crate::megacode_storage::harden_secret_file_permissions(&account_path);

    crate::megacode_core::env::set_var("GITHUB_TOKEN", trimmed);
    Ok(())
}

/// Remove saved GitHub credentials and cached account metadata.
pub fn clear_github_credentials() -> Result<()> {
    if let Ok(env_path) = github_env_path()
        && env_path.exists()
    {
        crate::megacode_storage::upsert_env_file_value(&env_path, "GITHUB_TOKEN", None)?;
    }
    if let Ok(models_path) = github_models_env_path()
        && models_path.exists()
    {
        crate::megacode_storage::upsert_env_file_value(&models_path, "GITHUB_TOKEN", None)?;
    }
    if let Ok(account_path) = github_account_path()
        && account_path.exists()
    {
        let _ = std::fs::remove_file(account_path);
    }
    crate::megacode_core::env::remove_var("GITHUB_TOKEN");
    Ok(())
}

fn github_user_agent() -> String {
    crate::megacode_provider_core::with_megacode_brand("megacode-github")
}

fn apply_github_api_headers(
    builder: reqwest::RequestBuilder,
    token: &str,
) -> reqwest::RequestBuilder {
    builder
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("Authorization", format!("Bearer {}", token.trim()))
        .header("User-Agent", github_user_agent())
}

/// Initiate GitHub OAuth Device Flow with `repo`, `read:user`, and `workflow` scopes.
pub async fn initiate_device_flow() -> Result<GithubDeviceCode> {
    let client = crate::provider::shared_http_client();
    let client_id = github_client_id();
    let resp = client
        .post(GITHUB_DEVICE_CODE_URL)
        .header("Accept", "application/json")
        .header("User-Agent", github_user_agent())
        .form(&[
            ("client_id", client_id.as_str()),
            ("scope", "repo read:user user:email workflow"),
        ])
        .audited_send()
        .await
        .context("Failed to start GitHub OAuth device flow")?;

    if !resp.status().is_success() {
        let body = crate::util::http_error_body(resp, "HTTP error").await;
        anyhow::bail!("GitHub device flow failed: {body}");
    }

    resp.json::<GithubDeviceCode>()
        .await
        .context("Failed to parse GitHub device code response")
}

/// Poll GitHub OAuth until the user authorizes the device code or it expires.
pub async fn poll_for_access_token(
    device_code: &str,
    interval_secs: u64,
    expires_in_secs: u64,
) -> Result<String> {
    let client = crate::provider::shared_http_client();
    let client_id = github_client_id();
    let mut interval = interval_secs.max(5);
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_secs(expires_in_secs.max(60));

    loop {
        if std::time::Instant::now() >= deadline {
            anyhow::bail!("GitHub device code expired before authorization completed.");
        }
        tokio::time::sleep(std::time::Duration::from_secs(interval)).await;

        let resp = client
            .post(GITHUB_ACCESS_TOKEN_URL)
            .header("Accept", "application/json")
            .header("User-Agent", github_user_agent())
            .form(&[
                ("client_id", client_id.as_str()),
                ("device_code", device_code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ])
            .audited_send()
            .await
            .context("Failed to poll GitHub OAuth access token")?;

        if !resp.status().is_success() {
            let body = crate::util::http_error_body(resp, "HTTP error").await;
            anyhow::bail!("GitHub token polling failed: {body}");
        }

        let token_resp: GithubAccessTokenResponse = resp
            .json()
            .await
            .context("Failed to parse GitHub access token response")?;

        if let Some(token) = token_resp.access_token
            && !token.trim().is_empty()
        {
            return Ok(token);
        }

        match token_resp.error.as_deref() {
            Some("authorization_pending") => continue,
            Some("slow_down") => {
                interval = interval.saturating_add(5);
                continue;
            }
            Some("expired_token") => {
                anyhow::bail!("GitHub device code expired. Run `megacode github login` again.");
            }
            Some("access_denied") => {
                anyhow::bail!("GitHub authorization was denied.");
            }
            Some(err) => {
                let desc = token_resp.error_description.unwrap_or_default();
                anyhow::bail!("GitHub auth error ({err}): {desc}");
            }
            None => anyhow::bail!("Unexpected empty response from GitHub OAuth endpoint"),
        }
    }
}

/// Validate a GitHub token against `/user` and return account profile + granted scopes.
pub async fn fetch_authenticated_user(token: &str) -> Result<GithubAccount> {
    let client = crate::provider::shared_http_client();
    let resp = apply_github_api_headers(client.get(format!("{GITHUB_API_BASE}/user")), token)
        .audited_send()
        .await
        .context("Failed to query GitHub /user")?;

    if !resp.status().is_success() {
        let body = crate::util::http_error_body(resp, "HTTP error").await;
        anyhow::bail!("GitHub authentication check failed: {body}");
    }

    let scopes = resp
        .headers()
        .get("x-oauth-scopes")
        .and_then(|v| v.to_str().ok())
        .map(|raw| {
            raw.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let user: GithubUserApiResponse = resp
        .json()
        .await
        .context("Failed to parse GitHub user response")?;

    let mut email = user.email.filter(|e| !e.trim().is_empty());
    if email.is_none()
        && let Ok(email_resp) =
            apply_github_api_headers(client.get(format!("{GITHUB_API_BASE}/user/emails")), token)
                .audited_send()
                .await
        && email_resp.status().is_success()
        && let Ok(entries) = email_resp.json::<Vec<GithubEmailApiEntry>>().await
    {
        email = entries
            .iter()
            .find(|e| e.primary && e.verified)
            .or_else(|| entries.iter().find(|e| e.verified))
            .or_else(|| entries.first())
            .map(|e| e.email.clone());
    }

    Ok(GithubAccount {
        login: user.login,
        name: user.name,
        email,
        html_url: user.html_url,
        scopes,
    })
}

/// List repositories accessible to the authenticated GitHub user, optionally filtered by substring.
pub async fn list_repos(
    token: &str,
    query: Option<&str>,
    limit: usize,
) -> Result<Vec<GithubRepoSummary>> {
    let client = crate::provider::shared_http_client();
    let per_page = limit.clamp(1, 100);
    let url = format!("{GITHUB_API_BASE}/user/repos?sort=updated&per_page={per_page}");
    let resp = apply_github_api_headers(client.get(url), token)
        .audited_send()
        .await
        .context("Failed to list GitHub repositories")?;

    if !resp.status().is_success() {
        let body = crate::util::http_error_body(resp, "HTTP error").await;
        anyhow::bail!("GitHub list repos failed: {body}");
    }

    let mut repos: Vec<GithubRepoSummary> = resp
        .json()
        .await
        .context("Failed to parse GitHub repository list")?;

    if let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) {
        let q_lower = q.to_ascii_lowercase();
        repos.retain(|r| {
            r.full_name.to_ascii_lowercase().contains(&q_lower)
                || r.description
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .contains(&q_lower)
        });
    }
    repos.truncate(limit.max(1));
    Ok(repos)
}

/// Create a new repository on the authenticated user's GitHub account.
pub async fn create_repo(
    token: &str,
    name: &str,
    description: Option<&str>,
    private: bool,
) -> Result<GithubRepoSummary> {
    let client = crate::provider::shared_http_client();
    let payload = serde_json::json!({
        "name": name.trim(),
        "description": description.unwrap_or_default(),
        "private": private,
    });
    let resp =
        apply_github_api_headers(client.post(format!("{GITHUB_API_BASE}/user/repos")), token)
            .json(&payload)
            .audited_send()
            .await
            .context("Failed to create GitHub repository")?;

    if !resp.status().is_success() {
        let body = crate::util::http_error_body(resp, "HTTP error").await;
        anyhow::bail!("GitHub create repo failed: {body}");
    }

    resp.json::<GithubRepoSummary>()
        .await
        .context("Failed to parse GitHub create-repo response")
}

/// Fetch a repository's default branch from GitHub.
pub async fn fetch_default_branch(token: &str, owner: &str, repo: &str) -> Result<String> {
    let client = crate::provider::shared_http_client();
    let resp = apply_github_api_headers(
        client.get(format!("{GITHUB_API_BASE}/repos/{owner}/{repo}")),
        token,
    )
    .audited_send()
    .await
    .context("Failed to query GitHub repository metadata")?;

    if !resp.status().is_success() {
        let body = crate::util::http_error_body(resp, "HTTP error").await;
        anyhow::bail!("GitHub repo lookup failed: {body}");
    }

    let info: GithubDefaultBranchOnly = resp
        .json()
        .await
        .context("Failed to parse GitHub repository metadata")?;
    Ok(info.default_branch)
}

/// Open a Pull Request on `owner/repo`.
#[allow(clippy::too_many_arguments)]
pub async fn create_pull_request(
    token: &str,
    owner: &str,
    repo: &str,
    title: &str,
    head: &str,
    base: &str,
    body: Option<&str>,
    draft: bool,
) -> Result<GithubPullRequest> {
    let client = crate::provider::shared_http_client();
    let payload = serde_json::json!({
        "title": title,
        "head": head,
        "base": base,
        "body": body.unwrap_or_default(),
        "draft": draft,
    });
    let resp = apply_github_api_headers(
        client.post(format!("{GITHUB_API_BASE}/repos/{owner}/{repo}/pulls")),
        token,
    )
    .json(&payload)
    .audited_send()
    .await
    .context("Failed to create GitHub pull request")?;

    if !resp.status().is_success() {
        let err_body = crate::util::http_error_body(resp, "HTTP error").await;
        anyhow::bail!("GitHub create PR failed: {err_body}");
    }

    resp.json::<GithubPullRequest>()
        .await
        .context("Failed to parse GitHub PR response")
}

/// Extract `(owner, repo)` from `owner/repo` or any GitHub HTTPS/SSH URL.
pub fn parse_github_owner_repo(input: &str) -> Option<(String, String)> {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }

    let path_part = if let Some(rest) = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))
        .or_else(|| trimmed.strip_prefix("git@github.com:"))
    {
        rest
    } else if !trimmed.contains("://") && !trimmed.contains('@') && !trimmed.contains(':') {
        trimmed
    } else {
        return None;
    };

    let clean = path_part.strip_suffix(".git").unwrap_or(path_part);
    let mut parts = clean.split('/').filter(|p| !p.is_empty());
    let owner = parts.next()?.to_string();
    let repo = parts.next()?.to_string();
    if parts.next().is_some() {
        return None;
    }
    Some((owner, repo))
}

/// Build ephemeral environment variables that authenticate `git` against `https://github.com/`
/// without persisting credentials in `.git/config` or printing tokens.
pub fn git_auth_env_vars_with_base(token: &str, existing_count: usize) -> Vec<(String, String)> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let encoded =
        base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{trimmed}"));
    let new_count = existing_count.saturating_add(1);
    vec![
        ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
        ("GITHUB_TOKEN".to_string(), trimmed.to_string()),
        ("GH_TOKEN".to_string(), trimmed.to_string()),
        ("GIT_CONFIG_COUNT".to_string(), new_count.to_string()),
        (
            format!("GIT_CONFIG_KEY_{existing_count}"),
            "http.https://github.com/.extraHeader".to_string(),
        ),
        (
            format!("GIT_CONFIG_VALUE_{existing_count}"),
            format!("Authorization: Basic {encoded}"),
        ),
    ]
}

fn current_git_config_count() -> usize {
    std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0)
}

/// Inject saved GitHub authentication into a `tokio::process::Command` if a token is available.
pub fn apply_git_auth_to_tokio_command(cmd: &mut TokioCommand) {
    if let Some(token) = load_github_token() {
        for (key, val) in git_auth_env_vars_with_base(&token, current_git_config_count()) {
            cmd.env(key, val);
        }
    }
}

/// Inject saved GitHub authentication into a `std::process::Command` if a token is available.
pub fn apply_git_auth_to_std_command(cmd: &mut std::process::Command) {
    if let Some(token) = load_github_token() {
        for (key, val) in git_auth_env_vars_with_base(&token, current_git_config_count()) {
            cmd.env(key, val);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_github_owner_repo_supports_slug_and_urls() {
        assert_eq!(
            parse_github_owner_repo("ZICKOr/megacode"),
            Some(("ZICKOr".to_string(), "megacode".to_string()))
        );
        assert_eq!(
            parse_github_owner_repo("https://github.com/ZICKOr/megacode.git"),
            Some(("ZICKOr".to_string(), "megacode".to_string()))
        );
        assert_eq!(
            parse_github_owner_repo("git@github.com:ZICKOr/megacode.git"),
            Some(("ZICKOr".to_string(), "megacode".to_string()))
        );
        assert_eq!(
            parse_github_owner_repo("ssh://git@github.com/ZICKOr/megacode/"),
            Some(("ZICKOr".to_string(), "megacode".to_string()))
        );
        assert_eq!(parse_github_owner_repo("https://gitlab.com/a/b"), None);
        assert_eq!(parse_github_owner_repo("only-owner"), None);
    }

    #[test]
    fn git_auth_env_vars_scopes_extra_header_to_github() {
        let vars = git_auth_env_vars_with_base("ghp_test123", 1);
        assert!(vars.contains(&("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())));
        assert!(vars.contains(&("GIT_CONFIG_COUNT".to_string(), "2".to_string())));
        assert!(vars.contains(&(
            "GIT_CONFIG_KEY_1".to_string(),
            "http.https://github.com/.extraHeader".to_string(),
        )));
        let header_val = vars
            .iter()
            .find(|(k, _)| k == "GIT_CONFIG_VALUE_1")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        assert!(header_val.starts_with("Authorization: Basic "));
        assert!(!header_val.contains("ghp_test123"));
    }
}
