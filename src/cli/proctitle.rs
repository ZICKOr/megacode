//! Mapping from parsed CLI arguments to an initial process title.
//!
//! This logic depends on the clap `Args`/`Command` types defined in `cli`, so
//! it lives in the CLI layer. The low-level title-setting primitives it uses
//! (`compact_process_title`, `session_name`, `set_title`) live in the
//! `process_title` core module.

use crate::cli::args::{AmbientCommand, Args, Command};
use crate::megacode_base::process_title::{compact_process_title, session_name, set_title};

pub(crate) fn initial_title(args: &Args) -> String {
    if args.gui {
        return "megacode gui".to_string();
    }
    match &args.command {
        Some(Command::Gui { .. }) => "megacode gui".to_string(),
        Some(Command::Serve { .. }) => "megacode:server".to_string(),
        Some(Command::MobileServe { .. }) => "megacode mobile-serve".to_string(),
        Some(Command::DeviceConnect { .. }) => "megacode device-connect".to_string(),
        Some(Command::Acp) => "megacode acp".to_string(),
        Some(Command::Server { .. }) => "megacode server".to_string(),
        Some(Command::Connect) => "megacode:client".to_string(),
        Some(Command::Support { .. }) => "megacode:support".to_string(),
        Some(Command::Run { .. }) => "megacode run".to_string(),
        Some(Command::Login { .. }) => "megacode login".to_string(),
        Some(Command::Account { .. }) => "megacode account".to_string(),
        Some(Command::Repl) => "megacode repl".to_string(),
        Some(Command::Update) => "megacode update".to_string(),
        Some(Command::Uninstall) => "megacode uninstall".to_string(),
        Some(Command::Doctor { .. }) => "megacode doctor".to_string(),
        Some(Command::Telemetry(_)) => "megacode telemetry".to_string(),
        Some(Command::Version { .. }) => "megacode version".to_string(),
        Some(Command::Usage { .. }) => "megacode usage".to_string(),
        Some(Command::SelfDev { .. }) => "megacode:selfdev".to_string(),
        Some(Command::Debug { .. }) => "megacode debug".to_string(),
        Some(Command::Auth(_)) => "megacode auth".to_string(),
        Some(Command::Provider(_)) => "megacode provider".to_string(),
        Some(Command::Memory(_)) => "megacode memory".to_string(),
        Some(Command::Session(_)) => "megacode session".to_string(),
        Some(Command::Ambient(subcommand)) => match subcommand {
            AmbientCommand::RunVisible => "megacode ambient visible".to_string(),
            _ => "megacode ambient".to_string(),
        },
        Some(Command::Schedule(_)) => "megacode schedule".to_string(),
        Some(Command::Cloud(_)) => "megacode cloud".to_string(),
        Some(Command::Plugin(_)) => "megacode plugin".to_string(),
        Some(Command::Pair { .. }) => "megacode pair".to_string(),
        Some(Command::Permissions) => "megacode permissions".to_string(),
        Some(Command::Transcript { .. }) => "megacode transcript".to_string(),
        Some(Command::Dictate { .. }) => "megacode dictate".to_string(),
        Some(Command::SetupHotkey {
            listen_macos_hotkey,
            notify_cli_launch,
            listen_windows_hotkey,
            uninstall,
        }) => {
            if *listen_macos_hotkey || *listen_windows_hotkey {
                "megacode hotkey listener".to_string()
            } else if notify_cli_launch.is_some() {
                "megacode shortcut reminder".to_string()
            } else if *uninstall {
                "megacode hotkey uninstall".to_string()
            } else {
                "megacode hotkey setup".to_string()
            }
        }
        Some(Command::Browser { .. }) => "megacode browser".to_string(),
        Some(Command::Replay { .. }) => "megacode replay".to_string(),
        Some(Command::Model(_)) => "megacode model".to_string(),
        Some(Command::ProviderTestCoverage { .. }) => "megacode provider-test-coverage".to_string(),
        Some(Command::ProviderDoctor { .. }) => "megacode provider-doctor".to_string(),
        Some(Command::BugBounty { .. }) => "megacode bugbounty".to_string(),
        Some(Command::AuthTest { .. }) => "megacode auth-test".to_string(),
        Some(Command::Restart { .. }) => "megacode restart".to_string(),
        Some(Command::Menubar { .. }) => "megacode menubar".to_string(),
        Some(Command::SetupLauncher) => "megacode setup-launcher".to_string(),
        #[cfg(unix)]
        Some(Command::ApiBridge { .. }) => "megacode api-bridge".to_string(),
        Some(Command::Free { .. }) => "megacode free".to_string(),
        Some(Command::Tokens { .. }) => "megacode tokens".to_string(),
        Some(Command::Github { .. }) => "megacode github".to_string(),
        Some(Command::Skill { .. }) => "megacode skill".to_string(),
        Some(Command::Mcp { .. }) => "megacode mcp".to_string(),
        None => {
            if let Some(resume) = args.resume.as_deref().filter(|resume| !resume.is_empty()) {
                let prefix = if crate::cli::selfdev::client_selfdev_requested() {
                    "megacode:d:"
                } else {
                    "megacode:c:"
                };
                compact_process_title(prefix, Some(&session_name(resume)))
            } else if crate::cli::selfdev::client_selfdev_requested() {
                "megacode:selfdev".to_string()
            } else {
                "megacode:client".to_string()
            }
        }
    }
}

pub(crate) fn set_initial_title(args: &Args) {
    set_title(initial_title(args));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::megacode_base::storage::lock_test_env;
    use clap::Parser;

    const SELFDEV_ENV: &str = crate::megacode_selfdev_types::CLIENT_SELFDEV_ENV;

    fn with_selfdev_env_removed<T>(f: impl FnOnce() -> T) -> T {
        let _guard = lock_test_env();
        let previous = std::env::var_os(SELFDEV_ENV);
        crate::megacode_core::env::remove_var(SELFDEV_ENV);
        let result = f();
        if let Some(value) = previous {
            crate::megacode_core::env::set_var(SELFDEV_ENV, value);
        }
        result
    }

    #[test]
    fn initial_title_labels_server() {
        with_selfdev_env_removed(|| {
            let args = Args::parse_from(["megacode", "serve"]);
            assert_eq!(initial_title(&args), "megacode:server");
        });
    }

    #[test]
    fn initial_title_labels_resume_client_with_short_name() {
        with_selfdev_env_removed(|| {
            let args = Args::parse_from(["megacode", "--resume", "session_fox_123"]);
            assert_eq!(initial_title(&args), "megacode:c:fox");
        });
    }

    #[test]
    fn initial_title_labels_selfdev_command() {
        with_selfdev_env_removed(|| {
            let args = Args::parse_from(["megacode", "self-dev"]);
            assert_eq!(initial_title(&args), "megacode:selfdev");
        });
    }

    #[test]
    fn initial_title_labels_windows_hotkey_listener() {
        let args = Args::parse_from(["megacode", "setup-hotkey", "--listen-windows-hotkey"]);
        assert_eq!(initial_title(&args), "megacode hotkey listener");
    }

    #[test]
    fn initial_title_labels_hotkey_uninstall() {
        let args = Args::parse_from(["megacode", "setup-hotkey", "--uninstall"]);
        assert_eq!(initial_title(&args), "megacode hotkey uninstall");
    }
}
