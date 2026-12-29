//! The GPUI view of a [`ScrollPane`]: the rows of
//! `Sources/NtakkerSettingsUI/SettingsRowHelpers.swift`, `ApiKeyStatusRow.swift`
//! and the two read-only rows of the Asking and Azure realtime panes, drawn
//! with the layout of their SwiftUI bodies.
//!
//! The view owns what SwiftUI keeps per row outside its `@State` values: the
//! text field of each row and the three timers (the 600 ms debounce, the
//! clearing of a text row's "Saved" badge, the number rows' saved flash).
//! Everything else is in the model.

use std::collections::HashMap;

use gpui::{
    AnyElement, Context, Entity, FontWeight, IntoElement, ParentElement, Render, Styled, Subscription, Window, div,
    prelude::*, px,
};
use native_look::layout::hairline_background;
use native_look::prelude::*;

use crate::api_key_status_chip::ApiKeyStatusChip;
use crate::api_key_status_row::ApiKeyStatusRow;
use crate::panes::asking_settings_view::AskingSettingsView;
use crate::panes::scroll_pane::{PaneEntry, PaneItem, PendingEffect, ScrollPane};
use crate::settings_row_helpers::{
    DEBOUNCE, NumberBadge, RowEffects, SAVED_FLASH, SaveState, SettingsTextRow, TEXT_FEEDBACK_CLEAR,
};

/// What a [`ScrollPaneView`] shows.
pub enum PaneModel {
    /// A pane that is only rows.
    Rows(ScrollPane),
    /// The Asking pane: rows, plus the provider that decides which.
    Asking(AskingSettingsView),
}

impl PaneModel {
    pub fn pane(&self) -> &ScrollPane {
        match self {
            PaneModel::Rows(pane) => pane,
            PaneModel::Asking(asking) => asking.pane(),
        }
    }

    pub fn pane_mut(&mut self) -> &mut ScrollPane {
        match self {
            PaneModel::Rows(pane) => pane,
            PaneModel::Asking(asking) => asking.pane_mut(),
        }
    }
}

/// How the rows are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowLayout {
    /// In the pane's own `ScrollView { VStack(spacing: 16) }`.
    Scroll,
    /// As rows of a grouped `Form` section, which the host view draws
    /// (`row_element`). There a `TextField` shows its title in front of the
    /// field, which in `SettingsTextRow` is the placeholder.
    Form,
}

pub struct ScrollPaneView {
    model: PaneModel,
    layout: RowLayout,
    inputs: HashMap<u64, (Entity<InputState>, Subscription)>,
    scroll: gpui::ScrollHandle,
}

impl ScrollPaneView {
    /// Creates the view and runs the pane's `.onAppear`: the rows load their
    /// values and, as in Swift, some write to the file (see
    /// `settings_row_helpers`).
    pub fn new(model: PaneModel, layout: RowLayout, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = ScrollPaneView { model, layout, inputs: HashMap::new(), scroll: gpui::ScrollHandle::new() };
        let pending = match &mut this.model {
            PaneModel::Rows(pane) => pane.appear(),
            PaneModel::Asking(asking) => asking.appear(),
        };
        this.sync_inputs(window, cx);
        this.start(pending, window, cx);
        this
    }

    pub fn model(&self) -> &PaneModel {
        &self.model
    }

