//! The SwiftUI controls: `Button`, `Toggle`, `Picker`, `Menu`, `Slider`,
//! `Stepper`, `ProgressView`.
//!
//! They are `gpui_lib::controls`, which draws them; this module gives them
//! SwiftUI's names and behaviour. Borderless, plain and link buttons are
//! text and symbols in the colours of their state.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, ClickEvent, CursorStyle, ElementId, Entity, IntoElement, MouseButton, ParentElement, Pixels,
    RenderOnce, SharedString, Styled, Window, canvas, div, prelude::*, px,
};
use gpui_lib::controls::{self as drawn, Arrows, Face};

use crate::menu::NativeMenu;
use crate::overlay::Help;
use crate::symbols::{constant, sf_symbol};
use crate::theme::{NativeTheme, ink};
use crate::typography::{Fg, Font, NativeStyled};

/// `controlSize(_:)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ControlSize {
    Mini,
    Small,
    #[default]
    Regular,
}

impl ControlSize {
    /// `NSFont.systemFontSize(for:)`.
    pub fn font_size(self) -> f32 {
        match self {
            ControlSize::Mini => 9.,
            ControlSize::Small => 11.,
            ControlSize::Regular => 13.,
        }
    }
    /// The library's controls come in two sizes.
    fn is_small(self) -> bool {
        self != ControlSize::Regular
    }
}

/// One option of a [`Picker`]: words, or an SF Symbol by its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Text(SharedString),
    Symbol(SharedString),
}

impl Segment {
    fn words(&self) -> &SharedString {
        let (Segment::Text(words) | Segment::Symbol(words)) = self;
        words
    }
}

pub(crate) fn child_id(id: &ElementId, name: &'static str) -> ElementId {
    ElementId::NamedChild(Arc::new(id.clone()), name.into())
}

/// The place an element was last drawn at, for the menu that opens over it.
fn place() -> (Rc<Cell<Bounds<Pixels>>>, impl IntoElement) {
    let bounds = Rc::new(Cell::new(Bounds::default()));
    let seen = bounds.clone();
    (bounds, canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| {}).absolute().size_full())
}

/// The library's push button for a title, a symbol or both, at its own width
/// or the one given.
#[allow(clippy::too_many_arguments)]
fn push(id: ElementId, title: &SharedString, symbol: &Option<SharedString>, size: ControlSize, width: Option<Pixels>, face: Face, enabled: bool, window: &Window, cx: &App) -> gpui::Stateful<gpui::Div> {
    let small = size.is_small();
    let symbol = symbol.as_ref().map(|name| constant(name));
    let words = (!title.is_empty()).then(|| title.clone());
    let own = words.as_ref().map(|words| drawn::words_width(words, if small { drawn::SUBHEADLINE } else { drawn::BODY }, window));
    let width = width.map(f32::from).unwrap_or_else(|| f32::from(drawn::push_size(symbol, own, small).width));
    drawn::push_button(id, symbol, words, None, width, small, face, enabled, &ink(window, cx))
}

/// `true` while the left button is held on the element with this id.
fn pressed_state(id: &ElementId, window: &mut Window, cx: &mut App) -> Entity<bool> {
    window.use_keyed_state(child_id(id, "pressed"), cx, |_, _| false)
}

fn track_press<E: StatefulInteractiveElement + InteractiveElement>(element: E, pressed: &Entity<bool>) -> E {
    let (down, up, out) = (pressed.clone(), pressed.clone(), pressed.clone());
    element
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            down.update(cx, |value, cx| {
                *value = true;
                cx.notify();
            })
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            up.update(cx, |value, cx| {
                if *value {
                    *value = false;
                    cx.notify();
                }
            })
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            out.update(cx, |value, cx| {
                if *value {
                    *value = false;
                    cx.notify();
                }
            })
        })
}

