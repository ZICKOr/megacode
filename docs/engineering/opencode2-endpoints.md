# OpenCode 2 Bridge Endpoint Spec — for `megacode mobile-serve`

Phase 1 output of the OpenCode Mobile bridge plan (see
`opencode-mobile-bridge-plan-2026-12-17.md`). This spec is the build contract
for the Rust bridge: the minimal OpenCode-2-compatible server surface that lets
the OpenCode Mobile APK drive MegaCode sessions.

## Sources (pinned)

- Client: `alvarolorentedev/opencode-mobile` @ `45904408` (2026-12-17),
  `@opencode/client` **2.4.2**. APK: arm64-v8a, GitHub releases / Play.
- Protocol reference (ground truth, re-fetch at build time):
  - `tests/fake-opencode/server.mjs` — deterministic native-v2 fake server.
  - `tests/fake-opencode/{state,session-helpers,fixtures,terminal,workspace}.mjs`
  - `tests/fake-opencode/self-test.mjs` — protocol conformance checks.
  - `docs/architecture/api-contract.md` — app-side contract notes.
- Advertised version: `GET /api/info` → `version: "2.4.2"` (match the app's
  pinned SDK; the app gates 2.3.0+ and 2.4.0+ features on the reported version).

## Transport and auth

- Bind `127.0.0.1` only (phone-local trust, same boundary as `--gui --web`).
- **Basic auth**: username `opencode`, password = the server's connection
  password or a pairing token (fake-server line 591-594:
  `Authorization: Basic base64("opencode:<secret>")`; failure →
  `401 {_tag: "UnauthorizedError", message: "Authentication required"}`).
- **Pairing**: one-shot codes, 5-minute TTL. `GET /auth/connect/<code>` →
  `200 {"token": "<pairingToken>"}`; the token then works as the Basic password.
  The TUI prints a scannable QR encoding `{"code","urls"}` JSON (the app's
  `pairing.ts` accepts current `{code, urls}` payloads and older
  `{urls, username, password}` shapes; URLs must be reachable from the phone —
  loopback is fine here since APK and bridge share the device).
- CORS: every JSON response carries `Access-Control-Allow-Origin: *` plus
  `Access-Control-Allow-Headers: Content-Type, Authorization, x-opencode-ticket`
  and `Access-Control-Allow-Methods: GET, POST, PUT, PATCH, DELETE, OPTIONS`;
  `OPTIONS` → `204`.

## Conventions

- Scoped reads take `location[directory]` as a query param; when required and
  absent → `400 {error: "location[directory] is required"}`.
- Most responses wrap payload in `{ location, data }` or `{ data }`; a handful
  (session list, project list, provider, model, agent, skill, reference)
  return bare arrays or `{ location, data }` — see table.
- Cursors are opaque: base64url of a JSON object (`{"offset":n}` for the fake;
  keep it opaque on both sides; "a first page alone must never be mistaken
  for the complete list").
- Unknown route → `404 {"error": "Not found"}`; wrong method on known route →
  the app treats `404/405` as *feature hidden*, so **any route we don't
  implement simply returns 404**.
- 409 busy: `{"_tag": "SessionBusyError", "sessionID", "message"}`.
- 400: `{"_tag": "BadRequest", "message"}`.
- SSE: `GET /api/event` — `Content-Type: text/event-stream`, immediate
  `data: <event>\n\n` of type `server.connected`, keepalives `: keepalive\n\n`,
  events as `data: <json>\n\n`. App polls instead when SSE is unavailable
  (ADR 0004), so one missing SSE event is recoverable; missing endpoints are not.
- Message IDs are client-minted `msg_*` per prompt submission and reused on
  retries (idempotency key); session IDs `session-*`, message IDs `message-*`
  server-side, event IDs `event-*` (any opaque unique strings work).

## Event envelope (SSE payload)

```json
{ "id": "event-7", "created": 1734..., "type": "<event>",
  "location": { "directory": "<active project dir>" }, "data": { ... } }
```

Event catalog used by the app's live reducer (emit the M-level set; O-level
are harmless extras; unknown types are ignored):

