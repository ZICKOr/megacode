//! `megacode uninstall` - remove installed launchers, builds, and user data.

use anyhow::{Result, bail};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct UninstallReport {
    pub(crate) removed: Vec<PathBuf>,
    pub(crate) skipped: Vec<PathBuf>,
}

pub fn run_uninstall() -> Result<()> {
    let mut report = UninstallReport::default();
    let (paths, _launcher_dir) = collect_cleanup_paths();

    #[cfg(target_os = "macos")]
    unload_macos_launch_agent();

    for path in &paths {
        remove_path(path, &mut report);
    }

    #[cfg(windows)]
    {
        if let Some(dir) = _launcher_dir.as_deref() {
            remove_windows_user_path_entry(dir);
        }
        remove_windows_registry_entries();
    }

    for path in &report.removed {
        println!("Removed {}", path.display());
    }
    if !report.skipped.is_empty() {
        for path in &report.skipped {
            println!(
                "Skipped {} (still present after removal attempt)",
                path.display()
            );
        }
        bail!(
            "{} path(s) could not be removed (likely in use). Close any running megacode processes and rerun `megacode uninstall`.",
            report.skipped.len()
        );
    }

    println!();
    println!("MegaCode has been uninstalled.");
    Ok(())
}

fn collect_cleanup_paths() -> (Vec<PathBuf>, Option<PathBuf>) {
    let mut paths = Vec::new();
    let mut launcher_dir = None;

    if let Ok(launcher) = crate::build::launcher_binary_path() {
        launcher_dir = launcher.parent().map(Path::to_path_buf);
        if let Some(parent) = launcher.parent()
            && cfg!(windows)
        {
            push_unique(&mut paths, parent.join("megacode.exe"));
            push_unique(&mut paths, parent.join("MegaCode.Desktop.exe"));
        }
        push_unique(&mut paths, launcher);
    }

    if let Ok(exe) = std::env::current_exe()
        && !is_inside_git_repo(&exe)
    {
        if let Some(parent) = exe.parent()
            && cfg!(windows)
        {
            push_unique(&mut paths, parent.join("MegaCode.Desktop.exe"));
        }
        push_unique(&mut paths, exe);
    }

    if let Ok(dir) = crate::storage::megacode_dir() {
        push_unique(&mut paths, dir);
    }
    if let Ok(dir) = crate::storage::app_config_dir() {
        push_unique(&mut paths, dir);
    }

    if let Some(home) = dirs::home_dir() {
        #[cfg(not(windows))]
        push_unique(&mut paths, home.join(".local").join("bin").join("megacode"));
        #[cfg(windows)]
        {
            let local_bin = home.join(".local").join("bin");
            push_unique(&mut paths, local_bin.join("megacode.exe"));
            push_unique(&mut paths, local_bin.join("MegaCode.Desktop.exe"));
        }
        #[cfg(target_os = "macos")]
        {
            push_unique(&mut paths, home.join("Applications").join("Megacode.app"));
            push_unique(&mut paths, home.join("Applications").join("megacode.app"));
            push_unique(
                &mut paths,
                home.join("Library")
                    .join("LaunchAgents")
                    .join("com.megacode.hotkey.plist"),
            );
        }
    }

    #[cfg(windows)]
    {
        if let Some(local) = env_path("LOCALAPPDATA") {
            push_unique(&mut paths, local.join("megacode"));
            push_unique(&mut paths, local.join("Programs").join("megacode"));
        }
        if let Some(program_files) = env_path("ProgramFiles") {
            push_unique(&mut paths, program_files.join("megacode"));
        }
        if let Some(appdata) = env_path("APPDATA") {
            push_unique(
                &mut paths,
                appdata
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs")
                    .join("MegaCode"),
            );
            push_unique(
                &mut paths,
                appdata
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs")
                    .join("Startup")
                    .join("megacode-hotkey.lnk"),
            );
        }
        if let Some(desktop) =
            dirs::desktop_dir().or_else(|| dirs::home_dir().map(|home| home.join("Desktop")))
        {
            push_unique(&mut paths, desktop.join("MegaCode.lnk"));
        }
    }

    (paths, launcher_dir)
}

fn push_unique(paths: &mut Vec<PathBuf>, path: PathBuf) {
    if path.as_os_str().is_empty() {
        return;
    }
    let key = path_key(&path);
    if !paths.iter().any(|existing| path_key(existing) == key) {
        paths.push(path);
    }
}

fn path_key(path: &Path) -> String {
    #[cfg(windows)]
    {
        path.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        path.to_string_lossy().trim_end_matches('/').to_string()
    }
}

