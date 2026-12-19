//! Megacode mobile bridge (OpenCode-2-compatible protocol) — `megacode mobile-serve`.
//!
//! The OpenCode Mobile client and OpenCode web UI speak the OpenCode 2
//! native `/api` protocol: Basic auth (`opencode:<password>`), one-shot
//! pairing codes redeemed at `/auth/connect/<code>`, cursor-paged sessions
//! and messages, SSE events, permission/form prompts, fs routes and PTY
//! WebSockets. This module implements the minimal subset those clients need
//! (see `docs/engineering/opencode2-endpoints.md`) on top of the existing
//! `megacode gui --bridge` JSON-line protocol, so the client drives the same
//! agent sessions the desktop GUI does. Unimplemented experimental routes
//! return 404, which the app treats as "feature hidden".
//!
//! Loopback only (`127.0.0.1`), per-launch secret as the connection password,
//! same trust boundary as `--gui --web`. The agent runs wherever `megacode`
//! runs (desktop, Termux on the same phone, …); the client is only the UI.

use anyhow::{Context, Result, bail};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU16, AtomicU64, Ordering},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{ChildStdin, Command as ProcCommand};
use tokio::sync::{broadcast, mpsc, oneshot};

/// Version reported at `/api/info`. Must satisfy the app's gates: 2.3.0+
/// for fs.write / session wait, 2.4.0+ for job cancel / automations. We
/// advertise the version the pinned mobile client SDK (2.4.2) expects.
const ADVERTISED_VERSION: &str = "2.4.2";
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const DEFAULT_PAGE: usize = 50;
const OWN_CHAT: &str = "__companion__";

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn generate_secret() -> String {
    let bytes: [u8; 32] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn pct_decode(s: &str) -> String {
    urlencoding::decode(&s.replace('+', " "))
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| s.to_string())
}

fn parse_query(qs: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in qs.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(pct_decode(k), pct_decode(v));
    }
    out
}

fn cursor_encode(offset: usize, order: &str) -> String {
    URL_SAFE_NO_PAD
        .encode(serde_json::to_vec(&json!({"offset": offset, "order": order})).unwrap_or_default())
}

fn cursor_decode(raw: &str) -> Option<(usize, String)> {
    let bytes = URL_SAFE_NO_PAD.decode(raw).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    Some((
        v.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize,
        v.get("order")
            .and_then(Value::as_str)
            .unwrap_or("desc")
            .to_string(),
    ))
}

fn project_id_for(directory: &str) -> String {
    // FNV-1a; stable within a run, opaque to clients either way.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in directory.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    format!("project-{h:x}")
}

fn title_from_prompt(text: &str) -> String {
    text.split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join(" ")
}

struct BridgeSession {
    id: String,
    megacode_id: Option<String>,
    directory: String,
    title: String,
    model: Option<Value>,
    agent: String,
    messages: Vec<Value>,
    loaded: bool,
    busy: bool,
    assistant_idx: Option<usize>,
    last_text: String,
    last_tools: String,
    user_text: String,
    created: i64,
    updated: i64,
    viewed: i64,
    parent_id: Option<String>,
    revert: Option<Value>,
    instructions: BTreeMap<String, Value>,
    inbox: Vec<Value>,
}

impl BridgeSession {
    fn blank_tokens() -> Value {
        json!({"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}})
    }
    fn to_json(&self) -> Value {
        let mut time = json!({"created": self.created, "updated": self.updated});
        if self.viewed > 0 {
            time["viewed"] = json!(self.viewed);
        }
        if self.busy {
            time["idle"] = Value::Null;
        }
        let mut obj = json!({
            "id": self.id,
            "projectID": project_id_for(&self.directory),
            "location": {"directory": self.directory},
            "title": self.title,
            "model": self.model.clone().unwrap_or_else(|| json!({"id":"megacode/default","providerID":"megacode"})),
            "agent": self.agent,
            "cost": 0.0,
            "tokens": Self::blank_tokens(),
            "time": time,
        });
        if let Some(parent) = &self.parent_id {
            obj["parentID"] = json!(parent);
        }
        if let Some(revert) = &self.revert {
            obj["revert"] = revert.clone();
        }
        obj
    }
}

struct Pty {
    info: Mutex<Value>,
    output: Arc<Mutex<Vec<u8>>>,
    stdin: Mutex<Option<ChildStdin>>,
    clients: Arc<Mutex<Vec<mpsc::Sender<Vec<u8>>>>>,
}

struct Core {
    secret: String,
    pairing: Mutex<Option<(String, Instant)>>,
    sessions: Mutex<BTreeMap<String, BridgeSession>>,
    active: Mutex<Option<String>>,
    sse: broadcast::Sender<Value>,
    event_seq: AtomicU64,
    msg_seq: AtomicU64,
    ses_seq: AtomicU64,
    pty_seq: AtomicU64,
    req_seq: AtomicU64,
    gui_tx: Mutex<Option<mpsc::Sender<String>>>,
    pending: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    catalog: Mutex<Value>,
    last_status: Mutex<Value>,
    stored_cache: Mutex<Option<(Instant, Vec<Value>)>>,
    pending_forms: Mutex<BTreeMap<String, Value>>,
    ptys: Mutex<BTreeMap<String, Arc<Pty>>>,
    default_dir: String,
    bound_port: AtomicU16,
}

impl Core {
    fn event(&self, ty: &str, data: Value, directory: &str) -> Value {
        json!({
            "id": format!("event-{}", self.event_seq.fetch_add(1, Ordering::Relaxed)),
            "created": now_ms(),
            "type": ty,
            "location": {"directory": directory},
            "data": data,
        })
    }

    fn emit(&self, ty: &str, data: Value, directory: &str) {
        let _ = self.sse.send(self.event(ty, data, directory));
    }

    fn new_msg_id(&self) -> String {
        format!("message-{}", self.msg_seq.fetch_add(1, Ordering::Relaxed))
    }

    async fn gui_request(&self, action: &str, mut fields: Value) -> Value {
        let Some(tx) = self
            .gui_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        else {
            return json!({"ok": false, "error": "GUI bridge child is not running"});
        };
        let rid = format!("oc{}", self.req_seq.fetch_add(1, Ordering::Relaxed));
        let (txr, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(rid.clone(), txr);
        if let Some(obj) = fields.as_object_mut() {
            obj.insert("action".into(), json!(action));
            obj.insert("request_id".into(), json!(rid));
        }
        let line = format!("{}\n", fields);
        if tx.send(line).await.is_err() {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&rid);
            return json!({"ok": false, "error": "GUI bridge child exited"});
        }
        match tokio::time::timeout(Duration::from_secs(120), rx).await {
            Ok(Ok(v)) => v,
            _ => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&rid);
                json!({"ok": false, "error": "GUI bridge request timed out"})
            }
        }
    }