| Type | data fields | Level |
|---|---|---|
| `server.connected` | `{}` | M |
| `session.created` | `sessionID, projectID, location` | M |
| `session.deleted` | `sessionID` | M |
| `session.renamed` | `sessionID, title` | M |
| `session.execution.started` / `succeeded` / `failed` | `sessionID` (+ `error`) | M |
| `session.retry.scheduled` | `sessionID, assistantMessageID, attempt, at, error` | M |
| `session.step.ended` | `sessionID, messageID` | M |
| `session.message.content.updated` | `sessionID, messageID, content: [part]` | M |
| `session.shell.ended` | `sessionID, shellID, shell {command,status,exit}` | M |
| `session.compaction.started` / `ended` | `sessionID` | M |
| `session.revert.staged` / `session.revert.cleared` | `sessionID, revert?` | O |
| `session.forked` | `sessionID` | O |
| `session.viewed` | `sessionID, idle` | O |
| `permission.asked` | the full permission request record | M |
| `form.created` | `{ form: <form record> }` | M |
| `project.updated` | projectInfo | O |
| `mcp.status.changed` | `{ server }` | O |
| `command.updated`, `config.updated` | invalidate cached catalogs | O (emit after slash-command catalog changes) |

## Record shapes (native v2, from fixtures/state)

**Session**
```json
{ "id": "session-1", "projectID": "project-demo",
  "location": { "directory": "/path" }, "title": "", 
  "model": { "id": "openai/gpt-4.1-mini", "providerID": "openai" },
  "agent": "build", "cost": 0.0,
  "tokens": { "input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0} },
  "time": { "created":..., "updated":..., "idle":... } }
```
Forked sessions add `parentID`. Assistant completion sets
`time.completed`, `tokens` (per-call usage), `cost`, `finish: "stop"`, and
accumulates into session totals; an `idle` message with `outcome` follows.

**Message record**: `{ "id", "type": "user|assistant|idle|shell|synthetic|...",
"time": {"created", "completed"?}, ...type-specific }`

- `user`: `{ text, files?: [{path, mention:{start,end,text}}?], agents?, skills?, metadata? }`
- `assistant`: `{ agent, model, content: [part], snapshot?, error?, retry? }`
  - parts: `{ type: "text", text }`,
    `{ type: "tool", id, name, time:{created,completed}, state: { status: "completed", input, content: [{type:"text",text}] } }`
    (also `reasoning` parts),
  - `snapshot: { start, end, files: [path] }` — turn diff reference.
- `idle`: `{ outcome: "succeeded" | "failed" }`
- `shell`: `{ command, status: "exited", exit, output: {output, cursor, size, truncated}, time }`

**Inbox item**: `{ id, sessionID, payload: { text, files?, agents?, skills? }, ... }`
(listed by `GET /api/session/:id/inbox`; DELETE/PATCH per item; the app's
"admitted" prompt inserts its own `msg_` id into the inbox flow).

**Permission request**
```json
{ "id": "permission-1", "sessionID": "session-1", "action": "edit_file",
  "resources": ["path"], "save": ["glob"], "metadata": { "source": "megacode" } }
```
Reply: `POST /api/session/:id/permission/:pid/reply` body `{ decision }`
(decision: allow/deny value, `always`-style save honored from `save` globs).
`GET /api/permission/request` → `{ data: [requests] }` (scoped to
`location[directory]`; 400 if missing).

**Form**
```json
{ "id": "question-1", "sessionID": "session-1", "title": "Approach",
  "fields": [{ "key","type":"string|multiselect|...", "title", "description",
               "options": [{label,value,description}?], "custom"?, "required"?,
               "when": [{key,op,value}]? }] }
```
Reply: `POST /api/session/:id/form/:fid/reply` (body = answers keyed by
field) / `.../cancel`. `GET /api/form` → `{ data: [forms] }` (400 without
`location[directory]`).

**Diff (turn diff, v2 shape)**: `[{ "file", "patch", "additions", "deletions",
"status" }]` from `GET /api/session/:id/diff?from=<userMessageID>`.
VCS: `GET /api/vcs/status`, `GET /api/vcs/diff?mode=working|branch`
(400 without `location[directory]`).

