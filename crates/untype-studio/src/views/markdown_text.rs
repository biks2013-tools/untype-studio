//! Port of `Sources/untype-studio/Views/MarkdownText.swift` — plan-024 T9.
//!
//! Enough Markdown for Ask answers and minutes: headings, bullets,
//! task-list items, rules and paragraphs, with inline styling and links.
//! `[mm:ss]` citations are turned into seek links first
//! (`TimecodeLinks`); the enclosing view handles them through
//! `on_open_url` (SwiftUI: the `openURL` environment action). Without a
//! handler a link is opened by the system, as SwiftUI's default does.
//!
//! Inline Markdown is parsed by Foundation itself
//! (`foundation_bridge::inline_markdown`), so the runs are the ones
//! `AttributedString(markdown:)` gives the Swift app.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, ElementId, FontStyle, FontWeight, HighlightStyle, InteractiveText, IntoElement, ParentElement, RenderOnce,
    SharedString, StrikethroughStyle, Styled, StyledText, Window, div, prelude::*, px,
};
use native_look::prelude::*;
use native_look::typography::MONOSPACED_FAMILY;
use ntakker_core::foundation as nf;
use untype_studio_kit::ask::timecode_links::TimecodeLinks;
use untype_studio_kit::foundation_ext as fx;

use crate::foundation_bridge::{self as fb, InlineRun};

/// `MarkdownText.Block`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Block {
    Heading(usize, String),
    Bullet { indent: usize, text: String, checked: Option<bool> },
    Rule,
    Paragraph(String),
}

/// `MarkdownText.blocks`.
pub fn blocks(markdown: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    fn flush(out: &mut Vec<Block>, paragraph: &mut Vec<String>) {
        if !paragraph.is_empty() {
            out.push(Block::Paragraph(paragraph.join(" ")));
        }
        paragraph.clear();
    }
    // `components(separatedBy: "\n")` splits between Characters: a "\r\n"
    // is one Character and does not separate lines.
    for raw in split_lines(markdown) {
        let characters = nf::characters(raw);
        let indent = characters.iter().take_while(|c| **c == " ").count() / 2;
        let line = nf::trimming_whitespaces(raw);
        if line.is_empty() {
            flush(&mut out, &mut paragraph);
            continue;
        }
        if nf::string_equal(line, "---") || nf::string_equal(line, "***") {
            flush(&mut out, &mut paragraph);
            out.push(Block::Rule);
            continue;
        }
        let line_characters = nf::characters(line);
        if fx::has_prefix(line, "#") {
            let level = line_characters.iter().take_while(|c| **c == "#").count();
            flush(&mut out, &mut paragraph);
            out.push(Block::Heading(level, nf::trimming_whitespaces(fx::drop_first(line, level)).to_string()));
            continue;
        }
        if fx::has_prefix(line, "- ") || fx::has_prefix(line, "* ") || fx::has_prefix(line, "+ ") {
            flush(&mut out, &mut paragraph);
            let mut item = fx::drop_first(line, 2).to_string();
            let mut checked = None;
            if fx::has_prefix(&item, "[ ] ") {
                checked = Some(false);
                item = fx::drop_first(&item, 4).to_string();
            } else if fx::has_prefix(&fx::lowercased(&item), "[x] ") {
                checked = Some(true);
                item = fx::drop_first(&item, 4).to_string();
            }
            out.push(Block::Bullet { indent, text: item, checked });
            continue;
        }
        if let Some(dot) = line_characters.iter().position(|c| *c == ".")
            && dot > 0
            && line_characters[..dot].iter().all(|c| fx::character_is_number(c))
            && line_characters.get(dot + 1) == Some(&" ")
        {
            // A numbered item keeps its number as written.
            flush(&mut out, &mut paragraph);
            out.push(Block::Paragraph(line.to_string()));
            continue;
        }
        paragraph.push(line.to_string());
    }
    flush(&mut out, &mut paragraph);
    out
}

/// `markdown.components(separatedBy: "\n")`: Foundation's literal search,
/// which also cuts inside a `\r\n` (the `\r` stays on the line; checked
/// against Swift in tests/swift_reference.rs).
fn split_lines(markdown: &str) -> Vec<&str> {
    markdown.split('\n').collect()
}

/// `MarkdownText.inline(_:)`: the runs of `text` after `[mm:ss]` became
/// links; one plain run of the text as written when Foundation refuses it.
pub fn inline(text: &str) -> Vec<InlineRun> {
    let linked = TimecodeLinks::linkify(text);
    fb::inline_markdown(&linked).unwrap_or_else(|| vec![InlineRun { text: text.to_string(), intent: 0, link: None }])
}

type OpenUrl = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// `MarkdownText(markdown:)`.
#[derive(IntoElement)]
pub struct MarkdownText {
    id: ElementId,
    markdown: String,
    on_open_url: Option<OpenUrl>,
}

impl MarkdownText {
    pub fn new(id: impl Into<ElementId>, markdown: impl Into<String>) -> Self {
        MarkdownText { id: id.into(), markdown: markdown.into(), on_open_url: None }
    }

    /// `.environment(\.openURL, OpenURLAction { … })` around the text: gets
    /// the link's absolute string (`untype-studio://seek?t=N` for a
    /// timecode; see `TimecodeLinks::seconds_from_url`).
    pub fn on_open_url(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_open_url = Some(Rc::new(handler));
        self
    }

