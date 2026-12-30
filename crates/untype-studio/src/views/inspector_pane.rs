//! Port of `Sources/untype-studio/Views/InspectorPane.swift` — plan-024 T9.
//!
//! How the SwiftUI views are carried over:
//!
//!   * `InspectorPane` is a GPUI view entity; each panel is an entity of
//!     its own, made when its tab is chosen and dropped when another is, so
//!     a panel's `@State` (the question being typed, the speakers' drafts)
//!     lives exactly as long as it does in SwiftUI.
//!   * `@AppStorage` values are read from and written to `UserDefaults`
//!     under the same keys.
//!   * `@Environment(LibraryStore.self)` is `LibraryStore::current`.
//!   * `.confirmationDialog` is an `NSAlert` sheet (`native_look::Alert`).
//!   * The `openURL` action `RecordingDetailView` installs around its
//!     content (RecordingDetailView.swift:67–73) is given to each
//!     `MarkdownText` here ([`open_url`]): a timecode link seeks the
//!     player, any other link is opened by the system.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{
    App, AppContext, ClickEvent, Context, Div, ElementId, Entity, FontWeight, IntoElement, ParentElement, Render,
    Styled, Window, div, px,
};
use jiff::Timestamp;
use native_look::dialogs;
use native_look::prelude::*;
use ntakker_core::foundation::{self as nf, Url};
use ntakker_settings_ui::UserDefaults;
use ntakker_settings_ui::extras::widgets::text_width;
use untype_studio_kit::ask::minutes_scope::MinutesScope;
use untype_studio_kit::ask::studio_ask::StudioAsk;
use untype_studio_kit::ask::timecode_links::TimecodeLinks;
use untype_studio_kit::calendar::meeting_matcher::{Confidence, MeetingMatch};
use untype_studio_kit::cutting::cut_plan::CutRange;
use untype_studio_kit::cutting::recording_cut_exporter::CutExportResult;
use untype_studio_kit::foundation_ext as fx;
use untype_studio_kit::library::recording::AudioTrackRole;
use untype_studio_kit::library::recording_naming::RecordingNaming;
use untype_studio_kit::retranscribe::retranscriber::Retranscriber;
use untype_studio_kit::transcript::studio_metadata::LinkedMeeting;

use crate::foundation_bridge as fb;
use crate::model::library_store::LibraryStore;
use crate::model::recording_workspace::{RecordingWorkspace, SpeakerSummary};
use crate::views::on_device_settings::{RetranscribeLanguagesChanged, follow_languages, store_languages};
use crate::views::markdown_text::MarkdownText;
use crate::views::truncation_tooltip::{truncation_tooltip, truncation_tooltip_full};
use crate::widgets::inspector_form::{InspectorForm, InspectorSection, form_row, labeled_row};
use crate::widgets::scroll_area::ScrollArea;
use crate::widgets::swiftui_text;

/// `InspectorPane.Tab`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Ask,
    Minutes,
    Speakers,
    Cut,
    Retranscribe,
    Info,
}

impl Tab {
    pub const ALL_CASES: [Tab; 6] = [Tab::Ask, Tab::Minutes, Tab::Speakers, Tab::Cut, Tab::Retranscribe, Tab::Info];

    pub fn raw_value(self) -> &'static str {
        match self {
            Tab::Ask => "Ask",
            Tab::Minutes => "Minutes",
            Tab::Speakers => "Speakers",
            Tab::Cut => "Cut",
            Tab::Retranscribe => "Re-transcribe",
            Tab::Info => "Info",
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<Tab> {
        Self::ALL_CASES.into_iter().find(|t| t.raw_value() == raw)
    }

    pub fn id(self) -> &'static str {
        self.raw_value()
    }

    pub fn icon(self) -> &'static str {
        match self {
            Tab::Ask => "bubble.left.and.text.bubble.right",
            Tab::Minutes => "list.bullet.clipboard",
            Tab::Speakers => "person.2",
            Tab::Cut => "scissors",
            Tab::Retranscribe => "waveform.badge.magnifyingglass",
            Tab::Info => "info.circle",
        }
    }
}

enum Panel {
    Ask(Entity<AskPanel>),
    Minutes(Entity<MinutesPanel>),
    Speakers(Entity<SpeakersPanel>),
    Cut(Entity<CutPanel>),
    Retranscribe(Entity<RetranscribePanel>),
    Info(Entity<InfoPanel>),
}

pub struct InspectorPane {
    workspace: Entity<RecordingWorkspace>,
    defaults: UserDefaults,
    tab: Tab,
    panel: Panel,
}

impl InspectorPane {
    /// `@AppStorage("studio.inspectorTab")`.
    pub const TAB_KEY: &'static str = "studio.inspectorTab";

    /// `InspectorPane(workspace:)` over `UserDefaults.standard`.
    pub fn new(workspace: Entity<RecordingWorkspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_defaults(workspace, UserDefaults::standard(), window, cx)
    }

    /// The pane over the given preferences (tests: a throwaway suite).
    pub fn with_defaults(
        workspace: Entity<RecordingWorkspace>,
        defaults: UserDefaults,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tab = Self::stored_tab(&defaults);
        let panel = Self::make_panel(tab, &workspace, &defaults, window, cx);
        InspectorPane { workspace, defaults, tab, panel }
    }

    /// `@AppStorage("studio.inspectorTab") private var tab = Tab.ask`: a
    /// stored value that names no tab gives the default.
    pub fn stored_tab(defaults: &UserDefaults) -> Tab {
        defaults.string(Self::TAB_KEY).and_then(|raw| Tab::from_raw_value(&raw)).unwrap_or(Tab::Ask)
    }

    fn make_panel(
        tab: Tab,
        workspace: &Entity<RecordingWorkspace>,
        defaults: &UserDefaults,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Panel {
        let (ws, defaults) = (workspace.clone(), defaults.clone());
        match tab {
            Tab::Ask => Panel::Ask(cx.new(|cx| AskPanel::new(ws, window, cx))),
            Tab::Minutes => Panel::Minutes(cx.new(|cx| MinutesPanel::new(ws, defaults, window, cx))),
            Tab::Speakers => Panel::Speakers(cx.new(|cx| SpeakersPanel::new(ws, window, cx))),
            Tab::Cut => Panel::Cut(cx.new(|cx| CutPanel::new(ws, cx))),
            Tab::Retranscribe => Panel::Retranscribe(cx.new(|cx| RetranscribePanel::new(ws, defaults, window, cx))),
            Tab::Info => Panel::Info(cx.new(|cx| InfoPanel::new(ws, cx))),
        }
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// `tab = …` (the picker's binding): stored, and the panel is made anew.
    pub fn set_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if tab == self.tab {
            return;
        }
        self.tab = tab;
        self.defaults.set_string(Self::TAB_KEY, tab.raw_value());
        self.panel = Self::make_panel(tab, &self.workspace, &self.defaults, window, cx);
        cx.notify();
    }

    pub fn ask_panel(&self) -> Option<&Entity<AskPanel>> {
        if let Panel::Ask(panel) = &self.panel { Some(panel) } else { None }
    }

    pub fn minutes_panel(&self) -> Option<&Entity<MinutesPanel>> {
        if let Panel::Minutes(panel) = &self.panel { Some(panel) } else { None }
    }

    pub fn speakers_panel(&self) -> Option<&Entity<SpeakersPanel>> {
        if let Panel::Speakers(panel) = &self.panel { Some(panel) } else { None }
    }

    pub fn cut_panel(&self) -> Option<&Entity<CutPanel>> {
        if let Panel::Cut(panel) = &self.panel { Some(panel) } else { None }
    }

    pub fn retranscribe_panel(&self) -> Option<&Entity<RetranscribePanel>> {
        if let Panel::Retranscribe(panel) = &self.panel { Some(panel) } else { None }
    }

    pub fn info_panel(&self) -> Option<&Entity<InfoPanel>> {
        if let Panel::Info(panel) = &self.panel { Some(panel) } else { None }
    }
}

impl Render for InspectorPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = Tab::ALL_CASES.iter().position(|t| *t == self.tab).unwrap_or(0);
        let panel = match &self.panel {
            Panel::Ask(panel) => panel.clone().into_any_element(),
            Panel::Minutes(panel) => panel.clone().into_any_element(),
            Panel::Speakers(panel) => panel.clone().into_any_element(),
            Panel::Cut(panel) => panel.clone().into_any_element(),
            Panel::Retranscribe(panel) => panel.clone().into_any_element(),
            Panel::Info(panel) => panel.clone().into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .native_font(Font::BODY)
            .fg(Fg::Primary, cx)
            .child(
                div().flex_none().w_full().p(px(10.)).flex().justify_center().child(
                    Picker::symbols("inspector-tab", Tab::ALL_CASES.map(Tab::icon), selected)
                        .segment_help(Tab::ALL_CASES.map(Tab::raw_value))
                        .on_change(cx.listener(|this, index: &usize, window, cx| {
                            if let Some(tab) = Tab::ALL_CASES.get(*index) {
                                this.set_tab(*tab, window, cx);
                            }
                        })),
                ),
            )
            .child(div().flex_none().w_full().px(px(12.)).child(text(self.tab.raw_value()).font(Font::HEADLINE)))
            .child(div().flex_none().w_full().pt(px(6.)).child(divider(cx)))
            .child(div().flex_1().min_h_0().w_full().child(panel))
    }
}

// MARK: - Shared pieces

/// `EnvironmentValues.openURL` as `RecordingDetailView` sets it: a
/// timecode link seeks the player (`.handled`), anything else goes to the
/// system (`.systemAction`).
pub fn open_url(workspace: &Entity<RecordingWorkspace>, url: &str, cx: &mut App) {
    if let Some(t) = Url::from_string(url).and_then(|url| TimecodeLinks::seconds_from_url(&url)) {
        let player = workspace.read(cx).player().clone();
        player.update(cx, |player, cx| player.seek(t, cx));
        return;
    }
    fb::open_url(url);
}

fn markdown(id: impl Into<ElementId>, content: impl Into<String>, workspace: &Entity<RecordingWorkspace>) -> MarkdownText {
    let workspace = workspace.clone();
    MarkdownText::new(id, content).on_open_url(move |url, _, cx| open_url(&workspace, url, cx))
}

/// A click that changes the workspace.
fn on_workspace(
    workspace: &Entity<RecordingWorkspace>,
    change: impl Fn(&mut RecordingWorkspace, &mut Context<RecordingWorkspace>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let workspace = workspace.clone();
    move |_, _, cx| workspace.update(cx, |ws, cx| change(ws, cx))
}

/// `workspace.player.seek(to: t); workspace.player.play()`.
fn play_from(workspace: &Entity<RecordingWorkspace>, t: f64) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let workspace = workspace.clone();
    move |_, _, cx| {
        let player = workspace.read(cx).player().clone();
        player.update(cx, |player, cx| {
            player.seek(t, cx);
            player.play(cx);
        });
    }
}

/// `@Environment(LibraryStore.self)`.
fn library(cx: &App) -> Entity<LibraryStore> {
    LibraryStore::current(cx).expect("the library (LibraryStore.current), as SwiftUI's environment gives it")
}

/// A text of several lines, broken where SwiftUI breaks it in a column
/// `width` wide (GPUI wraps a line that fills its width a word early).
/// Before the first layout the width is not known and GPUI wraps.
fn paragraph(content: impl Into<String>, font: Font, fg: Fg, width: f32, cx: &App) -> Div {
    let content: String = content.into();
    let element = div().native_font(font).fg(fg, cx);
    if width > 0. {
        let broken = swiftui_text::with_line_breaks(&content, font.size as f64, swiftui_text::REGULAR, width as f64);
        element.whitespace_nowrap().child(broken)
    } else {
        element.child(content)
    }
}

/// `Label(text, systemImage:)` in one colour, the text on as many lines as
/// it needs.
fn label(symbol: &'static str, content: String, color: Fg) -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.))
        .child(div().flex_none().h(Font::BODY.line_height()).flex().items_center().child(sf_symbol(symbol).fg(color)))
        .child(div().flex_1().min_w_0().child(text(content).fg(color)))
}

