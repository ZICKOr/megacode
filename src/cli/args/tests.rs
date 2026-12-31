#[cfg(test)]
#[allow(clippy::module_inception)]
mod tests {
    use super::super::*;
    use clap::{CommandFactory, Parser, error::ErrorKind};

    #[test]
    fn verify_args_parse() {
        // Verify that the Args struct parses without error.
        let args = Args::try_parse_from(["megacode"]);
        assert!(args.is_ok(), "default args should parse: {:?}", args.err());
    }

    #[test]
    fn verify_serve_command() {
        let args = Args::try_parse_from(["megacode", "serve"]).unwrap();
        assert!(matches!(args.command, Some(Command::Serve { .. })));
    }

    #[test]
    fn verify_version_command() {
        let args = Args::try_parse_from(["megacode", "version"]).unwrap();
        assert!(matches!(args.command, Some(Command::Version { .. })));
    }

    #[test]
    fn compatible_provider_accepts_discovery_or_manual_default() {
        let mut argv = vec![
            "megacode",
            "provider",
            "add",
            "team",
            "--base-url",
            "https://gateway.example/v1",
        ];
        let args = Args::try_parse_from(&argv).unwrap();
        assert!(args.model.is_none());
        argv.extend(["--model", "org/chat", "--discover", "--api-key-stdin"]);
        let args = Args::try_parse_from(argv).unwrap();
        assert_eq!(args.model.as_deref(), Some("org/chat"));
        assert!(matches!(
            args.command,
            Some(Command::Provider(ProviderCommand::Add {
                discover: true,
                api_key_stdin: true,
                ..
            }))
        ));
    }

    #[test]
    fn verify_run_command() {
        let args = Args::try_parse_from(["megacode", "run", "hello"]).unwrap();
        assert!(matches!(args.command, Some(Command::Run { .. })));
    }

    #[test]
    fn run_effort_and_reasoning_stream_flags() {
        for flag in ["--effort", "--variant"] {
            let args = Args::try_parse_from([
                "megacode",
                "run",
                flag,
                "low",
                "--ndjson",
                "--thinking",
                "hello",
            ])
            .unwrap();
            assert!(matches!(args.command, Some(Command::Run {
                effort: Some(level), thinking: true, ndjson: true, ..
            }) if level == "low"));
        }
        assert!(Args::try_parse_from(["megacode", "run", "--effort", "swarm", "hello"]).is_err());
        assert!(Args::try_parse_from(["megacode", "run", "--thinking", "hello"]).is_err());
    }

    #[test]
    fn verify_repl_command() {
        let args = Args::try_parse_from(["megacode", "repl"]).unwrap();
        assert!(matches!(args.command, Some(Command::Repl)));
    }

    #[test]
    fn verify_bug_bounty_orchestrate_parses() {
        // Regression: Orchestrate once defined a local `resume: bool`
        // whose clap id collided with the global `resume: Option<String>`,
        // panicking clap's downcast on every orchestrate invocation.
        let args = Args::try_parse_from([
            "megacode",
            "bug-bounty",
            "orchestrate",
            "http://localhost:3000",
            "--dry-run",
            "--resume-run",
        ])
        .unwrap();
        match args.command {
            Some(Command::BugBounty {
                command:
                    BugBountyCommand::Orchestrate {
                        resume_run,
                        dry_run,
                        ..
                    },
                ..
            }) => {
                assert!(resume_run);
                assert!(dry_run);
            }
            other => panic!("unexpected parse: {other:?}"),
        }
    }

    #[test]
    fn verify_update_command() {
        let args = Args::try_parse_from(["megacode", "update"]).unwrap();
        assert!(matches!(args.command, Some(Command::Update)));
    }

    #[test]
    fn verify_uninstall_command() {
        let args = Args::try_parse_from(["megacode", "uninstall"]).unwrap();
        assert!(matches!(args.command, Some(Command::Uninstall)));
    }

    #[test]
    fn verify_provider_flag() {
        let args = Args::try_parse_from(["megacode", "--provider", "openai"]).unwrap();
        assert_eq!(args.provider, ProviderChoice::Openai);
    }

    #[test]
    fn verify_model_flag() {
        let args = Args::try_parse_from(["megacode", "--model", "gpt-4"]).unwrap();
        assert_eq!(args.model.as_deref(), Some("gpt-4"));
    }

    #[test]
    fn verify_resume_flag() {
        let args = Args::try_parse_from(["megacode", "--resume"]).unwrap();
        assert_eq!(args.resume.as_deref(), Some(""));

        let args = Args::try_parse_from(["megacode", "--resume", "session-123"]).unwrap();
        assert_eq!(args.resume.as_deref(), Some("session-123"));
    }

    #[test]
    fn every_registered_subcommand_produces_help() {
        fn check_help(command: &clap::Command, path: &mut Vec<String>) -> usize {
            let mut checked = 0;
            for child in command.get_subcommands() {
                path.push(child.get_name().to_owned());
                let error = Args::try_parse_from(path.iter().map(String::as_str).chain(["--help"]))
                    .expect_err("help exits before running a command");
                assert_eq!(
                    error.kind(),
                    ErrorKind::DisplayHelp,
                    "{}: {error}",
                    path.join(" ")
                );
                let help = error.to_string();
                assert!(help.contains("Usage:"), "{}: {help}", path.join(" "));
                checked += 1 + check_help(child, path);
                path.pop();
            }
            checked
        }

        let cli = Args::command();
        let checked = check_help(&cli, &mut vec![cli.get_name().to_owned()]);
        assert!(checked >= cli.get_subcommands().count() && checked > 0);
    }

    #[test]
    fn verify_telemetry_command() {
        let args = Args::try_parse_from(["megacode", "telemetry", "status"]).unwrap();
        assert!(matches!(args.command, Some(Command::Telemetry(_))));
    }
}