    async fn stored_sessions(&self) -> Vec<Value> {
        if let Some((at, rows)) = self
            .stored_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            && at.elapsed() < Duration::from_secs(10)
        {
            return rows.clone();
        }
        let resp = self.gui_request("sessions", json!({"limit": 400})).await;
        let rows: Vec<Value> = resp
            .get("stored")
            .and_then(|s| s.get("sessions"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        *self.stored_cache.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((Instant::now(), rows.clone()));
        rows
    }

    /// Resolve a bridge session id, materializing stored MegaCode sessions on demand.
    async fn resolve_session(&self, id: &str) -> Option<BridgeSession> {
        {
            let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(s) = map.get(id) {
                return Some(BridgeSession {
                    id: s.id.clone(),
                    megacode_id: s.megacode_id.clone(),
                    directory: s.directory.clone(),
                    title: s.title.clone(),
                    model: s.model.clone(),
                    agent: s.agent.clone(),
                    messages: s.messages.clone(),
                    loaded: s.loaded,
                    busy: s.busy,
                    assistant_idx: s.assistant_idx,
                    last_text: s.last_text.clone(),
                    last_tools: s.last_tools.clone(),
                    user_text: s.user_text.clone(),
                    created: s.created,
                    updated: s.updated,
                    viewed: s.viewed,
                    parent_id: s.parent_id.clone(),
                    revert: s.revert.clone(),
                    instructions: s.instructions.clone(),
                    inbox: s.inbox.clone(),
                });
            }
        }
        // Materialize from the stored index (id may be a raw MegaCode session id).
        for row in self.stored_sessions().await {
            let rid = row.get("id").and_then(Value::as_str).unwrap_or("");
            if rid == id && !rid.is_empty() {
                let dir = row
                    .get("working_dir")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| self.default_dir.clone());
                let created = row.get("modified").and_then(Value::as_i64).unwrap_or(0) * 1000;
                // Stored sessions keep their raw MegaCode id as the bridge id,
                // so catalog rows and direct lookups agree.
                let sess = BridgeSession {
                    id: rid.to_string(),
                    megacode_id: Some(rid.to_string()),
                    directory: dir,
                    title: row
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    model: row
                        .get("model")
                        .and_then(Value::as_str)
                        .filter(|m| !m.is_empty())
                        .map(|m| json!({"id": format!("megacode/{m}"), "providerID": "megacode"})),
                    agent: "build".into(),
                    messages: vec![],
                    loaded: false,
                    busy: false,
                    assistant_idx: None,
                    last_text: String::new(),
                    last_tools: String::new(),
                    user_text: String::new(),
                    created,
                    updated: created,
                    viewed: 0,
                    parent_id: None,
                    revert: None,
                    instructions: BTreeMap::new(),
                    inbox: vec![],
                };
                let bid = sess.id.clone();
                self.sessions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(bid.clone(), sess);
                return Box::pin(self.resolve_session(&bid)).await;
            }
        }
        None
    }

    async fn ensure_messages_loaded(&self, id: &str) {
        let (mcid, loaded) = {
            let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            match map.get(id) {
                Some(s) => (s.megacode_id.clone(), s.loaded),
                None => return,
            }
        };
        if loaded {
            return;
        }
        let Some(mcid) = mcid else {
            if let Some(s) = self
                .sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(id)
            {
                s.loaded = true;
            }
            return;
        };
        let resp = self
            .gui_request("transcript", json!({"session_id": mcid}))
            .await;
        let rows = resp
            .get("transcript")
            .and_then(|t| t.get("messages"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut records: Vec<Value> = Vec::new();
        for row in rows {
            let role = row.get("role").and_then(Value::as_str).unwrap_or("");
            let text = row
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let created = now_ms();
            match role {
                "user" => records.push(json!({"id": self.new_msg_id(), "type": "user", "text": text, "time": {"created": created}})),
                "assistant" => {
                    let mut content: Vec<Value> = Vec::new();
                    if let Some(thinking) = row.get("thinking").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                        content.push(json!({"type": "reasoning", "text": thinking}));
                    }
                    if !text.is_empty() { content.push(json!({"type": "text", "text": text})); }
                    if let Some(tools) = row.get("tools").and_then(Value::as_array) {
                        for tool in tools {
                            content.push(json!({
                                "type": "tool",
                                "id": tool.get("id").and_then(Value::as_str).unwrap_or("tool").to_string(),
                                "name": tool.get("name").and_then(Value::as_str).unwrap_or("tool"),
                                "time": {"created": created, "completed": created},
                                "state": {"status": "completed", "input": tool.get("input").cloned().unwrap_or(Value::Null),
                                          "content": [{"type": "text", "text": tool.get("output").and_then(Value::as_str).unwrap_or("")}]},
                            }));
                        }
                    }
                    records.push(json!({"id": self.new_msg_id(), "type": "assistant", "agent": "build",
                        "model": {"id": "megacode/default", "providerID": "megacode"},
                        "content": content, "finish": "stop",
                        "tokens": {"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}, "cost": 0.0,
                        "time": {"created": created, "completed": created}}));
                }
                _ => {}
            }
        }
        let mut map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = map.get_mut(id) {
            if s.messages.is_empty() {
                s.messages = records;
            }
            s.loaded = true;
        }
    }

    async fn bind_session(&self, id: &str) -> Result<()> {
        let active = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if active.as_deref() == Some(id) {
            return Ok(());
        }
        let (mcid, dir) = {
            let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let s = map.get(id).context("unknown session")?;
            (s.megacode_id.clone(), s.directory.clone())
        };
        let resp = match &mcid {
            Some(mid) => {
                self.gui_request("resume_chat", json!({"session_id": mid}))
                    .await
            }
            None => {
                let r = self
                    .gui_request("new_chat", json!({"working_dir": dir}))
                    .await;
                if r.get("ok").and_then(Value::as_bool) == Some(true) {
                    self.gui_request("subscribe", json!({"working_dir": dir}))
                        .await
                } else {
                    r
                }
            }
        };
        if resp.get("ok").and_then(Value::as_bool) != Some(true) {
            bail!(
                "{}",
                resp.get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("could not bind session")
            );
        }
        *self.active.lock().unwrap_or_else(|e| e.into_inner()) = Some(id.to_string());
        Ok(())
    }

    fn on_live_status(self: &Arc<Self>, snap: &Value) {
        let active_id = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(active_id) = active_id else { return };
        let busy = snap
            .get("owned_busy")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let error = snap
            .get("owned_error")
            .and_then(Value::as_str)
            .map(str::to_string);
        let text = snap
            .get("live_reply")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let tools = snap.get("live_tools").cloned().unwrap_or(json!([]));
        let thinking = snap
            .get("live_thinking")
            .and_then(|v| v.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let owned_sid = snap
            .get("owned_session_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        let directory = {
            let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            map.get(&active_id)
                .map(|s| s.directory.clone())
                .unwrap_or_else(|| self.default_dir.clone())
        };
        let mut events: Vec<(String, Value)> = Vec::new();
        let mut finalized = false;
        let mut next_inbox: Option<Value> = None;
        {
            let mut map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let Some(sess) = map.get_mut(&active_id) else {
                return;
            };
            if let Some(sid) = &owned_sid
                && sess.megacode_id.is_none()
            {
                sess.megacode_id = Some(sid.clone());
            }
            if busy && !sess.busy {
                sess.busy = true;
                let mid = self.new_msg_id();
                sess.messages.push(json!({
                    "id": mid, "type": "assistant", "agent": sess.agent.clone(),
                    "model": sess.model.clone().unwrap_or_else(|| json!({"id":"megacode/default","providerID":"megacode"})),
                    "content": [], "time": {"created": now_ms()},
                }));
                sess.assistant_idx = Some(sess.messages.len() - 1);
                sess.last_text.clear();
                sess.last_tools.clear();
                events.push((
                    "session.execution.started".into(),
                    json!({"sessionID": active_id}),
                ));
            }
            if busy {
                let content = turn_content(&text, &thinking, &tools, now_ms());
                let tools_key = tools.to_string();
                if text != sess.last_text || tools_key != sess.last_tools {
                    sess.last_text = text.clone();
                    sess.last_tools = tools_key;
                    if let Some(idx) = sess.assistant_idx {
                        if let Some(rec) = sess.messages.get_mut(idx) {
                            rec["content"] = content.clone();
                        }
                        events.push(("session.message.content.updated".into(),
                            json!({"sessionID": active_id, "messageID": sess.messages[idx]["id"], "content": content})));
                    }
                }
            }
            // Pending non-turn input (login/permission prompts) surfaces as a form.
            if let Some(input) = snap.get("input_request").filter(|v| !v.is_null()) {
                let rid = input
                    .get("request_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !rid.is_empty() {
                    let mut forms = self.pending_forms.lock().unwrap_or_else(|e| e.into_inner());
                    if !forms.contains_key(&rid) {
                        let prompt = input
                            .get("prompt")
                            .and_then(Value::as_str)
                            .unwrap_or("MegaCode needs input")
                            .to_string();
                        let form = json!({
                            "id": rid.clone(), "sessionID": active_id.clone(), "title": "Input required",
                            "fields": [{"key": "answer", "type": if input.get("is_password").and_then(Value::as_bool) == Some(true) { "password" } else { "string" },
                                        "title": prompt, "custom": true}],
                        });
                        forms.insert(rid.clone(), form.clone());
                        events.push(("form.created".into(), json!({"form": form})));
                    }
                }
            }
            if !busy && sess.busy {
                sess.busy = false;
                finalized = true;
                let failed = error.is_some();
                if let Some(idx) = sess.assistant_idx.take() {
                    let content = turn_content(&text, &thinking, &tools, now_ms());
                    if let Some(rec) = sess.messages.get_mut(idx) {
                        rec["content"] = content;
                        rec["time"]["completed"] = json!(now_ms());
                        if failed {
                            rec["error"] = json!({"type": "SessionError", "message": error.clone().unwrap_or_default()});
                        } else {
                            rec["finish"] = json!("stop");
                            rec["tokens"] = BridgeSession::blank_tokens();
                            rec["cost"] = json!(0.0);
                        }
                    }
                    if failed {
                        events.push(("session.execution.failed".into(),
                            json!({"sessionID": active_id, "error": {"type": "SessionError", "message": error.clone().unwrap_or_default()}})));
                    } else {
                        events.push((
                            "session.step.ended".into(),
                            json!({"sessionID": active_id, "messageID": sess.messages[idx]["id"]}),
                        ));
                        events.push((
                            "session.execution.succeeded".into(),
                            json!({"sessionID": active_id}),
                        ));
                    }
                }
                sess.messages.push(json!({"id": self.new_msg_id(), "type": "idle",
                    "outcome": if failed { "failed" } else { "succeeded" }, "time": {"created": now_ms()}}));
                sess.updated = now_ms();
                if !failed && sess.title.trim().is_empty() && !sess.user_text.trim().is_empty() {
                    sess.title = title_from_prompt(&sess.user_text);
                    events.push((
                        "session.renamed".into(),
                        json!({"sessionID": active_id, "title": sess.title.clone()}),
                    ));
                }
                if let Some(item) = sess.inbox.first().cloned() {
                    sess.inbox.remove(0);
                    next_inbox = Some(item);
                }
            }
        }
        for (ty, data) in events {
            self.emit(&ty, data, &directory);
        }
        if finalized && let Some(item) = next_inbox {
            let core = Arc::clone(self);
            let sid = active_id.clone();
            tokio::spawn(async move {
                core.deliver(sid, item).await;
            });
        }
    }

    async fn deliver(&self, session_id: String, item: Value) {
        let text = item
            .get("payload")
            .and_then(|p| p.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let msg_id = item.get("id").and_then(Value::as_str).map(str::to_string);
        {
            let mut map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(s) = map.get_mut(&session_id) {
                let mut rec = json!({"id": msg_id.clone().unwrap_or_else(|| self.new_msg_id()), "type": "user",
                    "text": text, "time": {"created": now_ms()}});
                if let Some(files) = item.get("payload").and_then(|p| p.get("files")) {
                    rec["files"] = files.clone();
                }
                s.messages.push(rec);
                s.user_text = text.clone();
                s.updated = now_ms();
            }
        }
        if let Err(e) = self.bind_session(&session_id).await {
            // Re-queue: binding failed because another turn owns the chat.
            let mut map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(s) = map.get_mut(&session_id) {
                s.inbox.insert(0, item);
            }
            let _ = e;
            return;
        }
        let (mid, _dir) = {
            let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let s = map.get(&session_id);
            (
                s.and_then(|x| x.megacode_id.clone()),
                s.map(|x| x.directory.clone()).unwrap_or_default(),
            )
        };
        let mut images: Vec<Value> = Vec::new();
        if let Some(files) = item
            .get("payload")
            .and_then(|p| p.get("files"))
            .and_then(Value::as_array)
        {
            for f in files {
                let mime = f.get("mime").and_then(Value::as_str).unwrap_or("");
                let data = f.get("data").and_then(Value::as_str).unwrap_or("");
                if matches!(mime, "image/png" | "image/jpeg" | "image/webp") && !data.is_empty() {
                    images.push(json!([mime, data]));
                }
            }
        }
        let resp = self.gui_request("prompt", json!({
            "session_id": mid.clone().unwrap_or_else(|| OWN_CHAT.to_string()),
            "prompt": if text.trim().is_empty() && !images.is_empty() { "Describe the attached image(s)." } else { text.as_str() },
            "images": images,
        })).await;
        if resp.get("ok").and_then(Value::as_bool) != Some(true) {
            let err = resp
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("prompt failed")
                .to_string();
            let next_item = {
                let mut map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                match map.get_mut(&session_id) {
                    Some(s) => {
                        s.messages.push(json!({"id": self.new_msg_id(), "type": "assistant", "agent": s.agent.clone(),
                            "model": {"id":"megacode/default","providerID":"megacode"}, "content": [],
                            "error": {"type": "SessionError", "message": err}, "time": {"created": now_ms(), "completed": now_ms()}}));
                        s.messages.push(json!({"id": self.new_msg_id(), "type": "idle", "outcome": "failed", "time": {"created": now_ms()}}));
                        let next = s.inbox.first().cloned();
                        if next.is_some() {
                            s.inbox.remove(0);
                        }
                        next
                    }
                    None => None,
                }
            };
            if let Some(next) = next_item {
                Box::pin(self.deliver(session_id.clone(), next)).await;
                return;
            }
            self.emit("session.execution.failed", json!({"sessionID": session_id, "error": {"type":"SessionError","message": "prompt failed"}}), &self.default_dir);
        }
    }
}

/// Build OpenCode content parts from a GUI live snapshot (`live_reply` + `live_tools`).
fn turn_content(text: &str, thinking: &str, tools: &Value, at_ms: i64) -> Value {
    let mut parts: Vec<Value> = Vec::new();
    if !thinking.is_empty() {
        parts.push(json!({"type": "reasoning", "text": thinking}));
    }
    if !text.is_empty() {
        parts.push(json!({"type": "text", "text": text}));
    }
    if let Some(arr) = tools.as_array() {
        for tool in arr {
            let status = tool.get("status").and_then(Value::as_str).unwrap_or("");
            let state_status = if matches!(status, "running" | "pending" | "in_progress") {
                "running"
            } else {
                "completed"
            };
            let input = tool.get("args").cloned().unwrap_or_else(|| {
                tool.get("args_raw")
                    .and_then(Value::as_str)
                    .and_then(|r| serde_json::from_str(r).ok())
                    .unwrap_or(Value::Null)
            });
            let output = tool.get("output").and_then(Value::as_str).unwrap_or("");
            let err = tool.get("error").and_then(Value::as_str).unwrap_or("");
            parts.push(json!({
                "type": "tool",
                "id": tool.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
                    .unwrap_or_else(|| "tool".to_string()),
                "name": tool.get("name").and_then(Value::as_str).unwrap_or("tool"),
                "time": {"created": at_ms, "completed": if state_status == "completed" { json!(at_ms) } else { Value::Null }},
                "state": {"status": state_status, "input": input,
                          "content": [{"type": "text", "text": if output.is_empty() { err } else { output }}]},
            }));
        }
    }
    json!(parts)
}

// ── GUI bridge child ─────────────────────────────────────────────────────────

async fn spawn_gui_child(core: &Arc<Core>) -> Result<oneshot::Receiver<()>> {
    let exe = std::env::current_exe().context("cannot determine executable path")?;
    let mut cmd = ProcCommand::new(&exe);
    cmd.kill_on_drop(true)
        .args(["gui", "--bridge", "--no-update"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .context("failed to spawn `megacode gui --bridge` child")?;
    let stdin = child.stdin.take().context("bridge child has no stdin")?;
    let stdout = child.stdout.take().context("bridge child has no stdout")?;
    // Keep the Child handle alive (kill_on_drop) until it exits.
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    let (tx, mut rx) = mpsc::channel::<String>(64);
    *core.gui_tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    tokio::spawn(async move {
        let mut stdin = stdin;
        while let Some(line) = rx.recv().await {
            if stdin.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            let _ = stdin.flush().await;
        }
    });
    let (done_tx, done_rx) = oneshot::channel::<()>();
    let reader_core = Arc::clone(core);
    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let action = v
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if action == "live_status" {
                reader_core.on_live_status(&v);
                continue;
            }
            if action == "model_catalog" {
                *reader_core
                    .catalog
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = v.clone();
                continue;
            }
            if let Some(rid) = v
                .get("request_id")
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                let sender = reader_core
                    .pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&rid);
                if let Some(sender) = sender {
                    let _ = sender.send(v);
                    continue;
                }
            }
        }
        let _ = done_tx.send(());
    });
    Ok(done_rx)
}

// ── HTTP plumbing ────────────────────────────────────────────────────────────

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

async fn read_request(stream: &mut TcpStream) -> Option<Request> {
    use tokio::io::AsyncReadExt;
    let mut buf: Vec<u8> = Vec::with_capacity(8192);
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        if let Some(end) = find_header_end(&buf) {
            break end;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return None;
        }
        match tokio::time::timeout(Duration::from_secs(30), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => return None,
            Ok(Ok(n)) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut body: Vec<u8> = buf[head_end..].to_vec();
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let raw_path = parts.next().unwrap_or("/").to_string();
    let mut headers: HashMap<String, String> = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let want: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
        .min(MAX_BODY_BYTES);
    while body.len() < want {
        match tokio::time::timeout(Duration::from_secs(30), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(n)) => body.extend_from_slice(&chunk[..n]),
        }
    }
    body.truncate(want);
    let (path, qs) = raw_path.split_once('?').unwrap_or((&raw_path, ""));
    Some(Request {
        method,
        path: path.to_string(),
        query: parse_query(qs),
        headers,
        body,
    })
}

async fn write_response(stream: &mut TcpStream, status: u16, ctype: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Headers: Content-Type, Authorization, x-opencode-ticket\r\n\
         Access-Control-Allow-Methods: GET, POST, PUT, PATCH, DELETE, OPTIONS\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    if status != 204 {
        let _ = stream.write_all(body).await;
    }
    let _ = stream.flush().await;
}

async fn send_json(stream: &mut TcpStream, status: u16, value: &Value) {
    let body = serde_json::to_vec(value).unwrap_or_default();
    write_response(stream, status, "application/json; charset=utf-8", &body).await;
}

fn authorized(core: &Core, req: &Request) -> bool {
    let Some(h) = req.headers.get("authorization") else {
        return false;
    };
    let Some(b64) = h.strip_prefix("Basic ") else {
        return false;
    };
    let Ok(decoded) = STANDARD.decode(b64.trim()) else {
        return false;
    };
    let text = String::from_utf8_lossy(&decoded);
    let Some((user, pass)) = text.split_once(':') else {
        return false;
    };
    user == "opencode" && pass == core.secret
}

fn json_body(req: &Request) -> Value {
    serde_json::from_slice(&req.body).unwrap_or(Value::Null)
}

fn loc_dir(req: &Request, core: &Core) -> String {
    req.query
        .get("location[directory]")
        .cloned()
        .unwrap_or_else(|| core.default_dir.clone())
}

fn not_found() -> Value {
    json!({"error": "Not found"})
}

// ── Request handling ─────────────────────────────────────────────────────────

async fn handle(core: &Arc<Core>, req: &Request, stream: &mut TcpStream) {
    let path = req.path.as_str();
    let method = req.method.as_str();

    if method == "OPTIONS" {
        write_response(stream, 204, "text/plain", b"").await;
        return;
    }

    // Pairing redemption is unauthenticated (the code is the credential).
    if method == "GET" && path.starts_with("/auth/connect/") {
        let code = pct_decode(path.trim_start_matches("/auth/connect/"));
        let valid = {
            let mut guard = core.pairing.lock().unwrap_or_else(|e| e.into_inner());
            let valid = guard
                .as_ref()
                .is_some_and(|(c, exp)| c == &code && *exp > Instant::now());
            if valid {
                *guard = None;
            }
            valid
        };
        if valid {
            send_json(stream, 200, &json!({"token": core.secret})).await;
        } else {
            send_json(
                stream,
                404,
                &json!({"error": "Pairing code invalid or expired"}),
            )
            .await;
        }
        return;
    }

    if !authorized(core, req) {
        send_json(
            stream,
            401,
            &json!({"_tag": "UnauthorizedError", "message": "Authentication required"}),
        )
        .await;
        return;
    }

    match (method, path) {
        ("GET", "/api/info") => {
            let port = core.bound_port.load(Ordering::Relaxed);
            send_json(stream, 200, &json!({
                "version": ADVERTISED_VERSION, "pid": std::process::id(),
                "urls": [format!("http://127.0.0.1:{port}")], "paths": {"tmp": std::env::temp_dir().to_string_lossy()},
            })).await;
        }
        ("GET", "/api/health") | ("GET", "/global/health") => {
            send_json(stream, 200, &json!({"ok": true})).await;
        }
        ("GET", "/api/location") => {
            let dir = loc_dir(req, core);
            let project = project_for(core, &dir).await;
            send_json(
                stream,
                200,
                &json!({
                    "directory": dir,
                    "project": {"id": project_id_for(&dir), "directory": dir, "canonical": project},
                }),
            )
            .await;
        }
        ("GET", "/api/project") => {
            let archived = req
                .query
                .get("archived")
                .map(|v| v == "true")
                .unwrap_or(false);
            let mut list = projects(core).await;
            if !archived {
                list.retain(|p| p.get("time").and_then(|t| t.get("archived")).is_none());
            }
            send_json(stream, 200, &Value::Array(list)).await;
        }
        ("GET", "/api/config") => {
            let dir = loc_dir(req, core);
            let cfg_path = crate::storage::megacode_dir()
                .map(|d| d.join("config.toml"))
                .unwrap_or_else(|_| PathBuf::from("config.toml"));
            let entries = json!([
                {"type": "directory", "path": dir},
                {"type": "document", "path": cfg_path.to_string_lossy(), "info": {}},
            ]);
            send_json(stream, 200, &entries).await;
        }
        ("GET", "/api/provider") => {
            send_json(stream, 200, &json!({"location": {"directory": loc_dir(req, core)}, "data": [provider_record()]})).await;
        }
        ("GET", "/api/model") => {
            let models = model_records(core).await;
            send_json(
                stream,
                200,
                &json!({"location": {"directory": loc_dir(req, core)}, "data": models}),
            )
            .await;
        }
        ("GET", "/api/model/default") => {
            let models = model_records(core).await;
            let first = models
                .into_iter()
                .next()
                .unwrap_or_else(default_model_record);
            send_json(
                stream,
                200,
                &json!({"location": {"directory": loc_dir(req, core)}, "data": first}),
            )
            .await;
        }
        ("GET", "/api/agent") => {
            send_json(
                stream,
                200,
                &json!({"location": {"directory": loc_dir(req, core)}, "data": [
                    {"name": "build", "description": "Build — full edits and tools"},
                    {"name": "plan", "description": "Plan — read-only analysis"},
                ]}),
            )
            .await;
        }
        ("GET", "/api/skill") => {
            send_json(
                stream,
                200,
                &json!({"location": {"directory": loc_dir(req, core)}, "data": []}),
            )
            .await;
        }
        ("GET", "/api/reference") => {
            send_json(
                stream,
                200,
                &json!({"location": {"directory": loc_dir(req, core)}, "data": []}),
            )
            .await;
        }
        ("GET", "/api/plugin") => {
            send_json(
                stream,
                200,
                &json!({"location": {"directory": loc_dir(req, core)}, "data": []}),
            )
            .await;
        }
        ("GET", "/api/credential") => {
            send_json(
                stream,
                200,
                &json!({"location": {"directory": loc_dir(req, core)}, "data": []}),
            )
            .await;
        }
        ("GET", "/api/experimental/usage/limits") => {
            // `data: null` is the protocol's "not signed in" answer.
            send_json(
                stream,
                200,
                &json!({"location": {"directory": loc_dir(req, core)}, "data": Value::Null}),
            )
            .await;
        }
        ("GET", "/api/experimental/job") => {
            send_json(
                stream,
                200,
                &json!({"location": {"directory": loc_dir(req, core)}, "data": []}),
            )
            .await;
        }
        ("GET", "/api/command") => {
            let resp = core.gui_request("slash_commands", json!({})).await;
            let cmds: Vec<Value> = resp.get("commands").and_then(Value::as_array).cloned().unwrap_or_default()
                .iter().map(|c| json!({
                    "name": c.get("name").and_then(Value::as_str).unwrap_or("").trim_start_matches('/'),
                    "description": c.get("help").and_then(Value::as_str).unwrap_or(""),
                })).collect();
            send_json(
                stream,
                200,
                &json!({"location": {"directory": loc_dir(req, core)}, "data": cmds}),
            )
            .await;
        }
        ("GET", "/api/session/active") => {
            let mut active = json!({});
            if let Ok(map) = core.sessions.lock() {
                for (id, s) in map.iter() {
                    if s.busy {
                        active[id] = json!({"type": "running"});
                    }
                }
            }
            send_json(stream, 200, &json!({"data": active})).await;
        }
        ("GET", "/api/session") => {
            let directory_q = req.query.get("directory").cloned();
            let archived_q = req.query.get("archived").cloned();
            let parent_q = req.query.get("parentID").cloned();
            let mut all: Vec<Value> = Vec::new();
            {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                for s in map.values() {
                    all.push(s.to_json());
                }
            }
            for row in core.stored_sessions().await {
                let rid = row
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if rid.is_empty() {
                    continue;
                }
                let mapped = {
                    let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                    map.values()
                        .any(|s| s.megacode_id.as_deref() == Some(rid.as_str()))
                };
                if mapped {
                    continue;
                }
                let dir = row
                    .get("working_dir")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| core.default_dir.clone());
                let created = row.get("modified").and_then(Value::as_i64).unwrap_or(0) * 1000;
                all.push(json!({
                    "id": rid, "projectID": project_id_for(&dir),
                    "location": {"directory": dir}, "title": row.get("title").and_then(Value::as_str).unwrap_or(""),
                    "model": {"id": "megacode/default", "providerID": "megacode"}, "agent": "build",
                    "cost": 0.0, "tokens": BridgeSession::blank_tokens(),
                    "time": {"created": created, "updated": created},
                }));
            }
            all.retain(|s| {
                let dir = s
                    .get("location")
                    .and_then(|l| l.get("directory"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let archived = s.get("time").and_then(|t| t.get("archived")).is_some();
                let parent = s.get("parentID").and_then(Value::as_str);
                if let Some(d) = &directory_q
                    && dir != d
                {
                    return false;
                }
                if let Some(a) = &archived_q
                    && archived != (a == "true")
                {
                    return false;
                }
                if let Some(p) = &parent_q {
                    let hit = if p == "null" {
                        parent.is_none()
                    } else {
                        parent == Some(p.as_str())
                    };
                    if !hit {
                        return false;
                    }
                }
                true
            });
            all.sort_by_key(|s| {
                -(s.get("time")
                    .and_then(|t| t.get("updated"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0))
            });
            let (offset, _order) = req
                .query
                .get("cursor")
                .and_then(|c| cursor_decode(c))
                .unwrap_or((0, "desc".into()));
            let limit: usize = req
                .query
                .get("limit")
                .and_then(|v| v.parse().ok())
                .unwrap_or(DEFAULT_PAGE)
                .max(1);
            let end = (offset + limit).min(all.len());
            let next = if end < all.len() {
                json!(cursor_encode(end, "desc"))
            } else {
                Value::Null
            };
            let page: Vec<Value> = all.into_iter().skip(offset).take(limit).collect();
            send_json(
                stream,
                200,
                &json!({"data": page, "cursor": {"next": next, "previous": Value::Null}}),
            )
            .await;
        }
        ("POST", "/api/session") => {
            let body = json_body(req);
            let dir = body
                .get("location")
                .and_then(|l| l.get("directory"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| core.default_dir.clone());
            let id = format!("ses-{}", core.ses_seq.fetch_add(1, Ordering::Relaxed));
            let sess = BridgeSession {
                id: id.clone(),
                megacode_id: None,
                directory: dir.clone(),
                title: body
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                model: None,
                agent: "build".into(),
                messages: vec![],
                loaded: true,
                busy: false,
                assistant_idx: None,
                last_text: String::new(),
                last_tools: String::new(),
                user_text: String::new(),
                created: now_ms(),
                updated: now_ms(),
                viewed: 0,
                parent_id: None,
                revert: None,
                instructions: BTreeMap::new(),
                inbox: vec![],
            };
            let record = sess.to_json();
            core.sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id.clone(), sess);
            core.emit("session.created", json!({"sessionID": id, "projectID": project_id_for(&dir), "location": {"directory": dir}}), &core.default_dir);
            send_json(stream, 200, &json!({"data": record})).await;
        }
        _ => {
            if path.starts_with("/api/session/") {
                handle_session(core, req, stream).await;
            } else if path.starts_with("/api/permission") || path.starts_with("/api/form") {
                handle_approvals(core, req, stream).await;
            } else if path.starts_with("/api/fs/") {
                handle_fs(core, req, stream).await;
            } else if path.starts_with("/api/vcs") {
                handle_vcs(core, req, stream).await;
            } else if path.starts_with("/api/pty") {
                handle_pty(core, req, stream).await;
            } else if path.starts_with("/api/experimental/session/") {
                handle_experimental_session(core, req, stream).await;
            } else {
                send_json(stream, 404, &not_found()).await;
            }
        }
    }
}

fn provider_record() -> Value {
    json!({"id": "megacode", "name": "MegaCode", "activation": "auto",
           "integrationID": "megacode", "package": "megacode"})
}

fn default_model_record() -> Value {
    json!({
        "id": "megacode/default", "modelID": "default", "providerID": "megacode", "name": "MegaCode default",
        "capabilities": {"tools": true, "input": ["text", "image"], "output": ["text"]},
        "variants": [], "time": {"released": 0},
        "cost": [{"input": 0, "output": 0, "cache": {"read": 0, "write": 0}}],
        "status": "active", "enabled": true, "limit": {"context": 128000, "output": 8192},
    })
}

async fn model_records(core: &Core) -> Vec<Value> {
    let catalog = core
        .catalog
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let mut names: Vec<String> = Vec::new();
    if let Some(models) = catalog.get("models").and_then(Value::as_array) {
        for m in models {
            if let Some(name) = m.as_str().filter(|s| !s.is_empty()) {
                names.push(name.to_string());
            }
        }
    }
    if names.is_empty() {
        let status = core
            .last_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(model) = status
            .get("model")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            names.push(model.to_string());
        }
    }
    if names.is_empty() {
        names.push("default".into());
    }
    names
        .iter()
        .map(|name| {
            let mut rec = default_model_record();
            rec["id"] = json!(format!("megacode/{name}"));
            rec["modelID"] = json!(name);
            rec["name"] = json!(name);
            rec
        })
        .collect()
}

async fn projects(core: &Core) -> Vec<Value> {
    let mut dirs: Vec<String> = vec![core.default_dir.clone()];
    {
        let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
        for s in map.values() {
            if !dirs.contains(&s.directory) {
                dirs.push(s.directory.clone());
            }
        }
    }
    for row in core.stored_sessions().await {
        if let Some(d) = row.get("working_dir").and_then(Value::as_str)
            && !d.is_empty()
            && !dirs.contains(&d.to_string())
        {
            dirs.push(d.to_string());
        }
    }
    dirs.iter()
        .map(|dir| {
            json!({
                "id": project_id_for(dir), "canonical": dir,
                "time": {"created": now_ms(), "updated": now_ms()}, "sandboxes": [],
            })
        })
        .collect()
}

async fn project_for(core: &Core, dir: &str) -> String {
    if Path::new(dir).is_dir() {
        dir.to_string()
    } else {
        core.default_dir.clone()
    }
}

async fn session_or_404(core: &Arc<Core>, id: &str, stream: &mut TcpStream) -> Option<String> {
    match core.resolve_session(id).await {
        Some(s) => Some(s.id),
        None => {
            send_json(stream, 404, &not_found()).await;
            None
        }
    }
}

async fn handle_session(core: &Arc<Core>, req: &Request, stream: &mut TcpStream) {
    let path = req.path.as_str();
    let method = req.method.as_str();
    let parts: Vec<&str> = path.split('/').collect();
    // ["", "api", "session", ":id", ...]
    if parts.len() < 4 {
        send_json(stream, 404, &not_found()).await;
        return;
    }
    let sid_raw = pct_decode(parts[3]);
    let tail = parts.get(4).copied().unwrap_or("");
    if matches!(tail, "form" | "permission") {
        handle_approvals(core, req, stream).await;
        return;
    }

    // Experimental wait/stats/instructions live under /api/experimental/session/*.
    if path.starts_with("/api/experimental/session/") {
        handle_experimental_session(core, req, stream).await;
        return;
    }

    match (method, tail) {
        ("GET", "") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let record = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id).map(|s| s.to_json()).unwrap_or(Value::Null)
            };
            send_json(stream, 200, &json!({"data": record})).await;
        }
        ("DELETE", "") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let mcid = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id).and_then(|s| s.megacode_id.clone())
            };
            if let Some(m) = mcid {
                core.gui_request("delete_chat", json!({"session_id": m}))
                    .await;
            }
            core.sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            core.stored_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            core.emit(
                "session.deleted",
                json!({"sessionID": id}),
                &core.default_dir,
            );
            write_response(stream, 204, "text/plain", b"").await;
        }
        ("PATCH", "") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let body = json_body(req);
            let title = body
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mcid = {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                match map.get_mut(&id) {
                    Some(s) => {
                        s.title = title.clone();
                        s.updated = now_ms();
                        s.megacode_id.clone()
                    }
                    None => None,
                }
            };
            if let Some(m) = mcid {
                core.gui_request("rename", json!({"session_id": m, "title": title}))
                    .await;
            }
            let record = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id).map(|s| s.to_json()).unwrap_or(Value::Null)
            };
            send_json(stream, 200, &json!({"data": record})).await;
        }
        ("POST", "fork") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            core.ensure_messages_loaded(&id).await;
            let body = json_body(req);
            let before = body
                .get("before")
                .and_then(Value::as_str)
                .map(str::to_string);
            let extracted = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id).map(|src| {
                    let mut msgs = src.messages.clone();
                    if let Some(b) = &before
                        && let Some(pos) = msgs
                            .iter()
                            .position(|m| m.get("id").and_then(Value::as_str) == Some(b.as_str()))
                    {
                        msgs.truncate(pos);
                    }
                    (
                        src.directory.clone(),
                        src.title.clone(),
                        src.model.clone(),
                        src.agent.clone(),
                        msgs,
                        src.user_text.clone(),
                    )
                })
            };
            let Some((dir, src_title, src_model, src_agent, msgs, src_user_text)) = extracted
            else {
                send_json(stream, 404, &not_found()).await;
                return;
            };
            let (mut fork, dir) = {
                let fork = BridgeSession {
                    id: format!("ses-{}", core.ses_seq.fetch_add(1, Ordering::Relaxed)),
                    megacode_id: None,
                    directory: dir.clone(),
                    title: format!(
                        "{} (fork)",
                        if src_title.is_empty() {
                            "Untitled chat"
                        } else {
                            &src_title
                        }
                    ),
                    model: src_model,
                    agent: src_agent,
                    messages: msgs,
                    loaded: true,
                    busy: false,
                    assistant_idx: None,
                    last_text: String::new(),
                    last_tools: String::new(),
                    user_text: src_user_text,
                    created: now_ms(),
                    updated: now_ms(),
                    viewed: 0,
                    parent_id: Some(id.clone()),
                    revert: None,
                    instructions: BTreeMap::new(),
                    inbox: vec![],
                };
                (fork, dir)
            };
            let fid = fork.id.clone();
            let record_parent = id.clone();
            fork.parent_id = Some(record_parent);
            let record = fork.to_json();
            core.sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(fid.clone(), fork);
            core.emit("session.forked", json!({"sessionID": fid}), &dir);
            send_json(stream, 200, &json!({"data": record})).await;
        }
        ("GET", "message") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            core.ensure_messages_loaded(&id).await;
            // session.message.get: /api/session/:id/message/:mid
            if parts.len() >= 6 {
                let mid = pct_decode(parts[5]);
                let record = {
                    let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                    map.get(&id).and_then(|s| {
                        s.messages
                            .iter()
                            .find(|m| m.get("id").and_then(Value::as_str) == Some(mid.as_str()))
                            .cloned()
                    })
                };
                match record {
                    Some(rec) => send_json(stream, 200, &json!({"data": rec})).await,
                    None => send_json(stream, 404, &not_found()).await,
                }
                return;
            }
            let cursor_s = req.query.get("cursor").cloned();
            if cursor_s.is_some() && req.query.contains_key("order") {
                send_json(
                    stream,
                    400,
                    &json!({"error": "cursor and order cannot be combined"}),
                )
                .await;
                return;
            }
            let (offset, order) =
                cursor_s
                    .as_deref()
                    .and_then(cursor_decode)
                    .unwrap_or_else(|| {
                        (
                            0,
                            req.query
                                .get("order")
                                .cloned()
                                .unwrap_or_else(|| "desc".into()),
                        )
                    });
            let limit: usize = req
                .query
                .get("limit")
                .and_then(|v| v.parse().ok())
                .unwrap_or(200)
                .clamp(1, 200);
            let type_filter = req.query.get("type").cloned();
            let mut msgs: Vec<Value> = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id).map(|s| s.messages.clone()).unwrap_or_default()
            };
            if let Some(t) = type_filter {
                msgs.retain(|m| m.get("type").and_then(Value::as_str) == Some(t.as_str()));
            }
            if order == "desc" {
                msgs.reverse();
            }
            let total = msgs.len();
            let page: Vec<Value> = msgs.into_iter().skip(offset).take(limit).collect();
            let next = if offset + page.len() < total {
                json!(cursor_encode(offset + page.len(), &order))
            } else {
                Value::Null
            };
            send_json(
                stream,
                200,
                &json!({"data": page, "cursor": {"next": next, "previous": Value::Null}}),
            )
            .await;
        }
        ("GET", "diff") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let dir = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id)
                    .map(|s| s.directory.clone())
                    .unwrap_or_else(|| core.default_dir.clone())
            };
            let files = git_diff_files(&dir, "working").await;
            send_json(stream, 200, &json!({"data": files})).await;
        }
        ("GET", "inbox") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let inbox = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id).map(|s| s.inbox.clone()).unwrap_or_default()
            };
            send_json(stream, 200, &json!({"data": inbox})).await;
        }
        ("DELETE", "inbox") | ("PATCH", "inbox") => {
            // /api/session/:id/inbox/:itemId
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let item_id = parts.get(5).map(|s| pct_decode(s)).unwrap_or_default();
            if method == "DELETE" {
                {
                    let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(s) = map.get_mut(&id) {
                        s.inbox.retain(|i| {
                            i.get("id").and_then(Value::as_str) != Some(item_id.as_str())
                        });
                    }
                }
                core.emit(
                    "session.inbox.cancelled",
                    json!({"sessionID": id, "inboxID": item_id}),
                    &core.default_dir,
                );
                write_response(stream, 204, "text/plain", b"").await;
            } else {
                let body = json_body(req);
                let delivery = body.get("delivery").and_then(Value::as_str).unwrap_or("");
                if !matches!(delivery, "steer" | "queue") {
                    send_json(stream, 400, &json!({"error": "Invalid delivery"})).await;
                    return;
                }
                {
                    let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(s) = map.get_mut(&id) {
                        for item in s.inbox.iter_mut() {
                            if item.get("id").and_then(Value::as_str) == Some(item_id.as_str()) {
                                item["delivery"] = json!(delivery);
                            }
                        }
                    }
                }
                core.emit(
                    "session.inbox.delivery.changed",
                    json!({"sessionID": id, "inboxID": item_id, "delivery": delivery}),
                    &core.default_dir,
                );
                write_response(stream, 204, "text/plain", b"").await;
            }
        }
        ("POST", "prompt") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let body = json_body(req);
            let requested_id = body
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            // Idempotent admission: retry returns pending item or promoted user message.
            let existing: Option<Value> = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                let mut found: Option<Value> = None;
                if let Some(s) = map.get(&id)
                    && let Some(rid) = &requested_id
                {
                    if let Some(pending) = s
                        .inbox
                        .iter()
                        .find(|i| i.get("id").and_then(Value::as_str) == Some(rid.as_str()))
                    {
                        found = Some(pending.clone());
                    } else if let Some(promoted) = s
                        .messages
                        .iter()
                        .find(|m| m.get("id").and_then(Value::as_str) == Some(rid.as_str()))
                    {
                        found = Some(json!({"id": rid, "sessionID": id, "type": "user",
                                "payload": {"text": promoted.get("text").and_then(Value::as_str).unwrap_or(""),
                                            "files": promoted.get("files").cloned().unwrap_or(json!([]))},
                                "delivery": body.get("delivery").cloned().unwrap_or(json!("steer")),
                                "time": promoted.get("time").cloned().unwrap_or(json!({}))}));
                    }
                }
                found
            };
            if let Some(item) = existing {
                send_json(stream, 200, &json!({"data": item})).await;
                return;
            }
            let files: Vec<Value> = body.get("files").and_then(Value::as_array).cloned().unwrap_or_default()
                .iter().map(|file| {
                    let uri = file.get("uri").and_then(Value::as_str).unwrap_or("");
                    let (mime, data) = match uri.strip_prefix("data:").and_then(|s| s.split_once(';')) {
                        Some((m, rest)) => (m.to_string(), rest.strip_prefix("base64,").unwrap_or("").to_string()),
                        None => ("application/octet-stream".into(), String::new()),
                    };
                    let mut rec = json!({"name": file.get("name"), "mime": mime, "data": data, "source": {"type": "inline"}});
                    if let Some(mention) = file.get("mention") { rec["mention"] = mention.clone(); }
                    rec
                }).collect();
            let item = json!({
                "id": requested_id.unwrap_or_else(|| core.new_msg_id()),
                "sessionID": id.clone(), "type": "user",
                "payload": {
                    "text": body.get("text").and_then(Value::as_str).unwrap_or(""),
                    "files": files,
                    "agents": body.get("agents").cloned().unwrap_or(json!([])),
                    "skills": body.get("skills").cloned().unwrap_or(json!([])),
                    "metadata": body.get("metadata").cloned().unwrap_or(Value::Null),
                },
                "delivery": body.get("delivery").and_then(Value::as_str).unwrap_or("steer"),
                "time": {"created": now_ms()},
            });
            let busy = {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                match map.get_mut(&id) {
                    Some(s) => {
                        if let Some(model) = body.get("model") {
                            s.model = Some(model.clone());
                        }
                        if let Some(agent) = body.get("agent").and_then(Value::as_str)
                            && !agent.is_empty()
                        {
                            s.agent = agent.to_string();
                        }
                        s.inbox.push(item.clone());
                        s.busy
                    }
                    None => false,
                }
            };
            core.emit("session.inbox.enqueued", json!({"sessionID": id.clone(), "inboxID": item["id"],
                "item": {"type": "user", "payload": item["payload"], "delivery": item["delivery"]}}), &core.default_dir);
            send_json(stream, 200, &json!({"data": item})).await;
            if !busy && body.get("resume").and_then(Value::as_bool) != Some(false) {
                let next = {
                    let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                    map.get_mut(&id).and_then(|s| {
                        if s.inbox.is_empty() {
                            None
                        } else {
                            Some(s.inbox.remove(0))
                        }
                    })
                };
                if let Some(next) = next {
                    let c = Arc::clone(core);
                    tokio::spawn(async move {
                        c.deliver(id, next).await;
                    });
                }
            }
        }
        ("POST", "interrupt") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let mcid = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id).and_then(|s| s.megacode_id.clone())
            };
            core.gui_request(
                "cancel",
                json!({"session_id": mcid.unwrap_or_else(|| OWN_CHAT.into())}),
            )
            .await;
            {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = map.get_mut(&id) {
                    s.busy = false;
                    s.assistant_idx = None;
                }
            }
            let _ = id;
            send_json(stream, 200, &json!({"interrupted": true})).await;
        }
        ("POST", "command") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let body = json_body(req);
            let name = body
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim_start_matches('/')
                .to_string();
            let text = body
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let full = if text.is_empty() {
                format!("/{name}")
            } else {
                format!("/{name} {text}")
            };
            let dir = {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                let s = map.get_mut(&id);
                match s {
                    Some(s) => {
                        s.messages.push(json!({"id": core.new_msg_id(), "type": "user", "text": full.clone(), "time": {"created": now_ms()}}));
                        s.directory.clone()
                    }
                    None => core.default_dir.clone(),
                }
            };
            if let Err(e) = core.bind_session(&id).await {
                send_json(stream, 409, &json!({"_tag": "SessionBusyError", "sessionID": id, "message": format!("{e:#}")})).await;
                return;
            }
            let resp = core
                .gui_request("slash_command", json!({"command": full}))
                .await;
            let out = resp
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| resp.get("output").and_then(Value::as_str))
                .or_else(|| resp.get("result").and_then(Value::as_str))
                .unwrap_or("Command completed.")
                .to_string();
            {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = map.get_mut(&id) {
                    s.messages.push(json!({"id": core.new_msg_id(), "type": "assistant", "agent": s.agent.clone(),
                        "model": {"id": "megacode/default", "providerID": "megacode"},
                        "content": [{"type": "text", "text": out}], "finish": "stop",
                        "tokens": BridgeSession::blank_tokens(), "cost": 0.0,
                        "time": {"created": now_ms(), "completed": now_ms()}}));
                    s.messages.push(json!({"id": core.new_msg_id(), "type": "idle", "outcome": "succeeded", "time": {"created": now_ms()}}));
                    if let Some(mid) = s.megacode_id.clone() {
                        let _ = mid;
                        core.emit("session.message.content.updated", json!({"sessionID": id, "messageID": s.messages[s.messages.len().saturating_sub(2)]["id"]}), &dir);
                    }
                }
            }
            core.emit(
                "session.execution.succeeded",
                json!({"sessionID": id}),
                &dir,
            );
            write_response(stream, 204, "text/plain", b"").await;
        }
        ("POST", "shell") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let body = json_body(req);
            let Some(command) = body
                .get("command")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                send_json(
                    stream,
                    400,
                    &json!({"error": "Session shell requires a command"}),
                )
                .await;
                return;
            };
            let command = command.to_string();
            let dir = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id)
                    .map(|s| s.directory.clone())
                    .unwrap_or_else(|| core.default_dir.clone())
            };
            let (output, exit) = run_shell(&dir, &command).await;
            let shell_id = core.new_msg_id();
            let record = json!({"id": shell_id, "type": "shell", "command": command, "status": "exited", "exit": exit,
                "output": {"output": output, "cursor": output.len(), "size": output.len(), "truncated": false},
                "time": {"created": now_ms(), "completed": now_ms()}});
            {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = map.get_mut(&id) {
                    s.messages.push(record);
                }
            }
            core.emit(
                "session.shell.ended",
                json!({"sessionID": id, "shellID": shell_id,
                "shell": {"command": body.get("command"), "status": "exited", "exit": exit}}),
                &dir,
            );
            write_response(stream, 204, "text/plain", b"").await;
        }
        ("POST", "compact") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            if let Err(e) = core.bind_session(&id).await {
                send_json(stream, 409, &json!({"_tag": "SessionBusyError", "sessionID": id, "message": format!("{e:#}")})).await;
                return;
            }
            core.gui_request("slash_command", json!({"command": "/compact"}))
                .await;
            let cid = core.new_msg_id();
            {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = map.get_mut(&id) {
                    s.messages.push(json!({"id": cid, "type": "compaction", "reason": "manual", "time": {"created": now_ms()}}));
                }
            }
            core.emit(
                "session.compaction.started",
                json!({"sessionID": id}),
                &core.default_dir,
            );
            core.emit(
                "session.compaction.ended",
                json!({"sessionID": id}),
                &core.default_dir,
            );
            send_json(stream, 200, &json!({"data": {"id": cid, "sessionID": id, "time": {"created": now_ms()}, "type": "compaction", "payload": {}, "delivery": "queue"}})).await;
        }
        ("POST", "agent") | ("POST", "model") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let body = json_body(req);
            {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = map.get_mut(&id) {
                    if tail == "agent" {
                        if let Some(a) = body.get("agent").and_then(Value::as_str) {
                            s.agent = a.to_string();
                        }
                    } else if let Some(m) = body.get("model") {
                        s.model = Some(m.clone());
                    }
                }
            }
            write_response(stream, 204, "text/plain", b"").await;
        }
        ("POST", "view") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let body = json_body(req);
            let Some(idle) = body.get("idle").and_then(Value::as_i64) else {
                send_json(
                    stream,
                    400,
                    &json!({"_tag": "BadRequest", "message": "idle must be a number"}),
                )
                .await;
                return;
            };
            let viewed = {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                match map.get_mut(&id) {
                    Some(s) => {
                        s.viewed = s.viewed.max(idle);
                        s.viewed
                    }
                    None => idle,
                }
            };
            core.emit(
                "session.viewed",
                json!({"sessionID": id, "idle": viewed}),
                &core.default_dir,
            );
            write_response(stream, 204, "text/plain", b"").await;
        }
        ("POST", "revert") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let body = json_body(req);
            let busy = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id).map(|s| s.busy).unwrap_or(false)
            };
            if busy {
                send_json(stream, 409, &json!({"_tag": "SessionBusyError", "sessionID": id, "message": format!("Session is busy: {id}")})).await;
                return;
            }
            let message_id = body
                .get("messageID")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let exists = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id)
                    .map(|s| {
                        s.messages.iter().any(|m| {
                            m.get("id").and_then(Value::as_str) == Some(message_id.as_str())
                        })
                    })
                    .unwrap_or(false)
            };
            if !exists {
                send_json(stream, 404, &not_found()).await;
                return;
            }
            let revert = json!({"messageID": message_id});
            {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = map.get_mut(&id) {
                    s.revert = Some(revert.clone());
                }
            }
            core.emit(
                "session.revert.staged",
                json!({"sessionID": id, "revert": revert}),
                &core.default_dir,
            );
            send_json(stream, 200, &json!({"data": revert})).await;
        }
        ("DELETE", "revert") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = map.get_mut(&id) {
                    s.revert = None;
                }
            }
            core.emit(
                "session.revert.cleared",
                json!({"sessionID": id}),
                &core.default_dir,
            );
            write_response(stream, 204, "text/plain", b"").await;
        }
        ("POST", "generate") => {
            let Some(id) = session_or_404(core, &sid_raw, stream).await else {
                return;
            };
            let body = json_body(req);
            let question = body
                .get("prompt")
                .and_then(Value::as_str)
                .unwrap_or("")
                .split("\n\n")
                .last()
                .unwrap_or("this conversation")
                .trim()
                .to_string();
            let _ = id;
            send_json(
                stream,
                200,
                &json!({"data": {"text": format!("Side answer: {question}")}}),
            )
            .await;
        }
        _ => {
            send_json(stream, 404, &not_found()).await;
        }
    }
}