/// `role == .microphone ? a : b`.
fn by_role<T>(role: AudioTrackRole, microphone: T, other: T) -> T {
    if role == AudioTrackRole::Microphone { microphone } else { other }
}

const CHANNELS: [AudioTrackRole; 2] = [AudioTrackRole::Microphone, AudioTrackRole::System];

/// `"\(timecode(start)) – \(timecode(end))"`.
pub fn range_text(range: &CutRange, long: bool) -> String {
    format!("{} – {}", StudioAsk::timecode(range.start, long), StudioAsk::timecode(range.end, long))
}

/// `String(format: "(%.1f s)", duration)`.
pub fn seconds_text(duration: f64) -> String {
    format!("({duration:.1} s)")
}

/// The dates the inspector and the join view show, formatted by
/// Foundation for the user's locale. `Date.FormatStyle` asks ICU for the
/// best pattern of the fields it is given; `DateFormatter` does the same
/// for a template (compared with Swift: `swiftref inspector-format`).
pub mod dates {
    use jiff::Timestamp;
    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSDateFormatter, NSDateFormatterStyle, NSString};

    use crate::foundation_bridge as fb;

    fn template(date: Timestamp, template: &str) -> String {
        autoreleasepool(|_| {
            let f = NSDateFormatter::new();
            f.setLocalizedDateFormatFromTemplate(&NSString::from_str(template));
            f.stringFromDate(&fb::date_object(date)).to_string()
        })
    }

    fn styles(date: Timestamp, date_style: NSDateFormatterStyle, time_style: NSDateFormatterStyle) -> String {
        autoreleasepool(|_| {
            let f = NSDateFormatter::new();
            f.setDateStyle(date_style);
            f.setTimeStyle(time_style);
            f.stringFromDate(&fb::date_object(date)).to_string()
        })
    }

    /// `date.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated).hour().minute())`.
    pub fn weekday_day_month_hour_minute(date: Timestamp) -> String {
        template(date, "EEEdMMMjmm")
    }

    /// `date.formatted(.dateTime.hour().minute())`.
    pub fn hour_minute(date: Timestamp) -> String {
        template(date, "jmm")
    }

    /// `Text(date, format: .dateTime.day().month().year().hour().minute().second())`.
    pub fn day_month_year_hour_minute_second(date: Timestamp) -> String {
        template(date, "yMMMdjmmss")
    }

    /// `date.formatted(date: .abbreviated, time: .shortened)`.
    pub fn abbreviated_date_shortened_time(date: Timestamp) -> String {
        styles(date, NSDateFormatterStyle::MediumStyle, NSDateFormatterStyle::ShortStyle)
    }

    /// `date.formatted(date: .omitted, time: .standard)`.
    pub fn standard_time(date: Timestamp) -> String {
        styles(date, NSDateFormatterStyle::NoStyle, NSDateFormatterStyle::MediumStyle)
    }
}

/// `SpeakerColor.color(for:)`: the colour of a speaker's dot.
pub fn speaker_color(key: &str) -> Fg {
    crate::views::transcript_pane::SpeakerColor::color(key)
}

// MARK: - Ask

pub struct AskPanel {
    workspace: Entity<RecordingWorkspace>,
    /// `@State private var question`.
    question: Entity<TextareaState>,
    scroll: ScrollArea,
    /// The streaming answer as last seen (`.onChange(of: workspace.streamingAnswer)`).
    seen_answer: String,
}

impl AskPanel {
    pub const SUGGESTIONS: [&'static str; 4] = [
        "What were the main points?",
        "What did we agree on?",
        "Which open questions remain?",
        "What did each participant want?",
    ];
    pub const INTRODUCTION: &'static str =
        "Ask anything about this recording. Answers cite the moments they rely on — click a time to listen.";
    pub const PROMPT: &'static str = "Ask about this recording";
    /// The key context around the question field.
    pub const KEY_CONTEXT: &'static str = "AskField";

    /// The question field's own keys, bound once at launch, as SwiftUI's
    /// `TextField(axis: .vertical)` has them (checked in the Swift app):
    /// ⌥Return starts a new line and ⇧Return submits like Return (the
    /// input widget's own ⇧Return would start a new line).
    pub fn bind_keys(cx: &mut App) {
        use gpui_component::input::Enter;
        let context = Some("AskField > Input");
        cx.bind_keys([
            gpui::KeyBinding::new("alt-enter", Enter { secondary: false, shift: true }, context),
            gpui::KeyBinding::new("shift-enter", Enter { secondary: false, shift: false }, context),
        ]);
    }

    pub fn new(workspace: Entity<RecordingWorkspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // `TextField(…, axis: .vertical).lineLimit(1...4)`: Return submits,
        // ⌥Return starts a new line (`AskPanel::bind_keys`).
        let question =
            cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 4).placeholder(Self::PROMPT).submit_on_enter(true));
        cx.subscribe_in(&question, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => cx.notify(),
            // `.onSubmit(send)`
            InputEvent::PressEnter { secondary: false, shift: false } => this.send(window, cx),
            // (⌥Return arrives as the widget's "shift" Return and has started a new line.)
            // `Button("Ask", action: send).keyboardShortcut(.return, modifiers: .command)`
            InputEvent::PressEnter { secondary: true, .. } => {
                if this.can_ask(cx) {
                    this.send(window, cx);
                }
            }
            _ => {}
        })
        .detach();
        cx.observe(&workspace, |this, workspace, cx| {
            // `.onChange(of: workspace.streamingAnswer) { proxy.scrollTo("pending", anchor: .bottom) }`
            let answer = workspace.read(cx).streaming_answer().to_string();
            if answer != this.seen_answer {
                this.seen_answer = answer;
                this.scroll.scroll_to_bottom();
            }
            cx.notify();
        })
        .detach();
        AskPanel { workspace, question, scroll: ScrollArea::new(), seen_answer: String::new() }
    }

    /// The field's state (tests type into it).
    pub fn question(&self) -> &Entity<TextareaState> {
        &self.question
    }

    /// Whether the Ask button is enabled: `!(question.trimmingCharacters(in:
    /// .whitespaces).isEmpty || workspace.entries.isEmpty)`, while not asking.
    pub fn can_ask(&self, cx: &App) -> bool {
        let workspace = self.workspace.read(cx);
        !workspace.is_asking() && Self::ask_enabled(self.question.read(cx).value().as_ref(), workspace.entries().is_empty())
    }

    /// The Ask button's `.disabled(…)`, negated.
    pub fn ask_enabled(question: &str, no_entries: bool) -> bool {
        !(nf::trimming_whitespaces(question).is_empty() || no_entries)
    }

    /// `footer`.
    pub fn footer(provider_line: Option<&str>, qa_file_name: &str) -> String {
        let who = match provider_line {
            Some(line) => format!("Using {line}"),
            None => "Uses the Ask settings".to_string(),
        };
        format!("{who} · the whole transcript is sent · answers are saved to {qa_file_name}")
    }

    /// `send()`.
    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.question.read(cx).value().to_string();
        self.workspace.update(cx, |ws, cx| ws.ask(&question, cx));
        self.question.update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }
}

/// `ExchangeView`.
fn exchange_view(
    index: usize,
    question: &str,
    answer: &str,
    workspace: &Entity<RecordingWorkspace>,
    cx: &App,
) -> impl IntoElement + use<> {
    // `.quaternary.opacity(0.35)`: SwiftUI's quaternary style is the
    // primary one at a tenth (246 on white, 43 on the dark window's 35).
    let fill = NativeTheme::global(cx).label.opacity(0.035);
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(6.))
        .p(px(10.))
        .rounded(px(8.))
        .bg(fill)
        .child(text(question.to_string()).font(Font::BODY.bold()).selectable(("exchange-question", index)))
        .child(markdown(("exchange-answer", index), answer, workspace))
}

impl Render for AskPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.workspace.read(cx);
        let asking = workspace.is_asking();
        let mut column = div().w_full().flex().flex_col().items_start().gap(px(14.)).p(px(12.));
        if workspace.exchanges().is_empty() && !asking {
            column = column.child(paragraph(Self::INTRODUCTION, Font::BODY, Fg::Secondary, self.scroll.content_width() - 24., cx));
            for (index, suggestion) in Self::SUGGESTIONS.into_iter().enumerate() {
                column = column.child(
                    Button::new(("suggestion", index), suggestion)
                        .style(ButtonStyle::Link)
                        .on_click(on_workspace(&self.workspace, move |ws, cx| ws.ask(suggestion, cx))),
                );
            }
        }
        for (index, exchange) in workspace.exchanges().iter().enumerate() {
            column = column.child(exchange_view(index, &exchange.question, &exchange.answer, &self.workspace, cx));
        }
        if let Some(question) = workspace.pending_question() {
            let answer = if workspace.streaming_answer().is_empty() { "…" } else { workspace.streaming_answer() };
            column = column.child(exchange_view(usize::MAX, question, answer, &self.workspace, cx));
        }
        let footer = Self::footer(
            workspace.ask_provider_line(),
            &fx::last_path_component(&workspace.recording().studio_qa_url()),
        );
        let button = if asking {
            Button::new("ask-stop", "Stop").on_click(on_workspace(&self.workspace, |ws, _| ws.stop_asking()))
        } else {
            Button::new("ask-send", "Ask")
                .disabled(!self.can_ask(cx))
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.scroll.view("ask-scroll", column, cx)),
            )
            .child(divider(cx))
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(6.))
                    .p(px(12.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_end()
                            .gap(px(8.))
                            .child(gpui::InteractiveElement::key_context(div().flex_1().min_w_0(), Self::KEY_CONTEXT).child(TextArea::new(&self.question)))
                            .child(div().flex_none().child(button)),
                    )
                    .child(paragraph(
                        footer,
                        Font::CAPTION,
                        Fg::Secondary,
                        f32::from(self.scroll.handle().bounds().size.width) - 24.,
                        cx,
                    )),
            )
    }
}

// MARK: - Minutes

pub struct MinutesPanel {
    workspace: Entity<RecordingWorkspace>,
    scroll: ScrollArea,
    defaults: UserDefaults,
    /// `@AppStorage("studio.minutesLanguage") private var language = ""`.
    language: Entity<InputState>,
    /// `@State private var confirmingDelete`.
    confirming_delete: bool,
}

impl MinutesPanel {
    pub const LANGUAGE_KEY: &'static str = "studio.minutesLanguage";
    pub const LANGUAGE_PROMPT: &'static str = "Language (blank: as spoken)";
    pub const SCOPE_HELP: &'static str = "Minutes of the whole recording, or of one side alone: what the microphone recorded (you and the room) or the system audio (the other side of the call). Each has its own file; ● marks the ones written.";
    pub const DELETE_TITLE: &'static str = "Delete these minutes?";

