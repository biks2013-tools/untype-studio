//! The macOS semantic colours, read from AppKit for the appearance in effect,
//! and the System / Light / Dark switch (`NSApp.appearance`).
//!
//! [`NativeTheme`] is a GPUI global. It is filled by [`init`], and refreshed
//! when the appearance or the accent colour changes (see [`NativeTheme::refresh`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{App, Global, Hsla, px};
use objc2::msg_send;
use objc2_foundation::NSString;

use crate::appkit::{self, color_to_hsla, named_color, ns_app, with_appearance};

/// SwiftUI's `StudioAppearance`: what `NSApp.appearance` is set to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Appearance {
    /// Follow the system setting (`NSApp.appearance = nil`).
    #[default]
    System,
    Light,
    Dark,
}

/// The semantic colours of the current appearance. Field names follow
/// `NSColor` (`labelColor` → `label`).
#[derive(Clone, Debug)]
pub struct NativeTheme {
    pub appearance: Appearance,
    /// Whether the colours below are the dark ones.
    pub dark: bool,
    /// `Color.primary` / `NSColor.labelColor`.
    pub label: Hsla,
    /// `Color.secondary` / `.secondary` foreground style.
    pub secondary_label: Hsla,
    /// `.tertiary`.
    pub tertiary_label: Hsla,
    /// `.quaternary`.
    pub quaternary_label: Hsla,
    pub quinary_label: Hsla,
    pub placeholder_text: Hsla,
    pub disabled_control_text: Hsla,
    pub link: Hsla,
    pub separator: Hsla,
    pub window_background: Hsla,
    pub control_background: Hsla,
    pub text_background: Hsla,
    pub under_page_background: Hsla,
    /// Selected row in a focused list of the key window.
    pub selected_content_background: Hsla,
    /// Selected row when the list is not focused or the window is not key.
    pub unemphasized_selected_content_background: Hsla,
    pub selected_text_background: Hsla,
    pub unemphasized_selected_text_background: Hsla,
    pub alternate_selected_control_text: Hsla,
    /// `Color.accentColor` / `NSColor.controlAccentColor`.
    pub accent: Hsla,
    pub keyboard_focus_indicator: Hsla,
    pub red: Hsla,
    pub orange: Hsla,
    pub yellow: Hsla,
    pub green: Hsla,
    pub mint: Hsla,
    pub teal: Hsla,
    pub cyan: Hsla,
    pub blue: Hsla,
    pub indigo: Hsla,
    pub purple: Hsla,
    pub pink: Hsla,
    pub brown: Hsla,
    pub gray: Hsla,
    /// `NSColor.systemFillColor` and its weaker steps.
    pub fill: Hsla,
    pub secondary_fill: Hsla,
    pub tertiary_fill: Hsla,
    pub quaternary_fill: Hsla,
    pub quinary_fill: Hsla,
    /// The opaque colour a sidebar shows over a plain desktop (the material
    /// itself is drawn by an `NSVisualEffectView`, see `shell`).
    pub sidebar_background: Hsla,
    /// Fill of a selected sidebar row while the list is not the key focus.
    pub sidebar_selection: Hsla,
    /// The fill of a grouped `Form` section and of a `GroupBox`.
    pub group_background: Hsla,
}

impl Global for NativeTheme {}

static COLORS_CHANGED: AtomicBool = AtomicBool::new(false);

impl NativeTheme {
    /// The current theme. Panics if [`init`] was not called.
    pub fn global(cx: &App) -> &NativeTheme {
        cx.global::<NativeTheme>()
    }

