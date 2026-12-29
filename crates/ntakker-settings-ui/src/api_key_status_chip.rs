//! Port of `Sources/NtakkerSettingsUI/ApiKeyStatusChip.swift` — plan-008 Unit D.
//!
//! Compact status chip rendered to the right of an API-key section
//! header. v1.6 surfaces presence-only state ("Configured" /
//! "Not configured") per UR-ADR-8 (frozen).

use gpui::{App, FontWeight, IntoElement, ParentElement, RenderOnce, Styled, Window, div, px};
use native_look::prelude::*;

/// Compact status chip rendered to the right of an API-key section header.
#[derive(IntoElement, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApiKeyStatusChip {
    pub present: bool,
}

impl ApiKeyStatusChip {
    pub fn new(present: bool) -> Self {
        ApiKeyStatusChip { present }
    }

    /// The chip's text.
    pub fn text(&self) -> &'static str {
        if self.present { "Configured" } else { "Not configured" }
    }

    /// The dot's colour: green, or `tertiaryLabelColor`.
    pub fn dot(&self) -> Fg {
        if self.present { Fg::Green } else { Fg::Tertiary }
    }

    /// The text's colour: green, or secondary.
    pub fn foreground(&self) -> Fg {
        if self.present { Fg::Green } else { Fg::Secondary }
    }
}

impl RenderOnce for ApiKeyStatusChip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        hstack()
            .gap(px(4.))
            .flex_none()
            .child(div().flex_none().size(px(6.)).rounded_full().bg(self.dot().resolve(cx)))
            .child(text(self.text()).font(Font::system(11., FontWeight::MEDIUM)).fg(self.foreground()))
    }
}
