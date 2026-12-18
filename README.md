<a id="readme-top"></a>

<div align="center">

<a href="https://github.com/ZICKOr/megacode">
  <img src="assets/megacode-hero.jpg" alt="MegaCode — Free Multi-Provider AI Coding Agent" width="840">
</a>

<br>

# MegaCode: Free Multi-Provider AI Coding Agent

**Built in Rust by [ZieDev2026](https://github.com/ZICKOr). Scans and routes free-tier AI models across dozens of providers automatically, while its built-in NoBleed Token Saver cuts prompt and tool-output waste on every turn.**

<br>

[![Website](https://img.shields.io/badge/Website-zickor.github.io%2Fmegacode-0B0D12?style=for-the-badge&logo=githubpages&labelColor=0d1017&color=38BDF8)](https://zickor.github.io/megacode/)
[![GitHub repo](https://img.shields.io/badge/GitHub-ZICKOr%2Fmegacode-181717?style=for-the-badge&logo=github&labelColor=0d1017&color=22D3EE)](https://github.com/ZICKOr/megacode)
[![Rust](https://img.shields.io/badge/Built_in-Rust-DEA584?style=for-the-badge&logo=rust&labelColor=0d1017)](Cargo.toml)
[![License](https://img.shields.io/badge/License-MIT-F5A623?style=for-the-badge&labelColor=0d1017)](LICENSE)
[![Smart Free Router](https://img.shields.io/badge/Routing-Smart_Free_Router-2CBB5D?style=for-the-badge&labelColor=0d1017)](#smart-multi-provider-free-routing)
[![Token Saver](https://img.shields.io/badge/Token_Saver-NoBleed_Always_On-4A90D9?style=for-the-badge&labelColor=0d1017)](#built-in-nobleed-token-saver)

</div>

---

## Why MegaCode

- **Free-Tier First (Smart Free Router)**: Connects directly to **28+ curated free-tier providers**, local inference servers (**Ollama**, **LM Studio**, **llama.cpp**), and **custom OpenAI-compatible endpoints** via API key & URL.
- **Native GitHub Auth & Zero-Leak Git Agent**: Sign in once with `megacode github login` (browser OAuth or PAT) so MegaCode can clone, push, create repos, and open PRs on any public or private repository while automatically authenticating `git` inside agent `bash` sessions and enabling `github-models`.
- **Always-On NoBleed Token Saver**: Compresses noisy build/git/search outputs in native Rust, spills `>16 KB` outputs to disk for targeted `recall`, reads file outlines before full slices, deduplicates repeat reads, trims verbose tool schemas, and escalates terse replies automatically under context pressure.
- **Native Terminal UI & Desktop Workbench**: Fast Rust TUI (`megacode`) plus desktop GUI mode (`megacode --gui`).
- **45+ Built-in Tools & Parallel Swarms**: Edit files, run tests, search codebases with fast built-in grep, automate Firefox, interact with desktop apps, orchestrate MCP servers/skills, and spawn parallel swarm workers.

---

## Smart Multi-Provider Free Routing

MegaCode connects directly to free-tier providers and aggregates them natively inside the agent runtime — no separate proxy or JSON key export required for chat, thinking/planning, or tool execution:

```powershell
# 1. Connect built-in providers directly with API keys (supports multi-key pools)
megacode free setup groq --key gsk_...
megacode free add myhost --url https://api.example.com/v1 --key sk_...

# 2. Scan all configured providers & custom endpoints with live chat pings
#    Verifies working thinking/coding/chat models and activates #1 automatically
megacode free scan

# 3. Inspect ranked provider health, verified tags, latency, and local endpoints
megacode free status

# 4. Probe live endpoints or switch routing strategy / default provider
megacode free doctor
megacode free strategy fastest          # balanced | fastest | smartest | most-reliable | custom
megacode free use auto                  # or: megacode free use groq / nvidia-nim / ...
```

### Supported Providers & Auto-Failover

- **Built-in Free-Tier Providers**: `gemini-api`, `groq`, `cerebras`, `nvidia-nim`, `openrouter` (`:free` models), `mistral`, `github-models`, `cloudflare-ai`, `sambanova`, `cohere`, `huggingface`, `hyperbolic`, `siliconflow`, `novita`, `llm7`, `pollinations`, `requesty`, `routeway`, `electronhub`, `airforce`, `sealion`, `typhoon`, `unorouter`, `zai`, `tokenharbor`, plus local `ollama` (`11434`), `lmstudio` (`1234`), and `dragonmeta` / `llama.cpp` (`8080`).
- **Multi-Key Pool Rotation**: Stores multiple keys per provider and automatically rotates on `429` cooldowns.
- **Automatic Live Failover**: If an active provider returns `401`, `402`, `403`, `404`, `413`, `429`, or `5xx` (including async streaming errors), MegaCode puts that endpoint in cooldown and immediately fails over across all verified free models (built-in and custom `baseUrl` endpoints).
- **Subtask Routing**: Background compaction and summary subtasks automatically route to fast configured free models.

---

## Built-in NoBleed Token Saver

Active by default on every session (`[token_saver]` in `~/.megacode/config.toml`):

1. **Native Rust RTK Output Compression**: Strips ANSI escape codes, collapses consecutive duplicate lines, compacts Cargo/test build logs while keeping errors, caps repetitive grep matches, trims long git diffs/logs, and filters `node_modules` / `target` / cache noise.
2. **Automatic `>16 KB` Disk Spill & `recall` Tool**: Large command or search outputs spill to session storage cleanly, returning a compact head/tail preview and spill ID for selective inspection via `recall(id, query, start_line, end_line)`.
3. **Outline & Targeted `read`**: `read(mode="outline")` extracts symbols, signatures, and headings with line numbers first; `query` filters lines; per-session dedup skips re-reading unchanged files and invalidates automatically on edits.
4. **Cached `project_map`**: Generates a compact repository layout once and injects a lightweight dynamic map instead of repeated directory walks.
5. **Context-Escalating Terse Output**: `lite` by default, escalating to `full` at 20k context tokens and `ultra` at 60k tokens (keeping full clarity for security warnings and irreversible actions).
6. **Live Savings Telemetry**: Track live savings in the TUI status strip (`saved=... tok`), via `/tokens`, or on the CLI:

```powershell
megacode tokens                # breakdown across RTK, spills, outlines, dedup, schema trimming
megacode tokens style ultra    # off | lite | full | ultra
megacode tokens reset
```

---

## GitHub Login & Repository Workflows

Sign in to GitHub once so MegaCode can work on any public or private repository without embedding tokens in `.git/config` or leaking credentials in output:

```powershell
# 1. Interactive GitHub OAuth device login (opens browser) or direct PAT login
megacode github login
megacode github login --token <YOUR_PAT>

# 2. Check signed-in account, granted scopes, git auto-auth, and github-models readiness
megacode github status

# 3. Work with repositories and Pull Requests directly
megacode github repos [query]
megacode github clone owner/repo [dir]
megacode github create my-project --private
megacode github pr --title "Implement feature"
```

- **Zero-Leak Agent Git Auth**: When signed in, every `git` command run by the MegaCode agent (`bash` tool) automatically receives ephemeral `GIT_CONFIG_*` `http.https://github.com/.extraHeader` credentials and `GIT_TERMINAL_PROMPT=0` in process memory only — nothing is ever written to `.git/config`.
- **Automatic `github-models` Unlock**: Logging in also writes `GITHUB_TOKEN` to `~/.megacode/github-models.env`, immediately enabling GitHub Models inside Smart Free Router rotation.
- **TUI Check**: Inspect `/github` or `/github status` and run `/github logout` anytime inside the terminal UI.

---

## One-Line Install

Install MegaCode CLI and the Desktop workbench from [zickor.github.io/megacode/#install](https://zickor.github.io/megacode/#install):

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/ZICKOr/megacode/main/scripts/install.ps1 | iex
```

**macOS, Linux, & Termux:**
```bash
curl -fsSL https://raw.githubusercontent.com/ZICKOr/megacode/main/scripts/install.sh | bash
```

Both installers verify `SHA256SUMS` digests when present, configure `PATH` automatically, and create Start Menu / Desktop shortcuts (`MegaCode.Desktop.exe`) on Windows.

---

## Desktop App

Launch the built-in React + WebView2 / WKWebView desktop workbench anytime:

```powershell
megacode --gui     # native desktop window (or `MegaCode` Desktop shortcut)
megacode gui --web # open the same UI in your default browser
```

---

## MegaCode on Android (WebView APK + Termux)

### Option 1: Build the APK locally (requires Android SDK/Gradle)

```bash
# Install Android command-line tools (once)
wget https://dl.google.com/android/repository/commandlinetools-linux-11076708_latest.zip
unzip commandlinetools-linux-11076708_latest.zip -d cmdline-tools
yes | cmdline-tools/bin/sdkmanager --install "platforms;android-35" "build-tools;35.0.0"
yes | cmdline-tools/bin/sdkmanager --licenses

# Build the APK
./gradlew assembleRelease
# Output: app/build/outputs/apk/release/app-release.apk
```

### Option 2: Use OpenSource Mobile app with the bridge

Or use the upstream [OpenCode Mobile](https://getopencode.app/docs/getting-started)
app and the `mobile-serve` bridge (see below).

### Termux installation

```bash
# Termux on the phone
pkg install -y rust python clang git

# Optional: increase rustc stack limit for large crates
export RUST_MIN_STACK=16777216

# Install MegaCode
curl -fsSL https://raw.githubusercontent.com/ZICKOr/megacode/main/scripts/install.sh | bash

# Start the web GUI (auto-selects a stable port 19731-19741)
megacode gui --web    # or megacode mobile-serve
```

**If build crashes with SIGSEGV:** the stack is too small for rustc.
Set `RUST_MIN_STACK=16777216` before running the install script.

---

## Mobile Bridge (`megacode mobile-serve`)

When using the OpenCode Mobile APK (or the web UI from another device), run:

```bash
megacode mobile-serve       # defaults to 127.0.0.1:19750
megacode mobile-serve --port 19750 --password secret
```

The bridge prints a QR code and connection details:

```
MegaCode mobile bridge
URL: http://127.0.0.1:19750
Username: opencode
Password: <generated>
Pairing QR: <unicode QR>
```

- **QR code**: Scan it in the OpenCode Mobile app (pairing valid 5 minutes)
- **Manual connection**: `http://127.0.0.1:19750`, user `opencode`, the printed password
- **Protocol**: OpenCode-2 wire protocol (see `docs/engineering/opencode2-endpoints.md`)

The bridge spawns `megacode gui --bridge` internally, so sessions are shared
with the TUI and desktop GUI.

---

## Quick Start & Build from Source

### Prerequisites
- Rust toolchain (`stable`, `>= 1.94.1`)
- Node.js (`>= 22`) for embedding the Desktop GUI frontend (`src/cli/gui/ui`)
- Windows: Visual Studio 2022 Build Tools (MSVC x64) + Python 3 (for bundled skills compression)

### Build (Windows PowerShell)

```powershell
$vc = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
cmd /c "`"$vc`" >nul 2>&1 && set" | ForEach-Object {
  if ($_ -match '^([^=]+)=(.*)$') {
    [Environment]::SetEnvironmentVariable($matches[1], $matches[2], 'Process')
  }
}
$env:RUSTUP_TOOLCHAIN = "stable"
cargo build --release --bin megacode
```

### Build (Linux / macOS)

```bash
cargo build --release --bin megacode
```

Install the binary onto your `PATH` (e.g. `~/.cargo/bin/megacode` or `megacode.exe`) and run:

```bash
megacode
```

---

## TUI & CLI Commands

| Command | Description |
|---|---|
| `/free`, `megacode free status` | Show ranked free providers, key pool health, verified status, and local models |
| `megacode free scan` | Live-test configured & custom providers and lock in working free models |
| `/free setup [provider] [key]` | Inspect free provider signup links or save an API key |
| `/free add <id> <url> <key> [model]` | Connect a custom OpenAI-compatible API endpoint directly |
| `/free use <provider\|auto> [model]` | Switch active/default provider and model immediately |
| `/free strategy <mode>` | Switch strategy (`balanced`, `fastest`, `smartest`, `most-reliable`, `custom`) |
| `/free chain <id1> <id2> ...` | Set an ordered custom failover chain |
| `/tokens`, `megacode tokens` | View NoBleed Token Saver savings breakdown |
| `/tokens style <off\|lite\|full\|ultra>` | Set terse response discipline level |
| `/tokens spills` / `/tokens reset` | List session `>16 KB` spills or reset savings counters |
| `/github`, `megacode github status` | Show GitHub sign-in, scopes, git auto-auth, and `github-models` status |
| `megacode github login` / `repos` / `clone` / `create` / `pr` | Sign in to GitHub and manage repos or PRs (`--token`, `--private`, `--draft`) |
| `/model`, `/plan`, `/compact`, `/usage`, `/help` | Core session, planning, compaction, and help controls |

---

## Configuration & Attribution

- **Config & State**: `~/.megacode/` and `MEGACODE_*` environment variables. Never commit `*.env` or `verified-free-models.json`.
- **OAuth Callback**: OpenAI (Codex OAuth) listens on `http://localhost:1455/auth/callback` during `/login` (see [OAUTH.md](OAUTH.md)).
- **Author**: **ZieDev2026** — [https://github.com/ZICKOr](https://github.com/ZICKOr)
- **Repository**: [https://github.com/ZICKOr/megacode](https://github.com/ZICKOr/megacode)
- **License**: [MIT](LICENSE)
