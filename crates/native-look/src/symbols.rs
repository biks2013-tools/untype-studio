//! SF Symbols: `Image(systemName:)`, drawn by `gpui_lib::symbols`.

use gpui::{App, IntoElement, RenderOnce, SharedString, Window};
use gpui_lib::symbols::{self, Symbol, Weight};

use crate::typography::{Fg, Font};

/// The library takes the names of symbols as constants; the few that are
/// chosen while the app runs are kept once each.
pub(crate) fn named(name: &str) -> Symbol {
    symbols::named(constant(name))
}

pub(crate) fn constant(name: &str) -> &'static str {
    use std::cell::RefCell;
    use std::collections::HashSet;
    thread_local!(static NAMES: RefCell<HashSet<&'static str>> = RefCell::new(HashSet::new()));
    NAMES.with(|names| {
        let mut names = names.borrow_mut();
        if let Some(known) = names.get(name) {
            return *known;
        }
        let kept: &'static str = Box::leak(name.to_string().into_boxed_str());
        names.insert(kept);
        kept
    })
}

/// `Image(systemName: name)`.
///
/// Like SwiftUI it takes its point size and weight from the font and its tint
/// from the foreground style in effect; without `.font` / `.fg` those are the
/// ones inherited from the parent elements.
///
/// ```ignore
/// sf_symbol("gearshape")
/// sf_symbol("exclamationmark.triangle.fill").fg(Fg::Orange)
/// sf_symbol("folder.badge.questionmark").font(Font::system(40., FontWeight::NORMAL)).fg(Fg::Secondary)
/// ```
pub fn sf_symbol(name: impl Into<SharedString>) -> SfSymbol {
    SfSymbol { name: name.into(), font: None, fg: None }
}

#[derive(IntoElement)]
pub struct SfSymbol {
    name: SharedString,
    font: Option<Font>,
    fg: Option<Fg>,
}

impl SfSymbol {
    pub fn font(mut self, font: impl Into<Font>) -> Self {
        self.font = Some(font.into());
        self
    }
    pub fn fg(mut self, fg: impl Into<Fg>) -> Self {
        self.fg = Some(fg.into());
        self
    }
}

fn symbol_weight(weight: gpui::FontWeight) -> Weight {
    match weight.0 as i32 {
        ..=450 => Weight::Regular,
        451..=550 => Weight::Medium,
        551..=650 => Weight::Semibold,
        _ => Weight::Bold,
    }
}

impl RenderOnce for SfSymbol {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let inherited = window.text_style();
        let (point_size, weight) = match self.font {
            Some(font) => (font.size, font.weight),
            None => (f32::from(inherited.font_size.to_pixels(window.rem_size())), inherited.font_weight),
        };
        let color = self.fg.map(|fg| fg.resolve(cx)).unwrap_or(inherited.color);
        symbols::sf(named(&self.name), point_size, symbol_weight(weight), color)
    }
}
