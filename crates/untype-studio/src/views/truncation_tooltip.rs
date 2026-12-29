//! Port of `Sources/untype-studio/Views/TruncationTooltip.swift`.
//!
//! Line-limited labels that reveal their full text in a tooltip — but only
//! when the text is actually cut off. Use `truncation_tooltip(text, id,
//! lines)` in place of `.line_limit(lines)`.
//!
//! How it detects truncation: `native_look`'s `Text::truncation_tooltip`
//! measures the full text at the label's laid-out width every frame (the
//! Swift modifier lays out a hidden copy without line limit and compares
//! heights); when it does not fit in `lines` lines, the label is truncated.
//!
//! The Swift modifier takes the tooltip text apart from the label; every
//! caller but one passes the label's own text (`truncation_tooltip`). The
//! linked meeting's attendees line passes the full list
//! (`truncation_tooltip_full`).

use gpui::{ElementId, SharedString};
use native_look::prelude::*;
use native_look::typography::Text;

/// `Text(text).truncationTooltip(text, lines: lines)`: limits the label to
/// `lines` lines and shows the text as a tooltip when it doesn't fit.
/// Style the result further (`.font(..)`, `.fg(..)`).
pub fn truncation_tooltip(content: impl Into<SharedString>, id: impl Into<ElementId>, lines: usize) -> Text {
    text(content).line_limit(lines).truncation_tooltip(id)
}

/// `…truncationTooltip(text, lines:, otherwise:)`: `otherwise` is the
/// tooltip shown when the label fits.
pub fn truncation_tooltip_otherwise(
    content: impl Into<SharedString>,
    id: impl Into<ElementId>,
    lines: usize,
    otherwise: impl Into<SharedString>,
) -> Text {
    truncation_tooltip(content, id, lines).tooltip_otherwise(otherwise)
}

/// `Text(shown).truncationTooltip(full, lines: lines)`: the label shows
/// `shown`; the tooltip, when the label doesn't fit, is `full`.
pub fn truncation_tooltip_full(
    shown: impl Into<SharedString>,
    full: impl Into<SharedString>,
    id: impl Into<ElementId>,
    lines: usize,
) -> Text {
    truncation_tooltip(shown, id, lines).tooltip_full(full)
}
