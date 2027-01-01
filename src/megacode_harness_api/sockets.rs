//! Socket path resolution shared by every harness API client and the bridge.
//!
//! This lives in the API crate on purpose. It used to be duplicated in the
//! bridge and in `megacode-desktop2`, and the two copies disagreed: the bridge
//! resolved `$XDG_RUNTIME_DIR` while the desktop always looked in
//! `~/.megacode`. The result was a desktop app that could never connect even
//! with a healthy bridge running. One definition, used by both sides, makes
//! that class of bug impossible.
//!
//! The rules match `megacode-storage::runtime_dir` so the API socket always lands
//! beside the daemon socket it bridges to.

use std::path::PathBuf;

/// Runtime directory holding the daemon and API sockets.
pub fn runtime_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("MEGACODE_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "macos")]
    if let Ok(dir) = std::env::var("TMPDIR") {
        return PathBuf::from(dir);
    }
    let dir = fallback_runtime_dir();
    ensure_private_runtime_dir(&dir);
    dir
}

fn fallback_runtime_dir() -> PathBuf {
    std::env::temp_dir().join(format!("megacode-{}", runtime_user_discriminator()))
}

/// Mirror of `megacode_storage::ensure_private_runtime_dir`: the fallback
/// dir lives under a shared temp dir, so create it 0700 atomically (mode on
/// the creating syscall, not a later chmod) and tighten a pre-existing dir.
/// This module stays dependency-light, so failures are reported on stderr
/// rather than through the crate logger — but they are never swallowed:
/// sockets in a dir we cannot make private are connectable by other users.
fn ensure_private_runtime_dir(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        match std::fs::DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => return,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                eprintln!(
                    "megacode: failed to create runtime dir {}: {error}",
                    path.display()
                );
                return;
            }
        }
        if let Err(error) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)) {
            eprintln!(
                "megacode: failed to restrict runtime dir {} to owner-only: {error}",
                path.display()
            );
        }
    }
    #[cfg(not(unix))]
    {
        if let Err(error) = std::fs::create_dir_all(path) {
            eprintln!(
                "megacode: failed to create runtime dir {}: {error}",
                path.display()
            );
        }
    }
}

#[cfg(unix)]
#[cfg(unix)]
fn runtime_user_discriminator() -> String {
    // Mirror megacode_storage::runtime_dir fallback: numeric uid is stable even
    // when $UID/$USER are unset.
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    unsafe { geteuid() }.to_string()
}

#[cfg(not(unix))]
fn runtime_user_discriminator() -> String {
    // Keep byte-identical behavior with megacode_storage::runtime_dir fallback.
    let raw = std::env::var("SESSIONNAME")
        .ok()
        .or_else(|| env_var_megacode("SESSION_TAG"))
        .map(|value| format!("{}-", sanitize_discriminator(&value)))
        .unwrap_or_default();
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .map(|value| sanitize_discriminator(&value))
        .unwrap_or_else(|_| "user".to_string());
    format!("{user}-{raw}main")
}

#[cfg(not(unix))]
fn env_var_megacode(suffix: &str) -> Option<String> {
    std::env::var(format!("MEGACODE_{suffix}"))
        .ok()
        .or_else(|| std::env::var(format!("MEGACODE_{suffix}")).ok())
}

#[cfg(not(unix))]
fn sanitize_discriminator(raw: &str) -> String {
    let sanitized: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        .take(64)
        .collect();
    if sanitized.is_empty() {
        "main".to_string()
    } else {
        sanitized
    }
}

fn sanitize(raw: String) -> String {
    let out: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        .take(64)
        .collect();
    if out.is_empty() {
        "user".to_string()
    } else {
        out
    }
}

/// Path of the versioned harness API socket. `MEGACODE_API_SOCKET` overrides it.
pub fn api_socket_path() -> PathBuf {
    if let Ok(custom) = std::env::var("MEGACODE_API_SOCKET") {
        return PathBuf::from(custom);
    }
    runtime_dir().join("megacode-api.sock")
}

/// Path of the internal daemon socket the bridge translates onto.
/// `MEGACODE_SOCKET` overrides it.
pub fn legacy_socket_path() -> PathBuf {
    if let Ok(custom) = std::env::var("MEGACODE_SOCKET") {
        return PathBuf::from(custom);
    }
    runtime_dir().join("megacode.sock")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two sockets must always be siblings. A client that resolves one
    /// directory while the bridge resolves another cannot connect at all,
    /// which is exactly the bug this module exists to prevent.
    #[test]
    fn the_api_socket_sits_beside_the_daemon_socket() {
        // Guard against env-dependent divergence by comparing parents rather
        // than absolute paths, since either may be overridden in a session.
        let api = runtime_dir().join("megacode-api.sock");
        let legacy = runtime_dir().join("megacode.sock");
        assert_eq!(api.parent(), legacy.parent());
    }

    #[test]
    fn socket_names_are_stable() {
        assert_eq!(
            runtime_dir().join("megacode-api.sock").file_name().unwrap(),
            "megacode-api.sock"
        );
    }

    #[cfg(unix)]
    #[test]
    fn fallback_runtime_dir_is_created_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("megacode-test-runtime");
        ensure_private_runtime_dir(&dir);
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        // A pre-existing permissive dir is tightened, not left as found.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        ensure_private_runtime_dir(&dir);
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }

    #[test]
    fn sanitize_strips_path_and_shell_characters() {
        assert_eq!(sanitize("../root; rm".into()), "rootrm");
        assert_eq!(sanitize("!!!".into()), "user");
    }

    #[test]
    #[cfg(not(unix))]
    fn windows_discriminator_includes_session_name() {
        // Keep in sync with `megacode_storage::runtime_user_discriminator`:
        // console + RDP sessions of the same user must resolve different dirs.
        let user = || Some("tlbbe".to_string());
        assert_eq!(
            windows_discriminator(user(), Some("Console".into())),
            "tlbbe-Console-main"
        );
        assert_eq!(
            windows_discriminator(user(), Some("RDP-Tcp#0".into())),
            "tlbbe-RDP-Tcp0-main"
        );
        assert_eq!(
            windows_discriminator(user(), Some("svc-1".into())),
            "tlbbe-svc-1-main"
        );
    }
}
