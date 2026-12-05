#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(
    unknown_lints,
    clippy::collapsible_match,
    clippy::manual_checked_ops,
    clippy::unnecessary_sort_by,
    clippy::useless_conversion
)]
// The `swarm` tool's `json!` parameter schema is large; the default macro
// recursion limit (128) is exceeded once more properties are added.
#![recursion_limit = "256"]

//! Root `megacode` crate: the entrypoint + cli layer on top of the merged
//! crate stack (`megacode_base` -> `megacode_app_core` -> `megacode_tui`).
//!
//! All former workspace crates are merged into this single crate. The three
//! presentation layers (base, app-core, tui) are preserved as nested modules
//! with re-exports so `crate::<module>` paths resolve unchanged.

// Leaf modules (using `megacode_*` directory/file names)
pub mod megacode_agent_runtime;
pub mod megacode_ambient_types;
pub mod megacode_artifact;
pub mod megacode_auth_types;
#[cfg(feature = "azure-auth")]
pub mod megacode_azure_auth;
pub mod megacode_background_types;
pub mod megacode_batch_types;
// Canonical product identity.
pub mod megacode_brand;
pub mod megacode_build_meta;
pub mod megacode_build_support;
pub mod megacode_command_risk;
pub mod megacode_compaction_core;
pub mod megacode_config_types;
pub mod megacode_core;
pub mod megacode_decision_core;
#[cfg(feature = "embeddings")]
pub mod megacode_embedding;
pub mod megacode_fuzzy;
pub mod megacode_gateway_types;
pub mod megacode_github_star;
pub mod megacode_harness_api;
#[cfg(unix)]
pub mod megacode_harness_api_server;
pub mod megacode_import_core;
pub mod megacode_logging;
pub mod megacode_memory_types;
pub mod megacode_message_types;
pub mod megacode_muse;
pub mod megacode_notify_email;
pub mod megacode_overnight_core;
#[cfg(feature = "pdf")]
pub mod megacode_pdf;
pub mod megacode_plan;
pub mod megacode_productivity_core;
pub mod megacode_protocol;
pub mod megacode_provider_anthropic;
pub mod megacode_provider_anthropic_runtime;
pub mod megacode_provider_antigravity;
pub mod megacode_provider_antigravity_runtime;
pub mod megacode_provider_bedrock;
pub mod megacode_provider_claude_cli_runtime;
pub mod megacode_provider_copilot;
pub mod megacode_provider_copilot_runtime;
pub mod megacode_provider_core;
pub mod megacode_provider_cursor_runtime;
pub mod megacode_provider_doctor;
pub mod megacode_provider_env;
pub mod megacode_provider_gemini;
pub mod megacode_provider_gemini_runtime;
pub mod megacode_provider_metadata;
pub mod megacode_provider_muse;
pub mod megacode_provider_openai;
pub mod megacode_provider_openai_runtime;
pub mod megacode_provider_openrouter;
pub mod megacode_provider_openrouter_runtime;
pub mod megacode_render_core;
pub mod megacode_security_core;
pub mod megacode_selfdev_types;
pub mod megacode_session_types;
pub mod megacode_setup_hints;
pub mod megacode_side_panel_types;
pub mod megacode_storage;
pub mod megacode_swarm_core;
pub mod megacode_task_types;
pub mod megacode_telemetry_core;
pub mod megacode_terminal_image;
pub mod megacode_terminal_launch;
pub mod megacode_token_saver;
pub mod megacode_tool_core;
pub mod megacode_tool_types;
pub mod megacode_update_core;
pub mod megacode_usage_types;

// Foundation layer
pub mod megacode_base;
pub use megacode_base::*;

// Application core layer (re-exports megacode_base)
pub mod megacode_app_core;
pub use megacode_app_core::setup_hints;
pub use megacode_app_core::*;

// Presentation layer (re-exports megacode_app_core)
pub mod megacode_tui;
pub use megacode_tui::*;