    pub fn new(
        workspace: Entity<RecordingWorkspace>,
        defaults: UserDefaults,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stored = defaults.string(Self::LANGUAGE_KEY).unwrap_or_default();
        let language = cx.new(|cx| InputState::new(window, cx).placeholder(Self::LANGUAGE_PROMPT).default_value(stored));
        cx.subscribe(&language, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let value = state.read(cx).value().to_string();
                if this.defaults.string(Self::LANGUAGE_KEY).unwrap_or_default() != value {
                    this.defaults.set_string(Self::LANGUAGE_KEY, &value);
                }
            }
        })
        .detach();
        cx.observe(&workspace, |this, _, cx| {
            this.follow_scopes(cx);
            cx.notify();
        })
        .detach();
        // The jobs are the library's: `minutes`, `minutesGenerating` and
        // `minutesError` read them.
        if let Some(jobs) = workspace.read(cx).minutes_jobs.clone() {
            cx.observe(&jobs, |_, _, cx| cx.notify()).detach();
        }
        MinutesPanel { workspace, scroll: ScrollArea::new(), defaults, language, confirming_delete: false }
    }

    /// `.onChange(of: workspace.minutesScopes) { if !scopes.contains(workspace.minutesScope) { workspace.minutesScope = .whole } }`.
    fn follow_scopes(&mut self, cx: &mut Context<Self>) {
        let (scopes, scope) = {
            let ws = self.workspace.read(cx);
            (ws.minutes_scopes(), ws.minutes_scope)
        };
        if !scopes.contains(&scope) {
            self.workspace.update(cx, |ws, cx| {
                ws.minutes_scope = MinutesScope::Whole;
                cx.notify();
            });
        }
    }

    pub fn language(&self) -> &Entity<InputState> {
        &self.language
    }

    /// "Mic ●" while that side's minutes exist, "Mic …" while written.
    pub fn scope_title(scope: MinutesScope, running: bool, has_minutes: bool) -> String {
        format!("{}{}", scope.label(), if running { " …" } else if has_minutes { " ●" } else { "" })
    }

    /// The text shown while there are no minutes.
    pub fn placeholder(scope: MinutesScope, lines: usize, file_name: &str) -> String {
        if scope == MinutesScope::Whole {
            format!(
                "Minutes summarise the meeting: topics, decisions, action items and open questions, each linked to the moment it was said. They are saved to {file_name}."
            )
        } else {
            format!(
                "Minutes of the {} side alone ({lines} lines). If the two sides read like different conversations, Cut ▸ Tracks ▸ Split into Two Recordings writes each side as a recording of its own. They are saved to {file_name}.",
                if scope == MinutesScope::Microphone { "microphone" } else { "system audio" }
            )
        }
    }

    pub fn delete_help(file_name: &str) -> String {
        format!("Move these minutes ({file_name}) to the Trash")
    }

    pub fn delete_message(file_name: &str) -> String {
        format!("{file_name} goes to the Trash. Finder's Put Back restores it.")
    }

    pub fn rename_help(title: &str) -> String {
        format!("Name the recording after the minutes' title, “{title}”, in front of its date and time.")
    }

    /// The widths of "Show in Finder" and "Rename After Title…" in a pane
    /// `width` wide, where the five buttons do not fit: SwiftUI's `HStack`
    /// then gives the two long ones less than their titles need, and AppKit
    /// cuts the titles ("Show in…", "Rename A…" at the standard width).
    /// The first gets its widest cut title within half of what the short
    /// buttons leave, the second the rest. `measure` gives a title's width
    /// in the button's font. `None`: every button has its own width.
    pub fn fitted_widths(width: f32, measure: impl Fn(&str) -> f32) -> Option<(f32, f32)> {
        const SHOW: &str = "Show in Finder";
        const RENAME: &str = "Rename After Title…";
        // A bordered button is its title and 12 pt on each side; a cut
        // title keeps 5.5 pt.
        let button = |title: &str| measure(title) + 24.;
        // 10 pt each side, 8 pt between buttons, 10 pt where the spacer is.
        let left = width - 20. - (8. * 3. + 10.) - button("Copy") - button("Open") - button("Delete…");
        if button(SHOW) + button(RENAME) <= left {
            return None;
        }
        let half = left / 2.;
        let characters: Vec<char> = SHOW.chars().collect();
        let show = (1..characters.len())
            .rev()
            .map(|count| {
                let cut: String = characters[..count].iter().collect();
                measure(&format!("{}…", cut.trim_end())) + 11.
            })
            .find(|cut| *cut <= half)
            .unwrap_or(half)
            .max(0.);
        Some((show, (left - show).max(0.)))
    }

    /// The Write Minutes / Rewrite button's action.
    pub fn generate(&mut self, cx: &mut Context<Self>) {
        let value = self.language.read(cx).value().to_string();
        let language = nf::trimming_whitespaces(&value).to_string();
        self.workspace.update(cx, |ws, cx| {
            ws.generate_minutes(if language.is_empty() { None } else { Some(&language) }, cx)
        });
    }

    /// `confirmingDelete = true`: the confirmation dialog.
    pub fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirming_delete {
            return;
        }
        self.confirming_delete = true;
        let file_name = fx::last_path_component(&self.workspace.read(cx).minutes_url());
        let (workspace, this) = (self.workspace.clone(), cx.entity().downgrade());
        Alert::new(Self::DELETE_TITLE)
            .message(Self::delete_message(&file_name))
            .button("Move to Trash", ButtonRole::Destructive)
            .button("Cancel", ButtonRole::Cancel)
            .show(window, cx, move |index, _, cx| {
                let _ = this.update(cx, |this, _| this.confirming_delete = false);
                if index == 0 {
                    workspace.update(cx, |ws, cx| ws.delete_minutes(cx));
                }
            });
    }
}

impl Render for MinutesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.workspace.read(cx);
        let scopes = workspace.minutes_scopes();
        let scope = workspace.minutes_scope;
        let generating = workspace.minutes_generating(cx);
        let minutes = workspace.minutes(cx);
        let minutes_url = workspace.minutes_url();
        let file_name = fx::last_path_component(&minutes_url);

        let mut column = div().size_full().flex().flex_col();
        if scopes.len() > 1 {
            let titles: Vec<String> = scopes
                .iter()
                .map(|s| Self::scope_title(*s, workspace.is_minutes_running(*s, cx), workspace.has_minutes(*s)))
                .collect();
            let selected = scopes.iter().position(|s| *s == scope);
            let mut picker = Picker::new("minutes-scope", titles, selected.unwrap_or(0)).style(PickerStyle::Segmented);
            if selected.is_none() {
                picker = picker.no_selection();
            }
            let (ws, options) = (self.workspace.clone(), scopes.clone());
            column = column.child(
                // `.frame(maxWidth: 280)`: the control is centred in the frame.
                hstack().flex_none().w_full().px(px(12.)).pt(px(12.)).child(
                    div().w(px(280.)).max_w_full().flex().justify_center().child(
                        picker.help(Self::SCOPE_HELP).on_change(move |index: &usize, _, cx| {
                        if let Some(scope) = options.get(*index).copied() {
                            ws.update(cx, |ws, cx| {
                                ws.minutes_scope = scope;
                                cx.notify();
                            });
                        }
                    }),
                    ),
                ),
            );
        }
        let mut bar = hstack().flex_none().w_full().p(px(12.)).child(
            div().flex_1().min_w_0().child(div().w_full().max_w(px(200.)).child(TextField::new(&self.language))),
        );
        if generating {
            bar = bar
                .child(ProgressView::spinner().control_size(ControlSize::Small))
                .child(Button::new("minutes-stop", "Stop").on_click(on_workspace(&self.workspace, |ws, cx| ws.stop_minutes(cx))));
        } else {
            bar = bar.child(
                Button::new("minutes-write", if minutes.is_empty() { "Write Minutes" } else { "Rewrite" })
                    .style(ButtonStyle::BorderedProminent)
                    .disabled(workspace.minutes_entries().is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.generate(cx))),
            );
        }
        column = column.child(bar).child(divider(cx));

        if let Some(error) = workspace.minutes_error(cx) {
            // The text has what the symbol (15 pt and its gap) and the
            // button (its title and 20 pt) leave of the pane; broken where
            // SwiftUI breaks it (InspectorPane.swift:217–224).
            let pane = f32::from(self.scroll.handle().bounds().size.width);
            let error = if pane > 0. {
                let button = f32::from(text_width("Dismiss", 11., FontWeight::NORMAL, window)) + 20.;
                let room = pane - 20. - 22.5 - 8. - button;
                div().whitespace_nowrap().child(swiftui_text::with_line_breaks(
                    &error,
                    Font::CALLOUT.size as f64,
                    swiftui_text::REGULAR,
                    room as f64,
                ))
            } else {
                div().child(error)
            };
            column = column
                .child(
                    div()
                        .flex_none()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(8.))
                        .p(px(10.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .items_start()
                                .gap(px(7.5))
                                .native_font(Font::CALLOUT)
                                .fg(Fg::Red, cx)
                                .child(
                                    div().flex_none().h(Font::CALLOUT.line_height()).flex().items_center().child(
                                        sf_symbol("exclamationmark.triangle").font(Font::CALLOUT).fg(Fg::Red),
                                    ),
                                )
                                .child(div().flex_1().min_w_0().child(error)),
                        )
                        .child(
                            Button::new("minutes-dismiss", "Dismiss")
                                .control_size(ControlSize::Small)
                                .on_click(on_workspace(&self.workspace, |ws, cx| ws.dismiss_minutes_error(cx))),
                        ),
                )
                .child(divider(cx));
        }

        let body = if minutes.is_empty() && !generating {
            // (A `ScrollView` centres content narrower than itself: the text
            // is as wide as its longest line.)
            div()
                .w_full()
                .flex()
                .justify_center()
                .p(px(12.))
                .child(paragraph(
                    Self::placeholder(scope, workspace.minutes_entries().len(), &file_name),
                    Font::BODY,
                    Fg::Secondary,
                    self.scroll.content_width() - 24.,
                    cx,
                ))
        } else {
            div().w_full().p(px(12.)).child(markdown("minutes-text", minutes.clone(), &self.workspace))
        };
        column = column.child(div().flex_1().min_h_0().w_full().child(self.scroll.view("minutes-scroll", body, cx)));

        if !minutes.is_empty() && !generating {
            let exists = nf::file_exists(&minutes_url);
            let title = RecordingNaming::minutes_title(&minutes);
            // The pane's width, as last laid out (the standard width before that).
            let width = f32::from(self.scroll.handle().bounds().size.width);
            let fitted = if exists && title.is_some() {
                Self::fitted_widths(if width > 0. { width } else { 390. }, |title| {
                    f32::from(text_width(title, 13., FontWeight::NORMAL, window))
                })
            } else {
                None
            };
            let mut buttons = hstack().flex_none().w_full().p(px(10.)).child({
                let minutes = minutes.clone();
                Button::new("minutes-copy", "Copy").on_click(move |_, _, _| dialogs::copy_to_pasteboard(&minutes))
            });
            if exists {
                let (show, open) = (minutes_url.clone(), minutes_url.clone());
                buttons = buttons
                    .child(match fitted {
                        Some((width, _)) => Button::new("minutes-show", "Show in Finder").width(px(width))
                            .on_click(move |_, _, _| fb::activate_file_viewer_selecting(std::slice::from_ref(&show)))
                            .into_any_element(),
                        None => Button::new("minutes-show", "Show in Finder")
                            .on_click(move |_, _, _| fb::activate_file_viewer_selecting(std::slice::from_ref(&show)))
                            .into_any_element(),
                    })
                    .child(Button::new("minutes-open", "Open").on_click(move |_, _, _| {
                        dialogs::open_path(&open);
                    }))
                    .child(
                        Button::new("minutes-delete", "Delete…")
                            .help(Self::delete_help(&file_name))
                            .on_click(cx.listener(|this, _, window, cx| this.confirm_delete(window, cx))),
                    );
            }
            // (Where the buttons are cut, SwiftUI leaves 10 pt in the spacer's place.)
            buttons = buttons.child(if fitted.is_some() { div().flex_none().w(px(2.)).ml(px(-8.)) } else { spacer() });
            if let Some(title) = title {
                let (ws, rename_title) = (self.workspace.clone(), title.clone());
                let rename = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    let (recording, start) = {
                        let ws = ws.read(cx);
                        (ws.recording().clone(), ws.audio_start())
                    };
                    library(cx).update(cx, |library, cx| library.request_rename_after(&recording, &rename_title, start, cx));
                };
                buttons = buttons.child(match fitted {
                    Some((_, width)) => Button::new("minutes-rename", "Rename After Title…").width(px(width))
                        .help(Self::rename_help(&title))
                        .on_click(rename)
                        .into_any_element(),
                    None => Button::new("minutes-rename", "Rename After Title…")
                        .help(Self::rename_help(&title))
                        .on_click(rename)
                        .into_any_element(),
                });
            }
            column = column.child(divider(cx)).child(buttons);
        }
        column
    }
}

// MARK: - Speakers

pub struct SpeakersPanel {
    workspace: Entity<RecordingWorkspace>,
    scroll: ScrollArea,
    /// `@State private var drafts: [String: String]`.
    drafts: HashMap<String, String>,
    /// One field per raw speaker id.
    fields: HashMap<String, Entity<InputState>>,
    /// The placeholder each field shows.
    placeholders: HashMap<String, String>,
}