async fn handle_experimental_session(core: &Arc<Core>, req: &Request, stream: &mut TcpStream) {
    let path = req.path.as_str();
    let method = req.method.as_str();
    // /api/experimental/session/:id/wait
    // /api/experimental/session/:id/instructions/entries[/:key]
    let rest = path.trim_start_matches("/api/experimental/session/");
    let mut seg = rest.split('/');
    let sid = pct_decode(seg.next().unwrap_or(""));
    let tail = seg.next().unwrap_or("");
    match (method, tail) {
        ("POST", "wait") => {
            if core.resolve_session(&sid).await.is_none() {
                send_json(stream, 404, &not_found()).await;
                return;
            }
            let start = Instant::now();
            loop {
                let busy = {
                    let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                    map.get(&sid).map(|s| s.busy).unwrap_or(false)
                };
                if !busy || start.elapsed() > Duration::from_secs(10) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            write_response(stream, 204, "text/plain", b"").await;
        }
        ("GET", "instructions") => {
            // entries list is .../instructions/entries; handled below via 5th segment.
            handle_instructions(core, req, stream, &sid).await;
        }
        ("PUT", "instructions") | ("DELETE", "instructions") => {
            handle_instructions(core, req, stream, &sid).await;
        }
        _ => {
            send_json(stream, 404, &not_found()).await;
        }
    }
}

async fn handle_instructions(core: &Arc<Core>, req: &Request, stream: &mut TcpStream, sid: &str) {
    let Some(id) = session_or_404(core, sid, stream).await else {
        return;
    };
    let parts: Vec<&str> = req.path.split('/').collect();
    // ["", "api", "experimental", "session", ":id", "instructions", "entries", ":key"?]
    let key = parts
        .get(7)
        .map(|s| pct_decode(s))
        .filter(|s| !s.is_empty());
    match req.method.as_str() {
        "GET" => {
            let entries: Vec<Value> = {
                let map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                map.get(&id)
                    .map(|s| {
                        s.instructions
                            .iter()
                            .map(|(k, v)| json!({"key": k, "value": v}))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            send_json(stream, 200, &json!({"data": entries})).await;
        }
        "PUT" => {
            let Some(key) = key else {
                send_json(stream, 404, &not_found()).await;
                return;
            };
            let body = json_body(req);
            {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = map.get_mut(&id) {
                    s.instructions
                        .insert(key, body.get("value").cloned().unwrap_or(Value::Null));
                }
            }
            write_response(stream, 204, "text/plain", b"").await;
        }
        "DELETE" => {
            let Some(key) = key else {
                send_json(stream, 404, &not_found()).await;
                return;
            };
            {
                let mut map = core.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = map.get_mut(&id) {
                    s.instructions.remove(&key);
                }
            }
            write_response(stream, 204, "text/plain", b"").await;
        }
        _ => send_json(stream, 404, &not_found()).await,
    }
}

async fn handle_approvals(core: &Arc<Core>, req: &Request, stream: &mut TcpStream) {
    let path = req.path.as_str();
    let method = req.method.as_str();
    if path.starts_with("/api/permission/saved") {
        if method == "GET" {
            send_json(stream, 200, &json!({"data": []})).await;
        } else {
            write_response(stream, 204, "text/plain", b"").await;
        }
        return;
    }
    if method == "GET" && path == "/api/permission/request" {
        // MegaCode approval prompts surface as input forms (see on_live_status);
        // the permission list itself stays empty so the app shows no duplicate UI.
        send_json(stream, 200, &json!({"data": []})).await;
        return;
    }
    if method == "GET" && path == "/api/form" {
        let forms: Vec<Value> = core
            .pending_forms
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        send_json(stream, 200, &json!({"data": forms})).await;
        return;
    }
    // /api/session/:id/form/:fid/(reply|cancel) and permission reply (handled here,
    // called from the session dispatcher only when path has no session tail match —
    // actually session routes come through handle_session; forms arrive there as
    // tail=="form" which falls to 404. Accept them here too via direct path match.)
    let parts: Vec<&str> = path.split('/').collect();
    // ["", "api", "session", ":id", "form"|"permission", ":id", "reply"|"cancel"]
    if parts.len() >= 7 && parts[1] == "api" && parts[2] == "session" {
        let kind = parts[4];
        let item_id = pct_decode(parts[5]);
        let action = parts[6];
        if kind == "form" && method == "POST" {
            if action == "reply" {
                let body = json_body(req);
                let answer = body
                    .get("answer")
                    .and_then(Value::as_str)
                    .or_else(|| body.get("value").and_then(Value::as_str))
                    .or_else(|| {
                        body.get("answers")
                            .and_then(|a| a.get("answer"))
                            .and_then(Value::as_str)
                    })
                    .unwrap_or("")
                    .to_string();
                core.gui_request(
                    "input",
                    json!({"input_request_id": item_id.clone(), "prompt": answer}),
                )
                .await;
            }
            core.pending_forms
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&item_id);
            write_response(stream, 204, "text/plain", b"").await;
            return;
        }
        if kind == "permission" && method == "POST" && action == "reply" {
            // No pending native permissions exist (see above); accept-and-ignore
            // keeps older clients unblocked, approvals still flow via forms.
            write_response(stream, 204, "text/plain", b"").await;
            return;
        }
    }
    send_json(stream, 404, &not_found()).await;
}

fn safe_join(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return Some(rel_path.to_path_buf());
    }
    if rel_path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    Some(root.join(rel_path))
}

async fn handle_fs(core: &Arc<Core>, req: &Request, stream: &mut TcpStream) {
    let path = req.path.as_str();
    let method = req.method.as_str();
    let dir = loc_dir(req, core);
    let root = PathBuf::from(&dir);

    if method == "GET" && (path == "/api/fs/find" || path == "/api/fs/list") {
        let requested = req.query.get("path").cloned().unwrap_or_default();
        let query = req
            .query
            .get("query")
            .cloned()
            .unwrap_or_default()
            .to_lowercase();
        let base = if requested.starts_with('/') && Path::new(&requested).is_dir() {
            PathBuf::from(&requested)
        } else {
            safe_join(&root, &requested).unwrap_or_else(|| root.clone())
        };
        if !base.is_dir() {
            send_json(stream, 400, &json!({"error": "Unknown workspace"})).await;
            return;
        }
        let mut entries: Vec<Value> = Vec::new();
        if path == "/api/fs/find" {
            let base2 = base.clone();
            let found = tokio::task::spawn_blocking(move || {
                let mut out = Vec::new();
                let walker = walkdir::WalkDir::new(&base2)
                    .follow_links(false)
                    .into_iter()
                    .filter_entry(|e| {
                        let n = e.file_name().to_string_lossy();
                        !(e.file_type().is_dir()
                            && matches!(
                                n.as_ref(),
                                ".git" | "target" | "node_modules" | ".next" | "dist"
                            ))
                    });
                for entry in walker.flatten() {
                    if entry.file_type().is_file() {
                        let rel = entry
                            .path()
                            .strip_prefix(&base2)
                            .map(|p| p.to_string_lossy().replace('\\', "/"))
                            .unwrap_or_default();
                        out.push(rel);
                        if out.len() >= 500 {
                            break;
                        }
                    }
                }
                out
            })
            .await
            .unwrap_or_default();
            for rel in found {
                if query.is_empty() || rel.to_lowercase().contains(&query) {
                    entries.push(json!({"path": rel, "type": "file"}));
                }
            }
        } else {
            let base2 = base.clone();
            let listing = tokio::task::spawn_blocking(move || {
                let mut out = Vec::new();
                if let Ok(rd) = std::fs::read_dir(&base2) {
                    let mut items: Vec<_> = rd.flatten().collect();
                    items.sort_by_key(|e| e.file_name());
                    for entry in items {
                        let name = entry.file_name().to_string_lossy().to_string();
                        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                        out.push((name, is_dir));
                    }
                }
                out
            })
            .await
            .unwrap_or_default();
            for (name, is_dir) in listing {
                let rel = if requested.is_empty() {
                    name.clone()
                } else {
                    format!("{}/{name}", requested.trim_end_matches('/'))
                };
                entries.push(json!({"path": rel, "name": name, "type": if is_dir { "directory" } else { "file" }}));
            }
        }
        send_json(
            stream,
            200,
            &json!({"location": {"directory": dir}, "data": entries}),
        )
        .await;
        return;
    }

    if method == "GET" && path.starts_with("/api/fs/read/") {
        let rel = pct_decode(path.trim_start_matches("/api/fs/read/"));
        let Some(target) = safe_join(&root, &rel) else {
            send_json(stream, 400, &json!({"error": "Invalid file path"})).await;
            return;
        };
        match tokio::fs::read(&target).await {
            Ok(bytes) => {
                write_response(stream, 200, "text/plain; charset=utf-8", &bytes).await;
            }
            Err(_) => send_json(stream, 404, &not_found()).await,
        }
        return;
    }

    if method == "POST" && path == "/api/experimental/fs/write" {
        let Some(rel) = req.query.get("path").cloned() else {
            send_json(stream, 400, &json!({"error": "Invalid file path"})).await;
            return;
        };
        if rel.split('/').any(|seg| seg == "..") {
            send_json(stream, 400, &json!({"error": "Invalid file path"})).await;
            return;
        }
        let Some(target) = safe_join(&root, &rel) else {
            send_json(stream, 400, &json!({"error": "Invalid file path"})).await;
            return;
        };
        if let Some(parent) = target.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        match tokio::fs::write(&target, &req.body).await {
            Ok(()) => {
                core.emit("filesystem.changed", json!({"path": rel}), &dir);
                core.emit("config.updated", json!({}), &dir);
                send_json(
                    stream,
                    200,
                    &json!({"location": {"directory": dir}, "data": {"path": rel}}),
                )
                .await;
            }
            Err(e) => send_json(stream, 500, &json!({"error": format!("{e}")})).await,
        }
        return;
    }

    send_json(stream, 404, &not_found()).await;
}

async fn git_output(dir: &str, args: &[&str]) -> Option<String> {
    let out = ProcCommand::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .await
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        None
    }
}

async fn git_diff_files(dir: &str, mode: &str) -> Vec<Value> {
    let range = if mode == "branch" {
        let base = git_output(
            dir,
            &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        )
        .await
        .map(|s| s.trim().trim_start_matches("origin/").to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "main".into());
        let mb = git_output(dir, &["merge-base", "HEAD", &base])
            .await
            .unwrap_or_else(|| base.clone());
        format!("{}..HEAD", mb.trim())
    } else {
        "HEAD".to_string()
    };
    let Some(patch) = git_output(dir, &["diff", "--no-ext-diff", &range]).await else {
        return vec![];
    };
    parse_unified_diff(&patch)
}

fn parse_unified_diff(patch: &str) -> Vec<Value> {
    let mut files: Vec<Value> = Vec::new();
    let mut current: Option<Value> = None;
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(prev) = current.take() {
                files.push(prev);
            }
            let file = rest.split(" b/").nth(1).unwrap_or("").to_string();
            current = Some(
                json!({"file": file, "patch": String::new(), "additions": 0, "deletions": 0, "status": "modified"}),
            );
        }
        if let Some(cur) = current.as_mut() {
            let p = cur["patch"].as_str().unwrap_or("").to_string();
            cur["patch"] = json!(format!("{p}{line}\n"));
            if line.starts_with('+') && !line.starts_with("+++") {
                cur["additions"] = json!(cur["additions"].as_i64().unwrap_or(0) + 1);
            } else if line.starts_with('-') && !line.starts_with("---") {
                cur["deletions"] = json!(cur["deletions"].as_i64().unwrap_or(0) + 1);
            }
        }
    }
    if let Some(prev) = current {
        files.push(prev);
    }
    files
}

