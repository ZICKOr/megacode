use super::*;
use anyhow::{Context, bail};

impl SkillRegistry {
    /// Import a user-selected file of any name into the normal skill layout.
    /// Resources keep their relative paths; installation never executes them.
    pub fn install_file(source: &Path) -> Result<Skill> {
        let root = crate::storage::alphacode_dir()?.join("skills");
        Self::install_file_into(source, &root, false)
    }

    /// True if `source` looks like a remote git URL or `owner/repo` shorthand
    /// rather than an existing local path.
    pub fn is_remote_skill_source(source: &str) -> bool {
        let trimmed = source.trim();
        if trimmed.is_empty() || trimmed.starts_with('-') {
            return false;
        }
        if Path::new(trimmed).exists() {
            return false;
        }
        Self::normalize_skill_repo_url(trimmed).is_some()
    }

    /// Normalize a GitHub URL, `owner/repo` shorthand, or git URL into a safe
    /// clone URL. Rejects leading `-`, whitespace, and invalid shorthands.
    pub fn normalize_skill_repo_url(source: &str) -> Option<String> {
        let trimmed = source.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('-')
            || trimmed.chars().any(char::is_whitespace)
        {
            return None;
        }

        if let Some(rest) = trimmed
            .strip_prefix("https://github.com/")
            .or_else(|| trimmed.strip_prefix("http://github.com/"))
        {
            let clean = rest
                .split(['?', '#'])
                .next()
                .unwrap_or(rest)
                .trim_end_matches('/');
            let mut parts = clean.split('/');
            let owner = parts.next()?.trim();
            let repo_raw = parts.next()?.trim();
            let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw);
            if !is_valid_repo_segment(owner) || !is_valid_repo_segment(repo) {
                return None;
            }
            return Some(format!("https://github.com/{owner}/{repo}.git"));
        }

        if (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
            && url::Url::parse(trimmed)
                .ok()
                .is_some_and(|u| u.host_str().is_some())
        {
            return Some(trimmed.trim_end_matches('/').to_string());
        }

        if trimmed.starts_with("git@") && trimmed.contains(':') {
            return Some(trimmed.to_string());
        }

        if let Some((owner, repo_raw)) = trimmed.split_once('/')
            && !trimmed.contains('\\')
            && !owner.contains(':')
            && !repo_raw.contains('/')
        {
            let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw);
            if is_valid_repo_segment(owner) && is_valid_repo_segment(repo) {
                return Some(format!("https://github.com/{owner}/{repo}.git"));
            }
        }