impl SpeakersPanel {
    pub const EMPTY: &'static str = "No speakers yet — the transcript is empty.";
    pub const NO_LABELS: &'static str = "This transcript has no speaker labels (the provider did not separate speakers), so lines are labelled by source.";
    pub const PLAY_HELP: &'static str = "Hear this speaker's first line";

    pub fn new(workspace: Entity<RecordingWorkspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&workspace, window, |this, _, window, cx| {
            this.sync_fields(window, cx);
            cx.notify();
        })
        .detach();
        let mut panel = SpeakersPanel { workspace, scroll: ScrollArea::new(), drafts: HashMap::new(), fields: HashMap::new(), placeholders: HashMap::new() };
        panel.sync_fields(window, cx);
        panel
    }

    pub fn drafts(&self) -> &HashMap<String, String> {
        &self.drafts
    }

    /// The field of the speaker with this raw id.
    pub fn field(&self, raw: &str) -> Option<&Entity<InputState>> {
        self.fields.get(raw)
    }

    /// `"\(count) lines"`.
    pub fn count_text(count: usize) -> String {
        format!("{count} lines")
    }

    pub fn saved_note(metadata_file_name: &str) -> String {
        format!("Names are saved to {metadata_file_name} and used in the transcript, Ask and minutes.")
    }

    /// The fields follow the speakers: one per raw id, showing the draft,
    /// else the saved name (`drafts[raw] ?? workspace.metadata.speakerNames[raw] ?? ""`),
    /// over the placeholder `speakerName(for: raw) ?? raw`.
    fn sync_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let speakers: Vec<(String, String, String)> = {
            let ws = self.workspace.read(cx);
            ws.speakers()
                .into_iter()
                .filter_map(|s| s.raw)
                .map(|raw| {
                    let shown = self
                        .drafts
                        .get(&raw)
                        .cloned()
                        .or_else(|| ws.metadata().speaker_names.get(&raw).cloned())
                        .unwrap_or_default();
                    let placeholder = ws.metadata().speaker_name(Some(&raw)).unwrap_or_else(|| raw.clone());
                    (raw, shown, placeholder)
                })
                .collect()
        };
        self.fields.retain(|raw, _| speakers.iter().any(|(r, _, _)| r == raw));
        for (raw, shown, placeholder) in speakers {
            match self.fields.get(&raw) {
                Some(field) => {
                    // `set_value` is not an edit: it sends no `Change`.
                    if field.read(cx).value().as_ref() != shown.as_str() {
                        field.update(cx, |state, cx| state.set_value(shown, window, cx));
                    }
                    if self.placeholders.get(&raw) != Some(&placeholder) {
                        field.update(cx, |state, cx| state.set_placeholder(placeholder.clone(), window, cx));
                        self.placeholders.insert(raw.clone(), placeholder);
                    }
                }
                None => {
                    let field =
                        cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.clone()).default_value(shown));
                    self.placeholders.insert(raw.clone(), placeholder);
                    let key = raw.clone();
                    cx.subscribe_in(&field, window, move |this, state, event: &InputEvent, window, cx| match event {
                        InputEvent::Change => {
                            this.drafts.insert(key.clone(), state.read(cx).value().to_string());
                            cx.notify();
                        }
                        // `.onSubmit { save(raw) }`
                        InputEvent::PressEnter { .. } => this.save(&key, window, cx),
                        _ => {}
                    })
                    .detach();
                    self.fields.insert(raw, field);
                }
            }
        }
    }

    /// `save(_ raw:)`.
    pub fn save(&mut self, raw: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.drafts.remove(raw) else { return };
        self.workspace.update(cx, |ws, cx| ws.rename_speaker(raw, &draft, cx));
        self.sync_fields(window, cx);
        cx.notify();
    }

    /// The Save Names button: `for s in speakers { if let raw = s.raw { save(raw) } }`.
    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raws: Vec<String> = self.workspace.read(cx).speakers().into_iter().filter_map(|s| s.raw).collect();
        for raw in raws {
            self.save(&raw, window, cx);
        }
    }
}

impl Render for SpeakersPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.workspace.read(cx);
        let speakers: Vec<SpeakerSummary> = workspace.speakers();
        let mut column = div().w_full().flex().flex_col().items_start().gap(px(12.)).p(px(12.));
        if speakers.is_empty() {
            column = column.child(text(Self::EMPTY).fg(Fg::Secondary));
        } else if speakers.iter().all(|s| s.raw.is_none()) {
            column = column.child(text(Self::NO_LABELS).fg(Fg::Secondary));
        }
        for (index, speaker) in speakers.iter().enumerate() {
            let name = match speaker.raw.as_ref().and_then(|raw| self.fields.get(raw)) {
                Some(field) => div().flex_1().min_w_0().child(TextField::new(field)),
                None => div().flex_none().child(text(speaker.label.clone())),
            };
            column = column.child(
                hstack()
                    .w_full()
                    .child(div().flex_none().size(px(10.)).rounded_full().bg(speaker_color(&speaker.key).resolve(cx)))
                    .child(name)
                    .child(
                        div().flex_none().w(px(64.)).flex().justify_end().child(
                            text(Self::count_text(speaker.count)).font(Font::CAPTION).fg(Fg::Secondary),
                        ),
                    )
                    .child(
                        Button::icon(("speaker-play", index), "play.circle")
                            .style(ButtonStyle::Borderless)
                            .help(Self::PLAY_HELP)
                            .on_click(play_from(&self.workspace, speaker.first)),
                    ),
            );
        }
        if speakers.iter().any(|s| s.raw.is_some()) {
            column = column
                .child(
                    hstack().w_full().child(spacer()).child(
                        Button::new("speakers-save", "Save Names")
                            .style(ButtonStyle::BorderedProminent)
                            .disabled(self.drafts.is_empty())
                            .on_click(cx.listener(|this, _, window, cx| this.save_all(window, cx))),
                    ),
                )
                .child(
                    paragraph(
                        Self::saved_note(&fx::last_path_component(&workspace.recording().metadata_url())),
                        Font::CAPTION,
                        Fg::Secondary,
                        self.scroll.content_width() - 24.,
                        cx,
                    ),
                );
        }
        self.scroll.view("speakers-scroll", column, cx)
    }
}

// MARK: - Cut

pub struct CutPanel {
    workspace: Entity<RecordingWorkspace>,
    scroll: ScrollArea,
    library: Entity<LibraryStore>,
    /// The track "Remove from This Recording" is asking about.
    track_to_remove: Option<AudioTrackRole>,
    /// `@State private var confirmCutInPlace`.
    confirm_cut_in_place: bool,
    /// `SilencedBox`'s `@State private var confirmWrite`.
    confirm_write: bool,
}

