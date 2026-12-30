//! Every native-look widget in every state, laid out like
//! `reference/ReferenceGallery.swift` so the two windows can be compared.
//!
//!   cargo run -p native-look --example gallery -- [--light|--dark]

use gpui::{
    App, AppContext, Bounds, Context, Entity, FontWeight, IntoElement, KeyBinding, Menu, MenuItem, ParentElement,
    Pixels, Render, Styled, Window, actions, div, prelude::*, px,
};
use native_look::prelude::*;
use native_look::shell::{self, WindowConfig, content_root};

actions!(gallery, [Quit, OpenSettings, ToggleSidebar, AppearanceSystem, AppearanceLight, AppearanceDark, ShowAlert, ChooseFolder]);

struct Gallery {
    list: Entity<ListState<&'static str>>,
    search: Entity<InputState>,
    name: Entity<InputState>,
    filter: Entity<InputState>,
    secret: Entity<InputState>,
    languages: Entity<InputState>,
    multi: Entity<TextareaState>,
    tab: usize,
    on: bool,
    off: bool,
    speed: usize,
    provider: usize,
    scope: usize,
    tab_icon: usize,
    theme: usize,
    slider: f64,
    stepper: f64,
    popover: Option<Bounds<Pixels>>,
    sheet: bool,
    rename: Entity<InputState>,
    focus: gpui::FocusHandle,
    last_key: gpui::SharedString,
    lines: LazyListState,
    playing: usize,
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| {
            let mut state = ListState::new(cx);
            state.set_selection(["b"], cx);
            state
        });
        Gallery {
            list,
            search: cx.new(|cx| InputState::new(window, cx).placeholder("Search recordings and transcripts")),
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Name").default_value("Weekly sync")),
            filter: cx.new(|cx| InputState::new(window, cx).placeholder("Filter lines")),
            secret: cx.new(|cx| InputState::new(window, cx).placeholder("API key").masked(true).default_value("abcdef")),
            languages: cx.new(|cx| InputState::new(window, cx).placeholder("Languages").default_value("Weekly sync")),
            multi: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, 4)
                    .placeholder("Ask about this recording")
                    .default_value("A question that is long enough to wrap onto a second line in this field")
            }),
            tab: 0,
            on: true,
            off: false,
            speed: 1,
            provider: 0,
            scope: 0,
            tab_icon: 1,
            theme: 0,
            slider: 0.35,
            stepper: 0.25,
            popover: None,
            sheet: false,
            rename: cx.new(|cx| InputState::new(window, cx).placeholder("Name").default_value("Design review")),
            focus: cx.focus_handle(),
            last_key: "Press Space or an arrow key (not while typing)".into(),
            lines: LazyListState::new(LINE_COUNT, px(44.)),
            playing: 0,
        }
    }

    fn row(name: &'static str, detail: &'static str, row: RowState, id: &'static str) -> impl IntoElement {
        let secondary = if row.emphasized { Fg::OnSelection } else { Fg::Secondary };
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .py(px(2.))
            .child(text(name).line_limit(1).truncation_tooltip(id))
            .child(
                div().flex().items_center().gap(px(4.)).when(row.emphasized, |d| d.opacity(0.8)).child(
                    text(detail).font(Font::CAPTION).fg(secondary),
                )
                .child(sf_symbol("text.quote").font(Font::CAPTION).fg(secondary))
                .child(sf_symbol("list.bullet.clipboard").font(Font::CAPTION).fg(secondary)),
            )
    }

    fn sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = NativeTheme::global(cx).clone();
        div()
            .flex_none()
            .w(px(300.))
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.sidebar_background)
            .child(div().h(px(TOOLBAR_HEIGHT)).flex().items_center().justify_end().pr(px(7.5)).child(sidebar_toggle("sidebar-toggle", cx, |_, window, cx| window.dispatch_action(Box::new(ToggleSidebar), cx))))
            .child(div().px(px(9.5)).pt(px(8.5)).pb(px(8.5)).child(SearchField::new(&self.search)))
            .child(
                div().px(px(12.)).py(px(6.)).flex().justify_center().child(
                    Picker::new("tab", ["Meetings (3)", "Videos (0)"], self.tab)
                        .style(PickerStyle::Segmented)
                        .on_change(cx.listener(|this, ix: &usize, _, cx| {
                            this.tab = *ix;
                            cx.notify();
                        })),
                ),
            )
            .child(
                div().flex_1().min_h_0().child(
                    SidebarList::new("library", &self.list, &native_look::theme::ink(window, cx))
                        .header("December 2026")
                        .row("a", |row, _, _| Self::row("Weekly sync", "Dec 21 · 42:10", row, "a"))
                        .row("b", |row, _, _| Self::row("Design review with a long name that truncates", "Dec 19 · 1:02:33", row, "b"))
                        .row("c", |row, _, _| Self::row("Standup", "Dec 18 · 12:01", row, "c"))
                        .header("November 2026")
                        .row("d", |row, _, _| Self::row("Planning", "Nov 30 · 55:40", row, "d"))
                        .row("e", |row, _, _| Self::row("Retro", "Nov 12 · 31:09", row, "e"))
                        .context_menu(|_, at, window, cx| {
                            NativeMenu::new()
                                .item("Rename…", |_, _| {})
                                .item("Show in Finder", |_, _| {})
                                .separator()
                                .item("Move to Trash", |window, cx| {
                                    Alert::new("Move “Standup” to the Trash?")
                                        .message("You can put it back from the Trash.")
                                        .button("Move to Trash", ButtonRole::Destructive)
                                        .button("Cancel", ButtonRole::Cancel)
                                        .show(window, cx, |_, _, _| {});
                                })
                                .show_at(at, window, cx)
                        }),
                ),
            )
            .child(divider(cx))
            .child(
                hstack()
                    .px(px(12.))
                    .py(px(6.))
                    .child(text("5 recordings · 1,204 lines indexed").font(Font::CAPTION).fg(Fg::Secondary))
                    .child(spacer())
                    .child(Button::icon("rescan", "arrow.clockwise").style(ButtonStyle::Borderless).help("Rescan the library"))
                    .child(Button::icon("folder", "folder").style(ButtonStyle::Borderless).help("Choose the library folder").on_click(
                        |_, window, cx| {
                            OpenPanel::folders()
                                .prompt("Use as library")
                                .message("Choose the folder that holds your recordings.")
                                .show(window, cx, |_, _, _| {});
                        },
                    )),
            )
    }

    fn column1(&self, cx: &mut Context<Self>) -> impl IntoElement {
        vstack()
            .gap(px(6.))
            .w(px(250.))
            .child(text("Body text 13").font(Font::BODY))
            .child(text("Callout text 12").font(Font::CALLOUT))
            .child(text("Caption text 10").font(Font::CAPTION))
            .child(text("Caption2 text 10").font(Font::CAPTION2))
            .child(text("Headline 13").font(Font::HEADLINE))
            .child(text("Subheadline 11").font(Font::SUBHEADLINE))
            .child(text("Title2 bold").font(Font::TITLE2.bold()))
            .child(text("Title3 15").font(Font::TITLE3))
            .child(text("Body bold").font(Font::BODY.bold()))
            .child(text("Caption bold").font(Font::CAPTION.bold()))
            .child(text("00:12:34").font(Font::CALLOUT.monospaced_digit()))
            .child(text("sk-monospaced 11.5").font(Font::system(11.5, FontWeight::NORMAL).monospaced()))
            .child(text("API KEY").font(Font::system(11., FontWeight::SEMIBOLD)))
            .child(divider(cx))
            .child(text("Primary").fg(Fg::Primary))
            .child(text("Secondary").fg(Fg::Secondary))
            .child(text("Tertiary").fg(Fg::Tertiary))
            .child(text("Accent").fg(Fg::Accent))
            .child(
                hstack()
                    .child(text("Red").fg(Fg::Red))
                    .child(text("Orange").fg(Fg::Orange))
                    .child(text("Green").fg(Fg::Green))
                    .child(text("Yellow").fg(Fg::Yellow)),
            )
            .child(divider(cx))
            .child(text("A long line of body text that wraps over several lines inside a narrow column, to compare line height and wrapping."))
            .child(
                text("A long caption that wraps over several lines inside a narrow column, to compare line height.")
                    .font(Font::CAPTION)
                    .fg(Fg::Secondary),
            )
            .child(text("Truncated at the tail because it is far too long").line_limit(1).truncation_tooltip("t1"))
            .child(
                text("Truncated-in-the-middle-because-it-is-long.wav")
                    .line_limit(1)
                    .truncation(Truncation::Middle)
                    .truncation_tooltip("t2"),
            )
            .child(divider(cx))
            .child(
                hstack()
                    .native_font(Font::TITLE3)
                    .child(sf_symbol("gobackward.10"))
                    .child(sf_symbol("play.fill"))
                    .child(sf_symbol("goforward.10"))
                    .child(sf_symbol("slider.horizontal.3")),
            )
            .child(
                hstack()
                    .child(sf_symbol("exclamationmark.triangle.fill").fg(Fg::Orange))
                    .child(sf_symbol("xmark.octagon.fill").fg(Fg::Red))
                    .child(sf_symbol("checkmark.circle.fill").fg(Fg::Green))
                    .child(sf_symbol("circle").fg(Fg::Secondary))
                    .child(sf_symbol("person.2.wave.2"))
                    .child(sf_symbol("waveform"))
                    .child(sf_symbol("sparkles")),
            )
            .child(
                hstack()
                    .gap(px(6.))
                    .child(sf_symbol("text.quote").font(Font::CAPTION).fg(Fg::Secondary))
                    .child(sf_symbol("list.bullet.clipboard").font(Font::CAPTION).fg(Fg::Secondary))
                    .child(sf_symbol("exclamationmark.triangle.fill").font(Font::CAPTION).fg(Fg::Red)),
            )
            .child(sf_symbol("folder.badge.questionmark").font(Font::system(40., FontWeight::NORMAL)).fg(Fg::Secondary))
            .child(text(self.last_key.clone()).font(Font::CAPTION).fg(Fg::Secondary))
            .child(text("Selectable text: drag across it and press ⌘C.").selectable("selectable"))
    }

    fn column2(&self, cx: &mut Context<Self>) -> impl IntoElement {
        vstack()
            .w(px(280.))
            .child(
                hstack()
                    .child(Button::new("stop", "Stop").help("Stop playback"))
                    .child(Button::new("disabled", "Disabled").disabled(true))
                    .child(Button::new("delete", "Delete…").on_click(|_, window, cx| {
                        Alert::new("Delete the cut?")
                            .message("This cannot be undone.")
                            .button("Delete", ButtonRole::Destructive)
                            .button("Cancel", ButtonRole::Cancel)
                            .show(window, cx, |_, _, _| {});
                    })),
            )
            .child(
                hstack()
                    .child(Button::new("small", "Small").control_size(ControlSize::Small))
                    .child(Button::new("mini", "Mini").control_size(ControlSize::Mini)),
            )
            .child(
                hstack()
                    .child(Button::new("join", "Join").style(ButtonStyle::BorderedProminent))
                    .child(Button::new("off", "Off").style(ButtonStyle::BorderedProminent).disabled(true))
                    .child(Button::new("psmall", "Small").style(ButtonStyle::BorderedProminent).control_size(ControlSize::Small)),
            )
            .child(
                hstack()
                    .child(Button::new("parts", "Join the 3 Parts…").symbol("rectangle.stack.badge.plus"))
                    .child(Button::icon("bfolder", "folder")),
            )
            .child(
                hstack()
                    .child(Button::new("rename", "Rename").default_action().help("Opens the rename sheet").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.sheet = true;
                            this.rename.update(cx, |state, cx| state.focus(window, cx));
                            cx.notify();
                        },
                    )))
                    .child(Button::new("cancel", "Cancel").help("Opens a popover").on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                        this.popover = Some(Bounds::new(event.position(), gpui::size(px(1.), px(1.))));
                        cx.notify();
                    }))),
            )
            .child(
                hstack()
                    .gap(px(10.))
                    .child(Button::icon("b1", "arrow.clockwise").style(ButtonStyle::Borderless))
                    .child(Button::icon("b2", "trash").style(ButtonStyle::Borderless))
                    .child(Button::icon("b3", "xmark").style(ButtonStyle::Borderless).disabled(true))
                    .child(Button::new("b4", "00:12").style(ButtonStyle::Borderless).font(Font::CALLOUT.monospaced_digit()))
                    .child(Button::new("b5", "Mute").symbol("speaker.wave.2.fill").style(ButtonStyle::Borderless)),
            )
            .child(
                hstack()
                    .child(Button::new("link", "What was decided?").style(ButtonStyle::Link))
                    .child(Button::new("plain", "Plain").style(ButtonStyle::Plain)),
            )
            .child(
                Toggle::new("follow", "Follow", self.on).symbol("scope").style(ToggleStyle::Button).on_toggle(cx.listener(
                    |this, on: &bool, _, cx| {
                        this.on = *on;
                        cx.notify();
                    },
                )),
            )
            .child(divider(cx))
            .child(Toggle::new("skip", "Skip cuts", self.on).on_toggle(cx.listener(|this, on: &bool, _, cx| {
                this.on = *on;
                cx.notify();
            })))
            .child(Toggle::new("unchecked", "Unchecked", self.off).on_toggle(cx.listener(|this, on: &bool, _, cx| {
                this.off = *on;
                cx.notify();
            })))
            .child(Toggle::new("cdisabled", "Disabled", self.on).disabled(true))
            .child(
                hstack()
                    .child(Toggle::new("s1", "", self.on).style(ToggleStyle::Switch).on_toggle(cx.listener(|this, on: &bool, _, cx| {
                        this.on = *on;
                        cx.notify();
                    })))
                    .child(Toggle::new("s2", "", self.off).style(ToggleStyle::Switch).on_toggle(cx.listener(|this, on: &bool, _, cx| {
                        this.off = *on;
                        cx.notify();
                    })))
                    .child(Toggle::new("s3", "", self.on).style(ToggleStyle::Switch).disabled(true)),
            )
            .child(divider(cx))
            .child(
                hstack()
                    .child(Picker::new("speed", ["0.75×", "1×", "1.25×", "2×"], self.speed).width(px(70.)).on_change(cx.listener(
                        |this, ix: &usize, _, cx| {
                            this.speed = *ix;
                            cx.notify();
                        },
                    )))
                    .child(text("Provider"))
                    .child(Picker::new("provider", ["OpenAI", "Anthropic"], self.provider).on_change(cx.listener(
                        |this, ix: &usize, _, cx| {
                            this.provider = *ix;
                            cx.notify();
                        },
                    ))),
            )
            .child(div().w_full().flex().justify_center().child(Picker::new("scope", ["Everyone", "Mic", "System"], self.scope).style(PickerStyle::Segmented).on_change(
                cx.listener(|this, ix: &usize, _, cx| {
                    this.scope = *ix;
                    cx.notify();
                }),
            )))
            .child(
                Picker::symbols(
                    "pane",
                    ["bubble.left.and.text.bubble.right", "list.bullet.clipboard", "person.2", "scissors", "info.circle"],
                    self.tab_icon,
                )
                .segment_help(["Ask", "Minutes", "Speakers", "Cuts", "Info"])
                .on_change(cx.listener(|this, ix: &usize, _, cx| {
                    this.tab_icon = *ix;
                    cx.notify();
                })),
            )
            .child(MenuButton::new("speakers", "Speakers").symbol("person.2").menu(|_, _| {
                NativeMenu::new().item("Show everyone", |_, _| {}).separator().checked_item("Speaker 1", true, |_, _| {})
            }))
            .child(Slider::new("slider", self.slider, 0.0..=1.0).step(0.05).on_change(cx.listener(|this, value: &f64, _, cx| {
                this.slider = *value;
                cx.notify();
            })))
            .child(
                hstack()
                    .child(Stepper::new("stepper").on_step(cx.listener(|this, direction: &i32, _, cx| {
                        this.stepper += 0.25 * *direction as f64;
                        cx.notify();
                    })))
                    .child(text(format!("{:.2} s", self.stepper)).monospaced_digit()),
            )
            .child(divider(cx))
            .child(TextField::new(&self.name))
            .child(div().w_full().max_w(px(260.)).child(TextField::new(&self.filter)))
            .child(TextArea::new(&self.multi))
            .child(TextField::new(&self.secret))
    }

    fn column3(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = NativeTheme::global(cx).clone();
        vstack()
            .w(px(300.))
            .child(div().w_full().max_w(px(180.)).child(ProgressView::linear(Some(0.4))))
            .child(div().w_full().max_w(px(180.)).child(ProgressView::linear(None)))
            .child(
                hstack()
                    .gap(px(12.))
                    .child(ProgressView::spinner().control_size(ControlSize::Small))
                    .child(ProgressView::spinner().control_size(ControlSize::Mini))
                    .child(ProgressView::spinner())
                    .child(ProgressView::circular(0.6).control_size(ControlSize::Small)),
            )
            .child(
                vstack().gap(px(4.)).items_center().child(ProgressView::spinner()).child(text("Loading transcript…").fg(Fg::Secondary)),
            )
            .child(
                GroupBox::new()
                    .title("Selection")
                    .child(text("00:10 – 00:42").monospaced_digit())
                    .child(Button::new("addcut", "Add as Cut").style(ButtonStyle::BorderedProminent)),
            )
            .child(GroupBox::new().child(text("An untitled group box")))
            .child(labeled_content("Updates", Button::new("check", "Check Now")))
            .child(
                div().w_full().h(px(30.)).rounded(px(8.)).bg(theme.quaternary_label.opacity(theme.quaternary_label.a * 0.35)).flex().items_center().justify_center()
                    .child(text("quaternary 0.35").font(Font::CAPTION)),
            )
            .child(
                div().w_full().h(px(30.)).rounded(px(8.)).bg(theme.orange.opacity(0.12)).flex().items_center().justify_center()
                    .child(text("orange 0.12").font(Font::CAPTION)),
            )
            .child(
                div().id("form-scroll").w_full().h(px(420.)).overflow_y_scroll().child(
                    Form::new()
                        .child(
                            Section::new()
                                .header("Appearance")
                                .row(FormRow::new("Theme").control(
                                    Picker::new("theme", ["System", "Light", "Dark"], self.theme).style(PickerStyle::Segmented).on_change(
                                        cx.listener(|this, ix: &usize, _, cx| {
                                            this.theme = *ix;
                                            NativeTheme::set_appearance([Appearance::System, Appearance::Light, Appearance::Dark][*ix], cx);
                                            cx.notify();
                                        }),
                                    ),
                                ))
                                .row(FormRow::new("Install updates automatically").control(
                                    Toggle::new("auto", "", self.on).style(ToggleStyle::Switch).control_size(ControlSize::Mini).on_toggle(cx.listener(
                                        |this, on: &bool, _, cx| {
                                            this.on = *on;
                                            cx.notify();
                                        },
                                    )),
                                ))
                                .row(FormRow::new("Updates").control(Button::new("check2", "Check Now"))),
                        )
                        .child(
                            Section::new()
                                .header("Transcription")
                                .row(FormRow::new("Provider").control(Picker::new("provider2", ["OpenAI", "Anthropic"], self.provider)))
                                .row(FormRow::new("Languages").control(div().w(px(120.)).child(TextField::new(&self.languages).style(TextFieldStyle::Plain))))
                                .row(FormRow::custom(
                                    hstack().w_full().child(div().flex_none().child("Echo")).child(Slider::new("slider2", self.slider, 0.0..=1.0).step(0.05)),
                                ))
                                .row(FormRow::custom(
                                    text("A note under the controls, as caption text.").font(Font::CAPTION).fg(Fg::Secondary),
                                )),
                        ),
                ),
            )
    }
}