    /// One text field per row that has one; fields of rows that are gone
    /// are dropped, the placeholder of a kept one is refreshed.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted: Vec<(u64, String, String, bool)> = self
            .model
            .pane()
            .entries()
            .iter()
            .filter_map(|entry| match &entry.item {
                PaneItem::TextRow(row) => Some((entry.id, row.placeholder.clone(), row.typed().to_string(), false)),
                PaneItem::IntRow(row) => Some((entry.id, row.default_placeholder(), row.raw().to_string(), false)),
                PaneItem::FloatRow(row) => Some((entry.id, row.default_placeholder(), row.raw().to_string(), false)),
                PaneItem::KeyField(field) => Some((entry.id, field.edit_placeholder(), String::new(), true)),
                _ => None,
            })
            .collect();
        self.inputs.retain(|id, _| wanted.iter().any(|(wanted_id, ..)| wanted_id == id));
        for (id, placeholder, value, masked) in wanted {
            if let Some((input, _)) = self.inputs.get(&id) {
                input.update(cx, |state, cx| state.set_placeholder(placeholder, window, cx));
                continue;
            }
            // In a form the placeholder is drawn in front of the field.
            let shown = if self.layout == RowLayout::Form && !masked { String::new() } else { placeholder };
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder(shown).default_value(value).masked(masked));
            let subscription = cx.subscribe_in(&input, window, move |this, state, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Change => {
                        let text = state.read(cx).value().to_string();
                        let effects = this.model.pane_mut().text_changed(id, &text);
                        this.schedule(id, effects, window, cx);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        let effects = this.model.pane_mut().submit(id);
                        this.schedule(id, effects, window, cx);
                        cx.notify();
                    }
                    _ => {}
                }
            });
            self.inputs.insert(id, (input, subscription));
        }
    }

    fn start(&mut self, pending: Vec<PendingEffect>, window: &mut Window, cx: &mut Context<Self>) {
        for effect in pending {
            self.schedule(effect.row, effect.effects, window, cx);
        }
    }

    /// Starts the timers a row asked for.
    fn schedule(&mut self, row: u64, effects: RowEffects, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(token) = effects.debounce {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(DEBOUNCE).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let effects = this.model.pane_mut().debounce_elapsed(row, token);
                    this.schedule(row, effects, window, cx);
                    cx.notify();
                });
            })
            .detach();
        }
        if let Some(snapshot) = effects.feedback_clear {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(TEXT_FEEDBACK_CLEAR).await;
                let _ = this.update_in(cx, |this, _, cx| {
                    this.model.pane_mut().feedback_clear_elapsed(row, &snapshot);
                    cx.notify();
                });
            })
            .detach();
        }
        if effects.saved_flash {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(SAVED_FLASH).await;
                let _ = this.update_in(cx, |this, _, cx| {
                    this.model.pane_mut().saved_flash_elapsed(row);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn clear_input(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((input, _)) = self.inputs.get(&id) {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
    }

    // MARK: - Drawing

    fn label(label: &str, min_width: f32) -> gpui::Div {
        div().flex_none().min_w(px(min_width)).child(label.to_string())
    }

    fn caption(content: &str, fg: Fg) -> AnyElement {
        div().w_full().child(text(content.to_string()).font(Font::CAPTION).fg(fg)).into_any_element()
    }

    fn dot(id: u64, color: gpui::Hsla, help: &'static str) -> AnyElement {
        div().id(("badge", id as usize)).flex_none().size(px(6.)).rounded_full().bg(color).help(help).into_any_element()
    }

    fn symbol_badge(id: u64, symbol: &'static str, fg: Fg, help: &'static str) -> AnyElement {
        div().id(("badge", id as usize)).flex_none().child(sf_symbol(symbol).fg(fg)).help(help).into_any_element()
    }

    fn text_badge(id: u64, state: &SaveState, cx: &Context<Self>) -> AnyElement {
        let theme = NativeTheme::global(cx);
        let help = SettingsTextRow::badge_help(state);
        match state {
            SaveState::Clean => Self::dot(id, theme.gray.opacity(0.5), help),
            SaveState::Dirty => Self::dot(id, theme.orange, help),
            SaveState::Saved => Self::symbol_badge(id, "checkmark.circle.fill", Fg::Green, help),
            SaveState::Error(_) => Self::symbol_badge(id, "exclamationmark.triangle.fill", Fg::Red, help),
        }
    }

    fn number_badge(id: u64, badge: NumberBadge, cx: &Context<Self>) -> AnyElement {
        let theme = NativeTheme::global(cx);
        match badge {
            NumberBadge::Error => Self::symbol_badge(id, "exclamationmark.triangle.fill", Fg::Red, ""),
            NumberBadge::Saved => Self::symbol_badge(id, "checkmark.circle.fill", Fg::Green, ""),
            NumberBadge::Dirty => Self::dot(id, theme.orange, ""),
            NumberBadge::Clean => Self::dot(id, theme.gray.opacity(0.5), ""),
        }
    }

    fn row_stack() -> gpui::Div {
        div().flex().flex_col().items_start().gap(px(2.)).w_full()
    }

    fn row_line() -> gpui::Div {
        hstack().gap(px(12.)).w_full()
    }

    fn input(&self, id: u64) -> Option<Entity<InputState>> {
        self.inputs.get(&id).map(|(input, _)| input.clone())
    }

    fn number_row(
        &self,
        id: u64,
        label: &str,
        badge: NumberBadge,
        help: Option<&str>,
        error: Option<&str>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut line = Self::row_line().child(Self::label(label, 140.));
        if let Some(input) = self.input(id) {
            line = line.child(div().flex_none().w(px(120.)).child(TextField::new(&input)));
        }
        Self::row_stack()
            .child(line.child(Self::number_badge(id, badge, cx)).child(spacer()))
            .when_some(help, |this, help| this.child(Self::caption(help, Fg::Secondary)))
            .when_some(error, |this, error| this.child(Self::caption(error, Fg::Red)))
            .into_any_element()
    }

    fn key_field(&self, id: u64, entry: &PaneEntry, cx: &mut Context<Self>) -> AnyElement {
        let PaneItem::KeyField(field) = &entry.item else { return div().into_any_element() };
        let theme = NativeTheme::global(cx).clone();
        let resolved = field.resolved_key();
        let present = ApiKeyStatusRow::is_present(resolved);
        let mono = Font::system(11.5, FontWeight::NORMAL).monospaced();
        let field_box = || {
            div().relative().flex_1().min_w_0().px(px(8.)).py(px(4.)).child(hairline_background(
                theme.text_background,
                Some(theme.separator),
                px(5.),
            ))
        };
        let body = if field.row.is_editing() {
            let mut line = hstack().gap(px(5.)).w_full();
            if let Some(input) = self.input(id) {
                line = line.child(field_box().child(TextField::new(&input).style(TextFieldStyle::Plain).font(mono)));
            }
            line.child(
                Button::new(("key-save", id as usize), "Save")
                    .control_size(ControlSize::Small)
                    .disabled(!field.row.can_save())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(PaneItem::KeyField(field)) = this.model.pane_mut().item_mut(id) {
                            field.save_draft();
                        }
                        this.clear_input(id, window, cx);
                        cx.notify();
                    })),
            )
            .child(Button::new(("key-cancel", id as usize), "Cancel").control_size(ControlSize::Small).on_click(
                cx.listener(move |this, _, window, cx| {
                    if let Some(PaneItem::KeyField(field)) = this.model.pane_mut().item_mut(id) {
                        field.row.cancel();
                    }
                    this.clear_input(id, window, cx);
                    cx.notify();
                }),
            ))
        } else {
            hstack()
                .gap(px(5.))
                .w_full()
                .child(field_box().child(
                    text(ApiKeyStatusRow::collapsed_text(resolved))
                        .font(mono)
                        .fg(if present { Fg::Primary } else { Fg::Tertiary })
                        .line_limit(1),
                ))
                .child(
                    Button::new(("key-edit", id as usize), ApiKeyStatusRow::collapsed_button(resolved))
                        .control_size(ControlSize::Small)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(PaneItem::KeyField(field)) = this.model.pane_mut().item_mut(id) {
                                field.row.begin_editing();
                            }
                            this.clear_input(id, window, cx);
                            cx.notify();
                        })),
                )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .w_full()
            .py(px(2.))
            .child(
                hstack()
                    .w_full()
                    .child(
                        text(ApiKeyStatusRow::header(&field.provider_display_name()))
                            .font(Font::system(11., FontWeight::SEMIBOLD))
                            .fg(Fg::Secondary),
                    )
                    .child(spacer())
                    .child(ApiKeyStatusChip::new(present)),
            )
            .child(body)
            .into_any_element()
    }

    fn text_row(&self, id: u64, row: &SettingsTextRow, cx: &Context<Self>) -> AnyElement {
        let state = row.state();
        let mut line = Self::row_line().child(Self::label(&row.label, 140.));
        if let Some(input) = self.input(id) {
            line = match self.layout {
                RowLayout::Scroll => line.child(div().flex_1().min_w_0().child(TextField::new(&input))),
                // `TextField(placeholder, text:)` in a grouped form: the
                // title, then the field over a little more than half of
                // what the label leaves. A title that does not fit beside
                // the field on one line goes above it, and the field then
                // takes the whole width (seen in the Swift app: Studio ▸
                // Calendar command). The title's grow factor keeps the
                // field at its 55 % while they share a line.
                RowLayout::Form => line.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap_x(px(8.))
                        .gap_y(px(6.))
                        .child(div().flex_grow(1000.).flex_shrink(1.).min_w_0().child(text(row.placeholder.clone())))
                        .child(
                            div()
                                .flex_basis(gpui::relative(0.55))
                                .flex_grow(1.)
                                .flex_shrink_0()
                                .min_w_0()
                                .child(TextField::new(&input)),
                        ),
                ),
            };
        }
        let error = match &state {
            SaveState::Error(message) => Some(message.clone()),
            _ => None,
        };
        Self::row_stack()
            .child(line.child(Self::text_badge(id, &state, cx)))
            .when_some(row.help_text.as_deref(), |this, help| this.child(Self::caption(help, Fg::Secondary)))
            .when_some(error, |this, error| this.child(Self::caption(&error, Fg::Red)))
            .into_any_element()
    }

    fn entry_element(&self, entry: &PaneEntry, cx: &mut Context<Self>) -> AnyElement {
        let id = entry.id;
        match &entry.item {
            PaneItem::Title(title) => {
                div().pb(px(4.)).child(text(title.clone()).font(Font::TITLE2.bold())).into_any_element()
            }
            PaneItem::Callout(content) => {
                div().w_full().child(text(content.clone()).font(Font::CALLOUT).fg(Fg::Secondary)).into_any_element()
            }
            PaneItem::HelperText(content) => {
                div().w_full().pb(px(4.)).child(text(content.clone()).font(Font::CAPTION).fg(Fg::Secondary)).into_any_element()
            }
            PaneItem::Caption(content) => Self::caption(content, Fg::Secondary),
            PaneItem::SectionHeader(title) => {
                div().pt(px(8.)).child(text(title.clone()).font(Font::HEADLINE)).into_any_element()
            }
            PaneItem::Divider => div().w_full().py(px(4.)).child(divider(cx)).into_any_element(),
            PaneItem::TextRow(row) => self.text_row(id, row, cx),
            PaneItem::IntRow(row) => {
                self.number_row(id, &row.label, row.badge(), row.help_text.as_deref(), row.error_text(), cx)
            }
            PaneItem::FloatRow(row) => {
                self.number_row(id, &row.label, row.badge(), row.help_text.as_deref(), row.error_text(), cx)
            }
            PaneItem::ToggleRow(row) => Self::row_stack()
                .child(
                    Self::row_line().child(Self::label(&row.label, 140.)).child(spacer()).child(
                        Toggle::new(("toggle", id as usize), "", row.value()).style(ToggleStyle::Checkbox).on_toggle(
                            cx.listener(move |this, on: &bool, _, cx| {
                                this.model.pane_mut().toggle(id, *on);
                                cx.notify();
                            }),
                        ),
                    ),
                )
                .when_some(row.help_text.as_deref(), |this, help| this.child(Self::caption(help, Fg::Secondary)))
                .into_any_element(),
            PaneItem::PickerRow(row) => {
                let labels: Vec<String> = row.options.iter().map(|o| o.display_name.clone()).collect();
                let selected = row.selected_index();
                let mut picker = Picker::new(("picker", id as usize), labels, selected.unwrap_or(0));
                if selected.is_none() {
                    picker = picker.no_selection();
                }
                Self::row_stack()
                    .child(Self::row_line().child(Self::label(&row.label, 140.)).child(spacer()).child(
                        picker.on_change(cx.listener(move |this, index: &usize, _, cx| {
                            this.model.pane_mut().select(id, *index);
                            cx.notify();
                        })),
                    ))
                    .when_some(row.help_text.as_deref(), |this, help| this.child(Self::caption(help, Fg::Secondary)))
                    .into_any_element()
            }
            PaneItem::KeyField(_) => self.key_field(id, entry, cx),
            PaneItem::KeyValueRow { label, value } => Self::row_line()
                .child(Self::label(label, 140.))
                .child(text(value.clone()).fg(Fg::Secondary))
                .child(spacer())
                .into_any_element(),
            PaneItem::KeyStatusRow { label, configured, hint } => {
                let (symbol, title, fg) =
                    if *configured { ("checkmark.circle.fill", "Configured", Fg::Green) } else { ("circle", "Not set", Fg::Secondary) };
                Self::row_stack()
                    .child(
                        Self::row_line()
                            .child(
                                div().flex_none().min_w(px(220.)).child(
                                    text(label.clone()).font(Font::BODY.monospaced()),
                                ),
                            )
                            .child(spacer())
                            .child(
                                hstack()
                                    .gap(px(4.))
                                    .flex_none()
                                    .child(sf_symbol(symbol).font(Font::CAPTION).fg(fg))
                                    .child(text(title).font(Font::CAPTION).fg(fg)),
                            ),
                    )
                    .when_some(hint.as_deref(), |this, hint| this.child(Self::caption(hint, Fg::Secondary)))
                    .into_any_element()
            }
            PaneItem::ProviderPicker => {
                let PaneModel::Asking(asking) = &self.model else { return div().into_any_element() };
                let labels: Vec<&'static str> =
                    AskingSettingsView::provider_options().into_iter().map(|(_, label)| label).collect();
                let selected = asking.selected_index();
                let mut picker = Picker::new("llm-provider", labels, selected.unwrap_or(0));
                if selected.is_none() {
                    picker = picker.no_selection();
                }
                Self::row_line()
                    .child(Self::label("LLM provider", 140.))
                    .child(spacer())
                    .child(picker.on_change(cx.listener(|this, index: &usize, window, cx| {
                        let PaneModel::Asking(asking) = &mut this.model else { return };
                        let pending = asking.select(*index);
                        this.sync_inputs(window, cx);
                        this.start(pending, window, cx);
                        cx.notify();
                    })))
                    .into_any_element()
            }
        }
    }

    /// The row at `index`, for a host that lays the rows out itself (a form
    /// section). Call through `entity.update(cx, …)` while rendering.
    pub fn row_element(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        match self.model.pane().entries().get(index).cloned() {
            Some(entry) => self.entry_element(&entry, cx),
            None => div().into_any_element(),
        }
    }
}

impl Render for ScrollPaneView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entries = self.model.pane().entries().to_vec();
        let mut column = div().flex().flex_col().items_start().gap(px(16.)).p(px(20.)).pt(px(19.)).w_full();
        for entry in &entries {
            column = column.child(self.entry_element(entry, cx));
        }
        // `Spacer(minLength: 24)`
        column = column.child(div().flex_none().h(px(24.)));
        crate::extras::widgets::scroll_view("settings-pane-scroll", &self.scroll, column)
    }
}