impl CutPanel {
    pub const INTRODUCTION_SPLIT: &'static str = "Drag across the waveform (or use a line's menu) to select a range, then add it as a cut, make a new recording from it — or, dragged on the Mic or System lane, silence it on that channel only, to take out a noise heard on one side. Export writes a new copy without the cuts (transcript times shifted to match), with the silenced ranges silent, and optionally with the echo removed from the microphone. The original changes only with Cut This Recording, Remove from This Recording and Write to This Recording; what they replace goes to the Trash.";
    pub const INTRODUCTION_MIXED: &'static str = "Drag across the waveform (or use a line's menu) to select a range, then add it as a cut. Export writes a new copy without the cuts, transcript times shifted to match, and optionally with the echo removed from the microphone. The original changes only with Cut This Recording; what it replaces goes to the Trash.";
    pub const ECHO_TITLE: &'static str = "Remove echo from the microphone";
    pub const ECHO_NOTE: &'static str = "Subtracts the system audio the mic picked up from the speakers, over the whole track. Useful before re-transcribing the copy. Takes about a minute per hour of audio.";
    pub const SPLIT_HELP: &'static str = "Write two new recordings: one with the microphone track and its transcript lines, one with the system track and its lines. Each takes that side's minutes, when written. This recording is not changed.";
    pub const CUT_IN_PLACE_HELP: &'static str =
        "Remove the cuts from this recording itself, without a copy; the files as they are now go to the Trash";
    pub const CUT_IN_PLACE_TITLE: &'static str = "Remove the cuts from this recording?";
    pub const REMOVE_TRACK_MESSAGE: &'static str = "Its audio file and the transcript of that channel go to the Trash; the recording keeps the other track. Finder's Put Back restores them. Cuts and silences not yet exported are dropped.";
    pub const SILENCE_EMPTY: &'static str =
        "Nothing silenced. Drag on the Mic or System lane, then press Silence on Mic / System.";
    pub const SILENCE_NOTE: &'static str = "Silenced ranges are heard as silence now and written silent by Export Copy and New recording, or into this recording itself by Write to This Recording. The transcript lines are kept.";
    pub const WRITE_SILENCE_HELP: &'static str =
        "Write the silenced ranges into this recording's own track files; the files as they are now go to the Trash";
    pub const WRITE_SILENCE_TITLE: &'static str = "Write the silence into this recording?";
    pub const WRITE_SILENCE_MESSAGE: &'static str = "The track files with silenced ranges are rewritten, in the same format and length. The files as they are now go to the Trash (Finder's Put Back restores them, once the rewritten file is moved away). Cuts not yet exported are dropped.";

    pub fn new(workspace: Entity<RecordingWorkspace>, cx: &mut Context<Self>) -> Self {
        let library = library(cx);
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        // `library.jobProgress`
        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        CutPanel { workspace, scroll: ScrollArea::new(), library, track_to_remove: None, confirm_cut_in_place: false, confirm_write: false }
    }

    pub fn silence_help(role: AudioTrackRole) -> String {
        format!(
            "Replace this range with silence on the {} track only (in the exported copy; heard as silence now)",
            by_role(role, "microphone", "system")
        )
    }

    pub fn new_range_help(role: AudioTrackRole) -> String {
        format!("Write a new recording with this range of the {} track only", by_role(role, "microphone", "system"))
    }

    pub fn new_track_help(role: AudioTrackRole) -> String {
        format!(
            "Write a new recording that holds the whole {} track and its transcript lines",
            by_role(role, "microphone", "system")
        )
    }

    pub fn remove_track_help(role: AudioTrackRole) -> String {
        format!(
            "Move the {} track of this recording, and its transcript, to the Trash",
            by_role(role, "microphone", "system")
        )
    }

    /// `"Remove the \(trackToRemove == .microphone ? "microphone" : "system") track from this recording?"`.
    pub fn remove_track_title(role: Option<AudioTrackRole>) -> String {
        format!(
            "Remove the {} track from this recording?",
            if role == Some(AudioTrackRole::Microphone) { "microphone" } else { "system" }
        )
    }

    /// The line under the cuts.
    pub fn cuts_summary(removed: f64, result: f64) -> String {
        format!(
            "Removes {}; the copy will be {} long.",
            StudioAsk::timecode(removed, true),
            StudioAsk::timecode(result, true)
        )
    }

    /// The message of "Remove the cuts from this recording?".
    pub fn cut_in_place_message(cuts: usize, removed: f64, silence_is_empty: bool) -> String {
        format!(
            "The audio is rewritten without the {} ({} removed){} and the transcripts are re-timed. No new folder is made. The audio, transcripts and studio.json as they are now go to the Trash (Finder's Put Back restores them, once the new files are moved away). Minutes and saved answers are kept, but their timecodes will no longer match.",
            if cuts == 1 { "cut".to_string() } else { format!("{cuts} cuts") },
            StudioAsk::timecode(removed, true),
            if silence_is_empty { "" } else { ", with the silenced ranges silent," }
        )
    }

    /// The width of "Cut This Recording…" where the row of three buttons
    /// is `width` wide and they do not fit beside each other (8 pt
    /// between them); `None` where they do, or the width is not known.
    pub fn fitted_cut_width(width: f32, measure: impl Fn(&str) -> f32) -> Option<f32> {
        let button = |title: &str| measure(title) + 24.;
        let (clear, cut, export) = (button("Clear Cuts"), button("Cut This Recording…"), button("Export Copy"));
        if width <= 0. || clear + cut + export + 16. <= width {
            return None;
        }
        // 6 pt and 8 pt are left between the buttons.
        Some((width - clear - export - 14.).max(0.))
    }

    /// The text beside the export's progress bar.
    pub fn progress_text(removes_echo: bool, progress: f64) -> &'static str {
        if removes_echo && progress < 0.7 { "Removing echo…" } else { "Writing the copy…" }
    }

    /// `confirmCutInPlace = true`.
    pub fn confirm_cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_cut_in_place {
            return;
        }
        self.confirm_cut_in_place = true;
        let message = {
            let ws = self.workspace.read(cx);
            Self::cut_in_place_message(ws.cuts().len(), ws.cut_plan().removed_duration(), ws.silence().is_empty())
        };
        let (workspace, library, this) = (self.workspace.clone(), self.library.clone(), cx.entity().downgrade());
        Alert::new(Self::CUT_IN_PLACE_TITLE)
            .message(message)
            .button("Cut This Recording", ButtonRole::Destructive)
            .button("Cancel", ButtonRole::Cancel)
            .show(window, cx, move |index, _, cx| {
                let _ = this.update(cx, |this, _| this.confirm_cut_in_place = false);
                if index == 0 {
                    // `Task { await library.applyCuts(of: workspace) }`
                    library.update(cx, |library, cx| library.apply_cuts(&workspace, cx)).detach();
                }
            });
    }

    /// `trackToRemove = role`.
    pub fn confirm_remove_track(&mut self, role: AudioTrackRole, window: &mut Window, cx: &mut Context<Self>) {
        if self.track_to_remove.is_some() {
            return;
        }
        self.track_to_remove = Some(role);
        let (workspace, library, this) = (self.workspace.clone(), self.library.clone(), cx.entity().downgrade());
        Alert::new(Self::remove_track_title(Some(role)))
            .message(Self::REMOVE_TRACK_MESSAGE)
            .button("Move the Track to the Trash", ButtonRole::Destructive)
            .button("Cancel", ButtonRole::Cancel)
            .show(window, cx, move |index, _, cx| {
                let role = this.update(cx, |this, _| this.track_to_remove.take()).ok().flatten();
                if index != 0 {
                    return;
                }
                let Some(role) = role else { return };
                let recording = workspace.update(cx, |ws, cx| {
                    ws.pin_audio_start(cx);
                    ws.recording().clone()
                });
                // `Task { await library.removeTrack(role, from: rec) }`
                library.update(cx, |library, cx| library.remove_track(role, &recording, cx)).detach();
            });
    }

    /// `confirmWrite = true` (`SilencedBox`).
    pub fn confirm_write_silence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_write {
            return;
        }
        self.confirm_write = true;
        let (workspace, library, this) = (self.workspace.clone(), self.library.clone(), cx.entity().downgrade());
        Alert::new(Self::WRITE_SILENCE_TITLE)
            .message(Self::WRITE_SILENCE_MESSAGE)
            .button("Write the Silence", ButtonRole::Destructive)
            .button("Cancel", ButtonRole::Cancel)
            .show(window, cx, move |index, _, cx| {
                let _ = this.update(cx, |this, _| this.confirm_write = false);
                if index != 0 {
                    return;
                }
                let (recording, silence) = workspace.update(cx, |ws, cx| {
                    ws.pin_audio_start(cx);
                    (ws.recording().clone(), ws.silence().clone())
                });
                // `Task { await library.writeSilence(silence, into: rec) }`
                library.update(cx, |library, cx| library.write_silence(&silence, &recording, cx)).detach();
            });
    }

    /// `GroupBox("Selection")`.
    fn selection_box(&self, long: bool, cx: &App) -> GroupBox {
        let workspace = self.workspace.read(cx);
        let can_silence = workspace.can_silence();
        let group = GroupBox::new().title("Selection");
        let Some(s) = workspace.selection else {
            return group.child(div().w_full().child(text("Nothing selected").fg(Fg::Secondary)));
        };
        let mut group = group.child(
            hstack()
                .w_full()
                .child(text(range_text(&s, long)).monospaced_digit())
                .child(text(seconds_text(s.duration())).fg(Fg::Secondary))
                .child(spacer())
                .child(Button::new("selection-play", "Play").on_click(play_from(&self.workspace, s.start)))
                .child(
                    Button::new("selection-cut", "Add as Cut")
                        .style(ButtonStyle::BorderedProminent)
                        .on_click(on_workspace(&self.workspace, |ws, cx| ws.add_selection_as_cut(cx))),
                ),
        );
        if can_silence {
            let mut row = hstack().w_full().child(text("Silence on").fg(Fg::Secondary));
            for role in CHANNELS {
                let mut button = Button::new(("selection-silence", role as usize), by_role(role, "Mic", "System"))
                    .help(Self::silence_help(role))
                    .on_click(on_workspace(&self.workspace, move |ws, cx| ws.silence_selection(role, cx)));
                if workspace.selection_role == Some(role) {
                    button = button.style(ButtonStyle::BorderedProminent);
                }
                row = row.child(button);
            }
            group = group.child(row.child(spacer()));
        }
        let disabled = workspace.export_progress().is_some() || s.duration() <= 0.05;
        let mut row = hstack().w_full().child(text("New recording from").fg(Fg::Secondary));
        if can_silence {
            row = row.child(
                Button::new("selection-new-both", "Both")
                    .help("Write a new recording with this range of the microphone and the system track")
                    .disabled(disabled)
                    .on_click(on_workspace(&self.workspace, move |ws, cx| ws.new_recording(Some(s), None, cx))),
            );
            for role in CHANNELS {
                row = row.child(
                    Button::new(("selection-new", role as usize), by_role(role, "Mic", "System"))
                        .help(Self::new_range_help(role))
                        .disabled(disabled)
                        .on_click(on_workspace(&self.workspace, move |ws, cx| ws.new_recording(Some(s), Some(role), cx))),
                );
            }
        } else {
            row = row.child(
                Button::new("selection-new-range", "This Range")
                    .help("Write a new recording with this range only")
                    .disabled(disabled)
                    .on_click(on_workspace(&self.workspace, move |ws, cx| ws.new_recording(Some(s), None, cx))),
            );
        }
        group.child(row.child(spacer()))
    }

    /// `GroupBox("Cuts")`.
    fn cuts_box(&self, long: bool, cx: &App) -> GroupBox {
        let workspace = self.workspace.read(cx);
        let mut column = div().w_full().flex().flex_col().items_start().gap(px(6.));
        if workspace.cuts().is_empty() {
            column = column.child(div().w_full().child(text("No cuts yet").fg(Fg::Secondary)));
        }
        for (index, c) in workspace.cuts().iter().copied().enumerate() {
            column = column.child(
                hstack()
                    .w_full()
                    .child(text(range_text(&c, long)).monospaced_digit())
                    .child(text(seconds_text(c.duration())).fg(Fg::Secondary))
                    .child(spacer())
                    .child(
                        Button::icon(("cut-play", index), "play.circle")
                            .style(ButtonStyle::Borderless)
                            .help("Play from 3 s before the cut")
                            .on_click(play_from(&self.workspace, fx_max(0.0, c.start - 3.0))),
                    )
                    .child(
                        Button::icon(("cut-remove", index), "trash")
                            .style(ButtonStyle::Borderless)
                            .help("Remove this cut")
                            .on_click(on_workspace(&self.workspace, move |ws, cx| ws.remove_cut(c, cx))),
                    ),
            );
        }
        if !workspace.cuts().is_empty() {
            let plan = workspace.cut_plan();
            column = column
                .child(divider(cx))
                .child(text(Self::cuts_summary(plan.removed_duration(), plan.result_duration())).font(Font::CALLOUT));
        }
        GroupBox::new().title("Cuts").child(column)
    }

    /// `SilencedBox`: the ranges silenced on each channel, with "whole
    /// track" shortcuts.
    fn silenced_box(&self, long: bool, cx: &mut Context<Self>) -> GroupBox {
        let workspace = self.workspace.read(cx);
        let mut column = div().w_full().flex().flex_col().items_start().gap(px(6.));
        if workspace.silence().is_empty() {
            column = column.child(div().w_full().child(text(Self::SILENCE_EMPTY).fg(Fg::Secondary)));
        }
        for role in CHANNELS {
            let name = by_role(role, "Mic", "System");
            for (index, r) in workspace.silence().ranges(role).iter().copied().enumerate() {
                let id = role as usize * 10_000 + index;
                column = column.child(
                    hstack()
                        .w_full()
                        .child(div().flex_none().w(px(46.)).child(text(name).font(Font::CAPTION.bold())))
                        .child(text(range_text(&r, long)).monospaced_digit())
                        .child(text(seconds_text(r.duration())).fg(Fg::Secondary))
                        .child(spacer())
                        .child(
                            Button::icon(("silence-play", id), "play.circle")
                                .style(ButtonStyle::Borderless)
                                .help("Play from 3 s before")
                                .on_click(play_from(&self.workspace, fx_max(0.0, r.start - 3.0))),
                        )
                        .child(
                            Button::icon(("silence-remove", id), "trash")
                                .style(ButtonStyle::Borderless)
                                .help("Hear this range again (remove the silence)")
                                .on_click(on_workspace(&self.workspace, move |ws, cx| ws.remove_silence(r, role, cx))),
                        ),
                );
            }
        }
        let silence_is_empty = workspace.silence().is_empty();
        let exporting = workspace.export_progress().is_some();
        column = column
            .child(divider(cx))
            .child(
                hstack()
                    .w_full()
                    .child(
                        Button::new("silence-whole-mic", "Silence Whole Mic")
                            .control_size(ControlSize::Small)
                            .help("Silence the microphone track over the whole recording in the copy")
                            .on_click(on_workspace(&self.workspace, |ws, cx| {
                                ws.silence_whole_track(AudioTrackRole::Microphone, cx)
                            })),
                    )
                    .child(
                        Button::new("silence-whole-system", "Silence Whole System")
                            .control_size(ControlSize::Small)
                            .help("Silence the system-audio track over the whole recording in the copy")
                            .on_click(on_workspace(&self.workspace, |ws, cx| {
                                ws.silence_whole_track(AudioTrackRole::System, cx)
                            })),
                    )
                    .child(spacer())
                    .child(
                        Button::new("silence-clear", "Clear")
                            .control_size(ControlSize::Small)
                            .disabled(silence_is_empty)
                            .on_click(on_workspace(&self.workspace, |ws, cx| ws.clear_silences(cx))),
                    ),
            )
            .child(
                hstack().w_full().child(
                    Button::new("silence-write", "Write to This Recording…")
                        .control_size(ControlSize::Small)
                        .disabled(silence_is_empty || exporting)
                        .help(Self::WRITE_SILENCE_HELP)
                        .on_click(cx.listener(|this, _, window, cx| this.confirm_write_silence(window, cx))),
                ),
            )
            .child(paragraph(Self::SILENCE_NOTE, Font::CAPTION, Fg::Secondary, self.scroll.content_width() - 34., cx));
        GroupBox::new().title("Silenced").child(column)
    }

    /// `GroupBox("Tracks")`.
    fn tracks_box(&self, cx: &mut Context<Self>) -> GroupBox {
        let exporting = self.workspace.read(cx).export_progress().is_some();
        let mut only = hstack().w_full().child(text("New recording with only").fg(Fg::Secondary));
        for role in CHANNELS {
            only = only.child(
                Button::new(("tracks-only", role as usize), by_role(role, "Mic", "System"))
                    .help(Self::new_track_help(role))
                    .disabled(exporting)
                    .on_click(on_workspace(&self.workspace, move |ws, cx| ws.new_recording(None, Some(role), cx))),
            );
        }
        let split = hstack()
            .w_full()
            .child(text("Two conversations").fg(Fg::Secondary))
            .child(
                Button::new("tracks-split", "Split into Two Recordings")
                    .help(Self::SPLIT_HELP)
                    .disabled(exporting)
                    .on_click(on_workspace(&self.workspace, |ws, cx| ws.split_channels(cx))),
            )
            .child(spacer());
        let mut remove = hstack().w_full().child(text("Remove from this recording").fg(Fg::Secondary));
        for role in CHANNELS {
            remove = remove.child(
                Button::new(("tracks-remove", role as usize), by_role(role, "Mic…", "System…"))
                    .help(Self::remove_track_help(role))
                    .disabled(exporting)
                    .on_click(cx.listener(move |this, _, window, cx| this.confirm_remove_track(role, window, cx))),
            );
        }
        GroupBox::new().title("Tracks").child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(6.))
                .child(only.child(spacer()))
                .child(split)
                .child(remove.child(spacer())),
        )
    }
}