/// `buttonStyle(_:)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ButtonStyle {
    /// The default on macOS: the grey push button.
    #[default]
    Bordered,
    /// `.borderedProminent`: accent-filled.
    BorderedProminent,
    /// `.borderless`: label only, in the secondary colour, darker while pressed.
    Borderless,
    /// `.plain`: label only, no state colours.
    Plain,
    /// `.link`.
    Link,
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// SwiftUI `Button`.
///
/// ```ignore
/// Button::new("stop", "Stop").on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
/// Button::new("join", "Join").style(ButtonStyle::BorderedProminent).disabled(!ready)
/// Button::new("small", "Show File").control_size(ControlSize::Small)
/// Button::new("parts", "Join the 3 Parts…").symbol("rectangle.stack.badge.plus")   // Label(title, systemImage:)
/// Button::icon("rescan", "arrow.clockwise").style(ButtonStyle::Borderless).help("Rescan the library")
/// Button::new("rename", "Rename").default_action()                                 // .keyboardShortcut(.defaultAction)
/// ```
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    title: SharedString,
    symbol: Option<SharedString>,
    style: ButtonStyle,
    size: ControlSize,
    disabled: bool,
    default_action: bool,
    width: Option<Pixels>,
    font: Option<Font>,
    fg: Option<Fg>,
    help: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Button {
            id: id.into(),
            title: title.into(),
            symbol: None,
            style: ButtonStyle::Bordered,
            size: ControlSize::Regular,
            disabled: false,
            default_action: false,
            width: None,
            font: None,
            fg: None,
            help: None,
            on_click: None,
        }
    }
    /// A button whose label is only an SF Symbol (`Button { Image(systemName:) }`).
    pub fn icon(id: impl Into<ElementId>, symbol: impl Into<SharedString>) -> Self {
        Button::new(id, "").symbol(symbol)
    }
    /// Adds a leading SF Symbol: `Label(title, systemImage: symbol)`.
    pub fn symbol(mut self, symbol: impl Into<SharedString>) -> Self {
        self.symbol = Some(symbol.into());
        self
    }
    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// `.keyboardShortcut(.defaultAction)`: draws the accent-filled default
    /// button. The Return key itself is bound by the enclosing sheet or view.
    pub fn default_action(mut self) -> Self {
        self.default_action = true;
        self
    }
    /// The width of a bordered button; a longer title is cut ("Show in…").
    /// SwiftUI's `HStack` gives a `Button` less than its fitting width when
    /// the row is full.
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }
    /// The font of a borderless / plain / link label (bordered buttons use
    /// the control size's system font, as in AppKit).
    pub fn font(mut self, font: impl Into<Font>) -> Self {
        self.font = Some(font.into());
        self
    }
    /// The label colour of a borderless / plain button.
    pub fn fg(mut self, fg: impl Into<Fg>) -> Self {
        self.fg = Some(fg.into());
        self
    }
    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pressed_entity = pressed_state(&self.id, window, cx);
        let pressed = *pressed_entity.read(cx) && !self.disabled;
        let mut element = div().id(self.id.clone()).flex_none();
        match self.style {
            ButtonStyle::Bordered | ButtonStyle::BorderedProminent => {
                let filled = self.default_action || self.style == ButtonStyle::BorderedProminent;
                let face = if filled { Face::Default } else { Face::Plain };
                element = push(self.id.clone(), &self.title, &self.symbol, self.size, self.width, face, !self.disabled, window, cx);
            }
            ButtonStyle::Borderless | ButtonStyle::Plain | ButtonStyle::Link => {
                let theme = NativeTheme::global(cx);
                let color = match (self.style, self.disabled, pressed) {
                    (_, true, _) => theme.tertiary_label,
                    (ButtonStyle::Link, _, false) => theme.link,
                    (ButtonStyle::Link, _, true) => theme.link.opacity(0.6),
                    (ButtonStyle::Plain, _, false) => self.fg.map(|f| f.resolve(cx)).unwrap_or(theme.label),
                    (ButtonStyle::Plain, _, true) => self.fg.map(|f| f.resolve(cx)).unwrap_or(theme.label).opacity(0.6),
                    (_, _, false) => self.fg.map(|f| f.resolve(cx)).unwrap_or(theme.secondary_label),
                    (_, _, true) => self.fg.map(|f| f.resolve(cx)).unwrap_or(theme.label),
                };
                let font = self.font.unwrap_or(Font::system(self.size.font_size(), gpui::FontWeight::NORMAL));
                element = element
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .native_font(font)
                    .text_color(color)
                    .when(self.style == ButtonStyle::Link && !self.disabled, |this| this.cursor(CursorStyle::PointingHand))
                    .when_some(self.symbol.clone(), |this, symbol| this.child(sf_symbol(symbol)))
                    .when(!self.title.is_empty(), |this| this.child(self.title.clone()));
            }
        }
        if !self.disabled {
            element = track_press(element, &pressed_entity);
            if let Some(handler) = self.on_click {
                // GPUI reports a click of any mouse button; a button's action is the primary one's.
                element = element.on_click(move |event, window, cx| {
                    if event.standard_click() {
                        handler(event, window, cx)
                    }
                });
            }
        }
        element.when_some(self.help, |this, help| this.help(help))
    }
}