const LINE_COUNT: usize = 5000;

impl Gallery {
    fn line_text(index: usize) -> String {
        let sentence = "The quick brown fox jumps over the lazy dog while the meeting goes on. ";
        sentence.repeat(1 + (index * 7 + index / 3) % 5)
    }

    fn go_to(&mut self, index: usize, anchor: ScrollAnchor, animated: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.playing = index.min(LINE_COUNT - 1);
        let animation = animated.then_some(std::time::Duration::from_millis(250));
        self.lines.scroll_to_item(self.playing, anchor, animation, window, cx);
        cx.notify();
    }

    fn column4(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = NativeTheme::global(cx).clone();
        vstack()
            .w(px(300.))
            .flex_none()
            .child(div().w(px(300.)).h(px(200.)).child(content_unavailable(
                "text.quote",
                "No transcript",
                "This recording was made without transcription. Use Re-transcribe on the right to create one.",
            )))
            .child(div().w(px(300.)).h(px(190.)).child(ContentUnavailable::search("budget")))
            .child(
                div().w(px(300.)).h(px(260.)).child(
                    ContentUnavailable::new("Choose your recordings folder")
                        .symbol("folder.badge.questionmark")
                        .description("untype studio shows the recordings in one folder. Pick the folder that holds them.")
                        .action(Button::new("cuv-choose", "Choose Folder…").style(ButtonStyle::BorderedProminent)),
                ),
            )
            .child(
                hstack()
                    .gap(px(6.))
                    .child(Button::new("ll-top", "Top").control_size(ControlSize::Small).on_click(cx.listener(|this, _, window, cx| {
                        this.go_to(0, ScrollAnchor::Top, false, window, cx)
                    })))
                    .child(Button::new("ll-mid", "2500").control_size(ControlSize::Small).on_click(cx.listener(|this, _, window, cx| {
                        this.go_to(2500, ScrollAnchor::Center, true, window, cx)
                    })))
                    .child(Button::new("ll-next", "Next").control_size(ControlSize::Small).on_click(cx.listener(|this, _, window, cx| {
                        this.go_to(this.playing + 1, ScrollAnchor::Center, true, window, cx)
                    })))
                    .child(Button::new("ll-prev", "Previous").control_size(ControlSize::Small).on_click(cx.listener(|this, _, window, cx| {
                        this.go_to(this.playing.saturating_sub(1), ScrollAnchor::Center, true, window, cx)
                    })))
                    .child(Button::new("ll-last", "Last").control_size(ControlSize::Small).on_click(cx.listener(|this, _, window, cx| {
                        this.go_to(LINE_COUNT - 1, ScrollAnchor::Bottom, false, window, cx)
                    }))),
            )
            .child(
                lazy_list(&self.lines, cx.processor(move |this: &mut Gallery, index: usize, _, _| {
                    let playing = this.playing;
                    div()
                        .w_full()
                        .px(px(8.))
                        .py(px(4.))
                        .flex()
                        .gap(px(8.))
                        .when(index == playing, |this| this.bg(theme.accent.opacity(0.15)).rounded(px(6.)))
                        .child(div().w(px(36.)).flex_none().child(text(format!("{index}")).font(Font::CAPTION.monospaced_digit()).fg(Fg::Secondary)))
                        .child(div().flex_1().min_w_0().child(text(Gallery::line_text(index))))
                        .into_any_element()
                }))
                .w(px(300.))
                .h(px(180.))
                .rounded(px(8.))
                .bg(theme.group_background),
            )
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = NativeTheme::global(cx).clone();
        let popover_anchor = self.popover;
        let title = toolbar_title("native-look gallery", window, cx);
        let sheet_open = self.sheet;
        content_root(cx)
            .flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if text_input_focused(window) || event.keystroke.modifiers.modified() {
                    return;
                }
                let key = event.keystroke.key.as_str();
                if matches!(key, "space" | "left" | "right") {
                    this.last_key = format!("Last key: {key}").into();
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .when(sheet_open, |this| {
                this.child(
                    sheet(cx.listener(|this, _: &(), _, cx| {
                        this.sheet = false;
                        cx.notify();
                    }))
                    .child(
                        vstack()
                            .p(px(20.))
                            .gap(px(12.))
                            .w(px(400.))
                            .child(text("Rename Recording").font(Font::HEADLINE))
                            .child(TextField::new(&self.rename))
                            .child(
                                hstack()
                                    .w_full()
                                    .child(spacer())
                                    .child(Button::new("sheet-cancel", "Cancel").on_click(cx.listener(|this, _, _, cx| {
                                        this.sheet = false;
                                        cx.notify();
                                    })))
                                    .child(Button::new("sheet-rename", "Rename").default_action().on_click(cx.listener(|this, _, _, cx| {
                                        this.sheet = false;
                                        cx.notify();
                                    }))),
                            ),
                    ),
                )
            })
            .child(self.sidebar(window, cx))
            .child(sidebar_edge(cx))
            .child(
                div().flex_1().min_w_0().h_full().flex().flex_col().child(title).child(
                    div().id("detail").flex_1().min_h_0().overflow_y_scroll().child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(24.))
                            .p(px(16.))
                            .child(self.column1(cx))
                            .child(self.column2(cx))
                            .child(self.column3(cx))
                            .child(self.column4(cx)),
                    ),
                ),
            )
            .when_some(popover_anchor, |this, anchor| {
                this.child(
                    popover(anchor, cx.listener(|this, _: &(), _, cx| {
                        this.popover = None;
                        cx.notify();
                    }))
                    .child(div().w(px(340.)).p(px(16.)).text_color(theme.label).child("Popover content")),
                )
            })
    }
}