/// Swift's `max(a, b)` for `Double` (`b >= a ? b : a`).
fn fx_max(a: f64, b: f64) -> f64 {
    if b >= a { b } else { a }
}

/// `exportSummary(_:)`.
pub fn export_summary(r: &CutExportResult) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(role) = r.only_role {
        parts.push(format!("Holds the {} track only.", by_role(role, "microphone", "system")));
    }
    if r.is_extract {
        parts.push(format!(
            "A new recording from the selected range; {} transcript lines outside it left out.",
            r.dropped_lines
        ));
    } else if r.removed_seconds > 0.0 {
        parts.push(format!(
            "Removed {} and {} transcript lines.",
            StudioAsk::timecode(r.removed_seconds, true),
            r.dropped_lines
        ));
    }
    if let Some(d) = r.echo_delay {
        // `Int(d * 1000)`: toward zero.
        parts.push(format!("Echo removed from the microphone (echo delay {} ms).", (d * 1000.0) as i64));
    }
    for (role, name) in [(AudioTrackRole::Microphone, "microphone"), (AudioTrackRole::System, "system audio")] {
        if let Some(secs) = r.silenced_seconds.get(&role) {
            parts.push(format!("Silenced {} of the {name}.", StudioAsk::timecode(*secs, true)));
        }
    }
    parts.join(" ")
}

impl Render for CutPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (long, can_silence, can_remove_echo) = {
            let ws = self.workspace.read(cx);
            (ws.duration() >= 3600.0, ws.can_silence(), ws.can_remove_echo())
        };
        let mut column = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(12.))
            .p(px(12.))
            .child(
                paragraph(
                    if can_silence { Self::INTRODUCTION_SPLIT } else { Self::INTRODUCTION_MIXED },
                    Font::BODY,
                    Fg::Secondary,
                    self.scroll.content_width() - 24.,
                    cx,
                ),
            )
            .child(self.selection_box(long, cx))
            .child(self.cuts_box(long, cx));
        if can_silence {
            column = column.child(self.silenced_box(long, cx)).child(self.tracks_box(cx));
        }
        let workspace = self.workspace.read(cx);
        if can_remove_echo {
            let ws = self.workspace.clone();
            column = column.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(6.))
                    .child(
                        Toggle::new("export-removes-echo", "", workspace.export_removes_echo).on_toggle(
                            move |on: &bool, _, cx| {
                                let on = *on;
                                ws.update(cx, |ws, cx| {
                                    ws.export_removes_echo = on;
                                    cx.notify();
                                })
                            },
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap(px(2.))
                            .child(text(Self::ECHO_TITLE))
                            .child(text(Self::ECHO_NOTE).font(Font::CAPTION).fg(Fg::Secondary)),
                    ),
            );
        }
        let mut actions = hstack().w_full();
        if let Some(p) = workspace.export_progress() {
            actions = actions
                .child(div().flex_1().min_w_0().max_w(px(180.)).child(ProgressView::linear(Some(p as f32))))
                .child(text(Self::progress_text(workspace.export_removes_echo, p)).fg(Fg::Secondary));
        } else {
            let no_cuts = workspace.cuts().is_empty();
            // Beside the legacy scroller the three buttons do not fit:
            // SwiftUI then takes the difference from the middle one.
            let fitted = Self::fitted_cut_width(self.scroll.content_width() - 24., |title| {
                f32::from(text_width(title, 13., FontWeight::NORMAL, window))
            });
            actions = actions
                .child(
                    Button::new("cuts-clear", "Clear Cuts")
                        .disabled(no_cuts)
                        .on_click(on_workspace(&self.workspace, |ws, cx| ws.clear_cuts(cx))),
                )
                .child(match fitted {
                    // (SwiftUI leaves 6 pt where the spacer is.)
                    Some(_) => div().flex_none().w(px(0.)).ml(px(-2.)).mr(px(-8.)),
                    None => spacer(),
                })
                .child(match fitted {
                    Some(width) => Button::new("cuts-in-place", "Cut This Recording…").width(px(width))
                        .disabled(no_cuts || self.library.read(cx).job_progress().is_some())
                        .help(Self::CUT_IN_PLACE_HELP)
                        .on_click(cx.listener(|this, _, window, cx| this.confirm_cut(window, cx)))
                        .into_any_element(),
                    None => Button::new("cuts-in-place", "Cut This Recording…")
                        .disabled(no_cuts || self.library.read(cx).job_progress().is_some())
                        .help(Self::CUT_IN_PLACE_HELP)
                        .on_click(cx.listener(|this, _, window, cx| this.confirm_cut(window, cx)))
                        .into_any_element(),
                })
                .child(
                    Button::new("cuts-export", "Export Copy")
                        .style(ButtonStyle::BorderedProminent)
                        .disabled(!workspace.has_edits())
                        .on_click(on_workspace(&self.workspace, |ws, cx| ws.export_cut(cx))),
                );
        }
        column = column.child(actions);
        if let Some(r) = workspace.last_export() {
            let (open_folder, show_folder, library) = (r.folder.clone(), r.folder.clone(), self.library.clone());
            let mut saved = div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(6.))
                .child(label(
                    "checkmark.circle.fill",
                    format!("Saved {}", fx::last_path_component(&r.folder)),
                    Fg::Green,
                ))
                .child(text(export_summary(r)).font(Font::CALLOUT).fg(Fg::Secondary));
            if let Some(note) = workspace.last_export_note() {
                saved = saved.child(text(note.to_string()).font(Font::CALLOUT).fg(Fg::Secondary));
            }
            saved = saved.child(
                hstack()
                    .child(Button::new("export-open", "Open the Copy").on_click(move |_, _, cx| {
                        library.update(cx, |library, cx| library.reveal(&open_folder, cx))
                    }))
                    .child(Button::new("export-show", "Show in Finder").on_click(move |_, _, _| {
                        fb::activate_file_viewer_selecting(std::slice::from_ref(&show_folder))
                    })),
            );
            column = column.child(GroupBox::new().child(saved));
        }
        self.scroll.view("cut-scroll", column, cx)
    }
}

// MARK: - Re-transcribe

pub struct RetranscribePanel {
    workspace: Entity<RecordingWorkspace>,
    scroll: ScrollArea,
    defaults: UserDefaults,
    /// `@AppStorage("studio.retranscribeProvider")`; Swift's default is
    /// `parakeet`.
    provider: String,
    /// `@AppStorage("studio.retranscribeLanguages") private var languages = ""`.
    languages: Entity<InputState>,
}

impl RetranscribePanel {
    pub const PROVIDER_KEY: &'static str = "studio.retranscribeProvider";
    pub const LANGUAGES_KEY: &'static str = "studio.retranscribeLanguages";
    pub const DEFAULT_PROVIDER: &'static str = "cohere";
    /// Choices of earlier versions; the default stands for them.
    pub const REPLACED_PROVIDERS: [&'static str; 2] = ["parakeet", "whisperkit"];
    pub const INTRODUCTION: &'static str = "Run the recording through a transcription provider again, for a better transcript or one from a different engine. The result is saved as a new transcript next to the recording, with exact timing; the existing ones stay.";
    pub const LANGUAGES_PROMPT: &'static str = "Languages, e.g. el, en (blank: provider decides)";
    pub const SETTINGS_NOTE: &'static str = "Cohere Transcribe 2 and Whisper Large v3 Turbo run on this Mac: no audio leaves it, and their models (2.4 and 1.6 GB) are downloaded the first time, or before that in Settings. Give it the languages spoken, the main one first. Keys and models of the others come from the settings file (~/.tool-agents/untype-studio/.env). Soniox, Apple and Azure Realtime only work live, so they are not offered here.";

    pub fn new(
        workspace: Entity<RecordingWorkspace>,
        defaults: UserDefaults,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let provider = defaults
            .string(Self::PROVIDER_KEY)
            .filter(|id| !Self::REPLACED_PROVIDERS.contains(&id.as_str()))
            .unwrap_or_else(|| Self::DEFAULT_PROVIDER.to_string());
        let stored = defaults.string(Self::LANGUAGES_KEY).unwrap_or_default();
        let languages = cx.new(|cx| InputState::new(window, cx).placeholder(Self::LANGUAGES_PROMPT).default_value(stored));
        cx.subscribe(&languages, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                store_languages(&state, &this.defaults, cx);
            }
        })
        .detach();
        // The panes of the models in Settings have the same field.
        cx.observe_global_in::<RetranscribeLanguagesChanged>(window, |this, window, cx| {
            follow_languages(&this.languages, &this.defaults, window, cx);
        })
        .detach();
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        RetranscribePanel { workspace, scroll: ScrollArea::new(), defaults, provider, languages }
    }

    /// `names[id] ?? id`.
    pub fn provider_name(id: &str) -> &str {
        match id {
            "cohere" => "Cohere Transcribe 2 (on this Mac)",
            "whisper" => "Whisper Large v3 Turbo (on this Mac)",
            "gemini" => "Google Gemini",
            "azure" => "Azure OpenAI",
            "elevenlabs" => "ElevenLabs",
            other => other,
        }
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn set_provider(&mut self, id: &str, cx: &mut Context<Self>) {
        self.provider = id.to_string();
        self.defaults.set_string(Self::PROVIDER_KEY, id);
        cx.notify();
    }

    pub fn languages(&self) -> &Entity<InputState> {
        &self.languages
    }

    /// `languages.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }`.
    pub fn language_list(languages: &str) -> Vec<String> {
        nf::split_character(languages, ",", true)
            .into_iter()
            .map(|l| nf::trimming_whitespaces(l).to_string())
            .filter(|l| !l.is_empty())
            .collect()
    }

    /// `"\(Int(p.fraction * 100))% · \(p.segmentsSoFar) lines"`.
    pub fn progress_text(fraction: f64, segments_so_far: usize) -> String {
        format!("{}% · {} lines", (fraction * 100.0) as i64, segments_so_far)
    }

    pub fn done_text(segment_count: usize, files: &[PathBuf]) -> String {
        format!(
            "Wrote {segment_count} lines to {}. It is now the transcript shown; switch with the picker at the top.",
            files.iter().map(|f| fx::last_path_component(f)).collect::<Vec<_>>().join(", ")
        )
    }

    /// The Re-transcribe button's action.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        let languages = Self::language_list(self.languages.read(cx).value().as_ref());
        let provider = self.provider.clone();
        self.workspace.update(cx, |ws, cx| ws.retranscribe(&provider, &languages, cx));
    }
}

impl Render for RetranscribePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.workspace.read(cx);
        let ids = Retranscriber::BATCH_PROVIDER_IDS;
        let selected = ids.iter().position(|id| *id == self.provider);
        let mut picker = Picker::new("retranscribe-provider", ids.map(Self::provider_name), selected.unwrap_or(0));
        if selected.is_none() {
            picker = picker.no_selection();
        }
        let mut column = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(12.))
            .p(px(12.))
            .child(paragraph(Self::INTRODUCTION, Font::BODY, Fg::Secondary, self.scroll.content_width() - 24., cx))
            .child(hstack().child(text("Provider")).child(picker.on_change(cx.listener(
                move |this, index: &usize, _, cx| {
                    if let Some(id) = ids.get(*index) {
                        this.set_provider(id, cx);
                    }
                },
            ))))
            .child(div().w_full().child(TextField::new(&self.languages)))
            .child(paragraph(Self::SETTINGS_NOTE, Font::CAPTION, Fg::Secondary, self.scroll.content_width() - 24., cx));
        if let Some(p) = workspace.retranscribe_progress() {
            let mut progress = div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(6.))
                .child(div().w_full().child(ProgressView::linear(Some(p.fraction as f32))))
                .child(
                    hstack()
                        .w_full()
                        .child(text(Self::progress_text(p.fraction, p.segments_so_far)).monospaced_digit())
                        .child(spacer())
                        .child(
                            Button::new("retranscribe-cancel", "Cancel")
                                .on_click(on_workspace(&self.workspace, |ws, _| ws.cancel_retranscribe())),
                        ),
                );
            if let Some(last) = &p.last_text {
                progress = progress.child(
                    truncation_tooltip(last.clone(), "retranscribe-last", 3).font(Font::CALLOUT).fg(Fg::Secondary),
                );
            }
            column = column.child(progress);
        } else {
            column = column.child(
                hstack().w_full().child(spacer()).child(
                    Button::new("retranscribe-start", "Re-transcribe")
                        .style(ButtonStyle::BorderedProminent)
                        .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                ),
            );
        }
        if let Some(done) = workspace.retranscribe_done() {
            column = column.child(label(
                "checkmark.circle.fill",
                Self::done_text(done.segment_count, &done.files),
                Fg::Green,
            ));
        }
        self.scroll.view("retranscribe-scroll", column, cx)
    }
}

