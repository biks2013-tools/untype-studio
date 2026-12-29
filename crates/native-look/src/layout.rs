//! Stacks and the SwiftUI containers that draw something: `Divider`,
//! `GroupBox`, `LabeledContent`, grouped `Form` with `Section`s.
//!
//! Metrics were measured on SwiftUI windows on macOS 27 (reference/shots).

use gpui::{
    AnyElement, App, Div, Hsla, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window, canvas,
    div, prelude::*, px,
};

use crate::theme::NativeTheme;
use crate::typography::{Fg, Font, NativeStyled};

/// `HStack(spacing: 8)` with centre alignment, SwiftUI's defaults.
pub fn hstack() -> Div {
    div().flex().flex_row().items_center().gap(px(8.))
}

/// `VStack(alignment: .leading, spacing: 8)`.
pub fn vstack() -> Div {
    div().flex().flex_col().items_start().gap(px(8.))
}

/// `Spacer()`.
pub fn spacer() -> Div {
    div().flex_1()
}

/// The colour SwiftUI's `Divider` draws with (a little lighter than `separatorColor`).
pub fn divider_color(cx: &App) -> Hsla {
    if NativeTheme::global(cx).dark { gpui::rgba(0xffffff1a).into() } else { gpui::rgba(0x00000014).into() }
}

/// `Divider()` in a vertical stack: a 1 pt horizontal line across the width.
pub fn divider(cx: &App) -> Div {
    div().flex_none().w_full().h(px(1.)).bg(divider_color(cx))
}

/// `Divider()` in a horizontal stack: a 1 pt vertical line.
pub fn vertical_divider(cx: &App) -> Div {
    div().flex_none().h_full().w(px(1.)).bg(divider_color(cx))
}

/// The hairline between a `NavigationSplitView` sidebar and the detail
/// column: one device pixel wide.
pub fn sidebar_edge(cx: &App) -> impl IntoElement + use<> {
    let color: Hsla =
        if NativeTheme::global(cx).dark { gpui::rgba(0xffffff29).into() } else { gpui::rgba(0x00000016).into() };
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let hair = px(1.) / window.scale_factor();
            window.paint_quad(gpui::fill(gpui::Bounds::new(bounds.origin, gpui::size(hair, bounds.size.height)), color));
        },
    )
    .flex_none()
    .w(px(0.5))
    .h_full()
}

/// The fill of a `GroupBox` and of a grouped `Form` section.
pub fn group_fill(cx: &App) -> Hsla {
    NativeTheme::global(cx).group_background
}

/// SwiftUI `GroupBox`.
///
/// ```ignore
/// GroupBox::new().title("Selection").child(…)
/// ```
#[derive(IntoElement, Default)]
pub struct GroupBox {
    title: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl GroupBox {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }
}

impl ParentElement for GroupBox {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for GroupBox {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = NativeTheme::global(cx);
        div()
            .flex()
            .flex_col()
            .w_full()
            .when_some(self.title, |this, title| {
                this.child(
                    div()
                        .pl(px(10.))
                        .pb(px(3.))
                        .native_font(Font::SUBHEADLINE)
                        .text_color(theme.label)
                        .child(title),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(8.))
                    .w_full()
                    .p(px(5.))
                    .rounded(px(10.))
                    .bg(theme.group_background)
                    .children(self.children),
            )
    }
}

/// SwiftUI `LabeledContent(label) { content }` outside a form: the label, then the content.
pub fn labeled_content(label: impl Into<SharedString>, content: impl IntoElement) -> Div {
    hstack().child(div().child(label.into())).child(content)
}

/// `Form { … }.formStyle(.grouped)`: a column of [`Section`]s. Put it in a
/// scroll container; it does not scroll itself.
///
/// ```ignore
/// Form::new()
///     .child(Section::new().header("Appearance")
///         .row(FormRow::new("Theme").control(Picker::new(…).style(PickerStyle::Segmented)))
///         .row(FormRow::new("Install updates automatically").control(Toggle::new(…).style(ToggleStyle::Switch)))
///         .row(FormRow::custom(text("A note.").font(Font::CAPTION).fg(Fg::Secondary))))
/// ```
#[derive(IntoElement, Default)]
pub struct Form {
    sections: Vec<AnyElement>,
}

impl Form {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ParentElement for Form {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.sections.extend(elements);
    }
}

impl RenderOnce for Form {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .w_full()
            .px(px(20.))
            .py(px(20.))
            .gap(px(20.))
            .native_font(Font::BODY)
            .fg(Fg::Primary, cx)
            .children(self.sections)
    }
}