/// A second window laid out like the app's Settings: a pane list in the
/// sidebar (the traffic lights sit over it) and a grouped form beside it.
struct SettingsDemo {
    panes: Entity<ListState<&'static str>>,
}

impl SettingsDemo {
    fn new(cx: &mut Context<Self>) -> Self {
        let panes = cx.new(|cx| {
            let mut state = ListState::new(cx).single_selection();
            state.set_selection(["general"], cx);
            state
        });
        cx.observe(&panes, |_, _, cx| cx.notify()).detach();
        SettingsDemo { panes }
    }

    fn pane(symbol: &'static str, title: &'static str, row: RowState) -> impl IntoElement {
        hstack()
            .h(px(20.))
            .child(div().w(px(20.)).flex().justify_center().child(sf_symbol(symbol).fg(if row.emphasized { Fg::OnSelection } else { Fg::Accent })))
            .child(text(title))
    }
}

impl Render for SettingsDemo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = NativeTheme::global(cx).clone();
        let general = self.panes.read(cx).is_selected(&"general");
        content_root(cx)
            .flex()
            .child(
                div().flex_none().w(px(215.)).h_full().flex().flex_col().bg(theme.sidebar_background).child(div().h(px(TOOLBAR_HEIGHT))).child(
                    div().flex_1().min_h_0().child(
                        SidebarList::new("panes", &self.panes, &native_look::theme::ink(window, cx))
                            .row("general", |row, _, _| Self::pane("gearshape", "General", row))
                            .row("transcription", |row, _, _| Self::pane("waveform", "Transcription", row)),
                    ),
                ),
            )
            .child(sidebar_edge(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(toolbar_title(if general { "General" } else { "Transcription" }, window, cx))
                    .child(div().id("settings-scroll").flex_1().min_h_0().overflow_y_scroll().child(Form::new().child(if general {
                        Section::new()
                            .header("This app")
                            .footer("A second window, opened from the toolbar.")
                            .row(FormRow::new("Updates").control(Button::new("check", "Check Now")))
                    } else {
                        Section::new().header("Transcription").row(FormRow::new("Provider").control(Picker::new("settings-provider", ["OpenAI", "Anthropic"], 0)))
                    }))),
            )
    }
}