    fn read(appearance: Appearance) -> Self {
        let dark = appkit::app_is_dark();
        with_appearance(dark, || {
            let c = |name: &str| -> Hsla {
                named_color(name).map(|c| color_to_hsla(&c)).unwrap_or(gpui::transparent_black())
            };
            let label = c("labelColor");
            let quinary_fill = c("quinarySystemFillColor");
            let window_background = c("windowBackgroundColor");
            NativeTheme {
                appearance,
                dark,
                label,
                secondary_label: c("secondaryLabelColor"),
                tertiary_label: c("tertiaryLabelColor"),
                quaternary_label: c("quaternaryLabelColor"),
                quinary_label: c("quinaryLabelColor"),
                placeholder_text: c("placeholderTextColor"),
                disabled_control_text: c("disabledControlTextColor"),
                link: c("linkColor"),
                separator: c("separatorColor"),
                window_background,
                control_background: c("controlBackgroundColor"),
                text_background: c("textBackgroundColor"),
                under_page_background: c("underPageBackgroundColor"),
                selected_content_background: c("selectedContentBackgroundColor"),
                unemphasized_selected_content_background: c("unemphasizedSelectedContentBackgroundColor"),
                selected_text_background: c("selectedTextBackgroundColor"),
                unemphasized_selected_text_background: c("unemphasizedSelectedTextBackgroundColor"),
                alternate_selected_control_text: c("alternateSelectedControlTextColor"),
                accent: c("controlAccentColor"),
                keyboard_focus_indicator: c("keyboardFocusIndicatorColor"),
                red: c("systemRedColor"),
                orange: c("systemOrangeColor"),
                yellow: c("systemYellowColor"),
                green: c("systemGreenColor"),
                mint: c("systemMintColor"),
                teal: c("systemTealColor"),
                cyan: c("systemCyanColor"),
                blue: c("systemBlueColor"),
                indigo: c("systemIndigoColor"),
                purple: c("systemPurpleColor"),
                pink: c("systemPinkColor"),
                brown: c("systemBrownColor"),
                gray: c("systemGrayColor"),
                fill: c("systemFillColor"),
                secondary_fill: c("secondarySystemFillColor"),
                tertiary_fill: c("tertiarySystemFillColor"),
                quaternary_fill: c("quaternarySystemFillColor"),
                quinary_fill,
                // Measured from SwiftUI windows on macOS 27 (reference/shots).
                sidebar_selection: if dark { gpui::rgba(0xffffff23).into() } else { gpui::rgba(0x00000016).into() },
                // A tint over the window background, measured on a NavigationSplitView sidebar.
                sidebar_background: if dark { gpui::rgba(0xfffac806).into() } else { gpui::rgba(0x20100014).into() },
                group_background: gpui_lib::controls::ink_of(dark, true).clear().group,
            }
        })
    }

    /// Re-reads every colour from AppKit and repaints all windows. Called on
    /// appearance and accent changes; cheap enough to call freely.
    pub fn refresh(cx: &mut App) {
        let appearance = cx.try_global::<NativeTheme>().map(|t| t.appearance).unwrap_or_default();
        let theme = Self::read(appearance);
        sync_component_theme(&theme, cx);
        cx.set_global(theme);
        cx.refresh_windows();
    }

    /// `NSApp.appearance = nil | aqua | darkAqua`, for every window of the app,
    /// then refresh. This is what `StudioAppearance.apply()` does in Swift.
    pub fn set_appearance(appearance: Appearance, cx: &mut App) {
        let app = ns_app();
        match appearance {
            Appearance::System => app.setAppearance(None),
            Appearance::Light => app.setAppearance(Some(&appkit::named_appearance(false))),
            Appearance::Dark => app.setAppearance(Some(&appkit::named_appearance(true))),
        }
        if cx.has_global::<NativeTheme>() {
            cx.global_mut::<NativeTheme>().appearance = appearance;
        }
        Self::refresh(cx);
    }

    /// Selected-row fill: emphasized when the list has focus in the key window.
    pub fn selection_background(&self, emphasized: bool) -> Hsla {
        // The macOS 26/27 source list fills focused selected rows with the
        // accent colour (a little darker in light mode), not with
        // selectedContentBackgroundColor. Measured on the reference gallery.
        if !emphasized {
            self.sidebar_selection
        } else if self.dark {
            self.accent
        } else {
            let mut color = gpui::Rgba::from(self.accent);
            color.r *= 0.95;
            color.g *= 0.95;
            color.b *= 0.965;
            color.into()
        }
    }
}

