//! Native LSP code intelligence & diagnostics tool with lightweight fallback checks.

use super::{Tool, ToolContext, ToolOutput};
use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

pub struct LspTool;

impl LspTool {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Debug, Deserialize)]
struct LspInput {
    action: String,
    #[serde(default, alias = "path")]
    file_path: Option<String>,
    #[serde(default)]
    line: Option<u64>,
    #[serde(default)]
    character: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LspServerSpec {
    pub(crate) language_id: &'static str,
    pub(crate) program: &'static str,
    pub(crate) args: &'static [&'static str],
}

pub(crate) fn detect_server_for_path(path: &Path) -> Option<LspServerSpec> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    match ext.as_str() {
        "rs" => Some(LspServerSpec {
            language_id: "rust",
            program: "rust-analyzer",
            args: &[],
        }),
        "ts" | "tsx" => Some(LspServerSpec {
            language_id: "typescript",
            program: "typescript-language-server",
            args: &["--stdio"],
        }),
        "js" | "jsx" | "mjs" | "cjs" => Some(LspServerSpec {
            language_id: "javascript",
            program: "typescript-language-server",
            args: &["--stdio"],
        }),
        "py" => Some(LspServerSpec {
            language_id: "python",
            program: "pyright-langserver",
            args: &["--stdio"],
        }),
        "go" => Some(LspServerSpec {
            language_id: "go",
            program: "gopls",
            args: &[],
        }),
        "c" | "cpp" | "cc" | "cxx" | "h" | "hpp" => Some(LspServerSpec {
            language_id: "cpp",
            program: "clangd",
            args: &[],
        }),
        _ => None,
    }
}

fn encode_lsp_frame(message: &Value) -> Vec<u8> {
    let body = message.to_string();
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes()
}

fn parse_lsp_content_length(header_line: &str) -> Option<usize> {
    let (k, v) = header_line.split_once(':')?;
    if k.trim().eq_ignore_ascii_case("content-length") {
        v.trim().parse::<usize>().ok()
    } else {
        None
    }
}

async fn read_lsp_message(reader: &mut BufReader<tokio::process::ChildStdout>) -> Result<Value> {
    let mut content_length = None;
    let mut header = String::new();
    loop {
        header.clear();
        let n = reader.read_line(&mut header).await?;
        anyhow::ensure!(n > 0, "LSP server closed stdout");
        let trimmed = header.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some(len) = parse_lsp_content_length(trimmed) {
            content_length = Some(len);
        }
    }
    let len = content_length.context("Missing Content-Length header in LSP response")?;
    anyhow::ensure!(len <= 8 * 1024 * 1024, "LSP frame too large");
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

fn executable_on_path(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return true;
        }
        #[cfg(windows)]
        for ext in [".exe", ".cmd", ".bat"] {
            if dir.join(format!("{bin}{ext}")).is_file() {
                return true;
            }
        }
    }
    false
}

fn path_to_file_uri(path: &Path) -> String {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy().replace('\\', "/");
    let trimmed = s.strip_prefix("//?/").unwrap_or(&s);
    if trimmed.starts_with('/') {
        format!("file://{trimmed}")
    } else {
        format!("file:///{trimmed}")
    }
}

async fn run_lsp_stdio_query(
    spec: LspServerSpec,
    workspace_root: &Path,
    file_path: &Path,
    action: &str,
    line: u64,
    character: u64,
) -> Result<Value> {
    let mut cmd = tokio::process::Command::new(spec.program);
    cmd.args(spec.args)
        .current_dir(workspace_root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("LSP server `{}` not found on PATH", spec.program))?;
    let mut stdin = child.stdin.take().context("LSP stdin unavailable")?;
    let stdout = child.stdout.take().context("LSP stdout unavailable")?;
    let mut reader = BufReader::new(stdout);

    let root_uri = path_to_file_uri(workspace_root);
    let doc_uri = path_to_file_uri(file_path);
    let doc_text = tokio::fs::read_to_string(file_path)
        .await
        .unwrap_or_default();

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "processId": std::process::id(),
            "rootUri": root_uri,
            "capabilities": {}
        }
    });
    stdin.write_all(&encode_lsp_frame(&init_req)).await?;
    stdin.flush().await?;

    tokio::time::timeout(std::time::Duration::from_secs(6), async {
        loop {
            let msg = read_lsp_message(&mut reader).await?;
            if msg.get("id").and_then(Value::as_u64) == Some(1) {
                break Ok::<(), anyhow::Error>(());
            }
        }
    })
    .await
    .context("Timed out waiting for LSP initialize")??;

    let initialized = json!({"jsonrpc": "2.0", "method": "initialized", "params": {}});
    stdin.write_all(&encode_lsp_frame(&initialized)).await?;
    let did_open = json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": doc_uri,
                "languageId": spec.language_id,
                "version": 1,
                "text": doc_text
            }
        }
    });
    stdin.write_all(&encode_lsp_frame(&did_open)).await?;

    let pos = json!({"line": line.saturating_sub(1), "character": character});
    let (method, params) = match action {
        "definition" => (
            "textDocument/definition",
            json!({"textDocument": {"uri": doc_uri}, "position": pos}),
        ),
        "references" => (
            "textDocument/references",
            json!({
                "textDocument": {"uri": doc_uri},
                "position": pos,
                "context": {"includeDeclaration": true}
            }),
        ),
        "hover" => (
            "textDocument/hover",
            json!({"textDocument": {"uri": doc_uri}, "position": pos}),
        ),
        "symbols" => (
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": doc_uri}}),
        ),
        _ => anyhow::bail!("Unsupported LSP stdio action: {action}"),
    };
    let req = json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": params});
    stdin.write_all(&encode_lsp_frame(&req)).await?;
    stdin.flush().await?;

    let result = tokio::time::timeout(std::time::Duration::from_secs(6), async {
        loop {
            let msg = read_lsp_message(&mut reader).await?;
            if msg.get("id").and_then(Value::as_u64) == Some(2) {
                break Ok::<Value, anyhow::Error>(msg);
            }
        }
    })
    .await
    .context("Timed out waiting for LSP query response")??;

    let shutdown = json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown"});
    let _ = stdin.write_all(&encode_lsp_frame(&shutdown)).await;
    let _ = stdin.flush().await;
    Ok(result)
}