fn menus(appearance: Appearance) -> Vec<Menu> {
    vec![
        Menu::new("gallery").items([MenuItem::action("Quit gallery", Quit)]),
        Menu::new("File").items([
            MenuItem::action("Choose Library Folder…", ChooseFolder),
            MenuItem::separator(),
            MenuItem::action("Show Alert", ShowAlert).disabled(true),
        ]),
        Menu::new("View").items([MenuItem::submenu(Menu::new("Appearance").items([
            MenuItem::action("System", AppearanceSystem).checked(appearance == Appearance::System),
            MenuItem::action("Light", AppearanceLight).checked(appearance == Appearance::Light),
            MenuItem::action("Dark", AppearanceDark).checked(appearance == Appearance::Dark),
        ]))]),
    ]
}

fn set_appearance(appearance: Appearance, cx: &mut App) {
    NativeTheme::set_appearance(appearance, cx);
    cx.set_menus(menus(appearance));
}

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    shell::run(move |cx| {
        if arguments.iter().any(|a| a == "--dark") {
            NativeTheme::set_appearance(Appearance::Dark, cx);
        } else if arguments.iter().any(|a| a == "--light") {
            NativeTheme::set_appearance(Appearance::Light, cx);
        }
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None), KeyBinding::new("cmd-shift-o", ChooseFolder, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &OpenSettings, cx| {
            shell::open_window(WindowConfig::main("Settings").size(760., 560.).min_size(760., 560.), cx, |_, cx| cx.new(SettingsDemo::new))
                .detach();
        });
        cx.on_action(|_: &AppearanceSystem, cx| set_appearance(Appearance::System, cx));
        cx.on_action(|_: &AppearanceLight, cx| set_appearance(Appearance::Light, cx));
        cx.on_action(|_: &AppearanceDark, cx| set_appearance(Appearance::Dark, cx));
        cx.set_menus(menus(NativeTheme::global(cx).appearance));
        shell::open_window(WindowConfig::main("native-look gallery").size(1644., 952.).min_size(1180., 680.), cx, |window, cx| {
            install_toolbar(window, cx, vec![ToolbarItem::new("settings", "Settings", OpenSettings).symbol("gearshape").help("Open Settings")]);
            cx.new(|cx| Gallery::new(window, cx))
        })
        .detach();
    });
}
