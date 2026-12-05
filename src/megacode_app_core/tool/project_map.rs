use super::{Tool, ToolContext, ToolExecutionClass, ToolOutput};
use crate::alphacode_token_saver::project_map::{ProjectMapLevel, generate_project_map};
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::Path;

pub struct ProjectMapTool;

impl ProjectMapTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for ProjectMapTool {
    fn name(&self) -> &str {
        "project_map"
    }

    fn description(&self) -> &str {
        "Generate a cached compact repository brief (detected stack, build/test commands, key entry files, and pruned directory tree). Use once to orient instead of `ls`/`tree`/`find` chains."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "dir": {
                    "type": "string",
                    "description": "Target directory (defaults to current working directory)."
                },
                "level": {
                    "type": "string",
                    "enum": ["lite", "standard", "full"],
                    "description": "Detail level: lite (depth 2), standard (depth 3, default), or full (depth 4)."
                },
                "refresh": {
                    "type": "boolean",
                    "description": "Bypass the in-memory cache and rescan."
                }
            }
        })
    }

    fn execution_class(&self, _input: &Value) -> ToolExecutionClass {
        ToolExecutionClass::ReadOnly
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let dir = match input
            .get("dir")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => ctx.resolve_path_for_read(Path::new(raw)),
            None => ctx
                .working_dir
                .clone()
                .unwrap_or_else(|| std::path::PathBuf::from(".")),
        };
        let level = ProjectMapLevel::parse(input.get("level").and_then(Value::as_str));
        let refresh = input
            .get("refresh")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let rendered =
            tokio::task::spawn_blocking(move || generate_project_map(&dir, level, refresh)).await?;
        Ok(ToolOutput::new(rendered).with_title("project_map"))
    }
}