/// The colours of the library's controls for this window: the appearance in
/// effect, and whether the window is the key one. Clear greys, because the
/// controls stand on the window's material, on group boxes and on the sidebar.
pub fn ink(window: &gpui::Window, cx: &App) -> gpui_lib::controls::Ink {
    gpui_lib::controls::ink_of(NativeTheme::global(cx).dark, window.is_window_active()).clear()
}

/// Installs the theme global, gpui-component's theme (restyled to the same
/// colours) and the watcher for appearance / accent changes.
pub fn init(cx: &mut App) {
    gpui_component::init(cx);
    let theme = NativeTheme::read(Appearance::System);
    sync_component_theme(&theme, cx);
    cx.set_global(theme);
    observe_system_colors();
    // The notification block cannot reach GPUI; a light poll carries the flag
    // over. It also catches a system dark/light switch when no window observes it.
    cx.spawn(async move |cx| {
        let mut was_dark = appkit::app_is_dark();
        loop {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let dark = appkit::app_is_dark();
            if COLORS_CHANGED.swap(false, Ordering::Relaxed) || dark != was_dark {
                was_dark = dark;
                cx.update(|cx| NativeTheme::refresh(cx));
            }
        }
    })
    .detach();
}

fn observe_system_colors() {
    let block = block2::RcBlock::new(|_note: std::ptr::NonNull<objc2::runtime::AnyObject>| {
        COLORS_CHANGED.store(true, Ordering::Relaxed);
    });
    unsafe {
        let center: *mut objc2::runtime::AnyObject = msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
        let name = NSString::from_str("NSSystemColorsDidChangeNotification");
        let nil: *const objc2::runtime::AnyObject = std::ptr::null();
        let _token: *mut objc2::runtime::AnyObject =
            msg_send![center, addObserverForName: &*name, object: nil, queue: nil, usingBlock: &*block];
    }
}

/// Points gpui-component's tokens (used by the wrapped text input, scrollbars
/// and markdown) at the AppKit colours.
fn sync_component_theme(native: &NativeTheme, cx: &mut App) {
    use gpui_component::{Theme, ThemeMode};
    let mode = if native.dark { ThemeMode::Dark } else { ThemeMode::Light };
    Theme::change(mode, None, cx);
    let theme = Theme::global_mut(cx);
    theme.font_family = ".SystemUIFont".into();
    theme.font_size = px(13.);
    theme.mono_font_family = crate::typography::MONOSPACED_FAMILY.into();
    theme.mono_font_size = px(13.);
    theme.radius = px(6.);
    theme.radius_lg = px(10.);
    theme.shadow = false;
    theme.focus_ring = false;
    let c = &mut theme.colors;
    c.background = native.window_background;
    c.foreground = native.label;
    c.muted_foreground = native.placeholder_text;
    c.border = native.separator;
    c.input = gpui::transparent_black();
    c.ring = native.keyboard_focus_indicator;
    c.selection = native.selected_text_background;
    c.caret = native.label;
    c.link = native.link;
    c.popover = native.window_background;
    c.popover_foreground = native.label;
    c.primary = native.accent;
    c.accent = native.quaternary_fill;
    c.accent_foreground = native.label;
    c.scrollbar = gpui::transparent_black();
    c.scrollbar_thumb = native.tertiary_label;
    c.scrollbar_thumb_hover = native.secondary_label;
    // `Root` fills the window with this token. The window background is
    // AppKit's (the material under the content, or `content_root().bg(..)`).
    theme.tokens.background = gpui::transparent_black().into();
    // The scroller thumb is painted from the tokens, not from the colours above.
    theme.tokens.scrollbar_thumb = native.secondary_label.into();
    theme.tokens.scrollbar_thumb_hover = native.secondary_label.into();
    Theme::sync_base(cx);
}
