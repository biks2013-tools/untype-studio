//! `Form { … }.formStyle(.grouped)` as SwiftUI lays it out in the
//! inspector's Info tab. `native_look`'s `Form` has the measures of the
//! Settings window's forms; here, measured in the Swift app: 30 pt between
//! a section's box and the next header, 10 pt under a header, and 10 pt
//! above and below a row of free content (`native_look`: 20, 9 and 8).
//! Rows with a label and a control are `native_look`'s `FormRow`.

use gpui::{AnyElement, App, Div, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, prelude::*, px};
use native_look::prelude::*;

/// The form: a column of [`InspectorSection`]s. It does not scroll itself.
#[derive(IntoElement, Default)]
pub struct InspectorForm {
    sections: Vec<AnyElement>,
}

impl InspectorForm {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ParentElement for InspectorForm {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.sections.extend(elements);
    }
}

impl RenderOnce for InspectorForm {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .w_full()
            .p(px(20.))
            .gap(px(30.))
            .native_font(Font::BODY)
            .fg(Fg::Primary, cx)
            .children(self.sections)
    }
}

/// `Section("header") { rows }`.
#[derive(IntoElement, Default)]
pub struct InspectorSection {
    header: Option<SharedString>,
    rows: Vec<AnyElement>,
}

impl InspectorSection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn header(mut self, header: impl Into<SharedString>) -> Self {
        self.header = Some(header.into());
        self
    }

    /// Adds a row; rows are separated by inset dividers.
    pub fn row(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }
}

impl RenderOnce for InspectorSection {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = NativeTheme::global(cx);
        let line = if theme.dark { gpui::rgba(0xffffff14) } else { gpui::rgba(0x0000000f) };
        let mut group = div().flex().flex_col().w_full().rounded(px(10.)).bg(theme.group_background);
        let count = self.rows.len();
        for (ix, row) in self.rows.into_iter().enumerate() {
            group = group.child(row);
            if ix + 1 < count {
                group = group.child(div().mx(px(10.)).h(px(1.)).bg(line));
            }
        }
        div()
            .flex()
            .flex_col()
            .w_full()
            // A section without a header follows the one before it at
            // 10 pt (measured in the Swift app), not the form's 30.
            .when(self.header.is_none(), |this| this.mt(px(-20.)))
            .when_some(self.header, |this, header| {
                this.child(div().px(px(10.)).pb(px(10.)).native_font(Font::HEADLINE).child(header))
            })
            .child(group)
    }
}

/// A row of free content across the section's width.
pub fn form_row(content: impl IntoElement) -> Div {
    div().w_full().px(px(10.)).py(px(10.)).child(content)
}

/// `LabeledContent(label) { control }` in the form: the label at the
/// leading edge, the control at the trailing one.
pub fn labeled_row(label: impl Into<SharedString>, control: impl IntoElement) -> FormRow {
    FormRow::new(label).control(control)
}
