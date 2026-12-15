# Configuration

Megacode stores durable data outside the project. On Linux and macOS the
default root is `~/.megacode/`. On Windows it is `%USERPROFILE%/.megacode/`.
Set `MEGACODE_HOME` to override this root on any platform. The root contains
`config.toml`, `sessions/`, and `logs/`. Runtime sockets can use a separate root.

## Top-level config file

[config.example.toml](../config.example.toml) contains a minimal configuration.

The main config lives at `config.toml` inside the config directory. It is
created the first time you run `megacode login`. The schema is intentionally
flat and self-documenting:

```toml
# Default model used when a session does not override it.
default_model = "claude-api:claude-fable-5"

# Telemetry: "everything" | "no_content" | "nothing"
telemetry = "no_content"

# Maximum number of child agents the orchestrator may spawn.
max_child_agents = 16

# Reasoning effort: "none" | "low" | "medium" | "high" | "swarm" | "swarm-deep"
reasoning_effort = "low"

[providers.openai]
kind = "openai"
api_key = "env:MEGACODE_OPENAI_API_KEY"

[providers.anthropic]
kind = "anthropic"
api_key = "env:MEGACODE_ANTHROPIC_API_KEY"
```

`api_key = "env:..."` is the recommended form: the key is read from the named
environment variable at use time, never persisted to disk.

## Environment variables

| Variable | Purpose |
| --- | --- |
| `MEGACODE_OPENAI_API_KEY` | OpenAI API key |
| `MEGACODE_ANTHROPIC_API_KEY` | Anthropic API key |
| `MEGACODE_GEMINI_API_KEY` | Google Gemini API key |
| `MEGACODE_BEDROCK_*` | AWS Bedrock credentials (when `--features bedrock`) |
| `MEGACODE_NO_TELEMETRY=1` | Force telemetry off regardless of config |
| `MEGACODE_ROUNDED_PILLS=on\|off` | Override the rounded-pill glyph detector |
| `MEGACODE_SCRATCH_DIR` | Where scratch / venv / worktree files go (defaults to a per-user dir) |
| `MEGACODE_PURGE=1` | Used by the uninstall script to also remove config + sessions |

## Per-project overrides

Drop an `AGENTS.md` file in your project's working directory to add
project-specific guidance. Megacode reads it on every session start and
injects the contents into the system prompt as a `## Project Agents` section.

Prepend `@/path/to/file.md` to reference additional files.

## Sessions are crash-safe

Every message, every tool call, every checkpoint is persisted to disk
synchronously as it happens. Killing Megacode with `Ctrl+C`, dropping your
SSH connection, or a kernel panic all leave the session in a `Crashed`
state — never a corrupted one. Resume with `megacode --resume`.

## Resetting

To start fresh while keeping the binary, back up the state root and then remove
that directory. Removing the state root also removes saved sessions.