/// `toggleStyle(_:)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToggleStyle {
    /// The default outside a `Form` on macOS.
    #[default]
    Checkbox,
    /// The default inside a grouped `Form`.
    Switch,
    /// `.toggleStyle(.button)`.
    Button,
}

/// SwiftUI `Toggle`.
///
/// ```ignore
/// Toggle::new("skip", "Skip cuts", self.skip_cuts).on_toggle(cx.listener(|this, on, _, cx| { this.skip_cuts = *on; cx.notify(); }))
/// Toggle::new("auto", "", settings.auto_update).style(ToggleStyle::Switch)        // label supplied by the Form row
/// Toggle::new("follow", "Follow", self.follow).style(ToggleStyle::Button).symbol("scope")
/// ```
#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    title: SharedString,
    symbol: Option<SharedString>,
    on: bool,
    style: ToggleStyle,
    size: ControlSize,
    disabled: bool,
    help: Option<SharedString>,
    on_toggle: Option<Rc<dyn Fn(&bool, &mut Window, &mut App)>>,
}

impl Toggle {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, on: bool) -> Self {
        Toggle {
            id: id.into(),
            title: title.into(),
            symbol: None,
            on,
            style: ToggleStyle::Checkbox,
            size: ControlSize::Regular,
            disabled: false,
            help: None,
            on_toggle: None,
        }
    }
    pub fn style(mut self, style: ToggleStyle) -> Self {
        self.style = style;
        self
    }
    pub fn symbol(mut self, symbol: impl Into<SharedString>) -> Self {
        self.symbol = Some(symbol.into());
        self
    }
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }
    /// Called with the new value.
    pub fn on_toggle(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ink = ink(window, cx);
        let able = !self.disabled;
        let mut element = match self.style {
            ToggleStyle::Button => {
                let face = if self.on { Face::On } else { Face::Plain };
                push(self.id.clone(), &self.title, &self.symbol, self.size, None, face, able, window, cx)
            }
            ToggleStyle::Switch if self.size == ControlSize::Mini => {
                drawn::mini_switch(self.id.clone(), self.on, able, self.title.clone(), &ink)
            }
            ToggleStyle::Switch => drawn::switch_of(self.id.clone(), self.on, None, able, self.title.clone(), &ink),
            ToggleStyle::Checkbox => {
                let font = Font::system(self.size.font_size(), gpui::FontWeight::NORMAL);
                font.apply(drawn::check(self.id.clone(), self.on, able, self.title.clone(), &ink))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .whitespace_nowrap()
                    .text_color(if able { ink.label } else { ink.tertiary })
                    .when(!self.title.is_empty(), |this| this.child(self.title.clone()))
            }
        };
        if able && let Some(handler) = self.on_toggle {
            let new_value = !self.on;
            element = element.on_click(move |event, window, cx| {
                if event.standard_click() {
                    handler(&new_value, window, cx)
                }
            });
        }
        element.when_some(self.help, |this, help| this.help(help))
    }
}

/// `pickerStyle(_:)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PickerStyle {
    /// The pop-up button (`.menu`, the macOS default).
    #[default]
    Menu,
    Segmented,
    /// The pop-up in a row of a grouped `Form`: no frame, the value and the
    /// arrows in a round button.
    Row,
}

