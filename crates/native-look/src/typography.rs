//! SwiftUI text: `Font` values with the macOS point sizes, weights and line
//! heights, foreground styles, and the [`text`] element (line limit,
//! truncation with a tooltip, selection).
//!
//! Sizes are `NSFont.preferredFont(forTextStyle:)` on macOS 27; line heights are
//! `NSLayoutManager.defaultLineHeight(for:)`, read from AppKit at run time for
//! sizes outside the table.

use std::sync::Arc;

use gpui::{
    App, ElementId, FontFeatures, FontWeight, Hsla, IntoElement, ParentElement, Pixels, RenderOnce, SharedString,
    Styled, Window, canvas, div, prelude::*, px,
};

use crate::overlay::Help;
use crate::theme::NativeTheme;

pub const SYSTEM_FAMILY: &str = ".SystemUIFont";
/// SwiftUI's `.monospaced` design is SF Mono, which AppKit only hands out as
/// a system font; GPUI loads fonts by family name, so Menlo stands in.
pub const MONOSPACED_FAMILY: &str = ".AppleSystemUIFontMonospaced";

/// `Font.TextStyle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextStyle {
    LargeTitle,
    Title,
    Title2,
    Title3,
    Headline,
    Subheadline,
    Body,
    Callout,
    Footnote,
    Caption,
    Caption2,
}

/// A SwiftUI `Font`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    pub size: f32,
    pub weight: FontWeight,
    pub monospaced: bool,
    pub monospaced_digit: bool,
    pub italic: bool,
}

impl Font {
    pub const fn new(size: f32, weight: FontWeight) -> Self {
        Font { size, weight, monospaced: false, monospaced_digit: false, italic: false }
    }
    /// `.font(.body)` and friends.
    pub const fn style(style: TextStyle) -> Self {
        match style {
            TextStyle::LargeTitle => Font::new(26., FontWeight::NORMAL),
            TextStyle::Title => Font::new(22., FontWeight::NORMAL),
            TextStyle::Title2 => Font::new(17., FontWeight::NORMAL),
            TextStyle::Title3 => Font::new(15., FontWeight::NORMAL),
            TextStyle::Headline => Font::new(13., FontWeight::BOLD),
            TextStyle::Subheadline => Font::new(11., FontWeight::NORMAL),
            TextStyle::Body => Font::new(13., FontWeight::NORMAL),
            TextStyle::Callout => Font::new(12., FontWeight::NORMAL),
            TextStyle::Footnote => Font::new(10., FontWeight::NORMAL),
            TextStyle::Caption => Font::new(10., FontWeight::NORMAL),
            TextStyle::Caption2 => Font::new(10., FontWeight::MEDIUM),
        }
    }
    pub const BODY: Font = Font::style(TextStyle::Body);
    pub const CALLOUT: Font = Font::style(TextStyle::Callout);
    pub const CAPTION: Font = Font::style(TextStyle::Caption);
    pub const CAPTION2: Font = Font::style(TextStyle::Caption2);
    pub const HEADLINE: Font = Font::style(TextStyle::Headline);
    pub const SUBHEADLINE: Font = Font::style(TextStyle::Subheadline);
    pub const TITLE: Font = Font::style(TextStyle::Title);
    pub const TITLE2: Font = Font::style(TextStyle::Title2);
    pub const TITLE3: Font = Font::style(TextStyle::Title3);
    pub const LARGE_TITLE: Font = Font::style(TextStyle::LargeTitle);

