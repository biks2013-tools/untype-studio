//! The window's toolbar (`gpui_lib::toolbar`, the system's own `NSToolbar`)
//! and the two pieces a `NavigationSplitView` puts beside it, drawn in the
//! content columns: the title and the sidebar toggle.

use gpui::{App, ParentElement, SharedString, Styled, Window, div, prelude::*, px};
pub use gpui_lib::toolbar::{TOOLBAR_HEIGHT, ToolbarItem, install_toolbar};

use crate::overlay::Help;
use crate::symbols::sf_symbol;
use crate::theme::NativeTheme;
use crate::typography::{Font, NativeStyled};

/// The window title as a unified toolbar shows it at the leading edge of the
/// detail column: place it in a `TOOLBAR_HEIGHT` tall row at the top.
pub fn toolbar_title(title: impl Into<SharedString>, window: &Window, cx: &App) -> gpui::Div {
    let theme = NativeTheme::global(cx);
    // Measured in the key window: black at 62 % (light), white at 92 % (dark).
    let color = match (window.is_window_active(), theme.dark) {
        (true, false) => gpui::black().opacity(0.62),
        (true, true) => gpui::white().opacity(0.92),
        (false, _) => theme.tertiary_label,
    };
    div()
        .h(px(TOOLBAR_HEIGHT))
        .flex()
        .items_center()
        .pl(px(20.))
        .native_font(Font::system(15., gpui::FontWeight::BOLD))
        .text_color(color)
        .child(title.into())
}

/// The sidebar toggle of a `NavigationSplitView`: a round glass button with
/// the `sidebar.left` symbol, at the top trailing corner of the sidebar.
pub fn sidebar_toggle(
    id: impl Into<gpui::ElementId>,
    cx: &App,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let theme = NativeTheme::global(cx);
    let fill: gpui::Hsla = if theme.dark { gpui::rgba(0xffffff2b).into() } else { gpui::rgba(0xffffff4d).into() };
    div()
        .id(id.into())
        .relative()
        .size(px(36.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme.label)
        .child(crate::layout::glass_background(fill, px(18.), cx))
        .child(sf_symbol("sidebar.left").font(Font::system(15., gpui::FontWeight::MEDIUM)))
        .on_click(move |event, window, cx| {
            // (GPUI reports a click of any mouse button.)
            if event.standard_click() {
                on_click(event, window, cx)
            }
        })
        .help("Hide or show the sidebar")
}