// MARK: - Info

/// Info ▸ Meeting: the calendar meeting this recording is. Linked
/// meetings are saved in `<stem>.studio.json`; "Find in Calendar" runs the
/// configured calendar command (Settings ▸ Studio ▸ Calendar).
pub struct MeetingSection;

impl MeetingSection {
    pub const NO_MATCH: &'static str = "No meeting in your calendar overlaps this recording.";
    pub const RENAME_HELP: &'static str = "Name the recording after the meeting's subject, in front of its date and time.";
    pub const LINK_AND_RENAME_HELP: &'static str =
        "Link the meeting and name the recording after its subject, in front of its date and time.";

    /// `detail(_:confidence:)`.
    pub fn detail(m: &MeetingMatch, confidence: Option<Confidence>) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(confidence) = confidence {
            parts.push(confidence.raw_value().to_string());
        }
        // `Int((x * 100).rounded())`
        parts.push(format!("{} of the meeting recorded", Self::percent(m.meeting_coverage)));
        parts.push(format!("{} of the recording", Self::percent(m.recording_coverage)));
        if m.name_matches {
            parts.push("name matches".to_string());
        }
        parts.join(" · ")
    }

    /// `timeRange(_:_:)`.
    /// `"\(Int((x * 100).rounded())) %"`.
    pub fn percent(share: f64) -> String {
        format!("{} %", (share * 100.0).round() as i64)
    }

    pub fn time_range(start: Timestamp, end: Timestamp) -> String {
        format!("{}–{}", dates::weekday_day_month_hour_minute(start), dates::hour_minute(end))
    }

    /// The attendees line of a linked meeting, as shown and in full (its tooltip).
    pub fn attendees(attendees: &[String]) -> (String, String) {
        let count = attendees.len();
        let shown = format!(
            "{count} attendees: {}{}",
            attendees.iter().take(8).cloned().collect::<Vec<_>>().join(", "),
            if count > 8 { ", …" } else { "" }
        );
        (shown, format!("{count} attendees: {}", attendees.join(", ")))
    }

    /// `"This recording spans \(n) meetings: " + subjects.joined(separator: " · ")`.
    pub fn spans(covered: &[MeetingMatch]) -> String {
        format!(
            "This recording spans {} meetings: {}",
            covered.len(),
            covered.iter().map(|m| m.event.subject.clone()).collect::<Vec<_>>().join(" · ")
        )
    }

    /// `renameAfter(_:)`.
    fn rename_after(workspace: &Entity<RecordingWorkspace>, subject: &str, cx: &mut App) {
        let (recording, start) = {
            let ws = workspace.read(cx);
            (ws.recording().clone(), ws.audio_start())
        };
        library(cx).update(cx, |library, cx| library.request_rename_after(&recording, subject, start, cx));
    }

    fn linked(m: &LinkedMeeting, workspace: &Entity<RecordingWorkspace>, fit: Option<(f32, &dyn Fn(&str) -> f32)>) -> Div {
        let mut column = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(4.))
            .child(text(m.subject.clone()).font(Font::HEADLINE).selectable("meeting-subject"))
            .child(text(Self::time_range(m.start, m.end)).font(Font::CALLOUT).fg(Fg::Secondary));
        if let Some(organizer) = &m.organizer {
            column = column.child(text(format!("Organizer: {organizer}")).font(Font::CAPTION));
        }
        if !m.attendees.is_empty() {
            let (shown, full) = Self::attendees(&m.attendees);
            // The label is the first eight and "…"; its tooltip is the full list.
            column = column.child(
                truncation_tooltip_full(shown, full, "meeting-attendees", 3).font(Font::CAPTION).fg(Fg::Secondary),
            );
        }
        // `HStack { Open in Calendar?; Rename After Meeting…; Unlink }`:
        // where the row is too narrow SwiftUI gives each button its share
        // and AppKit cuts the titles (`fitted_buttons`).
        let has_link = m.web_link.as_deref().is_some_and(|link| Url::from_string(link).is_some());
        let titles: Vec<&str> =
            if has_link { vec![Self::OPEN, Self::RENAME, Self::UNLINK] } else { vec![Self::RENAME, Self::UNLINK] };
        let fitted = fit.and_then(|(width, measure)| {
            let naturals: Vec<f32> = titles.iter().map(|title| measure(title) + 24.).collect();
            Self::fitted_buttons(&naturals, width)
        });
        let width_of = |title: &str| {
            fitted.as_ref().and_then(|widths| titles.iter().position(|t| *t == title).map(|index| widths[index]))
        };
        let mut buttons = hstack().pt(px(2.));
        if let Some(link) = m.web_link.clone().filter(|_| has_link) {
            let open = move |_: &ClickEvent, _: &mut Window, _: &mut App| {
                fb::open_url(&link);
            };
            buttons = match width_of(Self::OPEN) {
                Some(width) => buttons.child(Button::new("meeting-open", Self::OPEN).width(px(width)).on_click(open)),
                None => buttons.child(Button::new("meeting-open", Self::OPEN).on_click(open)),
            };
        }
        let (ws, subject) = (workspace.clone(), m.subject.clone());
        let rename = move |_: &ClickEvent, _: &mut Window, cx: &mut App| Self::rename_after(&ws, &subject, cx);
        buttons = match width_of(Self::RENAME) {
            Some(width) => buttons
                .child(Button::new("meeting-rename", Self::RENAME).width(px(width)).help(Self::RENAME_HELP).on_click(rename)),
            None => buttons.child(Button::new("meeting-rename", Self::RENAME).help(Self::RENAME_HELP).on_click(rename)),
        };
        let unlink = on_workspace(workspace, |ws, cx| ws.unlink_meeting(cx));
        buttons = match width_of(Self::UNLINK) {
            Some(width) => buttons.child(Button::new("meeting-unlink", Self::UNLINK).width(px(width)).on_click(unlink)),
            None => buttons.child(Button::new("meeting-unlink", Self::UNLINK).on_click(unlink)),
        };
        column.child(buttons)
    }

    pub const OPEN: &'static str = "Open in Calendar";
    pub const RENAME: &'static str = "Rename After Meeting…";
    pub const UNLINK: &'static str = "Unlink";

    /// The widths SwiftUI's `HStack` (spacing 8) gives buttons of these
    /// natural widths in `width`, `None` when they fit: the narrowest is
    /// offered an equal share of what is left first and takes what it
    /// needs of it, then the next (measured: 126, 125 and 62 pt of 329 for
    /// 129, 170 and 62).
    pub fn fitted_buttons(naturals: &[f32], width: f32) -> Option<Vec<f32>> {
        let spacing = 8. * naturals.len().saturating_sub(1) as f32;
        if naturals.iter().sum::<f32>() + spacing <= width {
            return None;
        }
        let mut order: Vec<usize> = (0..naturals.len()).collect();
        order.sort_by(|a, b| naturals[*a].total_cmp(&naturals[*b]));
        let mut left = (width - spacing).max(0.);
        let mut widths = vec![0.; naturals.len()];
        for (taken, index) in order.into_iter().enumerate() {
            let share = left / (naturals.len() - taken) as f32;
            widths[index] = naturals[index].min(share);
            left -= widths[index];
        }
        Some(widths)
    }

    fn candidate(index: usize, m: &MeetingMatch, best: bool, confidence: Option<Confidence>, workspace: &Entity<RecordingWorkspace>) -> Div {
        let (link_event, rename_event, ws) = (m.event.clone(), m.event.clone(), workspace.clone());
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(2.))
                    .child(
                        truncation_tooltip(m.event.subject.clone(), ("candidate-subject", index), 2)
                            .font(Font::BODY.weight(if best { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })),
                    )
                    .child(text(Self::time_range(m.event.start, m.event.end)).font(Font::CAPTION).fg(Fg::Secondary))
                    .child(text(Self::detail(m, confidence)).font(Font::CAPTION2).fg(Fg::Secondary)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(4.))
                    .child(
                        Button::new(("candidate-link", index), "Link")
                            .on_click(on_workspace(workspace, move |ws, cx| ws.link_meeting(&link_event, cx))),
                    )
                    .child(
                        Button::new(("candidate-link-rename", index), "Link & Rename…")
                            .help(Self::LINK_AND_RENAME_HELP)
                            .on_click(move |_, _, cx| {
                                ws.update(cx, |ws, cx| ws.link_meeting(&rename_event, cx));
                                Self::rename_after(&ws, &rename_event.subject, cx);
                            }),
                    ),
            )
    }

    /// `Section("Meeting") { … }`.
    fn section(
        workspace: &Entity<RecordingWorkspace>,
        fit: Option<(f32, &dyn Fn(&str) -> f32)>,
        cx: &App,
    ) -> InspectorSection {
        let ws = workspace.read(cx);
        let mut section = InspectorSection::new().header("Meeting");
        if let Some(m) = &ws.metadata().meeting {
            return section.row(form_row(Self::linked(m, workspace, fit)));
        }
        let mut lookup = hstack().child(
            Button::new("meeting-find", if ws.meeting_result().is_none() { "Find in Calendar" } else { "Search Again" })
                .disabled(ws.finding_meeting())
                .on_click(on_workspace(workspace, |ws, cx| ws.find_meeting(cx))),
        );
        if ws.finding_meeting() {
            lookup = lookup.child(ProgressView::spinner().control_size(ControlSize::Small));
        }
        section = section.row(form_row(lookup));
        if let Some(error) = ws.meeting_error() {
            section =
                section.row(form_row(text(error.to_string()).font(Font::CAPTION).fg(Fg::Red).selectable("meeting-error")));
        }
        if let Some(r) = ws.meeting_result() {
            if r.matches.is_empty() {
                section = section.row(form_row(text(Self::NO_MATCH).font(Font::CAPTION).fg(Fg::Secondary)));
            } else {
                if r.spans_several_meetings() {
                    section = section.row(form_row(text(Self::spans(&r.covered)).font(Font::CAPTION).fg(Fg::Orange)));
                }
                for (i, m) in r.matches.iter().take(5).enumerate() {
                    section = section.row(form_row(Self::candidate(
                        i,
                        m,
                        i == 0,
                        if i == 0 { r.confidence } else { None },
                        workspace,
                    )));
                }
            }
        }
        section
    }
}

pub struct InfoPanel {
    workspace: Entity<RecordingWorkspace>,
    scroll: ScrollArea,
}

impl InfoPanel {
    pub const TIMING_NOTE: &'static str = "Live transcripts are placed by the clock time each line was written. If lines start a little early or late, shift them here. Transcripts made by the studio have exact timing and are not shifted.";
    /// `Stepper(…, in: -30...30, step: 0.25)`.
    pub const OFFSET_RANGE: (f64, f64) = (-30.0, 30.0);
    pub const OFFSET_STEP: f64 = 0.25;

    pub fn new(workspace: Entity<RecordingWorkspace>, cx: &mut Context<Self>) -> Self {
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        InfoPanel { workspace, scroll: ScrollArea::form() }
    }

    /// `String(format: "%+.2f s", syncOffsetSec)`.
    pub fn offset_text(seconds: f64) -> String {
        format!("{seconds:+.2} s")
    }