async fn fallback_diagnostics(workspace_root: &Path, file_path: &Path) -> Result<String> {
    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let (program, args): (&str, Vec<&str>) = match ext.as_str() {
        "rs" => ("cargo", vec!["check", "--message-format=short"]),
        "ts" | "tsx" => ("npx", vec!["tsc", "--noEmit"]),
        "py" => (
            "python",
            vec!["-m", "py_compile", file_path.to_str().unwrap_or_default()],
        ),
        "go" => ("go", vec!["vet", "./..."]),
        _ => {
            return Ok(format!(
                "No fallback checker registered for extension '.{ext}'."
            ));
        }
    };

    let mut cmd = tokio::process::Command::new(program);
    cmd.args(&args)
        .current_dir(workspace_root)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = tokio::time::timeout(std::time::Duration::from_secs(12), cmd.output())
        .await
        .context("Diagnostic command timed out")??;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{}{}", stdout, stderr).trim().to_string();
    if output.status.success() {
        Ok(if combined.is_empty() {
            "No diagnostics/errors reported.".to_string()
        } else {
            combined
        })
    } else {
        Ok(combined)
    }
}

#[async_trait]
impl Tool for LspTool {
    fn name(&self) -> &str {
        "lsp"
    }

    fn description(&self) -> &str {
        "Query code intelligence and compiler diagnostics via Language Server Protocol (definition, references, hover, symbols, diagnostics, status)."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["action"],
            "properties": {
                "intent": super::intent_schema_property(),
                "action": {
                    "type": "string",
                    "enum": ["status", "diagnostics", "definition", "references", "hover", "symbols"],
                    "description": "LSP operation to perform."
                },
                "file_path": {
                    "type": "string",
                    "description": "Target file path inside the workspace."
                },
                "line": {
                    "type": "integer",
                    "description": "1-based line number (required for definition/references/hover)."
                },
                "character": {
                    "type": "integer",
                    "description": "0-based column character offset (defaults to 0)."
                }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let params: LspInput = LspInput::deserialize(&input).map_err(|error| {
            anyhow::anyhow!(
                "lsp: {error}. {}",
                super::describe_received_arguments(&input)
            )
        })?;
        let action = params.action.trim().to_ascii_lowercase();
        let workspace_root: PathBuf = ctx
            .working_dir
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));

        if action == "status" {
            let candidates = [
                "rust-analyzer",
                "typescript-language-server",
                "pyright-langserver",
                "gopls",
                "clangd",
            ];
            let mut lines = Vec::new();
            for bin in candidates {
                let present = executable_on_path(bin);
                lines.push(format!(
                    "- {bin}: {}",
                    if present {
                        "available"
                    } else {
                        "not installed"
                    }
                ));
            }
            return Ok(ToolOutput::new(lines.join("\n")).with_title("LSP status".to_string()));
        }

        let raw_path = params
            .file_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .context("`file_path` is required for this lsp action")?;
        let resolved_path = ctx.resolve_path_for_read(Path::new(raw_path));
        anyhow::ensure!(
            resolved_path.is_file(),
            "File not found: {}",
            resolved_path.display()
        );

        if action == "diagnostics" {
            let diag = fallback_diagnostics(&workspace_root, &resolved_path).await?;
            return Ok(ToolOutput::new(diag).with_title(format!("Diagnostics: {raw_path}")));
        }

        let spec = detect_server_for_path(&resolved_path).with_context(|| {
            format!(
                "No language server mapping for `{}`",
                resolved_path.display()
            )
        })?;
        let line = params.line.unwrap_or(1);
        let character = params.character.unwrap_or(0);
        let resp = run_lsp_stdio_query(
            spec,
            &workspace_root,
            &resolved_path,
            &action,
            line,
            character,
        )
        .await?;
        Ok(ToolOutput::new(serde_json::to_string_pretty(&resp)?)
            .with_title(format!("LSP {action}: {raw_path}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsp_server_mapping_detects_known_extensions() {
        assert_eq!(
            detect_server_for_path(Path::new("src/main.rs")).map(|s| s.program),
            Some("rust-analyzer")
        );
        assert_eq!(
            detect_server_for_path(Path::new("app.tsx")).map(|s| s.program),
            Some("typescript-language-server")
        );
        assert_eq!(
            detect_server_for_path(Path::new("script.py")).map(|s| s.program),
            Some("pyright-langserver")
        );
        assert!(detect_server_for_path(Path::new("notes.md")).is_none());
    }

    #[test]
    fn lsp_frame_encoding_sets_content_length() {
        let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "shutdown"});
        let encoded = String::from_utf8(encode_lsp_frame(&msg)).expect("utf8");
        assert!(encoded.starts_with("Content-Length: "));
        let (hdr, body) = encoded.split_once("\r\n\r\n").expect("header split");
        assert_eq!(parse_lsp_content_length(hdr), Some(body.len()));
    }
}