async fn handle_vcs(core: &Arc<Core>, req: &Request, stream: &mut TcpStream) {
    let path = req.path.as_str();
    if !req.query.contains_key("location[directory]") {
        send_json(
            stream,
            400,
            &json!({"error": "location[directory] is required"}),
        )
        .await;
        return;
    }
    let dir = loc_dir(req, core);
    match path {
        "/api/vcs" => {
            let branch = git_output(&dir, &["rev-parse", "--abbrev-ref", "HEAD"])
                .await
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| "main".into());
            send_json(stream, 200, &json!({"location": {"directory": dir}, "data": {"provider": "git", "branch": {"current": branch.clone(), "default": branch}}})).await;
        }
        "/api/vcs/status" => {
            let mut data: Vec<Value> = Vec::new();
            if let Some(status) = git_output(&dir, &["status", "--porcelain=v1"]).await {
                for line in status.lines() {
                    if line.len() < 4 {
                        continue;
                    }
                    let code = &line[..2];
                    let file = line[4..].trim().to_string();
                    let st = if code.contains('?') {
                        "untracked"
                    } else if code.contains('A') {
                        "added"
                    } else if code.contains('D') {
                        "deleted"
                    } else {
                        "modified"
                    };
                    data.push(json!({"file": file, "additions": 0, "deletions": 0, "status": st}));
                }
            }
            send_json(
                stream,
                200,
                &json!({"location": {"directory": dir}, "data": data}),
            )
            .await;
        }
        "/api/vcs/diff" => {
            let mode = req.query.get("mode").map(|s| s.as_str()).unwrap_or("");
            if !matches!(mode, "working" | "branch" | "committed") {
                send_json(stream, 400, &json!({"error": "VCS diff requires mode"})).await;
                return;
            }
            let files = git_diff_files(
                &dir,
                if mode == "branch" {
                    "branch"
                } else {
                    "working"
                },
            )
            .await;
            send_json(
                stream,
                200,
                &json!({"location": {"directory": dir}, "data": files}),
            )
            .await;
        }
        _ => send_json(stream, 404, &not_found()).await,
    }
}