        None
    }

    /// Install skills from a local file, local directory, `owner/repo`, or Git URL.
    pub fn install_from_source(source: &str, skill_filter: Option<&str>) -> Result<Vec<Skill>> {
        let trimmed = source.trim();
        if trimmed.is_empty() {
            bail!("Provide a skill path, GitHub URL, or owner/repo");
        }
        let root = crate::storage::alphacode_dir()?.join("skills");
        let local = Path::new(trimmed);
        if local.exists() {
            if local.is_file() {
                return Ok(vec![Self::install_file_into(local, &root, false)?]);
            }
            if local.is_dir() {
                return Self::install_from_dir_into(local, &root, skill_filter);
            }
        }

        let Some(clone_url) = Self::normalize_skill_repo_url(trimmed) else {
            bail!(
                "Skill source '{}' not found locally and is not a valid GitHub URL or owner/repo",
                trimmed
            );
        };

        let temp_dir =
            tempfile::tempdir().context("Failed to create temporary directory for skill clone")?;
        let output = std::process::Command::new("git")
            .args([
                "clone",
                "--quiet",
                "--depth",
                "1",
                "--",
                &clone_url,
                &temp_dir.path().to_string_lossy(),
            ])
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .with_context(|| format!("Failed to run git clone for {clone_url}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if stderr.is_empty() {
                bail!("git clone failed for {clone_url}");
            }
            bail!("git clone failed for {clone_url}: {stderr}");
        }

        Self::install_from_dir_into(temp_dir.path(), &root, skill_filter)
    }

    /// Install all matching skills found under `source_dir` into `root`.
    pub(crate) fn install_from_dir_into(
        source_dir: &Path,
        root: &Path,
        skill_filter: Option<&str>,
    ) -> Result<Vec<Skill>> {
        let mut skill_files = Vec::new();
        collect_skill_files(source_dir, 0, &mut skill_files)?;
        skill_files.sort();
        if skill_files.is_empty() {
            bail!("No SKILL.md files found under {}", source_dir.display());
        }

        let filter = skill_filter.map(str::trim).filter(|s| !s.is_empty());
        let mut selected_files = Vec::new();
        for skill_file in skill_files {
            if let Some(wanted) = filter {
                let dir_match = skill_file
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(wanted));
                let parsed_match = Self::parse_skill(&skill_file)
                    .ok()
                    .is_some_and(|s| s.name.eq_ignore_ascii_case(wanted));
                if !dir_match && !parsed_match {
                    continue;
                }
            }
            selected_files.push(skill_file);
        }

        if selected_files.is_empty() {
            let wanted = filter.unwrap_or("");
            bail!(
                "No skill matching '{wanted}' found in {}",
                source_dir.display()
            );
        }

        let mut installed = Vec::with_capacity(selected_files.len());
        for skill_file in selected_files {
            installed.push(Self::install_file_into(&skill_file, root, true)?);
        }
        Ok(installed)
    }

    /// Remove an installed skill directory from `~/.alphacode/skills/<name>`.
    pub fn remove_installed(name: &str) -> Result<PathBuf> {
        let trimmed = name.trim();
        validate_install_name(trimmed)?;
        let root = crate::storage::alphacode_dir()?.join("skills");
        let slug = trimmed.split_whitespace().collect::<Vec<_>>().join("-");
        let target = root.join(&slug);
        let meta = std::fs::symlink_metadata(&target).with_context(|| {
            format!(
                "Installed skill '{}' not found at {}",
                trimmed,
                target.display()
            )
        })?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            bail!(
                "Refusing to remove non-directory skill path {}",
                target.display()
            );
        }
        std::fs::remove_dir_all(&target)?;
        Ok(target)
    }

    fn install_file_into(source: &Path, root: &Path, allow_replace: bool) -> Result<Skill> {
        let skill = Self::parse_skill(source)
            .with_context(|| format!("Invalid skill file: {}", source.display()))?;
        validate_install_name(&skill.name)?;
        if skill.description.trim().is_empty() || skill.content.trim().is_empty() {
            bail!("A skill needs a nonempty description and instruction body");
        }
        std::fs::create_dir_all(root)?;
        let destination = root.join(skill.name.split_whitespace().collect::<Vec<_>>().join("-"));
        let exists = destination.try_exists()?;
        if exists && !allow_replace {
            bail!(
                "Skill '{}' is already installed at {}",
                skill.name,
                destination.display()
            );
        }
        let staging = tempfile::tempdir_in(root)?;
        std::fs::copy(source, staging.path().join("SKILL.md"))?;
        let parent = source.parent().unwrap_or_else(|| Path::new("."));
        // Do not copy the whole working directory when a loose file is selected.
        for resource in ["references", "scripts", "assets", "agents"] {
            let path = parent.join(resource);
            if path.try_exists()? {
                copy_resources(&path, &staging.path().join(resource), 0)?;
            }
        }
        let mut installed = Self::parse_skill(&staging.path().join("SKILL.md"))?;
        if exists {
            std::fs::remove_dir_all(&destination)?;
        }
        // create_dir provides exclusive ownership even if two imports race.
        std::fs::create_dir(&destination)?;
        if let Err(error) = copy_resources(staging.path(), &destination, 0) {
            let _ = std::fs::remove_dir_all(&destination);
            return Err(error);
        }
        installed.path = destination.join("SKILL.md");
        Ok(installed)
    }
}

fn is_valid_repo_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn collect_skill_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Result<()> {
    if depth > 4 {
        return Ok(());
    }
    let metadata = std::fs::symlink_metadata(dir)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Ok(());
    }
    let candidate = dir.join("SKILL.md");
    if candidate.is_file() {
        out.push(candidate);
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();
        if matches!(name.as_ref(), ".git" | "node_modules" | "target") {
            continue;
        }
        let path = entry.path();
        if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir())
        {
            collect_skill_files(&path, depth + 1, out)?;
        }
    }
    Ok(())
}

fn validate_install_name(name: &str) -> Result<()> {
    if name.trim().is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b' ')
    {
        bail!("Skill name must contain 1–64 letters, digits, spaces, hyphens or underscores");
    }
    Ok(())
}