/// SwiftUI `Picker` (label hidden; put the label beside it or use a `Form` row).
///
/// ```ignore
/// Picker::new("speed", ["0.75×", "1×", "1.25×", "2×"], 1).width(px(70.)).on_change(cx.listener(|this, ix, _, cx| …))
/// Picker::new("tab", ["Meetings (3)", "Videos (0)"], 0).style(PickerStyle::Segmented)
/// Picker::symbols("pane", ["bubble.left.and.text.bubble.right", "list.bullet.clipboard"], 1)
///     .segment_help(["Ask", "Minutes"])
/// ```
#[derive(IntoElement)]
pub struct Picker {
    id: ElementId,
    options: Vec<Segment>,
    selected: Option<usize>,
    style: PickerStyle,
    size: ControlSize,
    disabled: bool,
    width: Option<Pixels>,
    help: Option<SharedString>,
    segment_help: Vec<SharedString>,
    on_change: Option<Rc<dyn Fn(&usize, &mut Window, &mut App)>>,
}

impl Picker {
    pub fn new<S: Into<SharedString>>(id: impl Into<ElementId>, options: impl IntoIterator<Item = S>, selected: usize) -> Self {
        Picker {
            id: id.into(),
            options: options.into_iter().map(|o| Segment::Text(o.into())).collect(),
            selected: Some(selected),
            style: PickerStyle::Menu,
            size: ControlSize::Regular,
            disabled: false,
            width: None,
            help: None,
            segment_help: Vec::new(),
            on_change: None,
        }
    }
    /// A segmented picker whose segments are SF Symbols.
    pub fn symbols<S: Into<SharedString>>(id: impl Into<ElementId>, symbols: impl IntoIterator<Item = S>, selected: usize) -> Self {
        let mut picker = Picker::new(id, Vec::<SharedString>::new(), selected).style(PickerStyle::Segmented);
        picker.options = symbols.into_iter().map(|s| Segment::Symbol(s.into())).collect();
        picker
    }
    /// No option selected (a binding whose value matches no tag).
    pub fn no_selection(mut self) -> Self {
        self.selected = None;
        self
    }
    pub fn style(mut self, style: PickerStyle) -> Self {
        self.style = style;
        self
    }
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// `.frame(width:)` of a pop-up picker. Without it the button fits the selected title.
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }
    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }
    /// One `.help` per segment (segmented style).
    pub fn segment_help<S: Into<SharedString>>(mut self, help: impl IntoIterator<Item = S>) -> Self {
        self.segment_help = help.into_iter().map(Into::into).collect();
        self
    }
    /// Called with the index of the chosen option.
    pub fn on_change(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Picker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ink = ink(window, cx);
        let (small, able) = (self.size.is_small(), !self.disabled);
        let points = if small { drawn::SUBHEADLINE } else { drawn::BODY };
        match self.style {
            PickerStyle::Segmented => {
                let symbols = self.options.iter().all(|option| matches!(option, Segment::Symbol(_)));
                let (track, parts) = if symbols {
                    // A screen reader says the segment's help, which is its name.
                    let named: Vec<(&'static str, SharedString)> = self
                        .options
                        .iter()
                        .enumerate()
                        .map(|(ix, option)| (constant(option.words()), self.segment_help.get(ix).cloned().unwrap_or_default()))
                        .collect();
                    drawn::symbol_segments("segment", &named, self.selected, able, &ink)
                } else {
                    let words: Vec<SharedString> = self.options.iter().map(|option| option.words().clone()).collect();
                    // Every segment is as wide as the widest needs.
                    let widest = words.iter().map(|words| drawn::segment_width(drawn::words_width(words, points, window), small)).fold(0., f32::max);
                    drawn::segments("segment", &words, &vec![widest; words.len()], self.selected, small, able, &ink)
                };
                let (handler, help) = (self.on_change, self.segment_help);
                let parts = parts.into_iter().enumerate().map(|(ix, part)| {
                    let handler = handler.clone().filter(|_| able);
                    part.when_some(handler, |part, handler| {
                        part.on_mouse_down(MouseButton::Left, move |_, window, cx| handler(&ix, window, cx))
                    })
                    .when_some(help.get(ix).cloned(), |part, help| part.help(help))
                });
                div()
                    .id(self.id)
                    .flex_none()
                    .child(track.children(parts))
                    .when_some(self.help, |this, help| this.help(help))
                    .into_any_element()
            }
            PickerStyle::Menu | PickerStyle::Row => {
                let title = self.selected.and_then(|ix| self.options.get(ix)).map(|option| option.words().clone()).unwrap_or_default();
                // As NSPopUpButton: wide enough for the widest option, whichever is selected.
                let width = self.width.map(f32::from).unwrap_or_else(|| {
                    let widest = self.options.iter().map(|option| drawn::words_width(option.words(), points, window)).fold(0., f32::max);
                    f32::from(drawn::menu_button_size(widest, small).width)
                });
                let (bounds, seen) = place();
                let (options, selected, handler) = (self.options, self.selected, self.on_change);
                let shown = match self.style {
                    PickerStyle::Row => drawn::row_popup(self.id, title, able, &ink),
                    _ => drawn::menu_button(self.id, title, Arrows::UpDown, width, small, able, &ink),
                };
                shown
                    .relative()
                    .child(seen)
                    .when(able, |this| {
                        this.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            let mut menu = NativeMenu::new().font_size(points);
                            for (ix, option) in options.iter().enumerate() {
                                let handler = handler.clone();
                                menu = menu.checked_item(option.words().clone(), Some(ix) == selected, move |window, cx| {
                                    if let Some(handler) = &handler {
                                        handler(&ix, window, cx);
                                    }
                                });
                            }
                            menu.show_over(bounds.get(), selected, window, cx);
                        })
                    })
                    .when_some(self.help, |this, help| this.help(help))
                    .into_any_element()
            }
        }
    }
}

