use super::{Tool, ToolContext, ToolExecutionClass, ToolOutput};
use crate::alphacode_token_saver::spill;
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{Value, json};

pub struct RecallTool;

impl RecallTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for RecallTool {
    fn name(&self) -> &str {
        "recall"
    }

    fn description(&self) -> &str {
        "Inspect large tool outputs that were spilled to disk (>16KB). Omit `id` to list recent spills, or pass `id` with `query` or `start_line`/`end_line`."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "string",
                    "description": "Spill ID returned in a spill notice (e.g., sp_0001_a1b2c3). Omit to list recent spills."
                },
                "query": {
                    "type": "string",
                    "description": "Case-insensitive substring filter to search within the spilled output."
                },
                "start_line": {
                    "type": "integer",
                    "description": "1-based start line to inspect."
                },
                "end_line": {
                    "type": "integer",
                    "description": "1-based inclusive end line to inspect."
                },
                "max_lines": {
                    "type": "integer",
                    "description": "Maximum lines to return (default 120, max 500)."
                }
            }
        })
    }

    fn execution_class(&self, _input: &Value) -> ToolExecutionClass {
        ToolExecutionClass::ReadOnly
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let Some(id) = id else {
            let spills = spill::list_spills(&ctx.session_id);
            if spills.is_empty() {
                return Ok(ToolOutput::new(
                    "No spilled tool outputs recorded for this session.".to_string(),
                ));
            }
            let lines: Vec<String> = spills
                .into_iter()
                .map(|(sid, bytes, line_count)| {
                    format!(
                        "- {sid} ({line_count} lines, {:.1} KB)",
                        bytes as f64 / 1024.0
                    )
                })
                .collect();
            return Ok(ToolOutput::new(format!(
                "Session spilled outputs:\n{}",
                lines.join("\n")
            )));
        };

        let query = input.get("query").and_then(Value::as_str);
        let start_line = input
            .get("start_line")
            .and_then(Value::as_u64)
            .map(|n| n as usize);
        let end_line = input
            .get("end_line")
            .and_then(Value::as_u64)
            .map(|n| n as usize);
        let max_lines = input
            .get("max_lines")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(120);

        let result =
            spill::recall_spill(&ctx.session_id, id, query, start_line, end_line, max_lines)?;
        Ok(ToolOutput::new(result).with_title(format!("recall:{id}")))
    }
}
