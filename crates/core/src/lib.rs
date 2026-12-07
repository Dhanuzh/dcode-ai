// `#[async_trait]` puts `#[must_use]` on futures that are already must-use;
// clippy 1.99+ reports that as `double_must_use`.
#![allow(clippy::double_must_use)]
pub mod agent;
pub mod agent_defs;
pub mod approval;
pub mod apps;
pub mod browser;
pub mod code_intel;
pub mod code_map;
pub mod command_safety;
pub mod cost;
pub mod dsurf_link;
pub mod harness;
pub mod hooks;
pub mod http;
pub mod image_shrink;
pub mod mcp_oauth;
pub mod nested_instructions;
pub mod plugin_installer;
pub mod provider;
pub mod repetition;
pub mod routing;
pub mod skill_installer;
pub mod skills;
pub mod tools;
pub mod undo;
pub mod video;