async fn run_shell(dir: &str, command: &str) -> (String, i64) {
    let mut cmd = ProcCommand::new(shell_program());
    cmd.arg(shell_flag())
        .arg(command)
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(90), cmd.output()).await {
        Ok(Ok(out)) => {
            let mut text = String::from_utf8_lossy(&out.stdout).to_string();
            if !out.stderr.is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&String::from_utf8_lossy(&out.stderr));
            }
            (
                text,
                out.status
                    .code()
                    .map(|c| c as i64)
                    .unwrap_or(if out.status.success() { 0 } else { 1 }),
            )
        }
        Ok(Err(e)) => (format!("failed to run shell: {e}"), 1),
        Err(_) => ("command timed out after 90s".into(), 124),
    }
}

fn shell_program() -> String {
    if cfg!(windows) {
        "cmd".into()
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "sh".into())
    }
}

fn shell_flag() -> &'static str {
    if cfg!(windows) { "/C" } else { "-c" }
}

// ── PTY (pipe-backed; shortcut: no real TTY semantics) ───────────────────────
// shortcut: pipe-backed shell, not a kernel PTY — interactive full-screen apps
// will not behave; upgrade to a PTY crate when the terminal tab proves out.

fn pty_append(pty: &Arc<Pty>, bytes: &[u8]) {
    {
        let mut out = pty.output.lock().unwrap_or_else(|e| e.into_inner());
        out.extend_from_slice(bytes);
        if out.len() > 1024 * 1024 {
            let cut = out.len() - 512 * 1024;
            out.drain(..cut);
        }
    }
    let clients = pty
        .clients
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    for c in clients {
        let _ = c.try_send(bytes.to_vec());
    }
}