fn copy_resources(source: &Path, destination: &Path, depth: usize) -> Result<()> {
    let metadata = std::fs::symlink_metadata(source)?;
    if metadata.file_type().is_symlink() || depth > 32 {
        bail!(
            "Unsupported linked or deeply nested resource: {}",
            source.display()
        );
    }
    if metadata.is_dir() {
        std::fs::create_dir_all(destination)?;
        for entry in std::fs::read_dir(source)? {
            let entry = entry?;
            copy_resources(
                &entry.path(),
                &destination.join(entry.file_name()),
                depth + 1,
            )?;
        }
    } else if metadata.is_file() {
        std::fs::copy(source, destination)?;
    } else {
        bail!("Unsupported resource: {}", source.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arbitrary_filename_imports_with_resources_and_reloads() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        std::fs::create_dir_all(source.join("references")).unwrap();
        std::fs::write(
            source.join("my hunting notes.txt"),
            "---\nname: custom-hunt\ndescription: Test a boundary\n---\nUse the owned fixture.",
        )
        .unwrap();
        std::fs::write(source.join("references/control.md"), "Control notes").unwrap();
        std::fs::write(source.join("unrelated.txt"), "Do not import").unwrap();
        let root = temp.path().join("installed");
        let installed =
            SkillRegistry::install_file_into(&source.join("my hunting notes.txt"), &root, false)
                .unwrap();
        assert_eq!(installed.name, "custom-hunt");
        assert_eq!(
            std::fs::read_to_string(root.join("custom-hunt/references/control.md")).unwrap(),
            "Control notes"
        );
        assert!(!root.join("custom-hunt/unrelated.txt").exists());
        let mut registry = SkillRegistry::default();
        registry.load_from_dir(&root).unwrap();
        assert!(registry.get("custom-hunt").is_some());
        assert_eq!(
            SkillRegistry::install_file_into(&source.join("my hunting notes.txt"), &root, false)
                .is_err(),
            true
        );
    }

    #[test]
    fn normalizes_github_and_shorthand_skill_sources() {
        assert_eq!(
            SkillRegistry::normalize_skill_repo_url("https://github.com/ibelick/skills").as_deref(),
            Some("https://github.com/ibelick/skills.git")
        );
        assert_eq!(
            SkillRegistry::normalize_skill_repo_url("https://github.com/ibelick/skills/tree/main")
                .as_deref(),
            Some("https://github.com/ibelick/skills.git")
        );
        assert_eq!(
            SkillRegistry::normalize_skill_repo_url("ibelick/skills").as_deref(),
            Some("https://github.com/ibelick/skills.git")
        );
        assert!(SkillRegistry::normalize_skill_repo_url("--upload-pack=bad").is_none());
        assert!(SkillRegistry::normalize_skill_repo_url("../escape").is_none());
        assert!(SkillRegistry::is_remote_skill_source("ibelick/skills"));
        assert!(!SkillRegistry::is_remote_skill_source("bad name"));
    }

    #[test]
    fn installs_multi_skill_directory_with_filter_and_replace() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        for (dir, name, desc, body) in [
            (
                "improve-ui",
                "improve-ui",
                "Refine UI hierarchy",
                "Inspect layout first.",
            ),
            (
                "extract-taste",
                "extract-taste",
                "Extract design tokens",
                "Read CSS tokens.",
            ),
        ] {
            let p = repo.join("skills").join(dir);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(
                p.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: {desc}\n---\n{body}"),
            )
            .unwrap();
        }
        let root = temp.path().join("installed");
        let installed = SkillRegistry::install_from_dir_into(&repo, &root, None).unwrap();
        assert_eq!(installed.len(), 2);
        assert!(root.join("improve-ui/SKILL.md").is_file());
        assert!(root.join("extract-taste/SKILL.md").is_file());

        // Filter + replace works cleanly
        std::fs::write(
            repo.join("skills/improve-ui/SKILL.md"),
            "---\nname: improve-ui\ndescription: Updated description\n---\nUpdated body.",
        )
        .unwrap();
        let filtered =
            SkillRegistry::install_from_dir_into(&repo, &root, Some("improve-ui")).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].description, "Updated description");
    }

    #[test]
    fn invalid_skill_does_not_create_installation() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("arbitrary.md");
        let root = temp.path().join("installed");
        for text in [
            "ordinary notes",
            "---\nname: ../escape\ndescription: test\n---\nBody",
            "---\nname: empty\ndescription: test\n---\n",
        ] {
            std::fs::write(&source, text).unwrap();
            assert!(SkillRegistry::install_file_into(&source, &root, false).is_err());
        }
        assert!(!root.exists());
    }
}