    fn inline_element(&self, index: usize, text: &str, cx: &App) -> gpui::Div {
        let theme = NativeTheme::global(cx);
        let mut content = String::new();
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        let mut links: Vec<(Range<usize>, String)> = Vec::new();
        for run in inline(text) {
            let range = content.len()..content.len() + run.text.len();
            content.push_str(&run.text);
            let mut style = HighlightStyle::default();
            let mut styled = false;
            if run.intent & InlineRun::STRONGLY_EMPHASIZED != 0 {
                style.font_weight = Some(FontWeight::BOLD);
                styled = true;
            }
            if run.intent & InlineRun::EMPHASIZED != 0 {
                style.font_style = Some(FontStyle::Italic);
                styled = true;
            }
            if run.intent & InlineRun::STRIKETHROUGH != 0 {
                style.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None });
                styled = true;
            }
            if run.link.is_some() {
                style.color = Some(theme.accent);
                styled = true;
            }
            if styled && !range.is_empty() {
                highlights.push((range.clone(), style));
            }
            if let Some(link) = run.link
                && !range.is_empty()
            {
                links.push((range, link));
            }
        }
        // `code` runs: the monospaced design of the same size.
        let code_ranges: Vec<Range<usize>> = {
            let mut ranges = Vec::new();
            let mut offset = 0;
            for run in inline(text) {
                let range = offset..offset + run.text.len();
                offset = range.end;
                if run.intent & InlineRun::CODE != 0 && !range.is_empty() {
                    ranges.push(range);
                }
            }
            ranges
        };
        let mut styled = StyledText::new(SharedString::from(content)).with_highlights(highlights);
        if !code_ranges.is_empty() {
            styled = styled.with_font_family_overrides(code_ranges.into_iter().map(|r| (r, MONOSPACED_FAMILY.into())));
        }
        let handler = self.on_open_url.clone();
        let (ranges, urls): (Vec<Range<usize>>, Vec<String>) = links.into_iter().unzip();
        let text = InteractiveText::new(ElementId::NamedInteger("markdown-inline".into(), index as u64), styled).on_click(
            ranges,
            move |link, window, cx| {
                if !PRIMARY_PRESS.get() {
                    return;
                }
                let Some(url) = urls.get(link) else { return };
                match &handler {
                    Some(handler) => handler(url, window, cx),
                    None => {
                        fb::open_url(url);
                    }
                }
            },
        );
        // `InteractiveText` reports a click of any mouse button and does
        // not say which; a link is followed by the primary one only.
        div().capture_any_mouse_down(|event, _, _| PRIMARY_PRESS.set(event.button == gpui::MouseButton::Left)).child(text)
    }
}

thread_local! {
    /// Whether the last mouse press on a markdown text was the primary button.
    static PRIMARY_PRESS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

impl RenderOnce for MarkdownText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut column = div().id(self.id.clone()).flex().flex_col().items_start().gap(px(6.)).w_full();
        for (index, block) in blocks(&self.markdown).into_iter().enumerate() {
            column = match block {
                Block::Heading(level, text) => {
                    let font = match level {
                        1 => Font::TITLE2.bold(),
                        2 => Font::TITLE3.bold(),
                        _ => Font::HEADLINE,
                    };
                    column.child(
                        div()
                            .w_full()
                            .pt(px(if level <= 2 { 6. } else { 2. }))
                            .native_font(font)
                            .child(self.inline_element(index, &text, cx)),
                    )
                }
                Block::Bullet { indent, text, checked } => column.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(6.))
                        .pl(px(indent as f32 * 14.))
                        .child(match checked {
                            Some(checked) => div()
                                .flex_none()
                                .h(Font::BODY.line_height())
                                .flex()
                                .items_center()
                                .child(
                                    sf_symbol(if checked { "checkmark.square" } else { "square" }).fg(Fg::Secondary),
                                )
                                .into_any_element(),
                            None => div().flex_none().fg(Fg::Secondary, cx).child("•").into_any_element(),
                        })
                        .child(div().flex_1().min_w_0().child(self.inline_element(index, &text, cx))),
                ),
                Block::Rule => column.child(div().w_full().child(divider(cx))),
                Block::Paragraph(text) => column.child(div().w_full().child(self.inline_element(index, &text, cx))),
            };
        }
        column
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_of_a_small_document() {
        let parsed = blocks("# Title\n\nfirst\nsecond line\n- [ ] open\n  - [X] done\n1. one\n***\n### Sub  \n+ plus");
        assert_eq!(
            parsed,
            vec![
                Block::Heading(1, "Title".into()),
                Block::Paragraph("first second line".into()),
                Block::Bullet { indent: 0, text: "open".into(), checked: Some(false) },
                Block::Bullet { indent: 1, text: "done".into(), checked: Some(true) },
                Block::Paragraph("1. one".into()),
                Block::Rule,
                Block::Heading(3, "Sub".into()),
                Block::Bullet { indent: 0, text: "plus".into(), checked: None },
            ]
        );
    }

    #[test]
    fn inline_runs_come_from_foundation() {
        let runs = inline("a **b** *c* `d` ~~e~~ [f](https://example.com/x) at [01:05]");
        let find = |text: &str| runs.iter().find(|r| r.text == text).unwrap_or_else(|| panic!("no run {text}: {runs:?}"));
        assert_eq!(find("b").intent, InlineRun::STRONGLY_EMPHASIZED);
        assert_eq!(find("c").intent, InlineRun::EMPHASIZED);
        assert_eq!(find("d").intent, InlineRun::CODE);
        assert_eq!(find("e").intent, InlineRun::STRIKETHROUGH);
        assert_eq!(find("f").link.as_deref(), Some("https://example.com/x"));
        assert_eq!(find("01:05").link.as_deref(), Some("untype-studio://seek?t=65"));
    }
}
