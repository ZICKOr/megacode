//! Structured interactive `question` tool for clarifying decisions and options.

use super::{StdinInputRequest, Tool, ToolContext, ToolOutput};
use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub struct QuestionTool;

impl QuestionTool {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct QuestionOption {
    label: String,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct QuestionInput {
    question: String,
    #[serde(default)]
    options: Vec<QuestionOption>,
    #[serde(default)]
    multi_select: bool,
}

#[async_trait]
impl Tool for QuestionTool {
    fn name(&self) -> &str {
        "question"
    }

    fn description(&self) -> &str {
        "Ask the user a structured multiple-choice or confirmation question when a material decision requires user input."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["question"],
            "properties": {
                "intent": super::intent_schema_property(),
                "question": {
                    "type": "string",
                    "description": "Clear question to show the user."
                },
                "options": {
                    "type": "array",
                    "description": "Optional selectable choices for the user.",
                    "items": {
                        "type": "object",
                        "required": ["label"],
                        "properties": {
                            "label": { "type": "string" },
                            "description": { "type": "string" }
                        }
                    }
                },
                "multi_select": {
                    "type": "boolean",
                    "description": "Whether the user may pick multiple options."
                }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let params: QuestionInput = QuestionInput::deserialize(&input).map_err(|error| {
            anyhow::anyhow!(
                "question: {error}. {}",
                super::describe_received_arguments(&input)
            )
        })?;

        let question_text = params.question.trim();
        anyhow::ensure!(!question_text.is_empty(), "question must not be empty");

        let mut prompt_lines = vec![question_text.to_string()];
        for (idx, opt) in params.options.iter().enumerate() {
            if let Some(desc) = opt.description.as_deref().filter(|d| !d.trim().is_empty()) {
                prompt_lines.push(format!("{}. {} — {}", idx + 1, opt.label, desc.trim()));
            } else {
                prompt_lines.push(format!("{}. {}", idx + 1, opt.label));
            }
        }

        if let Some(tx) = ctx.stdin_request_tx.as_ref() {
            let (resp_tx, resp_rx) = tokio::sync::oneshot::channel();
            let req = StdinInputRequest {
                request_id: uuid::Uuid::new_v4().to_string(),
                prompt: prompt_lines.join("\n"),
                is_password: false,
                response_tx: resp_tx,
            };
            if tx.send(req).is_ok()
                && let Ok(Ok(answer)) =
                    tokio::time::timeout(std::time::Duration::from_secs(300), resp_rx).await
            {
                let trimmed = answer.trim().to_string();
                let resolved = if let Ok(num) = trimmed.parse::<usize>()
                    && num >= 1
                    && let Some(opt) = params.options.get(num - 1)
                {
                    opt.label.clone()
                } else {
                    trimmed
                };
                return Ok(ToolOutput::new(format!("User answered: {resolved}"))
                    .with_title("User decision".to_string()));
            }
        }

        let payload = json!({
            "question": question_text,
            "multi_select": params.multi_select,
            "options": params.options,
        });
        let formatted = format!(
            "[MEGACODE_QUESTION_JSON]{}[/MEGACODE_QUESTION_JSON]\n{}",
            payload,
            prompt_lines.join("\n")
        );
        Ok(ToolOutput::new(formatted).with_title("Question for user".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alphacode_tool_core::ToolExecutionMode;

    #[tokio::test]
    async fn question_tool_formats_structured_card_without_stdin() {
        let tool = QuestionTool::new();
        let ctx = ToolContext {
            session_id: "q_test".to_string(),
            message_id: "m1".to_string(),
            tool_call_id: "tc1".to_string(),
            working_dir: None,
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: ToolExecutionMode::AgentTurn,
        };
        let out = tool
            .execute(
                json!({
                    "question": "Pick database?",
                    "options": [{"label": "SQLite"}, {"label": "Postgres"}]
                }),
                ctx,
            )
            .await
            .expect("question output");
        assert!(out.output.contains("[MEGACODE_QUESTION_JSON]"));
        assert!(out.output.contains("SQLite"));
        assert!(out.output.contains("Postgres"));
    }
}