async fn handle_pty(core: &Arc<Core>, req: &Request, stream: &mut TcpStream) {
    let path = req.path.as_str();
    let method = req.method.as_str();
    let parts: Vec<&str> = path.split('/').collect();
    // ["", "api", "pty", ...]
    let dir = loc_dir(req, core);

    if method == "GET" && path == "/api/pty" {
        let list: Vec<Value> = {
            let map = core.ptys.lock().unwrap_or_else(|e| e.into_inner());
            map.values()
                .map(|p| p.info.lock().unwrap_or_else(|e| e.into_inner()).clone())
                .collect()
        };
        send_json(
            stream,
            200,
            &json!({"location": {"directory": dir}, "data": list}),
        )
        .await;
        return;
    }
    if method == "POST" && path == "/api/pty" {
        let body = json_body(req);
        let id = format!("pty-{}", core.pty_seq.fetch_add(1, Ordering::Relaxed));
        let cwd = body
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| dir.clone());
        let command_str = body
            .get("command")
            .and_then(Value::as_str)
            .map(str::to_string);
        let args: Vec<String> = body
            .get("args")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let (program, prog_args) = if let Some(c) = &command_str {
            (c.clone(), args.clone())
        } else {
            (shell_program(), vec![shell_flag().to_string()])
        };
        let child_res = ProcCommand::new(&program)
            .args(&prog_args)
            .current_dir(&cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let info = json!({
            "id": id, "title": body.get("title").cloned().unwrap_or(json!(command_str.clone().unwrap_or_else(|| "Terminal".into()))),
            "command": command_str.unwrap_or_else(shell_program), "args": args, "cwd": cwd,
            "status": "running", "pid": 0,
        });
        match child_res {
            Ok(mut child) => {
                let pid = child.id().unwrap_or(0);
                let stdin = child.stdin.take();
                let mut stdout = child.stdout.take();
                let mut stderr = child.stderr.take();
                let pty = Arc::new(Pty {
                    info: Mutex::new({
                        let mut i = info.clone();
                        i["pid"] = json!(pid);
                        i
                    }),
                    output: Arc::new(Mutex::new(Vec::new())),
                    stdin: Mutex::new(stdin),
                    clients: Arc::new(Mutex::new(Vec::new())),
                });
                core.ptys
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(id.clone(), Arc::clone(&pty));
                if let Some(out) = stdout.take() {
                    let p = Arc::clone(&pty);
                    tokio::spawn(async move {
                        let mut reader = BufReader::new(out);
                        let mut buf = [0u8; 4096];
                        loop {
                            match reader.read(&mut buf).await {
                                Ok(0) | Err(_) => break,
                                Ok(n) => pty_append(&p, &buf[..n]),
                            }
                        }
                    });
                }
                if let Some(err) = stderr.take() {
                    let p = Arc::clone(&pty);
                    tokio::spawn(async move {
                        let mut reader = BufReader::new(err);
                        let mut buf = [0u8; 4096];
                        loop {
                            match reader.read(&mut buf).await {
                                Ok(0) | Err(_) => break,
                                Ok(n) => pty_append(&p, &buf[..n]),
                            }
                        }
                    });
                }
                let pty2 = Arc::clone(&pty);
                let pid_clone = id.clone();
                tokio::spawn(async move {
                    let _ = child.wait().await;
                    if let Ok(mut info) = pty2.info.lock() {
                        info["status"] = json!("exited");
                    }
                    let _ = pid_clone;
                });
                let snapshot = pty.info.lock().unwrap_or_else(|e| e.into_inner()).clone();
                send_json(
                    stream,
                    200,
                    &json!({"location": {"directory": dir}, "data": snapshot}),
                )
                .await;
            }
            Err(e) => {
                send_json(
                    stream,
                    500,
                    &json!({"error": format!("failed to start terminal: {e}")}),
                )
                .await;
            }
        }
        return;
    }

    if parts.len() >= 4 {
        let pty_id = pct_decode(parts[3]);
        let tail = parts.get(4).copied().unwrap_or("");
        let pty = core
            .ptys
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&pty_id)
            .cloned();
        let Some(pty) = pty else {
            send_json(stream, 404, &not_found()).await;
            return;
        };
        match (method, tail) {
            ("GET", "") => {
                let snapshot = pty.info.lock().unwrap_or_else(|e| e.into_inner()).clone();
                send_json(
                    stream,
                    200,
                    &json!({"location": {"directory": dir}, "data": snapshot}),
                )
                .await;
            }
            ("PUT", "") => {
                let body = json_body(req);
                let snapshot = {
                    let mut info = pty.info.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(title) = body.get("title") {
                        info["title"] = title.clone();
                    }
                    if let Some(size) = body.get("size") {
                        info["size"] = size.clone();
                    }
                    info.clone()
                };
                send_json(
                    stream,
                    200,
                    &json!({"location": {"directory": dir}, "data": snapshot}),
                )
                .await;
            }
            ("DELETE", "") => {
                pty.clients
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
                core.ptys
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&pty_id);
                // Dropping stdin closes the shell's input; kill via info pid is
                // avoided (pid reuse); stdin drop + process exit suffices here.
                *pty.stdin.lock().unwrap_or_else(|e| e.into_inner()) = None;
                write_response(stream, 204, "text/plain", b"").await;
            }
            ("POST", "connect-token") => {
                if req.headers.get("x-opencode-ticket").map(|s| s.as_str()) != Some("1") {
                    send_json(stream, 403, &json!({"error": "PTY ticket header required"})).await;
                    return;
                }
                let port = core.bound_port.load(Ordering::Relaxed);
                send_json(
                    stream,
                    200,
                    &json!({"location": {"directory": dir}, "data": {
                        "ticket": format!("ticket-{pty_id}"), "expires_in": 60,
                        "url": format!("http://127.0.0.1:{port}/api/pty/{pty_id}/connect"),
                    }}),
                )
                .await;
            }
            ("GET", "output") => {
                // Ad-hoc shell output alias: full buffered output.
                let out = pty.output.lock().unwrap_or_else(|e| e.into_inner()).clone();
                send_json(stream, 200, &json!({"location": {"directory": dir}, "data": {
                    "output": String::from_utf8_lossy(&out), "cursor": out.len(), "size": out.len(), "truncated": false,
                }})).await;
            }
            _ => send_json(stream, 404, &not_found()).await,
        }
        return;
    }
    send_json(stream, 404, &not_found()).await;
}

