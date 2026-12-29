//! `TextField(…).textFieldStyle(.roundedBorder)` where the views place it
//! themselves: `native_look`'s fields, 26 pt high with their border.

use gpui::{App, Entity, ParentElement, Styled, Window, div, px};
use native_look::prelude::*;

/// A single-line field, 26 pt high, filling the width it is given.
pub fn rounded_field(state: &Entity<InputState>, _: &Window, _: &App) -> gpui::Div {
    div().w_full().h(px(26.)).flex().child(TextField::new(state))
}

/// `TextField(…, axis: .vertical).textFieldStyle(.roundedBorder)`: grows
/// with its text between the row limits of the state's `auto_grow`.
pub fn rounded_text_area(state: &Entity<TextareaState>, _: &Window, _: &App) -> gpui::Div {
    div().w_full().min_h(px(26.)).child(TextArea::new(state))
}
