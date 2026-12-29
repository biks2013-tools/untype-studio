//! The colours of the window's sidebar in its three states. The list itself
//! is `gpui_lib::source_list`.

use gpui::App;
use native_look::prelude::*;

/// The text colours of a sidebar list, measured on the Swift app's
/// sidebar (its material makes them differ from the label colours
/// elsewhere): row titles are plain black or white, the caption line and
/// the section headers lighter than `secondaryLabel` / `tertiaryLabel`.
pub struct SidebarText;

/// How the window's sidebar is drawn: as the Swift app draws it in the key
/// window, behind another window, and under a sheet (all three measured on
/// the Swift app, light and dark). `ContentView` sets it on every render.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarLook {
    #[default]
    Key,
    NotKey,
    UnderSheet,
}

impl gpui::Global for SidebarLook {}

impl SidebarLook {
    pub fn current(cx: &App) -> SidebarLook {
        cx.try_global::<SidebarLook>().copied().unwrap_or_default()
    }

    /// The sidebar's fill.
    pub fn background(self, cx: &App) -> gpui::Hsla {
        let theme = NativeTheme::global(cx);
        match (self, theme.dark) {
            (SidebarLook::Key, _) => theme.sidebar_background,
            (SidebarLook::NotKey, false) => gpui::rgb(0xf3f2f1).into(),
            (SidebarLook::NotKey, true) => gpui::rgb(0x2b2624).into(),
            (SidebarLook::UnderSheet, false) => gpui::rgb(0xf7f6f6).into(),
            (SidebarLook::UnderSheet, true) => gpui::rgb(0x272422).into(),
        }
    }
}

impl SidebarText {
    fn ink(cx: &App, light: f32, dark: f32) -> gpui::Hsla {
        if NativeTheme::global(cx).dark { gpui::white().opacity(dark) } else { gpui::black().opacity(light) }
    }
    /// A row's title.
    pub fn primary(cx: &App) -> gpui::Hsla {
        match SidebarLook::current(cx) {
            SidebarLook::Key => Self::ink(cx, 1.0, 1.0),
            SidebarLook::NotKey => Self::ink(cx, 0.43, 0.36),
            SidebarLook::UnderSheet => Self::ink(cx, 0.20, 0.18),
        }
    }
    /// A row's caption line (`.foregroundStyle(.secondary)` in a row).
    pub fn secondary(cx: &App) -> gpui::Hsla {
        match SidebarLook::current(cx) {
            SidebarLook::UnderSheet => Self::ink(cx, 0.20, 0.18),
            _ => Self::ink(cx, 0.43, 0.36),
        }
    }
    /// A section header.
    pub fn header(cx: &App) -> gpui::Hsla {
        match SidebarLook::current(cx) {
            SidebarLook::UnderSheet => Self::ink(cx, 0.16, 0.12),
            _ => Self::ink(cx, 0.32, 0.24),
        }
    }
}
