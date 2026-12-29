//! Widgets `native-look` does not have yet.

use gpui::{
    App, Entity, FontWeight, IntoElement, ParentElement, Pixels, ScrollHandle, SharedString, Styled, Window, div,
    prelude::*, px,
};
use gpui_component::scroll::Scrollbar;
use native_look::prelude::*;

/// The width of `content` on one line in the system font.
pub fn text_width(content: &str, size: f32, weight: FontWeight, window: &Window) -> Pixels {
    if content.is_empty() {
        return px(0.);
    }
    let style = gpui::TextStyle {
        font_family: native_look::typography::SYSTEM_FAMILY.into(),
        font_size: px(size).into(),
        font_weight: weight,
        ..window.text_style()
    };
    let run = style.to_run(content.len());
    window.text_system().shape_line(SharedString::from(content.to_string()), px(size), &[run], None).width
}

/// `content` cut at the tail with "…" so that it fits `max_width` on one
/// line (`lineLimit(1)` with tail truncation, for places that take a plain
/// string, like a sidebar section header).
pub fn truncated_tail(content: &str, size: f32, weight: FontWeight, max_width: Pixels, window: &Window) -> String {
    if text_width(content, size, weight, window) <= max_width {
        return content.to_string();
    }
    let characters: Vec<char> = content.chars().collect();
    for keep in (1..characters.len()).rev() {
        let candidate: String = characters[..keep].iter().collect::<String>().trim_end().to_string() + "…";
        if text_width(&candidate, size, weight, window) <= max_width {
            return candidate;
        }
    }
    "…".to_string()
}

/// A `TextField` with a title in a grouped `Form`: no bezel, and its text
/// ends at the trailing edge of the space the title leaves. GPUI's input
/// has no trailing alignment, so the field is given the width of its text
/// and pushed to the trailing edge; while empty it takes the whole space.
pub fn trailing_field(state: &Entity<InputState>, window: &Window, cx: &App) -> impl IntoElement + use<> {
    let value = state.read(cx).value();
    let field = TextField::new(state).style(TextFieldStyle::Plain);
    if value.is_empty() {
        return div().flex_1().min_w_0().child(field);
    }
    // The input's own side padding and room for the caret after the text.
    let width = text_width(&value, 13., FontWeight::NORMAL, window) + px(20.);
    div().flex_1().min_w_0().flex().justify_end().child(div().flex_none().w(width).max_w_full().child(field))
}

/// `ScrollView { content }` filling its place, with the overlay scroller.
pub fn scroll_view(id: &'static str, handle: &ScrollHandle, content: impl IntoElement) -> gpui::Div {
    div()
        .relative()
        .size_full()
        .child(div().id(id).track_scroll(handle).overflow_y_scroll().size_full().child(content))
        .child(Scrollbar::vertical(handle))
}

/// Selectable text (`.textSelection(.enabled)`) in a given font and colour.
/// native-look's `text(..).selectable(id)` draws through gpui-component's
/// `Label`, which sets its own colour and line height; here both are given.
pub fn selectable_text(id: &'static str, content: impl Into<SharedString>, font: Font, fg: Fg, cx: &App) -> gpui::Stateful<gpui::Div> {
    font.apply(div().id(id).min_w_0()).child(
        gpui_component::label::Label::new(content.into())
            .selectable(true)
            .text_color(fg.resolve(cx))
            .line_height(font.line_height()),
    )
}

/// A menu `Picker` in a grouped `Form`.
pub fn form_menu_picker(
    id: impl Into<gpui::ElementId>,
    options: Vec<SharedString>,
    selected: Option<usize>,
    on_change: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Picker {
    let picker = Picker::new(id, options, selected.unwrap_or(0)).style(PickerStyle::Row).on_change(on_change);
    if selected.is_none() { picker.no_selection() } else { picker }
}
