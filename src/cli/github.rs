use crate::alphacode_base::auth::github::{
    GithubAccount, apply_git_auth_to_std_command, clear_github_credentials, create_pull_request,
    create_repo, fetch_authenticated_user, fetch_default_branch, initiate_device_flow, list_repos,
    load_github_token, load_saved_account, parse_github_owner_repo, poll_for_access_token,
    save_github_credentials,
};
use anyhow::{Context, Result};
use clap::Subcommand;
use std::path::PathBuf;
use std::process::Command;

#[derive(Subcommand, Debug, Clone)]
pub enum GithubCommand {
    /// Authenticate with GitHub via browser OAuth device flow or a personal access token
    Login {
        /// Personal access token (`ghp_...` or `github_pat_...`); if omitted, starts interactive device flow
        #[arg(long)]
        token: Option<String>,
        /// Do not auto-open the verification URL in a browser
        #[arg(long)]
        no_browser: bool,
    },
    /// Show the currently signed-in GitHub account, scopes, and git/model readiness
    Status,
    /// List GitHub repositories accessible to the signed-in account
    Repos {
        /// Optional substring filter across repository name or description
        query: Option<String>,
        /// Maximum number of repositories to show
        #[arg(long, default_value_t = 25)]
        limit: usize,
    },
    /// Clone a GitHub repository (`owner/repo`, repo name, or URL) using MegaCode GitHub auth
    Clone {
        /// Repository slug (`owner/repo`), bare repo name (uses your account), or GitHub URL
        repo: String,
        /// Optional local target directory
        target_dir: Option<PathBuf>,
    },
    /// Create a new GitHub repository and optionally add remote + push the current repo
    Create {
        /// Repository name
        name: String,
        /// Create a private repository instead of public
        #[arg(long)]
        private: bool,
        /// Repository description
        #[arg(long)]
        description: Option<String>,
        /// Only create the repository on GitHub without configuring origin or pushing
        #[arg(long)]
        no_push: bool,
    },
    /// Push the current branch and open a Pull Request on GitHub
    Pr {
        /// Pull request title (defaults to latest commit subject)
        #[arg(long)]
        title: Option<String>,
        /// Pull request body text
        #[arg(long)]
        body: Option<String>,
        /// Base branch name (defaults to repository default branch)
        #[arg(long)]
        base: Option<String>,
        /// Open as a draft pull request
        #[arg(long)]
        draft: bool,
    },
    /// Remove stored GitHub credentials and cached account metadata
    Logout,
}

fn require_token() -> Result<String> {
    load_github_token().context("Not logged in to GitHub. Run `megacode github login` first.")
}