    /// What a press on the stepper sets (`direction` 1 or −1): one step
    /// from the value, inside the range; `None` where the stepper's half
    /// is disabled (the value is at that end).
    pub fn stepped_offset(value: f64, direction: i32) -> Option<f64> {
        let (low, high) = Self::OFFSET_RANGE;
        if (direction > 0 && value >= high) || (direction < 0 && value <= low) {
            return None;
        }
        let next = value + Self::OFFSET_STEP * direction as f64;
        Some(next.clamp(low, high))
    }

    /// `fileRow(_:detail:)`.
    fn file_row(id: usize, url: &Path, detail: Option<String>) -> Div {
        let name = fx::last_path_component(url);
        let mut names = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .child(div().w_full().child(truncation_tooltip(name, ("file-name", id), 1).truncation(Truncation::Middle)));
        if let Some(detail) = detail {
            names = names.child(text(detail).font(Font::CAPTION).fg(Fg::Secondary));
        }
        let url = url.to_path_buf();
        hstack().w_full().child(names).child(
            Button::icon(("file-open", id), "arrow.up.forward.app")
                .style(ButtonStyle::Borderless)
                .help("Open")
                .on_click(move |_, _, _| {
                    dialogs::open_path(&url);
                }),
        )
    }
}

impl Render for InfoPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A row of the form has the pane less the form's 20 pt and the
        // row's 10 pt on each side.
        let pane = f32::from(self.scroll.handle().bounds().size.width);
        let measure = |title: &str| f32::from(text_width(title, 13., FontWeight::NORMAL, window));
        let fit: Option<(f32, &dyn Fn(&str) -> f32)> = if pane > 0. { Some((pane - 60., &measure)) } else { None };
        let workspace = self.workspace.read(cx);
        let rec = workspace.recording().clone();
        let offset = workspace.metadata().sync_offset_sec;
        let ws = self.workspace.clone();
        let timing = InspectorSection::new()
            .header("Timing")
            .row(labeled_row("Audio started", 
                text(dates::day_month_year_hour_minute_second(workspace.audio_start())).fg(Fg::Secondary),
            ))
            // (SwiftUI gives this row 6 pt above and 10.5 pt below its controls.)
            .row(
                hstack()
                    .w_full()
                    .px(px(10.))
                    .pt(px(6.))
                    .pb(px(10.5))
                    .child(text("Line offset"))
                    .child(spacer())
                    .child(
                hstack()
                    .child(text(Self::offset_text(offset)).monospaced_digit().fg(Fg::Secondary))
                    .child(Stepper::new("info-offset").on_step(move |direction: &i32, _, cx| {
                        let direction = *direction;
                        ws.update(cx, |ws, cx| {
                            if let Some(next) = Self::stepped_offset(ws.metadata().sync_offset_sec, direction) {
                                ws.set_sync_offset(next, cx);
                            }
                        })
                    }))
                    .child(
                        Button::new("info-offset-reset", "Reset")
                            .disabled(offset == 0.0)
                            .on_click(on_workspace(&self.workspace, |ws, cx| ws.set_sync_offset(0.0, cx))),
                    ),
                    ),
            )
            .row(form_row(text(Self::TIMING_NOTE).font(Font::CAPTION).fg(Fg::Secondary)));
        let mut audio = InspectorSection::new().header("Audio");
        for (index, track) in rec.tracks.iter().enumerate() {
            audio = audio.row(form_row(Self::file_row(index, &track.url, Some(track.role.raw_value().to_string()))));
        }
        let mut transcripts = InspectorSection::new().header("Transcripts");
        for (index, transcript) in rec.transcripts.iter().enumerate() {
            let detail = if workspace.is_exact(transcript) { "exact timing" } else { "live" };
            transcripts =
                transcripts.row(form_row(Self::file_row(1_000 + index, &transcript.url, Some(detail.to_string()))));
        }
        let mut form = InspectorForm::new()
            .child(MeetingSection::section(&self.workspace, fit, cx))
            .child(timing)
            .child(audio)
            .child(transcripts);
        if !rec.attachments.is_empty() {
            let mut notes = InspectorSection::new().header("Notes");
            for (index, attachment) in rec.attachments.iter().enumerate() {
                notes = notes.row(form_row(Self::file_row(2_000 + index, attachment, None)));
            }
            form = form.child(notes);
        }
        let shown = rec.tracks.first().map(|t| t.url.clone()).unwrap_or_else(|| rec.folder.clone());
        form = form.child(InspectorSection::new().row(form_row(
            Button::new("info-show-folder", "Show Folder in Finder")
                .on_click(move |_, _, _| fb::activate_file_viewer_selecting(std::slice::from_ref(&shown))),
        )));
        self.scroll.view("info-scroll", form, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_have_the_swift_raw_values_and_symbols() {
        assert_eq!(
            Tab::ALL_CASES.map(Tab::raw_value),
            ["Ask", "Minutes", "Speakers", "Cut", "Re-transcribe", "Info"]
        );
        assert_eq!(Tab::from_raw_value("Re-transcribe"), Some(Tab::Retranscribe));
        assert_eq!(Tab::from_raw_value("ask"), None);
        assert_eq!(Tab::Retranscribe.icon(), "waveform.badge.magnifyingglass");
    }

    #[test]
    fn the_ask_button_needs_a_question_and_lines() {
        assert!(AskPanel::ask_enabled("why?", false));
        assert!(!AskPanel::ask_enabled("  \t ", false));
        // `.whitespaces` does not hold the newline.
        assert!(AskPanel::ask_enabled("\n", false));
        assert!(!AskPanel::ask_enabled("why?", true));
        assert_eq!(
            AskPanel::footer(None, "r.studio-qa.md"),
            "Uses the Ask settings · the whole transcript is sent · answers are saved to r.studio-qa.md"
        );
        assert_eq!(
            AskPanel::footer(Some("OpenAI · gpt"), "r.studio-qa.md"),
            "Using OpenAI · gpt · the whole transcript is sent · answers are saved to r.studio-qa.md"
        );
    }

    #[test]
    fn minutes_scope_titles_and_placeholders() {
        assert_eq!(MinutesPanel::scope_title(MinutesScope::Whole, false, false), "Both");
        assert_eq!(MinutesPanel::scope_title(MinutesScope::Microphone, false, true), "Mic ●");
        assert_eq!(MinutesPanel::scope_title(MinutesScope::System, true, true), "System …");
        assert!(MinutesPanel::placeholder(MinutesScope::Whole, 3, "a.minutes.md").ends_with("They are saved to a.minutes.md."));
        assert!(
            MinutesPanel::placeholder(MinutesScope::System, 2, "a.system.minutes.md")
                .starts_with("Minutes of the system audio side alone (2 lines). If the two sides")
        );
        assert!(MinutesPanel::placeholder(MinutesScope::Microphone, 1, "x").starts_with("Minutes of the microphone side alone (1 lines)."));
    }

    #[test]
    fn the_minutes_buttons_share_what_is_left() {
        // Seven points a character.
        let measure = |title: &str| title.chars().count() as f32 * 7.;
        assert_eq!(MinutesPanel::fitted_widths(600., measure), None);
        let (show, rename) = MinutesPanel::fitted_widths(390., measure).expect("cut");
        // Copy 52, Open 52, Delete… 73; 390 − 20 − 34 − 177 = 159 left.
        assert_eq!(show + rename, 159.);
        // "Show in…" is 8 characters: 56 + 11.
        assert_eq!(show, 67.);
        let (show, rename) = MinutesPanel::fitted_widths(100., measure).expect("cut");
        assert_eq!((show, rename), (0., 0.));
    }

    #[test]
    fn cut_texts() {
        assert_eq!(range_text(&CutRange::new(5.9, 65.0), false), "00:05 – 01:05");
        assert_eq!(range_text(&CutRange::new(5.9, 3665.0), true), "00:00:05 – 01:01:05");
        assert_eq!(seconds_text(1.25), "(1.2 s)");
        assert_eq!(seconds_text(0.35), "(0.3 s)");
        assert_eq!(seconds_text(59.96), "(60.0 s)");
        assert_eq!(CutPanel::cuts_summary(61.0, 3600.0), "Removes 00:01:01; the copy will be 01:00:00 long.");
        assert!(CutPanel::cut_in_place_message(1, 2.0, true).starts_with(
            "The audio is rewritten without the cut (00:00:02 removed) and the transcripts are re-timed."
        ));
        assert!(CutPanel::cut_in_place_message(3, 2.0, false).starts_with(
            "The audio is rewritten without the 3 cuts (00:00:02 removed), with the silenced ranges silent, and the transcripts"
        ));
        assert_eq!(CutPanel::remove_track_title(Some(AudioTrackRole::Microphone)), "Remove the microphone track from this recording?");
        assert_eq!(CutPanel::remove_track_title(Some(AudioTrackRole::System)), "Remove the system track from this recording?");
        assert_eq!(CutPanel::remove_track_title(None), "Remove the system track from this recording?");
        assert_eq!(CutPanel::progress_text(true, 0.69), "Removing echo…");
        assert_eq!(CutPanel::progress_text(true, 0.7), "Writing the copy…");
        assert_eq!(CutPanel::progress_text(false, 0.1), "Writing the copy…");
    }

    #[test]
    fn retranscribe_texts() {
        assert_eq!(RetranscribePanel::language_list(" el, en ,, \t,de"), ["el", "en", "de"]);
        assert!(RetranscribePanel::language_list("").is_empty());
        assert_eq!(RetranscribePanel::provider_name("azure"), "Azure OpenAI");
        assert_eq!(RetranscribePanel::provider_name("soniox"), "soniox");
        assert_eq!(RetranscribePanel::progress_text(0.999, 12), "99% · 12 lines");
        assert_eq!(
            RetranscribePanel::done_text(4, &[PathBuf::from("/a/r.mic.x.transcript.jsonl"), PathBuf::from("/a/r.sys.x.transcript.jsonl")]),
            "Wrote 4 lines to r.mic.x.transcript.jsonl, r.sys.x.transcript.jsonl. It is now the transcript shown; switch with the picker at the top."
        );
    }

    #[test]
    fn the_meeting_buttons_share_a_narrow_row() {
        assert_eq!(MeetingSection::fitted_buttons(&[129., 170., 62.], 400.), None);
        // Measured in the Swift app: 126, 125 and 62 pt.
        assert_eq!(MeetingSection::fitted_buttons(&[129., 170., 62.], 329.), Some(vec![125.5, 125.5, 62.]));
        assert_eq!(MeetingSection::fitted_buttons(&[170., 62.], 200.), Some(vec![130., 62.]));
        assert_eq!(MeetingSection::fitted_buttons(&[170., 62.], 240.), None);
    }

    #[test]
    fn the_offset_stepper_stays_in_its_range() {
        assert_eq!(InfoPanel::offset_text(0.0), "+0.00 s");
        assert_eq!(InfoPanel::offset_text(-1.5), "-1.50 s");
        assert_eq!(InfoPanel::offset_text(0.25), "+0.25 s");
        assert_eq!(InfoPanel::stepped_offset(0.0, 1), Some(0.25));
        assert_eq!(InfoPanel::stepped_offset(0.0, -1), Some(-0.25));
        assert_eq!(InfoPanel::stepped_offset(29.9, 1), Some(30.0));
        assert_eq!(InfoPanel::stepped_offset(30.0, 1), None);
        assert_eq!(InfoPanel::stepped_offset(-30.0, -1), None);
        assert_eq!(InfoPanel::stepped_offset(-30.0, 1), Some(-29.75));
    }

    #[test]
    fn speaker_colours_follow_the_key() {
        assert_eq!(speaker_color("source:microphone"), Fg::Blue);
        assert_eq!(speaker_color("source:system"), Fg::Orange);
        // "1": 49 % 10 = 9 → red; "Speaker 1" as Swift's reduce over the scalars.
        assert_eq!(speaker_color("1"), Fg::Red);
        let n = "Speaker 1".chars().fold(0u32, |n, c| n.wrapping_mul(31).wrapping_add(c as u32));
        assert_eq!(speaker_color("Speaker 1"), [Fg::Blue, Fg::Orange, Fg::Green, Fg::Purple, Fg::Pink, Fg::Teal, Fg::Brown, Fg::Indigo, Fg::Mint, Fg::Red][(n % 10) as usize]);
    }
}
