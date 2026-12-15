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

// CLI + entrypoint layer
pub mod cli;

use anyhow::Result;

pub async fn run() -> Result<()> {
    cli::startup::run().await
}
