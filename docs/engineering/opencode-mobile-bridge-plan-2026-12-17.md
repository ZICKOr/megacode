# OpenCode Mobile Bridge Plan — run Megacode sessions from the OpenCode client

Date: 2026-12-17. Status: proposed, not started.

## Goal

Use the existing OpenCode Mobile client (`alvarolorentedev/opencode-mobile`) as the
mobile UI for Megacode. The agent runs on-device in Termux (`megacode` source build, already
supported by `scripts/install.sh`); the client connects to an OpenCode-2-compatible bridge
served by Megacode and drives the same sessions (prompt, stream, permissions, files, terminal).

## Research findings (2026-12-17)

- Client primary contract: OpenCode 2 native `/api` surface, SDK `@opencode/client` 2.4.2.
  Basic auth, fixed username `opencode`, password is configured password or a
  `/auth/connect/<code>` → `{token}` pairing token.
- Probe set: `GET /api/info`, `/api/health`, `/global/health` (concurrent; v1-vs-v2 detection).
- Experimental routes (jobs/usage/artifacts/automations/media/client-mcp/session
  export-import/generate-text) are version-gated; 404/405 = feature hidden. Minimal server
  is a supported shape.
- App's own oracle: `tests/fake-opencode/server.mjs` (native v2), `self-test.mjs`,
  `session-helpers.mjs`, `state.mjs`, `terminal.mjs`, `workspace.mjs`, `fixtures.mjs`,
  plus `docs/architecture/api-contract.md` (full contract, event list, cursor semantics,
  message record types, prompt/inbox semantics, pty connect-token + WS protocol).
- MegaCode backing assets:
  - `src/cli/gui/web.rs`: tokio HTTP + WS server, per-launch token, loopback bind, CSP.
  - `src/cli/gui/{chat_lifecycle,session_operations,requests,db}.rs`: agent session driving.
  - `src/megacode_base/login_qr.rs::render_unicode_qr`: on-screen QR for pairing.
  - Termux build already supported (CHANGELOG 264, install.sh termux mode).

## Architecture

```
OpenCode Mobile client ──HTTP/SSE/WS (Basic auth)──► megacode mobile-serve (Termux, 127.0.0.1)
   (existing app, unmodified)                            (new bridge subcommand)
                                                          │
                                                          └─► megacode_app_core agent + gui db (sessions, messages)
```

One new subcommand, one new module, no changes to existing GUI/TUI behavior.

## Phases

### Phase 1 — Protocol spec extraction (~0.5 day) ✅ done 2026-12-17 → `opencode2-endpoints.md`
1. Read `tests/fake-opencode/{server,state,session-helpers,terminal,workspace,fixtures}.mjs`
   from `alvarolorentedev/opencode-mobile` at the release we pin.
