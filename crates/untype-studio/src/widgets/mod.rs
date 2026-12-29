//! Widgets the app needs that `native-look` does not have (see each file).

pub mod inspector_form;
pub mod rounded_field;
pub mod sidebar_look;
pub mod swiftui_text;

// General pieces that live in the shared library.
pub use gpui_lib::{borderless, legacy_scroller, scroll_area};