    /// `.system(size:weight:)`.
    pub const fn system(size: f32, weight: FontWeight) -> Self {
        Font::new(size, weight)
    }
    /// `.bold()`.
    pub const fn bold(mut self) -> Self {
        self.weight = FontWeight::BOLD;
        self
    }
    pub const fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }
    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }
    /// `.monospacedDigit()`.
    pub const fn monospaced_digit(mut self) -> Self {
        self.monospaced_digit = true;
        self
    }
    /// `design: .monospaced`.
    pub const fn monospaced(mut self) -> Self {
        self.monospaced = true;
        self
    }

    /// The height SwiftUI gives one line of `Text` in this font (16 for
    /// body, 13 for caption). Measured on macOS 27 with
    /// `NSHostingView.fittingSize`; it is the same for every weight and for
    /// the monospaced design, and is not what `NSLayoutManager` reports.
    pub fn line_height(&self) -> Pixels {
        const TABLE: [(f32, f32); 20] = [
            (9., 11.), (10., 13.), (11., 14.), (11.5, 14.), (12., 15.), (13., 16.), (14., 17.), (15., 19.), (16., 19.),
            (17., 21.), (18., 21.), (19., 23.), (20., 24.), (22., 26.), (24., 28.), (26., 31.), (28., 33.), (32., 38.),
            (40., 47.), (48., 56.),
        ];
        let size = self.size;
        if let Some((_, height)) = TABLE.iter().find(|(s, _)| (s - size).abs() < 0.01) {
            return px(*height);
        }
        for pair in TABLE.windows(2) {
            let ((s0, h0), (s1, h1)) = (pair[0], pair[1]);
            if size > s0 && size < s1 {
                return px((h0 + (h1 - h0) * (size - s0) / (s1 - s0)).round());
            }
        }
        px((size * 1.1777 + 0.5).round())
    }

    /// Applies family, size, weight, line height and features to an element.
    pub fn apply<E: Styled>(&self, element: E) -> E {
        let mut element = element
            .font_family(if self.monospaced { MONOSPACED_FAMILY } else { SYSTEM_FAMILY })
            .text_size(px(self.size))
            .font_weight(self.weight)
            .line_height(self.line_height());
        if self.monospaced_digit {
            element = element.font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
        }
        if self.italic {
            element = element.italic();
        }
        element
    }
}

impl From<TextStyle> for Font {
    fn from(style: TextStyle) -> Self {
        Font::style(style)
    }
}

/// `foregroundStyle(_:)` values.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Fg {
    #[default]
    Primary,
    Secondary,
    Tertiary,
    Quaternary,
    /// `Color.accentColor` / `.tint`.
    Accent,
    Red,
    Orange,
    Yellow,
    Green,
    Mint,
    Teal,
    Cyan,
    Blue,
    Indigo,
    Purple,
    Pink,
    Brown,
    Gray,
    Link,
    /// White on a selected, emphasized row.
    OnSelection,
    Color(Hsla),
}

impl Fg {
    pub fn resolve(self, cx: &App) -> Hsla {
        let t = NativeTheme::global(cx);
        match self {
            Fg::Primary => t.label,
            Fg::Secondary => t.secondary_label,
            Fg::Tertiary => t.tertiary_label,
            Fg::Quaternary => t.quaternary_label,
            Fg::Accent => t.accent,
            Fg::Red => t.red,
            Fg::Orange => t.orange,
            Fg::Yellow => t.yellow,
            Fg::Green => t.green,
            Fg::Mint => t.mint,
            Fg::Teal => t.teal,
            Fg::Cyan => t.cyan,
            Fg::Blue => t.blue,
            Fg::Indigo => t.indigo,
            Fg::Purple => t.purple,
            Fg::Pink => t.pink,
            Fg::Brown => t.brown,
            Fg::Gray => t.gray,
            Fg::Link => t.link,
            Fg::OnSelection => t.alternate_selected_control_text,
            Fg::Color(color) => color,
        }
    }
}

impl From<Hsla> for Fg {
    fn from(color: Hsla) -> Self {
        Fg::Color(color)
    }
}

/// `.font(_:)` and `.foregroundStyle(_:)` for any GPUI element; children
/// inherit both, as in SwiftUI.
pub trait NativeStyled: Styled + Sized {
    fn native_font(self, font: impl Into<Font>) -> Self {
        font.into().apply(self)
    }
    fn fg(self, style: impl Into<Fg>, cx: &App) -> Self {
        self.text_color(style.into().resolve(cx))
    }
}
impl<E: Styled + Sized> NativeStyled for E {}

/// `truncationMode(_:)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Truncation {
    #[default]
    Tail,
    Middle,
    Head,
}

/// SwiftUI `Text`.
///
/// ```ignore
/// text("Dec 21 · 42:10").font(Font::CAPTION).fg(Fg::Secondary)
/// text(name).line_limit(1).truncation_tooltip("row-name")   // TruncationTooltip.swift
/// text(error).selectable("error-text")                       // .textSelection(.enabled)
/// ```
#[derive(IntoElement)]
pub struct Text {
    content: SharedString,
    font: Option<Font>,
    fg: Option<Fg>,
    line_limit: Option<usize>,
    truncation: Truncation,
    tooltip_id: Option<ElementId>,
    tooltip_otherwise: Option<SharedString>,
    tooltip_full: Option<SharedString>,
    selectable_id: Option<ElementId>,
}

/// Creates a [`Text`]. Without `.font` / `.fg` it inherits both from its parents.
pub fn text(content: impl Into<SharedString>) -> Text {
    Text {
        content: content.into(),
        font: None,
        fg: None,
        line_limit: None,
        truncation: Truncation::Tail,
        tooltip_id: None,
        tooltip_otherwise: None,
        tooltip_full: None,
        selectable_id: None,
    }
}