/// `Section("header") { rows }` of a grouped form.
#[derive(IntoElement, Default)]
pub struct Section {
    header: Option<SharedString>,
    footer: Option<SharedString>,
    rows: Vec<AnyElement>,
}

impl Section {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn header(mut self, header: impl Into<SharedString>) -> Self {
        self.header = Some(header.into());
        self
    }
    pub fn footer(mut self, footer: impl Into<SharedString>) -> Self {
        self.footer = Some(footer.into());
        self
    }
    /// Adds a row; rows are separated by inset dividers.
    pub fn row(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }
}

impl RenderOnce for Section {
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
            .when_some(self.header, |this, header| {
                this.child(div().px(px(10.)).pb(px(9.)).native_font(Font::HEADLINE).child(header))
            })
            .child(group)
            .when_some(self.footer, |this, footer| {
                this.child(
                    div().px(px(10.)).pt(px(6.)).native_font(Font::SUBHEADLINE).text_color(theme.secondary_label).child(footer),
                )
            })
    }
}

/// One row of a grouped form section: a label at the leading edge and a
/// control at the trailing edge (`LabeledContent`, or any control with a
/// visible label, inside a `Form`).
#[derive(IntoElement)]
pub struct FormRow {
    label: Option<SharedString>,
    control: Option<AnyElement>,
    custom: Option<AnyElement>,
}

impl FormRow {
    pub fn new(label: impl Into<SharedString>) -> Self {
        FormRow { label: Some(label.into()), control: None, custom: None }
    }
    /// A row with arbitrary content across its width (a note, a slider, …).
    pub fn custom(content: impl IntoElement) -> Self {
        FormRow { label: None, control: None, custom: Some(content.into_any_element()) }
    }
    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }
}

impl RenderOnce for FormRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let row = div().flex().items_center().w_full().min_h(px(36.)).px(px(10.)).py(px(8.)).gap(px(8.));
        match self.custom {
            Some(custom) => row.child(custom),
            // A control too wide to sit next to its label goes on a second
            // line at the trailing edge, as in SwiftUI's grouped form.
            None => row
                .flex_wrap()
                .justify_end()
                .gap_y(px(12.))
                .when_some(self.label, |this, label| this.child(div().flex_none().mr_auto().child(label)))
                .when_some(self.control, |this, control| this.child(div().flex_none().max_w_full().child(control))),
        }
    }
}

/// A rounded fill with an optional half-point (one device pixel on a Retina
/// display) outline, as an absolutely positioned background: add it as the
/// first child of a `relative()` element. `radius` larger than half the
/// height gives a capsule.
pub fn hairline_background(fill: Hsla, outline: Option<Hsla>, radius: Pixels) -> impl IntoElement + use<> {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let radius = radius.min(bounds.size.height / 2.);
            let (width, color) = match outline {
                Some(color) => (px(1.) / window.scale_factor(), color),
                None => (px(0.), gpui::transparent_black()),
            };
            window.paint_quad(gpui::quad(bounds, radius, fill, width, color, gpui::BorderStyle::default()));
        },
    )
    .absolute()
    .size_full()
}