/// SwiftUI `Menu { … } label: { Label(title, systemImage:) }`: a pull-down
/// button that shows a native menu under it.
///
/// ```ignore
/// MenuButton::new("speakers", "Speakers").symbol("person.2").menu(move |_, _| {
///     NativeMenu::new().checked_item("Speaker 1", true, …).separator().item("Show everyone", …)
/// })
/// ```
#[derive(IntoElement)]
pub struct MenuButton {
    id: ElementId,
    title: SharedString,
    symbol: Option<SharedString>,
    size: ControlSize,
    disabled: bool,
    help: Option<SharedString>,
    build: Option<Rc<dyn Fn(&mut Window, &mut App) -> NativeMenu>>,
}

impl MenuButton {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        MenuButton { id: id.into(), title: title.into(), symbol: None, size: ControlSize::Regular, disabled: false, help: None, build: None }
    }
    pub fn symbol(mut self, symbol: impl Into<SharedString>) -> Self {
        self.symbol = Some(symbol.into());
        self
    }
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }
    /// Builds the menu each time the button is pressed.
    pub fn menu(mut self, build: impl Fn(&mut Window, &mut App) -> NativeMenu + 'static) -> Self {
        self.build = Some(Rc::new(build));
        self
    }
}

impl RenderOnce for MenuButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (bounds, seen) = place();
        let (build, able) = (self.build, !self.disabled);
        drawn::button_with(self.id, self.symbol.as_ref().map(|name| constant(name)), self.title, true, self.size.is_small(), drawn::Push::Plain, able, &ink(window, cx))
            .relative()
            .child(seen)
            .when(able, |this| {
                this.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    if let Some(build) = &build {
                        build(window, cx).show_below(bounds.get(), window, cx);
                    }
                })
            })
            .when_some(self.help, |this, help| this.help(help))
    }
}

/// SwiftUI `Slider(value:in:step:)`. Fills the width it is given.
///
/// ```ignore
/// Slider::new("echo", self.strength, 0.0..=1.0).step(0.05).on_change(cx.listener(|this, value, _, cx| { this.strength = *value; cx.notify(); }))
/// ```
#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    value: f64,
    min: f64,
    max: f64,
    step: Option<f64>,
    disabled: bool,
    on_change: Option<Rc<dyn Fn(&f64, &mut Window, &mut App)>>,
}

