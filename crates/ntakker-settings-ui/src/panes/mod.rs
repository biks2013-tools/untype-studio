//! The panes of `Sources/NtakkerSettingsUI/Panes/`, one module per Swift
//! file, plus what they share here: [`scroll_pane`] (the pane as data) and
//! [`scroll_pane_view`] (its GPUI view). Swift's WhisperKit and Parakeet panes
//! were removed on 2026-12-30: the studio does not use those models any more.

pub mod asking_settings_view;
pub mod azure_batch_settings_view;
pub mod azure_realtime_settings_view;
pub mod eleven_labs_settings_view;
pub mod gemini_settings_view;
pub mod scroll_pane;
pub mod shared_core_panes;
pub mod soniox_settings_view;
pub mod scroll_pane_view;