**Model / provider / agent / skill / reference / command catalogs**
(`GET /api/{provider,model,model/default,agent,skill,reference,command}`):
```json
model: { "id": "prov/modelID", "modelID", "providerID", "name",
  "capabilities": { "tools": true, "input": ["text"], "output": ["text"] },
  "variants": [], "cost": [{ "input", "output", "cache": { "read", "write" } }],
  "status": "active", "enabled": true,
  "limit": { "context": 128000, "output": 4096 } }
provider: { "id", "name", "activation": "auto", "integrationID", "package" }
agent/skill/command: arrays of `{ name, description?, ...metadata }`
reference: [{ "name","path","description","hidden","source":{type,path} }]
```

**Pty record**: `{ "id": "pty-1", "projectID", "command"?, "cwd"?, "size"?,
"status" }`. Routes: `GET /api/pty` (list), `POST /api/pty` (create),
`GET/PUT/DELETE /api/pty/:id`, `POST /api/pty/:id/connect-token` →
`{ data: { url, token, cursor } }`; WS connects to `/api/pty/:id/connect`
with `?ticket=<token>&cursor=<n>`.
WS framing (terminal.mjs): server first sends `output.slice(cursor)` (cursor
`"-1"` → empty), then `"\x00" + JSON({ "cursor": <new output length> })`;
subsequent output arrives as raw text frames; client → server: raw input
bytes; server closes `1000` on exit.

**Project / location**: `GET /api/location?location[directory]=` →
`{ directory, project: { id, directory, canonical } }` (resolving a directory
also *unarchives* it and registers new top-level dirs as projects).
`GET /api/project?archived=` → bare array of
`{ id, canonical, time: {created, updated, archived?}, sandboxes, vcs?, name? }`.

**Config**: `GET /api/config` → config document entries for the location.

**Shell (ad-hoc, not PTY)**: `GET /api/shell` → `{ location, data }`,
`POST /api/shell` → run + output, `GET /api/shell/:id` →
`{ output: {...}, ... }`, `DELETE /api/shell/:id`,
`GET /api/shell/:id/output` — the fake also exposes `/api/shell` records with
cursor-paged output.

## Route table — bridge implementation tiers

**M (minimum viable: connect → chat → stream → approve → files → terminal).**
App core screens depend on these; everything else degrades on 404/405.

| Route | Method | Notes |
|---|---|---|
| `/api/info` | GET | `{ version: "2.4.2", pid, urls, paths: { tmp } }` |
| `/api/health`, `/global/health` | GET | `200` (probe set; 5s app timeout) |
| `/auth/connect/<code>` | GET | pairing → `{ token }` |
| `/api/event` | GET | SSE (envelope + catalog above) |
| `/api/location` | GET | resolve/unarchive |
| `/api/project` | GET | catalog |
| `/api/config` | GET | config document |
| `/api/provider`, `/api/model`, `/api/model/default` | GET | advertise megacode provider + `/model` choices |
| `/api/agent`, `/api/skill`, `/api/command` | GET | agent/skill/ slash catalogs (commands → megacode slash commands) |
| `/api/session` | GET/POST | list (cursor, `directory`, `archived`, `parentID` filters; default page 50) / create `{ location: { directory }, title }` |
| `/api/session/active` | GET | `{ data: { "<sid>": { type: "running" } } }` (busy only, no retries) |
| `/api/session/:id` | GET/DELETE/PATCH | fetch / delete / update (title) |
| `/api/session/:id/fork` | POST | `{ before? }` |
| `/api/session/:id/message` | GET | page 200 initial / 20 recovery, `order=desc`, `type` single-record filter, cursor paging |
| `/api/session/:id/diff` | GET | `?from=` turn diff, v2 shape |
| `/api/session/:id/inbox` | GET | list; `DELETE/PATCH /inbox/:itemId` |
| `/api/session/:id/prompt` | POST | `{ messageID?, sessionID, text, files, agents, skills, delivery }`; idempotent on `messageID`; 4xx definite-reject vs 5xx uncertain (no auto replay) |
| `/api/session/:id/interrupt` | POST | abort active turn |
| `/api/session/:id/command` | POST | `{ command, arguments }` → slash catalog execution |
| `/api/session/:id/shell` | POST | `{ command }` → `shell` message record |
| `/api/session/:id/compact` | POST | megacode compaction; emit started/ended |
| `/api/session/:id/(agent|model)` | POST | selection |
| `/api/session/:id/view` | POST | `{ idle }` read-receipt (stale-safe: max) |
| `/api/session/:id/revert(/stage)` | POST/DELETE | 409 when busy |
| `/api/permission/request` | GET | pending list (scoped) |
| `/api/session/:id/permission/:pid/reply` | POST | `{ decision }` |
| `/api/form` | GET | pending forms (scoped) |
| `/api/session/:id/form/:fid/(reply|cancel)` | POST | answers / cancel |
| `/api/fs/find`, `/api/fs/list` | GET | directory listing for the file browser |
| `/api/fs/read/<path>` | GET | raw bytes (streaming; `?location[directory]=`) |
| `/api/pty` | GET/POST | list / create |
| `/api/pty/:id` | GET/PUT/DELETE | manage |
| `/api/pty/:id/connect-token` | POST | `{ url, token, cursor }` |
| WS `/api/pty/:id/connect` | upgrade | ticket + cursor frames (terminal.mjs protocol) |
| `/api/vcs/status`, `/api/vcs/diff` | GET | scoped |