2. Produce `docs/engineering/opencode2-endpoints.md`: exact route table (method, path,
   request/response JSON, error codes), event names + payload shapes, cursor semantics,
   pty WS frame protocol, advertised version string to report (must be ≥2.3.0 for
   fs.write/session-wait, ≤ the app's installed SDK 2.4.2 features).
3. Pin target OpenCode release + client version; record the floor in the spec.

### Phase 2 — Bridge implementation (~5–10 days) — implemented 2026-12-17 in `src/cli/mobile_bridge.rs` (`megacode mobile-serve`, default port 19750); verified 2026-12-18 — clippy clean, 5 unit tests pass, live smoke (auth/info/session CRUD incl. stored-session merge/fs/shell/SSE + a real agent turn through the GUI bridge) passed on this machine. Remaining: on-device Termux + client pairing test (Phase 3). Notable simplifications vs this plan: PTY is pipe-backed (no kernel PTY; full-screen apps degrade); agent approvals surface as input forms, `GET /api/permission/request` stays empty to avoid duplicate UI; transcript history for stored sessions is synthesized from the GUI transcript (last 40 messages).
New module `src/cli/opencode_bridge/` (or `src/megacode_opencode/`), subcommand
`megacode mobile-serve [--port 19750]`.

2.1 Server core — reuse `cli/gui/web.rs` server stack (tokio TcpListener +
`tokio-tungstenite`, per-launch token). Auth: `Basic opencode:<token>`; token printed and
minted at launch (same model as `generate_gui_token`). Bind 127.0.0.1 only (phone-local
trust; same boundary as the GUI bridge).

2.2 Endpoints (minimal v2 set):
- Probes: `/api/info` (version + capability flags; omit experimental capabilities),
  `/api/health`, `/global/health`.
- Pairing: mint one-shot codes; `GET /auth/connect/<code>` → `{token}`; TUI prints a
  scannable `{code, urls}` Unicode QR via `login_qr::render_unicode_qr`.
- Sessions: `session.list` (cursor paging, `directory` filter), `session.get`,
  `session.active`, create/update/remove/fork, `session.wait`, `session.view`,
  `session.compact`, `session.interrupt`, `session.prompt` (client-minted `msg_` id,
  idempotent retry semantics per contract), `session.command`, `session.shell`,
  `message.list` (single-type filter, cursor), `message.get`, `session.diff`,
  inbox list/update/cancel.
- Permissions/forms: `permission.request.list`, `permission.reply`,
  `permission.saved.list/remove`, `form.list`, `session.form.reply/cancel` —
  backed by the agent's approval/permission machinery.
- Location/project/fs: `location.get`, `project.list`, `file.list/read/write`,
  `GET /api/fs/read/<path>` streaming.
- PTY: `pty.list/create/update/delete`, `pty.connect.token`, WS
  `/api/pty/:id/connect` with cursor resume — spawn `$PREFIX` shell under Termux.
- Events: SSE stream emitting the native event types the reducer consumes
  (message/text/reasoning/tool/inbox deltas, busy/idle, session/permission/
  file/pty updates, compaction). Polling fallback is app-side; we only need SSE.
- Everything else: 404 (feature hiding works).

2.3 Mapping onto MegaCode core:
- Sessions/messages → `cli/gui/db.rs` SQLite + `chat_lifecycle`/`session_operations`;
  OpenCode record types synthesized at the boundary (msg ids `msg_*`, durable sequence
  ordering per contract).
- Live turn events → bridge the agent turn stream (same source the GUI uses) to SSE.
- Tools (swarm, recon, security) → generic OpenCode tool-part cards; no bespoke UI.
- Providers/models → advertise one `megacode` provider group from the provider catalog;
  model picker maps to `/model` choices.

2.4 Tests (required before "done"):
- Port `self-test.mjs` route-by-route assertions into a Rust integration test that
  exercises the bridge (same fixtures, real HTTP client).
- `cargo test --lib` for the new module; strict gates per AGENTS.md.
- Real-device smoke: mobile client ↔ bridge on a Termux phone: connect (QR), list/create
  session, prompt + live stream, permission reply, file open, terminal tab.

### Phase 3 — On-device packaging + keep-alive (~0.5 day + device testing)
- Termux build check: `pkg install rust clang git`, source build; verify `rusqlite`
  bundled sqlite and `tokio::process` under Bionic; add a termux-packages recipe
  later if it proves out.
- Keep agent alive in background: `termux-wake-lock` + Termux:API notification
  plugin; document a one-liner `termux-setup-service` launch (Termux runs megacode as a
  service, client stays the UI).
- Docs: short "Megacode on Termux" page in README (Termux + bridge + QR).

## Risks
- **Event payload fidelity** is the top risk: the app reconciles live transcripts
  against native record shapes; a subtle mismatch breaks live view (history reads still
  work). Mitigated by fake-server self-test as oracle + early real-device smoke.
- **Protocol drift**: pin OpenCode 2 release + client version; revisit on upstream bump.
- **PTY on Termux**: cursor-resume WS frames must match `terminal.mjs` exactly;
  worst case the terminal tab degrades (rest of the app still works).
- **Background limits**: Android may suspend Termux under aggressive battery modes;
  wake-lock mitigates but user must allow.
- Security: bridge executes shell commands; 127.0.0.1-only bind + per-launch token is
  the boundary (same threat model as `--gui --web`).

## Skipped / out of scope
- Custom mobile client (no Gradle/JNI work).
- OpenCode 1 compat layer (v1 is legacy; app defaults to v2).
- Experimental surfaces (jobs/usage/artifacts/automations/media/client-mcp/export):
  404 until genuinely needed.
- Cloud Link (managed connector) — unrelated product.
