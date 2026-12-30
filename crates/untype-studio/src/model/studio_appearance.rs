//! Port of `Sources/untype-studio/Model/StudioAppearance.swift` — 2026-10-18.
//!
//! Light / dark / follow-the-system for the whole studio. Applied through
//! `NSApp.appearance` (`NativeTheme::set_appearance`), so every window
//! follows it — the main window, the Settings window, popovers, sheets and
//! the open/save panels — and "System" really goes back to following macOS.
//!
//! A per-app preference (UserDefaults), like the other UI state; it is not
//! one of the shared settings in ~/.tool-agents/untype-studio/.env.

use gpui::{App, Global, IntoElement, ParentElement, Styled};
use native_look::prelude::*;
use ntakker_settings_ui::UserDefaults;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StudioAppearance {
    System,
    Light,
    Dark,
}

/// The defaults the appearance is kept in: `UserDefaults.standard` in the
/// app, a throwaway suite in tests.
struct AppearanceDefaults(UserDefaults);

impl Global for AppearanceDefaults {}

impl StudioAppearance {
    pub const USER_DEFAULTS_KEY: &'static str = "studio.appearance";
    pub const ALL_CASES: [StudioAppearance; 3] =
        [StudioAppearance::System, StudioAppearance::Light, StudioAppearance::Dark];

    pub fn raw_value(self) -> &'static str {
        match self {
            StudioAppearance::System => "system",
            StudioAppearance::Light => "light",
            StudioAppearance::Dark => "dark",
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<StudioAppearance> {
        Self::ALL_CASES.into_iter().find(|a| a.raw_value() == raw)
    }

    pub fn id(self) -> &'static str {
        self.raw_value()
    }

    pub fn title(self) -> &'static str {
        match self {
            StudioAppearance::System => "System",
            StudioAppearance::Light => "Light",
            StudioAppearance::Dark => "Dark",
        }
    }

    /// Where the choice is kept. Call once at startup, before `current`.
    pub fn install_defaults(defaults: UserDefaults, cx: &mut App) {
        cx.set_global(AppearanceDefaults(defaults));
    }

    fn defaults(cx: &App) -> UserDefaults {
        cx.try_global::<AppearanceDefaults>().map(|d| d.0.clone()).unwrap_or_else(UserDefaults::standard)
    }

    /// The stored choice; an unknown or missing value means `.system`.
    pub fn current(cx: &App) -> StudioAppearance {
        Self::stored(&Self::defaults(cx))
    }

    /// `current` read from `defaults`.
    pub fn stored(defaults: &UserDefaults) -> StudioAppearance {
        defaults.string(Self::USER_DEFAULTS_KEY).and_then(|raw| Self::from_raw_value(&raw)).unwrap_or(Self::System)
    }

    /// Apply `raw` (a stored value) to the whole app.
    pub fn apply(raw: &str, cx: &mut App) {
        let mode = Self::from_raw_value(raw).unwrap_or(Self::System);
        NativeTheme::set_appearance(
            match mode {
                StudioAppearance::System => Appearance::System,
                StudioAppearance::Light => Appearance::Light,
                StudioAppearance::Dark => Appearance::Dark,
            },
            cx,
        );
    }

    /// The picker's binding setter: store the choice (`@AppStorage`) and
    /// apply it at once.
    pub fn choose(self, cx: &mut App) {
        Self::defaults(cx).set_string(Self::USER_DEFAULTS_KEY, self.raw_value());
        Self::apply(self.raw_value(), cx);
        // Everything that shows the choice (the View menu's checkmark, the
        // Settings picker) redraws.
        cx.set_global(AppearanceChanged(self));
        cx.refresh_windows();
    }
}

/// Set on every choice; observe it (`cx.observe_global::<AppearanceChanged>`)
/// to follow the appearance (the app does, to rebuild the menu bar).
pub struct AppearanceChanged(pub StudioAppearance);

impl Global for AppearanceChanged {}

/// `StudioAppearancePicker.Style`. `.menu` is the View ▸ Appearance menu
/// (built with the menu bar in `untype_studio_app`); `.segmented` is the
/// control of Settings ▸ General.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioAppearancePickerStyle {
    Menu,
    Segmented,
}

/// The System / Light / Dark choice, used in Settings ▸ General and in
/// the View ▸ Appearance menu. Choosing applies it at once.
pub struct StudioAppearancePicker;

impl StudioAppearancePicker {
    /// `StudioAppearancePicker(label:, style: .segmented)` as a form row.
    pub fn segmented_row(label: &str, cx: &App) -> impl IntoElement + use<> {
        let current = StudioAppearance::current(cx);
        let selected = StudioAppearance::ALL_CASES.iter().position(|a| *a == current).unwrap_or(0);
        // Measured on the Swift app: the label and the control sit 2 pt
        // above the middle of the 40 pt row.
        FormRow::custom(
            gpui::div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .relative()
                .top(gpui::px(-2.))
                .child(gpui::div().child(label.to_string()))
                .child(
                    Picker::new("studio-appearance", StudioAppearance::ALL_CASES.map(|a| a.title()), selected)
                        .style(PickerStyle::Segmented)
                        .on_change(|index: &usize, _, cx| {
                            if let Some(choice) = StudioAppearance::ALL_CASES.get(*index) {
                                choice.choose(cx);
                            }
                        }),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_values_and_titles_are_the_swift_ones() {
        assert_eq!(StudioAppearance::ALL_CASES.map(|a| a.raw_value()), ["system", "light", "dark"]);
        assert_eq!(StudioAppearance::ALL_CASES.map(|a| a.title()), ["System", "Light", "Dark"]);
        assert_eq!(StudioAppearance::from_raw_value("dark"), Some(StudioAppearance::Dark));
        assert_eq!(StudioAppearance::from_raw_value("Dark"), None);
        assert_eq!(StudioAppearance::USER_DEFAULTS_KEY, "studio.appearance");
    }

    #[test]
    fn a_missing_or_unknown_stored_value_is_system() {
        let defaults = UserDefaults::in_memory();
        assert_eq!(StudioAppearance::stored(&defaults), StudioAppearance::System);
        defaults.set_string(StudioAppearance::USER_DEFAULTS_KEY, "sepia");
        assert_eq!(StudioAppearance::stored(&defaults), StudioAppearance::System);
        defaults.set_string(StudioAppearance::USER_DEFAULTS_KEY, "light");
        assert_eq!(StudioAppearance::stored(&defaults), StudioAppearance::Light);
    }
}