**O (nice to have; 404-acceptable, add when trivial from M):**
`/api/reference`, `/api/session/:id/generate` (`/btw`),
`/api/experimental/session/stats` (mission-control window; zero-fill is fine),
`/api/plugin` (`{ data: [] }`), `/api/credential` (empty list OK — app maps
"no accounts"), `/api/shell` ad-hoc runs, `experimental.job` (list `[]`),
`experimental.usage/limits` (`{ data: null }` = not signed in, which is
truthful), `experimental.automation` (list `[]`).

**S (never implement, return 404):** `experimental.fs/write`,
`experimental.mcp/*`, `/api/mcp`, `integration/*` (no provider OAuth from
the phone), `experimental.media/*`, `experimental.artifacts/*`,
`experimental.client-mcp`, `experimental.session/(export|import)`,
`/api/experimental/generate/text` (auto-router classifier — app falls back to
default model on 404), Cloud Link `/_cloudlink/*` and `v1/*` control plane,
`/api/pty/:id/output` if the connect-token flow is complete.

## Cursor + retry semantics (must match)

- `session.list` page: default 50; `cursor.next` base64url JSON; follow until
  `next` is null.
- `message.list`: initial window 200 `desc`; older pages 20, cursor-only; a
  short page = end (do not return a `next` for it); `type` filter is a single
  record type applied before pagination.
- Retry flow (session-level): on provider failure, create the assistant
  message with `error` + `retry: { attempt, at, error }`, set session status
  `retry`, emit `session.execution.failed` then `session.retry.scheduled`;
  `session.active` excludes retries.
- `prompt` 5xx/timeout = uncertain (app keeps input, no replay); definite
  4xx keeps input too but is terminal.

## MegaCode mapping notes (Phase 2 reference)

- Sessions/messages → `cli/gui/db.rs` SQLite + `chat_lifecycle` /
  `session_operations`; OpenCode record types synthesized at the boundary
  (`msg_` ids, durable sequence order, `time.created`/`time.completed`).
- Live turn → bridge the agent turn stream (same source the GUI consumes) to
  SSE: map text deltas to `session.message.content.updated`, tool starts to
  tool parts, permission asks to `permission.asked` (agent approval
  machinery → OpenCode permission records, `resources` = target paths,
  `save` = glob allow rules), questions/forms to `form.created`.
- Slash commands (`megacode` TUI slash catalog) → `/api/command` +
  `session.command`; `/compact` → session compaction.
- Providers: advertise one `megacode` provider group; model catalog from the
  `/model` picker (id `megacode/<modelID>`), `enabled` per configured
  provider.
- PTY: spawn `$PREFIX` shell (Termux); the terminal tab then works with
  `pkg install bash git` state.
- Swarm/recon/security tools → generic `tool` parts (name + input/output
  text); no bespoke cards.

## Verification oracle

Port `tests/fake-opencode/self-test.mjs` checks into a Rust integration
test against the running bridge (HTTP client + SSE reader + WS client,
loopback fixture). Real-device smoke: APK manual connection
(`127.0.0.1:<port>`, user `opencode`, password or scanned QR) → list/create
session → prompt + live stream → permission reply → file open → terminal.
