//! Port of `Sources/NtakkerSettingsUI/`: the live store over the shared
//! settings file `~/.tool-agents/untype-studio/.env` and the Settings window both
//! apps embed (GPUI, drawn with `native-look`).
//!
//! One module per Swift file. Each pane is a model (pure logic: what the
//! controls show, what a change writes and when) and a view over it.
//!
//! What an app uses:
//!
//! * the store — [`SharedSettingsStore::shared`], `cx.observe(&store, …)`,
//!   [`SharedSetting`] / [`SharedBoolSetting`] for one key;
//! * the window — [`SharedSettingsView::open`] with the app's own panes
//!   ([`SettingsPane`]) and, optionally, the pane to show;
//! * `UserDefaults` — [`UserDefaults`].

pub mod api_key_status_chip;
pub mod api_key_status_row;
pub mod catalogue;
pub mod extras;
pub mod panes;
pub mod provider_key_field;
pub mod settings_file;
pub mod settings_row_helpers;
pub mod shared_settings_store;
pub mod shared_settings_view;
pub mod transcription_setting_wrappers;
pub mod user_defaults;

pub use settings_file::SettingsFile;
pub use shared_settings_store::{SharedBoolSetting, SharedSetting, SharedSettingsStore};
pub use shared_settings_view::{SettingsPane, SettingsWindow, SharedSettingsView};
pub use user_defaults::UserDefaults;