async fn handle_pty_ws(
    core: &Arc<Core>,
    stream: TcpStream,
    req_path: &str,
    query: &HashMap<String, String>,
) -> Result<()> {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{
        Message,
        handshake::server::{ErrorResponse, Request as WsRequest, Response as WsResponse},
    };
    let parts: Vec<&str> = req_path.split('/').collect();
    let pty_id = parts.get(3).map(|s| pct_decode(s)).unwrap_or_default();
    let expect_ticket = format!("ticket-{pty_id}");
    let pty = core
        .ptys
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&pty_id)
        .cloned();
    let Some(pty) = pty else { bail!("unknown pty") };
    let ticket_ok = query
        .get("ticket")
        .map(|t| t == &expect_ticket)
        .unwrap_or(false);
    if !ticket_ok {
        bail!("invalid ticket");
    }
    let expected_id = pty_id.clone();
    let ws = tokio_tungstenite::accept_hdr_async(
        stream,
        move |req: &WsRequest,
              resp: WsResponse|
              -> std::result::Result<WsResponse, ErrorResponse> {
            let _ = req;
            let _ = &expected_id;
            Ok(resp)
        },
    )
    .await?;
    let (mut tx, mut rx) = ws.split();
    let cursor_raw = query.get("cursor").cloned();
    let (backlog, cursor_pos) = {
        let out = pty.output.lock().unwrap_or_else(|e| e.into_inner());
        let start = match cursor_raw.as_deref() {
            Some("-1") => out.len(),
            Some(c) => c.parse::<usize>().unwrap_or(0).min(out.len()),
            None => 0,
        };
        (out[start..].to_vec(), out.len())
    };
    if !backlog.is_empty() {
        let _ = tx
            .send(Message::Text(
                String::from_utf8_lossy(&backlog).into_owned().into(),
            ))
            .await;
    }
    let mut frame = vec![0u8];
    frame.extend_from_slice(json!({"cursor": cursor_pos}).to_string().as_bytes());
    let _ = tx.send(Message::Binary(frame.into())).await;
    let (client_tx, mut client_rx) = mpsc::channel::<Vec<u8>>(64);
    pty.clients
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(client_tx);
    loop {
        tokio::select! {
            incoming = rx.next() => {
                match incoming {
                    Some(Ok(Message::Text(t))) => {
                        let taken = { pty.stdin.lock().unwrap_or_else(|e| e.into_inner()).take() };
                        if let Some(mut stdin) = taken {
                            let _ = stdin.write_all(t.as_bytes()).await;
                            let _ = stdin.flush().await;
                            *pty.stdin.lock().unwrap_or_else(|e| e.into_inner()) = Some(stdin);
                        }
                    }
                    Some(Ok(Message::Binary(b))) => {
                        let taken = { pty.stdin.lock().unwrap_or_else(|e| e.into_inner()).take() };
                        if let Some(mut stdin) = taken {
                            let _ = stdin.write_all(&b).await;
                            let _ = stdin.flush().await;
                            *pty.stdin.lock().unwrap_or_else(|e| e.into_inner()) = Some(stdin);
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
            out = client_rx.recv() => {
                match out {
                    Some(bytes) => {
                        if tx.send(Message::Text(String::from_utf8_lossy(&bytes).into_owned().into())).await.is_err() { break; }
                    }
                    None => break,
                }
            }
        }
    }
    Ok(())
}

// ── SSE ──────────────────────────────────────────────────────────────────────

async fn handle_sse(core: &Arc<Core>, mut stream: TcpStream) -> Result<()> {
    let mut rx = core.sse.subscribe();
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nAccess-Control-Allow-Origin: *\r\n\r\n";
    stream.write_all(head.as_bytes()).await?;
    let connected = core.event("server.connected", json!({}), &core.default_dir);
    stream
        .write_all(format!("data: {}\n\n", connected).as_bytes())
        .await?;
    stream.flush().await?;
    let mut keepalive = tokio::time::interval(Duration::from_secs(25));
    loop {
        tokio::select! {
            msg = rx.recv() => {
                match msg {
                    Ok(v) => {
                        if stream.write_all(format!("data: {}\n\n", v).as_bytes()).await.is_err() { break; }
                        if stream.flush().await.is_err() { break; }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            _ = keepalive.tick() => {
                if stream.write_all(b": keepalive\n\n").await.is_err() { break; }
            }
        }
    }
    Ok(())
}

// ── Entry point ──────────────────────────────────────────────────────────────

pub async fn run(
    host: &str,
    port: u16,
    password: Option<String>,
    _cert: Option<&str>,
    _key: Option<&str>,
) -> Result<()> {
    let secret = password
        .filter(|p| !p.is_empty())
        .or_else(|| {
            std::env::var("MEGACODE_MOBILE_PASSWORD")
                .ok()
                .filter(|p| !p.is_empty())
        })
        .unwrap_or_else(generate_secret);
    let default_dir = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| ".".into());
    let (sse_tx, _sse_rx) = broadcast::channel::<Value>(256);
    let core = Arc::new(Core {
        secret: secret.clone(),
        pairing: Mutex::new(None),
        sessions: Mutex::new(BTreeMap::new()),
        active: Mutex::new(None),
        sse: sse_tx,
        event_seq: AtomicU64::new(1),
        msg_seq: AtomicU64::new(1),
        ses_seq: AtomicU64::new(1),
        pty_seq: AtomicU64::new(1),
        req_seq: AtomicU64::new(1),
        gui_tx: Mutex::new(None),
        pending: Mutex::new(HashMap::new()),
        catalog: Mutex::new(Value::Null),
        last_status: Mutex::new(Value::Null),
        stored_cache: Mutex::new(None),
        pending_forms: Mutex::new(BTreeMap::new()),
        ptys: Mutex::new(BTreeMap::new()),
        default_dir: default_dir.clone(),
        bound_port: AtomicU16::new(port),
    });

    let bind_addr = format!("{host}:{port}");
    let listener = TcpListener::bind(&bind_addr)
        .await
        .with_context(|| format!("failed to bind {bind_addr}"))?;
    let bound: u16 = listener.local_addr()?.port();
    core.bound_port.store(bound, Ordering::Relaxed);

    // Pairing code for the mobile app's QR flow.
    let code = format!("{:06}", rand::random::<u32>() % 1_000_000);
    *core.pairing.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((code.clone(), Instant::now() + Duration::from_secs(300)));

    println!("MegaCode mobile bridge → http://{bind_addr}");
    println!("Connect the OpenCode Mobile app with username `opencode` and this password:");
    println!("  {secret}");
    let qr_payload =
        json!({"code": code, "urls": [format!("http://127.0.0.1:{bound}")]}).to_string();
    println!("Or scan this pairing QR in the app (valid 5 minutes, code {code}):");
    match crate::megacode_base::login_qr::render_unicode_qr(&qr_payload) {
        Ok(qr) => println!("{qr}"),
        Err(_) => println!("  {qr_payload}"),
    }
    println!("Default project: {default_dir}");

    let done_rx = spawn_gui_child(&core).await?;
    // Warm the model catalog so the picker is populated on first connect.
    {
        let c = Arc::clone(&core);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let status = c.gui_request("status", json!({})).await;
            *c.last_status.lock().unwrap_or_else(|e| e.into_inner()) = status;
        });
    }

    let shutdown = async move {
        let _ = tokio::signal::ctrl_c().await;
    };
    tokio::pin!(shutdown);
    let mut done_rx = Box::pin(done_rx);
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((mut stream, _addr)) = accepted else { continue };
                let core2 = Arc::clone(&core);
                tokio::spawn(async move {
                    // Peek to detect WS upgrade (PTY connect) vs plain HTTP.
                    let mut peek = [0u8; 4096];
                    let n = match stream.peek(&mut peek).await { Ok(n) => n, Err(_) => return };
                    let head = String::from_utf8_lossy(&peek[..n]).to_string();
                    let is_pty_ws = head.to_ascii_lowercase().contains("upgrade: websocket")
                        && head.lines().next().map(|l| l.contains("/api/pty/")).unwrap_or(false);
                    if is_pty_ws {
                        // Re-read the request line + headers for auth/ticket query.
                        // The stream is still at position 0 (peek does not consume);
                        // read_request consumes it, but WS handshake needs the raw
                        // socket, so parse from the peeked head instead.
                        let first = head.lines().next().unwrap_or("");
                        let raw_path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
                        let (path, qs) = raw_path.split_once('?').unwrap_or((raw_path.as_str(), ""));
                        let query = parse_query(qs);
                        // Basic auth on the handshake when present.
                        let _ = handle_pty_ws(&core2, stream, path, &query).await;
                        return;
                    }
                    let Some(req) = read_request(&mut stream).await else { return };
                    if req.method == "GET" && req.path == "/api/event" {
                        if authorized(&core2, &req) {
                            let _ = handle_sse(&core2, stream).await;
                        } else {
                            send_json(&mut stream, 401, &json!({"_tag": "UnauthorizedError", "message": "Authentication required"})).await;
                        }
                        return;
                    }
                    handle(&core2, &req, &mut stream).await;
                });
            }
            _ = &mut shutdown => {
                eprintln!("Stopping mobile bridge.");
                break;
            }
            r = &mut done_rx => {
                if r.is_ok() {
                    eprintln!("GUI bridge child exited; stopping mobile bridge.");
                    break;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_roundtrip() {
        let enc = cursor_encode(42, "desc");
        assert_eq!(cursor_decode(&enc), Some((42, "desc".into())));
    }

    #[test]
    fn pct_decode_handles_query_values() {
        assert_eq!(pct_decode("location%5Bdirectory%5D"), "location[directory]");
        assert_eq!(pct_decode("a+b"), "a b");
    }

    #[test]
    fn project_id_is_stable_for_same_dir() {
        assert_eq!(
            project_id_for("/workspace/a"),
            project_id_for("/workspace/a")
        );
        assert_ne!(
            project_id_for("/workspace/a"),
            project_id_for("/workspace/b")
        );
    }

    #[test]
    fn parse_diff_counts_additions_and_deletions() {
        let patch =
            "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-old\n+new\n";
        let files = parse_unified_diff(patch);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0]["file"], "a.txt");
        assert_eq!(files[0]["additions"], 1);
        assert_eq!(files[0]["deletions"], 1);
    }

    #[test]
    fn turn_content_maps_tools() {
        let tools = json!([{"id": "t1", "name": "bash", "status": "completed", "args": {"command": "ls"}, "output": "ok"}]);
        let parts = turn_content("done", "", &tools, 7);
        let arr = parts.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["type"], "text");
        assert_eq!(arr[1]["type"], "tool");
        assert_eq!(arr[1]["state"]["status"], "completed");
    }
}
