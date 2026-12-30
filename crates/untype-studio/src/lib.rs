//! Port of untype studio's app target (`Sources/untype-studio`): the app
//! and its command line. One module per Swift file, in the Swift folders.
//!
//! The shell and the library side — `studio_command_line`,
//! `untype_studio_app`, `model::{library_store, studio_appearance,
//! studio_update_model}`, `views::{content_view, library_sidebar,
//! markdown_text, truncation_tooltip}`.
//!
//! The models and commands of the open recording —
//! `model::{recording_workspace, player_controller, minutes_jobs_model,
//! studio_environment, main_signal}`, `join_command`,
//! `clean_echo_command` — and its views: `views::{recording_detail_view,
//! transcript_pane, inspector_pane, join_view}`.
//!
//! `cli`: the commands the Swift app does not have.

pub mod clean_echo_command;
pub mod cli;
pub mod foundation_bridge;
pub mod join_command;
pub mod model;
pub mod studio_command_line;
pub mod untype_studio_app;
pub mod views;
pub mod widgets;