fn run_git_capture(args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.args(args);
    apply_git_auth_to_std_command(&mut cmd);
    let output = cmd
        .output()
        .with_context(|| format!("Failed to execute `git {}`", args.join(" ")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        anyhow::bail!("`git {}` failed: {stderr}", args.join(" "));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn run_git_inherit(args: &[&str]) -> Result<()> {
    let mut cmd = Command::new("git");
    cmd.args(args);
    apply_git_auth_to_std_command(&mut cmd);
    let status = cmd
        .status()
        .with_context(|| format!("Failed to execute `git {}`", args.join(" ")))?;
    if !status.success() {
        anyhow::bail!("`git {}` exited with status {status}", args.join(" "));
    }
    Ok(())
}

fn maybe_configure_git_identity(account: &GithubAccount) {
    let current_name = run_git_capture(&["config", "--global", "--get", "user.name"]).ok();
    if current_name.as_deref().unwrap_or("").trim().is_empty() {
        let name = account
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&account.login);
        let _ = run_git_inherit(&["config", "--global", "user.name", name]);
    }

    let current_email = run_git_capture(&["config", "--global", "--get", "user.email"]).ok();
    if current_email.as_deref().unwrap_or("").trim().is_empty() {
        let email = account
            .email
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("{}@users.noreply.github.com", account.login));
        let _ = run_git_inherit(&["config", "--global", "user.email", &email]);
    }
}

async fn resolve_clone_url(raw_repo: &str, token: Option<&str>) -> Result<String> {
    let trimmed = raw_repo.trim();
    if trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("ssh://")
        || trimmed.starts_with("git@")
    {
        return Ok(trimmed.to_string());
    }
    if let Some((owner, name)) = parse_github_owner_repo(trimmed) {
        return Ok(format!("https://github.com/{owner}/{name}.git"));
    }
    if !trimmed.contains('/') {
        let login = if let Some(acc) = load_saved_account() {
            acc.login
        } else if let Some(tok) = token {
            fetch_authenticated_user(tok).await?.login
        } else {
            anyhow::bail!(
                "Pass `owner/repo` (or run `megacode github login` to clone `{trimmed}` from your own account)."
            );
        };
        return Ok(format!("https://github.com/{login}/{trimmed}.git"));
    }
    anyhow::bail!("Unrecognized GitHub repository reference: {trimmed}")
}

pub async fn run_github_command(action: GithubCommand) -> Result<()> {
    match action {
        GithubCommand::Login { token, no_browser } => {
            let resolved_token = if let Some(tok) = token {
                let trimmed = tok.trim().to_string();
                if trimmed.is_empty() {
                    anyhow::bail!("--token cannot be empty");
                }
                trimmed
            } else {
                let device = initiate_device_flow().await?;
                println!();
                println!("GitHub Device Login");
                println!("  1. Open: {}", device.verification_uri);
                println!("  2. Enter code: {}", device.user_code);
                println!();
                if !no_browser {
                    let _ = open::that(&device.verification_uri);
                }
                println!("Waiting for authorization in browser...");
                poll_for_access_token(&device.device_code, device.interval, device.expires_in)
                    .await?
            };

            let account = fetch_authenticated_user(&resolved_token).await?;
            save_github_credentials(&resolved_token, &account)?;
            maybe_configure_git_identity(&account);

            println!(
                "Logged in to GitHub as @{} ({})",
                account.login, account.html_url
            );
            if !account.scopes.is_empty() {
                println!("Scopes: {}", account.scopes.join(", "));
            }
            println!(
                "Enabled: automatic git auth in agent tools + github-models in MegaCode Free Router."
            );
        }
        GithubCommand::Status => {
            let Some(token) = load_github_token() else {
                println!("GitHub: not logged in");
                println!(
                    "Run `megacode github login` (OAuth device flow) or `megacode github login --token <PAT>`."
                );
                return Ok(());
            };

            match fetch_authenticated_user(&token).await {
                Ok(account) => {
                    println!(
                        "GitHub: signed in as @{} ({})",
                        account.login, account.html_url
                    );
                    if !account.scopes.is_empty() {
                        println!("Scopes: {}", account.scopes.join(", "));
                    }
                    println!(
                        "Agent git auto-auth: active (`http.https://github.com/.extraHeader`)"
                    );
                    println!("Free Router github-models: ready (`github-models.env`)");
                }
                Err(err) => {
                    if let Some(saved) = load_saved_account() {
                        println!(
                            "GitHub: cached session @{} (live verification warning: {err})",
                            saved.login
                        );
                    } else {
                        println!("GitHub: token present, live check failed ({err})");
                    }
                }
            }
        }
        GithubCommand::Repos { query, limit } => {
            let token = require_token()?;
            let repos = list_repos(&token, query.as_deref(), limit).await?;
            if repos.is_empty() {
                println!("No matching repositories found.");
                return Ok(());
            }
            for repo in repos {
                let vis = if repo.private { "private" } else { "public" };
                let desc = repo
                    .description
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("");
                if desc.is_empty() {
                    println!("{} [{}] ({})", repo.full_name, vis, repo.default_branch);
                } else {
                    println!(
                        "{} [{}] ({}) - {}",
                        repo.full_name, vis, repo.default_branch, desc
                    );
                }
            }
        }
        GithubCommand::Clone { repo, target_dir } => {
            let token = load_github_token();
            let url = resolve_clone_url(&repo, token.as_deref()).await?;
            let target_str = target_dir.as_ref().map(|p| p.to_string_lossy().to_string());
            let mut args = vec!["clone", url.as_str()];
            if let Some(ref dir) = target_str {
                args.push(dir.as_str());
            }
            run_git_inherit(&args)?;
        }
        GithubCommand::Create {
            name,
            private,
            description,
            no_push,
        } => {
            let token = require_token()?;
            let created = create_repo(&token, &name, description.as_deref(), private).await?;
            println!("Created {} ({})", created.full_name, created.html_url);

            if !no_push
                && run_git_capture(&["rev-parse", "--is-inside-work-tree"])
                    .map(|v| v == "true")
                    .unwrap_or(false)
            {
                if run_git_capture(&["remote", "get-url", "origin"]).is_err() {
                    run_git_inherit(&["remote", "add", "origin", &created.clone_url])?;
                }
                if run_git_capture(&["rev-parse", "--verify", "HEAD"]).is_ok() {
                    run_git_inherit(&["push", "-u", "origin", "HEAD"])?;
                }
            }
        }
        GithubCommand::Pr {
            title,
            body,
            base,
            draft,
        } => {
            let token = require_token()?;
            let remote_url = run_git_capture(&["remote", "get-url", "origin"])
                .context("Current directory has no `origin` git remote")?;
            let (owner, repo) = parse_github_owner_repo(&remote_url).with_context(|| {
                format!("Origin remote `{remote_url}` does not look like a GitHub repository")
            })?;

            let head = run_git_capture(&["rev-parse", "--abbrev-ref", "HEAD"])?;
            if head == "HEAD" {
                anyhow::bail!("Detached HEAD: checkout a named branch before opening a PR.");
            }
            let base_branch = match base {
                Some(b) if !b.trim().is_empty() => b,
                _ => fetch_default_branch(&token, &owner, &repo).await?,
            };
            let pr_title = match title {
                Some(t) if !t.trim().is_empty() => t,
                _ => run_git_capture(&["log", "-1", "--pretty=%s"])
                    .unwrap_or_else(|_| format!("Merge {head} into {base_branch}")),
            };

            run_git_inherit(&["push", "-u", "origin", &head])?;
            let pr = create_pull_request(
                &token,
                &owner,
                &repo,
                &pr_title,
                &head,
                &base_branch,
                body.as_deref(),
                draft,
            )
            .await?;
            println!("Opened PR #{}: {} ({})", pr.number, pr.title, pr.html_url);
        }
        GithubCommand::Logout => {
            clear_github_credentials()?;
            println!("Logged out of GitHub and cleared saved GitHub credentials.");
        }
    }
    Ok(())
}