// Re-export sub-module public items at crate root for internal crate:: paths
pub use megacode_command_risk::{RiskAssessment, RiskLevel};
pub use megacode_harness_api::{API_VERSION_MAJOR, ApiEvent, ApiRequest, ClientFrame, ServerFrame};
pub use megacode_memory_types::{MemoryEntry, MemoryStore};
pub use megacode_plan::{NodeMeta, PlanItem, VersionedPlan, summarize_plan_graph};
pub use megacode_provider_core::ModelRoute;
pub use megacode_provider_core::ResolvedCredential;
pub use megacode_provider_openrouter::{PinSource, ProviderPin};
pub use megacode_tui_account_picker::{
    AccountPickerCommand, AccountPickerItem, AccountPickerSummary, AccountProviderKind,
};
pub use megacode_tui_markdown::{
    bold_color, code_bg, code_fg, heading_color, heading_h1_color, heading_h2_color,
    heading_h3_color, html_fg, link_fg, math_fg, math_inline_fg, md_dim_color, text_color,
};
pub use megacode_tui_mermaid::DiagramInfo;
pub use megacode_tui_messages::{DisplayMessage, WrappedLineMap};
pub use megacode_tui_render::memory_tiles;
pub use megacode_tui_render::swarm_tiles;
pub use megacode_tui_style::color;
pub use megacode_tui_style::harmony;
pub use megacode_tui_style::palette;
pub use megacode_tui_workspace::{color_support, workspace_map};

// TUI sub-modules (presentation layer leaves)
pub mod megacode_tui_account_picker;
pub mod megacode_tui_anim;
pub mod megacode_tui_core;
pub mod megacode_tui_markdown;
pub mod megacode_tui_mermaid;
pub mod megacode_tui_messages;
pub mod megacode_tui_permissions;
pub mod megacode_tui_render;
pub mod megacode_tui_session_picker;
pub mod megacode_tui_style;
pub mod megacode_tui_tool_display;
pub mod megacode_tui_usage_overlay;
pub mod megacode_tui_visual_debug;
pub mod megacode_tui_workspace;