/// The background of a small glass control (the sidebar's search capsule,
/// the round sidebar toggle): a fill with the dark outer hairline and the
/// light inner rim Liquid Glass draws. Add it as the first child of a
/// `relative()` element.
pub fn glass_background(fill: Hsla, radius: Pixels, cx: &App) -> impl IntoElement + use<> {
    let dark = NativeTheme::global(cx).dark;
    let (outer, rim): (Hsla, Hsla) = if dark {
        (gpui::rgba(0x00000033).into(), gpui::rgba(0xffffff38).into())
    } else {
        (gpui::rgba(0x00000014).into(), gpui::rgba(0xffffffe6).into())
    };
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let hair = px(1.) / window.scale_factor();
            let radius = radius.min(bounds.size.height / 2.);
            window.paint_quad(gpui::quad(bounds, radius, fill, hair, outer, gpui::BorderStyle::default()));
            let inner = gpui::Bounds::new(
                gpui::point(bounds.left() + hair, bounds.top() + hair),
                gpui::size(bounds.size.width - hair * 2., bounds.size.height - hair * 2.),
            );
            window.paint_quad(gpui::quad(
                inner,
                (radius - hair).max(px(0.)),
                gpui::transparent_black(),
                hair * 2.,
                rim,
                gpui::BorderStyle::default(),
            ));
        },
    )
    .absolute()
    .size_full()
}

/// `ContentUnavailableView(title, systemImage:, description:)`: the centred
/// empty state of a pane. It fills its parent and centres itself in it.
///
/// ```ignore
/// content_unavailable("waveform", "No recording selected", "Pick a recording on the left.")
/// ContentUnavailable::search("budget")                       // ContentUnavailableView.search(text:)
/// ContentUnavailable::new("Choose your recordings folder")
///     .symbol("folder.badge.questionmark")
///     .description("untype studio reads the recordings ntakker saved.")
///     .action(Button::new("choose", "Choose Folder…").style(ButtonStyle::BorderedProminent))
/// ```
pub fn content_unavailable(
    symbol: impl Into<SharedString>,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
) -> ContentUnavailable {
    ContentUnavailable::new(title).symbol(symbol).description(description)
}

#[derive(IntoElement)]
pub struct ContentUnavailable {
    title: SharedString,
    symbol: Option<SharedString>,
    description: Option<SharedString>,
    actions: Vec<AnyElement>,
}

impl ContentUnavailable {
    pub fn new(title: impl Into<SharedString>) -> Self {
        ContentUnavailable { title: title.into(), symbol: None, description: None, actions: Vec::new() }
    }

    /// `ContentUnavailableView.search(text:)`; an empty `query` gives
    /// `ContentUnavailableView.search`.
    pub fn search(query: &str) -> Self {
        let title = if query.is_empty() { "No Results".to_string() } else { format!("No Results for “{query}”") };
        ContentUnavailable::new(title).symbol("magnifyingglass").description("Check the spelling or try a new search.")
    }

    /// SwiftUI leaves the symbol out when the view is too low for it; do the
    /// same by not setting one.
    pub fn symbol(mut self, symbol: impl Into<SharedString>) -> Self {
        self.symbol = Some(symbol.into());
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// A control of the `actions:` block, under the description.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for ContentUnavailable {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = NativeTheme::global(cx);
        let text_font = Font::TITLE3;
        div().size_full().flex().flex_col().items_center().justify_center().child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .w_full()
                .max_w(px(CONTENT_UNAVAILABLE_MAX_WIDTH))
                .px(px(CONTENT_UNAVAILABLE_SIDE_PADDING))
                .text_center()
                .text_color(theme.secondary_label)
                .when_some(self.symbol, |this, symbol| {
                    this.child(
                        div().mb(px(CONTENT_UNAVAILABLE_SYMBOL_GAP)).child(
                            crate::symbols::sf_symbol(symbol)
                                .font(Font::system(CONTENT_UNAVAILABLE_SYMBOL_SIZE, gpui::FontWeight::NORMAL))
                                .fg(Fg::Tertiary),
                        ),
                    )
                })
                .child(div().native_font(text_font.bold()).child(self.title))
                .when_some(self.description, |this, description| {
                    this.child(div().mt(px(5.5)).native_font(text_font).line_height(px(20.)).child(description))
                })
                .when(!self.actions.is_empty(), |this| {
                    this.child(div().mt(px(17.5)).flex().flex_col().items_center().gap(px(8.)).children(self.actions))
                }),
        )
    }
}

const CONTENT_UNAVAILABLE_MAX_WIDTH: f32 = 420.;
const CONTENT_UNAVAILABLE_SIDE_PADDING: f32 = 24.;
const CONTENT_UNAVAILABLE_SYMBOL_SIZE: f32 = 36.;
const CONTENT_UNAVAILABLE_SYMBOL_GAP: f32 = 24.;