impl Text {
    pub fn font(mut self, font: impl Into<Font>) -> Self {
        self.font = Some(font.into());
        self
    }
    pub fn fg(mut self, fg: impl Into<Fg>) -> Self {
        self.fg = Some(fg.into());
        self
    }
    /// `.bold()` on the current (or body) font.
    pub fn bold(mut self) -> Self {
        self.font = Some(self.font.unwrap_or(Font::BODY).bold());
        self
    }
    pub fn monospaced_digit(mut self) -> Self {
        self.font = Some(self.font.unwrap_or(Font::BODY).monospaced_digit());
        self
    }
    /// `.lineLimit(n)`: truncates with an ellipsis after `n` lines.
    pub fn line_limit(mut self, lines: usize) -> Self {
        self.line_limit = Some(lines);
        self
    }
    pub fn truncation(mut self, mode: Truncation) -> Self {
        self.truncation = mode;
        self
    }
    /// `.truncationTooltip(text, lines:)`: shows the full text as a tooltip,
    /// but only while it is truncated. Needs an id unique among its siblings.
    pub fn truncation_tooltip(mut self, id: impl Into<ElementId>) -> Self {
        self.tooltip_id = Some(id.into());
        self
    }
    /// The tooltip to show while the text *is* truncated, when it is not
    /// the label's own text (`.truncationTooltip(fullText, lines:)` on a
    /// label that shows a shortened form of `fullText`).
    pub fn tooltip_full(mut self, full: impl Into<SharedString>) -> Self {
        self.tooltip_full = Some(full.into());
        self
    }
    /// The tooltip to show while the text is *not* truncated (`otherwise:`).
    pub fn tooltip_otherwise(mut self, help: impl Into<SharedString>) -> Self {
        self.tooltip_otherwise = Some(help.into());
        self
    }
    /// `.textSelection(.enabled)`. Needs an id unique among its siblings.
    pub fn selectable(mut self, id: impl Into<ElementId>) -> Self {
        self.selectable_id = Some(id.into());
        self
    }
}

impl RenderOnce for Text {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut base = div().min_w_0();
        if let Some(font) = self.font {
            base = font.apply(base);
        }
        if let Some(fg) = self.fg {
            base = base.text_color(fg.resolve(cx));
        }
        if let Some(lines) = self.line_limit {
            base = match (lines, self.truncation) {
                (1, Truncation::Tail) => base.truncate(),
                (1, Truncation::Middle) => base.whitespace_nowrap().overflow_hidden().text_ellipsis_middle(),
                (1, Truncation::Head) => base.whitespace_nowrap().overflow_hidden().text_ellipsis_start(),
                (n, _) => base.overflow_hidden().text_ellipsis().line_clamp(n),
            };
        }
        if let Some(id) = self.selectable_id {
            return base
                .child(gpui_component::label::Label::new(self.content).selectable(true))
                .id(id)
                .into_any_element();
        }
        let Some(id) = self.tooltip_id else {
            return base.child(self.content).into_any_element();
        };
        // Truncation is known only after layout: a probe measures the full
        // text at the laid-out width each frame and keeps the answer for the
        // next render, like the hidden copy in TruncationTooltip.swift.
        let truncated = window.use_keyed_state(id.clone(), cx, |_, _| false);
        let is_truncated = *truncated.read(cx);
        let lines = self.line_limit.unwrap_or(1);
        let content = self.content.clone();
        let probe = canvas(
            move |bounds, window, cx| {
                let style = window.text_style();
                let font_size = style.font_size.to_pixels(window.rem_size());
                let run = style.to_run(content.len());
                let now = if lines <= 1 {
                    let line = window.text_system().shape_line(content.clone(), font_size, &[run], None);
                    line.width > bounds.size.width + px(0.5)
                } else {
                    window
                        .text_system()
                        .shape_text(content.clone(), font_size, &[run], Some(bounds.size.width), None)
                        .map(|shaped| shaped.iter().map(|l| l.wrap_boundaries().len() + 1).sum::<usize>() > lines)
                        .unwrap_or(false)
                };
                if now != *truncated.read(cx) {
                    truncated.update(cx, |value, cx| {
                        *value = now;
                        cx.notify();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let help = if is_truncated {
            Some(self.tooltip_full.clone().unwrap_or_else(|| self.content.clone()))
        } else {
            self.tooltip_otherwise.clone()
        };
        base.relative()
            .child(self.content)
            .child(probe)
            .id(id)
            .when_some(help, |this, help| this.help(help))
            .into_any_element()
    }
}
