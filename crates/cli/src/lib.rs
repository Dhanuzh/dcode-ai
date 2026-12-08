// `#[async_trait]` puts `#[must_use]` on futures that are already must-use;
// clippy 1.99+ reports that as `double_must_use`.
#![allow(clippy::double_must_use)]
pub mod activity;
pub mod approval_prompts;
pub mod board_work;
pub mod bugreport;
pub mod chat_image;
pub mod checkpoints;
pub mod diagram;
pub mod feedback;
pub mod ffmpeg_setup;
pub mod file_mentions;
pub mod handoff;
pub mod herdr;
pub mod host;
pub mod image_attach;
pub mod invite;
pub mod ipc_pending;
pub mod jira_sync;
pub mod loop_task;
pub mod oauth_login;
#[cfg(feature = "p2p")]
pub mod p2p;
/// Built without the `p2p` feature: the same functions, all saying so.
#[cfg(not(feature = "p2p"))]
#[path = "p2p_off.rs"]
pub mod p2p;
pub mod people;
pub mod prompt;
pub mod recap;
pub mod relay;
pub mod replay;
pub mod schedule;
pub mod share;
pub mod shell_hook;
pub mod signin;
pub mod slack;
pub mod slash_commands;
pub mod stream;
pub mod tailscale;
pub mod teams;
pub mod tool_ui;
pub mod tui;
pub mod update_check;
pub mod voice;
pub mod watch;