// Backwards-compatible internal path aliases so existing `crate::alphacode_*`
// references, macros, and serde paths continue resolving without churn.
pub use megacode_agent_runtime as alphacode_agent_runtime;
pub use megacode_ambient_types as alphacode_ambient_types;
pub use megacode_app_core as alphacode_app_core;
pub use megacode_artifact as alphacode_artifact;
pub use megacode_auth_types as alphacode_auth_types;
#[cfg(feature = "azure-auth")]
pub use megacode_azure_auth as alphacode_azure_auth;
pub use megacode_background_types as alphacode_background_types;
pub use megacode_base as alphacode_base;
pub use megacode_batch_types as alphacode_batch_types;
pub use megacode_brand as alphacode_brand;
pub use megacode_build_meta as alphacode_build_meta;
pub use megacode_build_support as alphacode_build_support;
pub use megacode_command_risk as alphacode_command_risk;
pub use megacode_compaction_core as alphacode_compaction_core;
pub use megacode_config_types as alphacode_config_types;
pub use megacode_core as alphacode_core;
pub use megacode_decision_core as alphacode_decision_core;
#[cfg(feature = "embeddings")]
pub use megacode_embedding as alphacode_embedding;
pub use megacode_fuzzy as alphacode_fuzzy;
pub use megacode_gateway_types as alphacode_gateway_types;
pub use megacode_github_star as alphacode_github_star;
pub use megacode_harness_api as alphacode_harness_api;
#[cfg(unix)]
pub use megacode_harness_api_server as alphacode_harness_api_server;
pub use megacode_import_core as alphacode_import_core;
pub use megacode_logging as alphacode_logging;
pub use megacode_memory_types as alphacode_memory_types;
pub use megacode_message_types as alphacode_message_types;
pub use megacode_muse as alphacode_muse;
pub use megacode_notify_email as alphacode_notify_email;
pub use megacode_overnight_core as alphacode_overnight_core;
#[cfg(feature = "pdf")]
pub use megacode_pdf as alphacode_pdf;
pub use megacode_plan as alphacode_plan;
pub use megacode_productivity_core as alphacode_productivity_core;
pub use megacode_protocol as alphacode_protocol;
pub use megacode_provider_anthropic as alphacode_provider_anthropic;
pub use megacode_provider_anthropic_runtime as alphacode_provider_anthropic_runtime;
pub use megacode_provider_antigravity as alphacode_provider_antigravity;
pub use megacode_provider_antigravity_runtime as alphacode_provider_antigravity_runtime;
pub use megacode_provider_bedrock as alphacode_provider_bedrock;
pub use megacode_provider_claude_cli_runtime as alphacode_provider_claude_cli_runtime;
pub use megacode_provider_copilot as alphacode_provider_copilot;
pub use megacode_provider_copilot_runtime as alphacode_provider_copilot_runtime;
pub use megacode_provider_core as alphacode_provider_core;
pub use megacode_provider_cursor_runtime as alphacode_provider_cursor_runtime;
pub use megacode_provider_doctor as alphacode_provider_doctor;
pub use megacode_provider_env as alphacode_provider_env;
pub use megacode_provider_gemini as alphacode_provider_gemini;
pub use megacode_provider_gemini_runtime as alphacode_provider_gemini_runtime;
pub use megacode_provider_metadata as alphacode_provider_metadata;
pub use megacode_provider_muse as alphacode_provider_muse;
pub use megacode_provider_openai as alphacode_provider_openai;
pub use megacode_provider_openai_runtime as alphacode_provider_openai_runtime;
pub use megacode_provider_openrouter as alphacode_provider_openrouter;
pub use megacode_provider_openrouter_runtime as alphacode_provider_openrouter_runtime;
pub use megacode_render_core as alphacode_render_core;
pub use megacode_security_core as alphacode_security_core;
pub use megacode_selfdev_types as alphacode_selfdev_types;
pub use megacode_session_types as alphacode_session_types;
pub use megacode_setup_hints as alphacode_setup_hints;
pub use megacode_side_panel_types as alphacode_side_panel_types;
pub use megacode_storage as alphacode_storage;
pub use megacode_swarm_core as alphacode_swarm_core;
pub use megacode_task_types as alphacode_task_types;
pub use megacode_telemetry_core as alphacode_telemetry_core;
pub use megacode_terminal_image as alphacode_terminal_image;
pub use megacode_terminal_launch as alphacode_terminal_launch;
pub use megacode_token_saver as alphacode_token_saver;
pub use megacode_tool_core as alphacode_tool_core;
pub use megacode_tool_types as alphacode_tool_types;
pub use megacode_tui as alphacode_tui;
pub use megacode_tui_account_picker as alphacode_tui_account_picker;
pub use megacode_tui_anim as alphacode_tui_anim;
pub use megacode_tui_core as alphacode_tui_core;
pub use megacode_tui_markdown as alphacode_tui_markdown;
pub use megacode_tui_mermaid as alphacode_tui_mermaid;
pub use megacode_tui_messages as alphacode_tui_messages;
pub use megacode_tui_permissions as alphacode_tui_permissions;
pub use megacode_tui_render as alphacode_tui_render;
pub use megacode_tui_session_picker as alphacode_tui_session_picker;
pub use megacode_tui_style as alphacode_tui_style;
pub use megacode_tui_tool_display as alphacode_tui_tool_display;
pub use megacode_tui_usage_overlay as alphacode_tui_usage_overlay;
pub use megacode_tui_visual_debug as alphacode_tui_visual_debug;
pub use megacode_tui_workspace as alphacode_tui_workspace;
pub use megacode_update_core as alphacode_update_core;
pub use megacode_usage_types as alphacode_usage_types;

// CLI + entrypoint layer
pub mod cli;

use anyhow::Result;

pub async fn run() -> Result<()> {
    cli::startup::run().await
}