#[cfg(windows)]
fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn is_inside_git_repo(path: &Path) -> bool {
    let mut dir = if path.is_dir() {
        Some(path)
    } else {
        path.parent()
    };
    while let Some(current) = dir {
        if current.join(".git").exists() {
            return true;
        }
        dir = current.parent();
    }
    false
}

fn remove_path(path: &Path, report: &mut UninstallReport) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    let is_dir = metadata.file_type().is_dir();

    #[cfg(windows)]
    if should_defer_windows_path(path) && schedule_windows_cleanup(path, is_dir) {
        report.removed.push(path.to_path_buf());
        return;
    }

    let result = if metadata.file_type().is_symlink() {
        fs::remove_file(path).or_else(|_| fs::remove_dir(path))
    } else if is_dir {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };

    if result.is_ok() && fs::symlink_metadata(path).is_err() {
        report.removed.push(path.to_path_buf());
    } else {
        #[cfg(windows)]
        if should_defer_windows_path(path) && schedule_windows_cleanup(path, is_dir) {
            report.removed.push(path.to_path_buf());
            return;
        }
        report.skipped.push(path.to_path_buf());
    }
}

#[cfg(windows)]
fn should_defer_windows_path(path: &Path) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = exe.canonicalize().unwrap_or(exe);
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let exe_key = path_key(&exe);
    let path_key = path_key(&path);
    path.is_file() && exe_key == path_key
        || path.is_dir() && (exe_key == path_key || exe_key.starts_with(&format!("{path_key}\\")))
}

#[cfg(windows)]
fn schedule_windows_cleanup(path: &Path, is_dir: bool) -> bool {
    use std::process::Stdio;

    let target = path.to_string_lossy().replace('\'', "''");
    let remove = if is_dir {
        format!("Remove-Item -LiteralPath '{target}' -Recurse -Force -ErrorAction SilentlyContinue")
    } else {
        format!("Remove-Item -LiteralPath '{target}' -Force -ErrorAction SilentlyContinue")
    };
    let script = format!("Start-Sleep -Milliseconds 1500; {remove}");
    crate::megacode_base::platform::helper_command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

#[cfg(windows)]
fn remove_windows_user_path_entry(bin_dir: &Path) {
    let target = bin_dir.to_string_lossy().replace('\'', "''");
    let script = r#"$t='__TARGET__'.Trim().TrimEnd('\','/');
$k=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment',$true)
if($null -eq $k){exit 0}
try {
  if($k.GetValueNames() -notcontains 'Path'){exit 0}
  $kind=$k.GetValueKind('Path')
  $raw=$k.GetValue('Path',$null,[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
  if([string]::IsNullOrEmpty($raw)){exit 0}
  $entries=@($raw -split ';')
  $kept=@($entries | Where-Object { $_ -eq '' -or ($_.Trim().TrimEnd('\','/') -ine $t) })
  if($kept.Count -eq $entries.Count){exit 0}
  $k.SetValue('Path',(($kept -join ';').TrimEnd(';')),$kind)
} finally { $k.Close() }"#
        .replace("__TARGET__", &target);
    let _ = crate::megacode_base::platform::helper_command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output();
}

#[cfg(windows)]
fn remove_windows_registry_entries() {
    for app in ["megacode.exe", "MegaCode.Desktop.exe"] {
        let key = format!(r"HKCU\Software\Classes\Applications\{app}");
        let _ = crate::megacode_base::platform::helper_command("reg")
            .args(["delete", &key, "/f"])
            .output();
    }
}

#[cfg(target_os = "macos")]
fn unload_macos_launch_agent() {
    if let Some(home) = dirs::home_dir() {
        let plist = home
            .join("Library")
            .join("LaunchAgents")
            .join("com.megacode.hotkey.plist");
        if plist.exists() {
            let _ = std::process::Command::new("launchctl")
                .arg("unload")
                .arg(&plist)
                .status();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_path_removes_files_and_directories_but_ignores_missing() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("launcher");
        let dir = temp.path().join("data");
        fs::write(&file, b"launcher").unwrap();
        fs::create_dir_all(dir.join("nested")).unwrap();
        fs::write(dir.join("nested").join("file"), b"data").unwrap();

        let mut report = UninstallReport::default();
        remove_path(&file, &mut report);
        remove_path(&dir, &mut report);
        remove_path(&temp.path().join("missing"), &mut report);

        assert!(!file.exists());
        assert!(!dir.exists());
        assert_eq!(report.removed, vec![file, dir]);
        assert!(report.skipped.is_empty());
    }
}