impl Slider {
    pub fn new(id: impl Into<ElementId>, value: f64, range: std::ops::RangeInclusive<f64>) -> Self {
        Slider { id: id.into(), value, min: *range.start(), max: *range.end(), step: None, disabled: false, on_change: None }
    }
    /// `step:`. A stepped slider snaps to the steps and shows tick marks, as in SwiftUI.
    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_change(mut self, handler: impl Fn(&f64, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (min, step) = (self.min, self.step);
        let span = (self.max - self.min).max(f64::EPSILON);
        let ticks = step.map(|step| ((span / step).round() as usize + 1).min(200)).unwrap_or(0);
        let handler = self.on_change;
        let ink = ink(window, cx);
        drawn::slider(
            self.id,
            (self.value - min) / span,
            ticks,
            !self.disabled,
            "",
            &ink,
            move |fraction, window, cx| {
                let mut value = min + fraction * span;
                if let Some(step) = step {
                    value = min + ((value - min) / step).round() * step;
                }
                if let Some(handler) = &handler {
                    handler(&value, window, cx);
                }
            },
            window,
            cx,
        )
    }
}

/// SwiftUI `Stepper` with its label hidden: the up/down arrows only.
///
/// ```ignore
/// Stepper::new("offset").on_step(cx.listener(|this, direction, _, cx| { this.offset += 0.25 * *direction as f64; cx.notify(); }))
/// ```
#[derive(IntoElement)]
pub struct Stepper {
    id: ElementId,
    disabled: bool,
    on_step: Option<Rc<dyn Fn(&i32, &mut Window, &mut App)>>,
}

impl Stepper {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Stepper { id: id.into(), disabled: false, on_step: None }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// Called with `+1` (up arrow) or `-1` (down arrow); apply step and range yourself.
    pub fn on_step(mut self, handler: impl Fn(&i32, &mut Window, &mut App) + 'static) -> Self {
        self.on_step = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Stepper {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let able = !self.disabled;
        let (frame, up, down) = drawn::stepper_of("up", "down", (able, able), &ink(window, cx));
        let handler = self.on_step.filter(|_| able);
        let half = |half: gpui::Stateful<gpui::Div>, direction: i32| {
            half.when_some(handler.clone(), |half, handler| {
                half.on_mouse_down(MouseButton::Left, move |_, window, cx| handler(&direction, window, cx))
            })
        };
        div().id(self.id).flex_none().child(frame.child(half(up, 1)).child(half(down, -1)))
    }
}

/// SwiftUI `ProgressView`.
///
/// ```ignore
/// ProgressView::linear(Some(0.4))                 // ProgressView(value: 0.4)
/// ProgressView::linear(None)                      // indeterminate bar
/// ProgressView::spinner().control_size(ControlSize::Small)
/// ProgressView::circular(0.6).control_size(ControlSize::Small)
/// ```
#[derive(IntoElement)]
pub struct ProgressView {
    kind: ProgressKind,
    size: ControlSize,
}

#[derive(Clone, Copy)]
enum ProgressKind {
    Linear(Option<f32>),
    Spinner,
    Circular(f32),
}

impl ProgressView {
    /// A bar that fills the width it is given (limit it with a parent `max_w`).
    pub fn linear(value: Option<f32>) -> Self {
        ProgressView { kind: ProgressKind::Linear(value), size: ControlSize::Regular }
    }
    /// The indeterminate spinner (`ProgressView()`).
    pub fn spinner() -> Self {
        ProgressView { kind: ProgressKind::Spinner, size: ControlSize::Regular }
    }
    /// `ProgressView(value:).progressViewStyle(.circular)`.
    pub fn circular(value: f32) -> Self {
        ProgressView { kind: ProgressKind::Circular(value), size: ControlSize::Regular }
    }
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for ProgressView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ink = ink(window, cx);
        // The room AppKit gives the control: its bar is 8 pt high in it.
        let row = || div().w_full().min_w(px(20.)).h(px(if self.size.is_small() { 12. } else { 20. })).flex().items_center();
        let side = match self.size {
            ControlSize::Mini => 10.,
            ControlSize::Small => 16.,
            ControlSize::Regular => 32.,
        };
        match self.kind {
            ProgressKind::Linear(Some(value)) => row().child(drawn::progress_across(value, &ink)).into_any_element(),
            ProgressKind::Linear(None) => row().child(drawn::progress_sweep("sweep", &ink)).into_any_element(),
            ProgressKind::Circular(value) => drawn::progress_ring(value, side, &ink).into_any_element(),
            ProgressKind::Spinner => drawn::turning_of("spinner", side, &ink, window, cx).into_any_element(),
        }
    }
}
