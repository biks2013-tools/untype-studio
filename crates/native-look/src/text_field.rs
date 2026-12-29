//! `TextField`, `SecureField` and the `.searchable` field.
//!
//! Text editing is gpui-component's input engine (`InputState` /
//! `TextareaState`): selection, IME, undo, clipboard and the native context
//! menu come from it. The frame and the ring of the keys are `gpui-lib`'s.
//!
//! State handling: create the state once, keep the entity in your view, and
//! subscribe for changes.
//!
//! ```ignore
//! let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name").default_value("Weekly sync"));
//! cx.subscribe_in(&name, window, |this, state, event: &InputEvent, window, cx| match event {
//!     InputEvent::Change => this.name_changed(state.read(cx).value(), cx),
//!     InputEvent::PressEnter { .. } => this.submit(window, cx),       // .onSubmit
//!     _ => {}
//! }).detach();
//! // render:
//! TextField::new(&self.name)                       // .textFieldStyle(.roundedBorder)
//! TextField::new(&self.key).style(TextFieldStyle::Plain)
//! // SecureField: InputState::new(window, cx).masked(true)
//! // axis: .vertical, lineLimit(1...4): TextareaState::new(window, cx).auto_grow(1, 4) with TextArea::new(&state)
//! // focus: state.update(cx, |s, cx| s.focus(window, cx));  set text: s.set_value("…", window, cx)
//! ```

use gpui::{App, Entity, Focusable, IntoElement, RenderOnce, Styled, Window, div, prelude::*, px};
pub use gpui_component::input::{InputEvent, InputState, TextareaState};
use gpui_component::input::{Input, Textarea};
use gpui_component::{Sizable, Size};

/// gpui-component draws input text at 0.875 of its size value; this size
/// gives text of exactly `font_size` points (13 for the regular control size,
/// as SwiftUI) with 8 pt side padding.
fn input_size(font_size: f32) -> Size {
    Size::Size(px(font_size / 0.875))
}

use gpui_lib::controls;

use crate::controls::ControlSize;
use crate::theme::ink;
use crate::typography::{Fg, Font, NativeStyled};

/// `textFieldStyle(_:)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextFieldStyle {
    /// `.roundedBorder`.
    #[default]
    RoundedBorder,
    /// `.plain`: no bezel, no focus ring.
    Plain,
}

/// SwiftUI `TextField` / `SecureField` (single line). Fills the width it is given.
#[derive(IntoElement)]
pub struct TextField {
    state: Entity<InputState>,
    style: TextFieldStyle,
    size: ControlSize,
    disabled: bool,
    font: Option<Font>,
}

impl TextField {
    pub fn new(state: &Entity<InputState>) -> Self {
        TextField { state: state.clone(), style: TextFieldStyle::RoundedBorder, size: ControlSize::Regular, disabled: false, font: None }
    }
    pub fn style(mut self, style: TextFieldStyle) -> Self {
        self.style = style;
        self
    }
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn font(mut self, font: impl Into<Font>) -> Self {
        self.font = Some(font.into());
        self
    }
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let font = self.font.unwrap_or(Font::system(self.size.font_size(), gpui::FontWeight::NORMAL));
        let focused = self.state.focus_handle(cx).is_focused(window);
        let input = Input::new(&self.state).appearance(false).bordered(false).disabled(self.disabled).with_size(input_size(font.size));
        match self.style {
            TextFieldStyle::Plain => font.apply(div().w_full()).fg(Fg::Primary, cx).child(input).into_any_element(),
            // 26 pt with its border, which `field_frame` draws a point outside.
            TextFieldStyle::RoundedBorder => {
                let frame = font
                    .apply(controls::field_frame(focused && window.is_window_active(), &ink(window, cx)))
                    .w_full()
                    .fg(if self.disabled { Fg::Tertiary } else { Fg::Primary }, cx)
                    .child(div().w_full().ml(px(-3.)).child(input));
                div().w_full().min_w_0().p(px(1.)).child(frame).into_any_element()
            }
        }
    }
}

/// `TextField(axis: .vertical)` with `.lineLimit(min...max)`: grows with its
/// text between the row limits given to `TextareaState::auto_grow`.
#[derive(IntoElement)]
pub struct TextArea {
    state: Entity<TextareaState>,
    disabled: bool,
}

impl TextArea {
    pub fn new(state: &Entity<TextareaState>) -> Self {
        TextArea { state: state.clone(), disabled: false }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for TextArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focused = self.state.focus_handle(cx).is_focused(window);
        let frame = Font::BODY
            .apply(controls::area_frame(focused && window.is_window_active(), &ink(window, cx)))
            .w_full()
            .min_h(px(24.))
            .fg(Fg::Primary, cx)
            .child(div().mx(px(-3.)).py(px(1.)).child(Textarea::new(&self.state).appearance(false).bordered(false).disabled(self.disabled).with_size(input_size(13.))));
        div().w_full().min_w_0().p(px(1.)).child(frame)
    }
}

/// The `.searchable` field of a sidebar: a capsule with a magnifying glass
/// and, while there are words, the button that clears them. The prompt is
/// the state's placeholder.
#[derive(IntoElement)]
pub struct SearchField {
    state: Entity<InputState>,
}

impl SearchField {
    pub fn new(state: &Entity<InputState>) -> Self {
        SearchField { state: state.clone() }
    }
}

impl RenderOnce for SearchField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ink = ink(window, cx);
        let focused = self.state.focus_handle(cx).is_focused(window) && window.is_window_active();
        let words = !self.state.read(cx).value().is_empty();
        let state = self.state.clone();
        Font::BODY
            .apply(controls::capsule_search_frame(focused, &ink))
            .child(div().flex_1().min_w_0().ml(px(-8.)).child(Input::new(&self.state).appearance(false).bordered(false).with_size(input_size(13.))))
            .when(words, |frame| {
                frame.child(controls::clear_button("clear-search", &ink).on_click(move |event, window, cx| {
                    if !event.standard_click() {
                        return;
                    }
                    state.update(cx, |state, cx| {
                        state.set_value("", window, cx);
                        cx.emit(InputEvent::Change);
                        cx.notify();
                    })
                }))
            })
    }
}
