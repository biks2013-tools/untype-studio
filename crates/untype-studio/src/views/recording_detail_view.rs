//! Port of `Sources/untype-studio/Views/RecordingDetailView.swift` — plan-024 T9.
//!
//! Header, player and waveform on top; transcript on the left and the
//! tools (Ask, Minutes, Speakers, Cut, Re-transcribe, Info) on the right.
//!
//! How the SwiftUI views map: `RecordingDetailView` is the GPUI view entity
//! (one per recording id, made by `ContentView`); `RecordingHeader`,
//! `TranscriptPicker`, `ErrorBanner`, `PlayerBar`, `WaveformStrip`,
//! `ChannelLane`, `WaveformLane`, `EchoSettingsView` and `PaneResizeHandle`
//! are its `fn`s of the same names in snake case. `TranscriptPane` and
//! `InspectorPane` are view entities of their own.
//!
//! Two things the Swift body does are done elsewhere in this port:
//! `.onChange(of: SharedSettingsStore.shared.values)` and
//! `.onChange(of: player.canFilterEcho, initial: true)` are inside
//! `model::player_controller` (it observes the settings store and applies the
//! `studio.echoFilter` preference itself); the `openURL` action for
//! `untype-studio://seek?t=` links is where the links are drawn
//! (`views::markdown_text`).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, AppContext, Bounds, Context, DispatchPhase, Entity, Hsla, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Path, PathBuilder, Pixels, Render, SharedString,
    StyleRefinement, Styled, Window, canvas, deferred, div, point, prelude::*, px,
};
use jiff::Timestamp;
use native_look::prelude::*;
use ntakker_settings_ui::UserDefaults;
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSDate, NSDateFormatter, NSString};
use untype_studio_kit::ask::studio_ask::StudioAsk;
use untype_studio_kit::audio::echo_processor::{Adaptation, EchoFilterSettings, Suppression};
use untype_studio_kit::cutting::cut_plan::CutRange;
use untype_studio_kit::library::recording::AudioTrackRole;

use crate::model::library_store::LibraryStore;
use crate::model::player_controller::PlayerController;
use crate::model::recording_workspace::RecordingWorkspace;
use crate::views::inspector_pane::InspectorPane;
use crate::views::transcript_pane::TranscriptPane;
use crate::views::truncation_tooltip::{truncation_tooltip, truncation_tooltip_otherwise};
use crate::widgets::borderless::{BorderlessPicker, borderless};

/// Swift's `max(a, b)` / `min(a, b)` for `Double`.
fn swift_max(a: f64, b: f64) -> f64 {
    if b >= a { b } else { a }
}
fn swift_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// What a `WaveformLane` shows: the whole recording (`role: nil`) or one channel.
type LaneRole = Option<AudioTrackRole>;

pub struct RecordingDetailView {
    workspace: Entity<RecordingWorkspace>,
    library: Entity<LibraryStore>,
    defaults: UserDefaults,
    transcript: Entity<TranscriptPane>,
    inspector: Entity<InspectorPane>,
    /// `@AppStorage("studio.inspectorWidth")`.
    inspector_width: f64,
    /// `@State dragStartWidth`.
    drag_start_width: Option<f64>,
    /// The resize handle's drag: where the pointer went down (window x).
    handle_drag: Option<f32>,
    /// The `GeometryReader`'s size and the inspector's frame, as last laid out.
    body_bounds: Rc<Cell<Bounds<Pixels>>>,
    inspector_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// `PlayerBar`'s `@State showEchoSettings` and the button it points at.
    show_echo_settings: bool,
    echo_button_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// `WaveformLane`'s `@State dragStart`, with the lane it belongs to.
    lane_drag: Option<(LaneRole, LaneGesture)>,
    lane_bounds: Rc<RefCell<HashMap<LaneRole, Bounds<Pixels>>>>,
    lane_paths: Rc<RefCell<HashMap<LaneRole, LanePath>>>,
    /// The header's date text and the session's other parts, kept between
    /// the player's 20 Hz notifications.
    date_text: Option<(Timestamp, SharedString)>,
    session_part_ids: Vec<String>,
}

impl RecordingDetailView {
    pub const INSPECTOR_WIDTH_KEY: &'static str = "studio.inspectorWidth";
    pub const INSPECTOR_STANDARD_WIDTH: f64 = 390.;
    pub const INSPECTOR_MIN_WIDTH: f64 = 300.;
    pub const TRANSCRIPT_MIN_WIDTH: f64 = 380.;

    pub fn new(
        workspace: Entity<RecordingWorkspace>,
        library: Entity<LibraryStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_defaults(workspace, library, UserDefaults::standard(), window, cx)
    }

    /// The view over the given preferences (tests: a throwaway suite).
    pub fn with_defaults(
        workspace: Entity<RecordingWorkspace>,
        library: Entity<LibraryStore>,
        defaults: UserDefaults,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let player = workspace.read(cx).player().clone();
        cx.observe(&workspace, |this, _, cx| {
            this.refresh_session_parts(cx);
            cx.notify();
        })
        .detach();
        cx.observe(&library, |this, _, cx| {
            this.refresh_session_parts(cx);
            cx.notify();
        })
        .detach();
        cx.observe(&player, |_, _, cx| cx.notify()).detach();
        // SwiftUI's popover is transient: it closes when the window stops
        // being the key window (another app or window comes to the front).
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() && this.show_echo_settings {
                this.show_echo_settings = false;
                cx.notify();
            }
        })
        .detach();
        let transcript = cx.new(|cx| TranscriptPane::new(workspace.clone(), window, cx));
        let inspector = cx.new(|cx| InspectorPane::with_defaults(workspace.clone(), defaults.clone(), window, cx));
        let mut this = RecordingDetailView {
            workspace,
            library,
            inspector_width: Self::stored_inspector_width(&defaults),
            defaults,
            transcript,
            inspector,
            drag_start_width: None,
            handle_drag: None,
            body_bounds: Rc::default(),
            inspector_bounds: Rc::default(),
            show_echo_settings: false,
            echo_button_bounds: Rc::default(),
            lane_drag: None,
            lane_bounds: Rc::default(),
            lane_paths: Rc::default(),
            date_text: None,
            session_part_ids: Vec::new(),
        };
        this.refresh_session_parts(cx);
        this
    }

    /// `@AppStorage("studio.inspectorWidth") … = Self.inspectorStandardWidth`:
    /// the stored number, or the standard width while nothing is stored.
    pub fn stored_inspector_width(defaults: &UserDefaults) -> f64 {
        if defaults.has(Self::INSPECTOR_WIDTH_KEY) {
            defaults.double(Self::INSPECTOR_WIDTH_KEY)
        } else {
            Self::INSPECTOR_STANDARD_WIDTH
        }
    }

    /// `clampedInspectorWidth(_:available:)`.
    pub fn clamped_inspector_width(proposed: f64, available: f64) -> f64 {
        let max_width = swift_max(Self::INSPECTOR_MIN_WIDTH, available - Self::TRANSCRIPT_MIN_WIDTH - 1.);
        swift_min(swift_max(proposed, Self::INSPECTOR_MIN_WIDTH), max_width)
    }

    pub fn workspace(&self) -> &Entity<RecordingWorkspace> {
        &self.workspace
    }

    pub fn transcript(&self) -> &Entity<TranscriptPane> {
        &self.transcript
    }

    pub fn inspector(&self) -> &Entity<InspectorPane> {
        &self.inspector
    }

    pub fn inspector_width(&self) -> f64 {
        self.inspector_width
    }

    fn set_inspector_width(&mut self, width: f64, cx: &mut Context<Self>) {
        self.inspector_width = width;
        self.defaults.set_double(Self::INSPECTOR_WIDTH_KEY, width);
        cx.notify();
    }

    /// `PaneResizeHandle.onDrag`: `translation` is the pointer's horizontal
    /// distance from where the drag began; `width` the inspector's width on
    /// screen and `available` the width of the two panes together.
    pub fn resize_dragged(&mut self, translation: f64, width: f64, available: f64, cx: &mut Context<Self>) {
        let start = self.drag_start_width.unwrap_or(width);
        if self.drag_start_width.is_none() {
            self.drag_start_width = Some(start);
        }
        self.set_inspector_width(Self::clamped_inspector_width(start - translation, available), cx);
    }

    /// `PaneResizeHandle.onEnd`.
    pub fn resize_ended(&mut self) {
        self.drag_start_width = None;
    }

    /// `PaneResizeHandle.onReset`.
    pub fn resize_reset(&mut self, cx: &mut Context<Self>) {
        self.set_inspector_width(Self::INSPECTOR_STANDARD_WIDTH, cx);
    }

    fn refresh_session_parts(&mut self, cx: &mut Context<Self>) {
        let recording = self.workspace.read(cx).recording().clone();
        self.session_part_ids = self.library.read(cx).session_parts(&recording).iter().map(|part| part.id()).collect();
    }

    /// The waveform strip's height: `workspace.canSilence ? 112 : 72`.
    pub fn waveform_strip_height(can_silence: bool) -> f32 {
        if can_silence { 112. } else { 72. }
    }
}

// MARK: - RecordingHeader

impl RecordingDetailView {
    /// `Text(date, format: .dateTime.weekday(.wide).day().month(.wide).year().hour().minute())`.
    ///
    /// `Date.FormatStyle` asks ICU for the best pattern of the skeleton
    /// `EEEEdMMMMyjmm` in the user's locale; so does
    /// `setLocalizedDateFormatFromTemplate`.
    pub fn header_date(date: Timestamp) -> String {
        autoreleasepool(|_| {
            let formatter = NSDateFormatter::new();
            formatter.setLocalizedDateFormatFromTemplate(&NSString::from_str("EEEEdMMMMyjmm"));
            let date: objc2::rc::Retained<NSDate> = crate::foundation_bridge::date_object(date);
            formatter.stringFromDate(&date).to_string()
        })
    }

    /// The third text of the header's details: `mic + system`, or the
    /// audio file's extension in capitals.
    pub fn header_kind(workspace: &RecordingWorkspace) -> String {
        let tracks = &workspace.recording().tracks;
        if tracks.len() > 1 {
            return "mic + system".to_string();
        }
        tracks
            .first()
            .map(|track| track.url.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default())
            .unwrap_or_default()
    }

    /// `"\(workspace.entries.count) lines"`.
    pub fn header_lines(count: usize) -> String {
        format!("{count} lines")
    }

    pub fn join_parts_title(count: usize) -> String {
        format!("Join the {count} Parts…")
    }

    pub fn join_parts_help(count: usize) -> String {
        format!("This session was recorded in {count} parts: select them all to join them into one recording")
    }

    fn recording_header(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let workspace = self.workspace.read(cx);
        let name = workspace.recording().display_name();
        let audio_start = workspace.audio_start();
        let duration = workspace.duration();
        let kind = Self::header_kind(workspace);
        let lines = Self::header_lines(workspace.entries().len());
        let meeting = workspace.metadata().meeting.as_ref().map(|m| m.subject.clone());
        let date = match &self.date_text {
            Some((at, text)) if *at == audio_start => text.clone(),
            _ => {
                let text: SharedString = Self::header_date(audio_start).into();
                self.date_text = Some((audio_start, text.clone()));
                text
            }
        };

        let mut titles = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.))
            .min_w_0()
            .flex_shrink_1()
            // (SwiftUI's line of this font is half a point taller than GPUI's.)
            .child(div().max_w_full().pb(px(0.5)).child(truncation_tooltip(name, "header-name", 1).font(Font::TITLE2.bold())));
        if let Some(subject) = meeting {
            // `Label(subject, systemImage: "calendar")`: the title starts
            // 22.5 pt in, the symbol is centred 7.5 pt in (measured).
            titles = titles.child(
                div()
                    .max_w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .native_font(Font::CALLOUT)
                    .child(div().flex_none().w(px(LABEL_CALLOUT_TITLE_X)).flex().child(
                        div().w(px(LABEL_CALLOUT_ICON_BOX)).flex().justify_center().child(sf_symbol("calendar")),
                    ))
                    .child(div().min_w_0().child(truncation_tooltip_otherwise(
                        subject,
                        "header-meeting",
                        1,
                        "Linked meeting (Info ▸ Meeting)",
                    ))),
            );
        }
        let mut details = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .native_font(Font::CALLOUT)
            .fg(Fg::Secondary, cx)
            .whitespace_nowrap()
            .child(date);
        if duration > 0. {
            details = details.child(StudioAsk::timecode(duration, true));
        }
        details = details.child(kind).child(lines);
        titles = titles.child(details);

        let mut header = div()
            .flex_none()
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(8.))
            .px(px(16.))
            .pt(px(12.))
            .pb(px(5.5))
            .child(titles)
            .child(div().flex_1().min_w(px(8.)));
        let parts = self.session_part_ids.clone();
        if !parts.is_empty() {
            let library = self.library.clone();
            let count = parts.len();
            // `HStack(alignment: .firstTextBaseline)`: the button's title
            // sits on the name's baseline.
            header = header.child(
                div().flex_none().pt(px(HEADER_BUTTON_TOP)).child(
                    Button::new("join-parts", Self::join_parts_title(count))
                        .symbol("rectangle.stack.badge.plus")
                        .help(Self::join_parts_help(count))
                        .on_click(move |event, _, cx| {
                            if !event.standard_click() {
                                return;
                            }
                            let selection: BTreeSet<String> = parts.iter().cloned().collect();
                            library.update(cx, |library, cx| library.set_selection(selection, cx));
                        }),
                ),
            );
        }
        header.child(self.transcript_picker(cx))
    }

    /// `TranscriptPicker.pickerTitle`.
    pub fn transcript_picker_title(workspace: &RecordingWorkspace) -> String {
        let shown: Vec<_> = workspace
            .recording()
            .transcripts
            .iter()
            .filter(|t| workspace.visible_transcripts().contains(&t.url))
            .collect();
        match shown.len() {
            0 => "No transcript shown".to_string(),
            1 => shown[0].display_name(),
            n => format!("{n} transcripts"),
        }
    }

    /// The menu's rows: title, whether it is ticked, the transcript's file.
    pub fn transcript_picker_items(workspace: &RecordingWorkspace) -> Vec<(String, bool, std::path::PathBuf)> {
        workspace
            .recording()
            .transcripts
            .iter()
            .map(|t| {
                let title = t.display_name() + if workspace.is_exact(t) { " · exact timing" } else { "" };
                (title, workspace.visible_transcripts().contains(&t.url), t.url.clone())
            })
            .collect()
    }

    /// `TranscriptPicker`: which transcripts are shown (several can be on
    /// at once, e.g. mic + system).
    fn transcript_picker(&self, cx: &App) -> AnyElement {
        let workspace = self.workspace.read(cx);
        if workspace.recording().transcripts.is_empty() {
            return div()
                .flex_none()
                .pt(px(HEADER_TEXT_TOP))
                .child(text("No transcript").font(Font::BODY).fg(Fg::Secondary))
                .into_any_element();
        }
        let entity = self.workspace.clone();
        div()
            .flex_none()
            .child(MenuButton::new("transcript-picker", menu_label_title(&Self::transcript_picker_title(workspace))).symbol("text.quote").menu(
                move |_, cx| {
                    let mut menu = NativeMenu::new();
                    for (title, on, url) in Self::transcript_picker_items(entity.read(cx)) {
                        let entity = entity.clone();
                        menu = menu.checked_item(title, on, move |_, cx| {
                            entity.update(cx, |ws, cx| ws.set_transcript_visible(&url, !on, cx));
                        });
                    }
                    menu
                },
            ))
            .into_any_element()
    }
}

/// Measured on the Swift app (`RecordingHeader`, `PlayerBar`).
const LABEL_CALLOUT_TITLE_X: f32 = 22.5;
const LABEL_CALLOUT_ICON_BOX: f32 = 15.;
const HEADER_BUTTON_TOP: f32 = 1.;
const HEADER_TEXT_TOP: f32 = 5.;
const PLAYER_BAR_CONTENT_HEIGHT: f32 = 19.;
const LABEL_TITLE3_GAP: f32 = 8.5;
const CHECKBOX_TITLE_GAP: f32 = 5.;

/// The title of a `Menu { … } label: { Label(title, systemImage:) }`.
/// SwiftUI leaves 5.5 pt more between the symbol and the title than
/// AppKit's pop-up button (`native_look::MenuButton`) does; a four-per-em
/// and a six-per-em space in front of the title are that wide at 13 pt.
pub fn menu_label_title(title: &str) -> String {
    format!("\u{2005}\u{2006}{title}")
}

// MARK: - ErrorBanner

/// `ErrorBanner(message:dismiss:)`.
pub fn error_banner(
    message: impl Into<SharedString>,
    dismiss: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let theme = NativeTheme::global(cx);
    div().flex_none().w_full().px(px(12.)).pb(px(6.)).child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(8.))
            .p(px(10.))
            .rounded(px(8.))
            .bg(theme.orange.opacity(0.12))
            .native_font(Font::CALLOUT)
            .text_color(theme.label)
            .child(div().flex_none().child(sf_symbol("exclamationmark.triangle.fill").fg(Fg::Orange)))
            .child(div().min_w_0().child(text(message).selectable("error-banner-text")))
            .child(div().flex_1().min_w(px(8.)))
            .child(borderless("error-banner-dismiss", |_, _, _| sf_symbol("xmark")).on_click(dismiss)),
    )
}

// MARK: - PlayerBar

impl RecordingDetailView {
    pub const ECHO_ON_TITLE: &'static str = "Echo removed";
    pub const ECHO_OFF_TITLE: &'static str = "Remove echo";
    pub const ECHO_ON_HELP: &'static str = "Echo filter on: the system audio that leaked into the microphone is being subtracted. Click to hear the original.";
    pub const ECHO_OFF_HELP: &'static str = "Echo filter: subtract the system audio that leaked into the microphone (speakers picked up by the mic), while you listen. The files are not changed.";
    pub const ECHO_SETTINGS_HELP: &'static str =
        "Echo filter settings: strength, extra suppression, adaptation speed, echo delay";
    pub const SKIP_CUTS_HELP: &'static str = "Preview the cut: playback jumps over the ranges marked for removal";

    /// The player bar's clock: `"<now> / <duration>"`, both in long form.
    pub fn player_clock(current_time: f64, duration: f64) -> String {
        format!("{} / {}", StudioAsk::timecode(current_time, true), StudioAsk::timecode(duration, true))
    }

    /// A speed's name in the picker: `r == 1 ? "1×" : String(format: "%g×", r)`.
    pub fn rate_title(rate: f32) -> String {
        if rate == 1. {
            return "1×".to_string();
        }
        // `%g` of these values: the shortest decimal form.
        format!("{rate}×")
    }

    fn player_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let workspace = self.workspace.read(cx);
        let player_entity = workspace.player().clone();
        let player = player_entity.read(cx);
        let theme = NativeTheme::global(cx);
        let playing = player.is_playing();
        let skip = |seconds: f64| {
            let player = player_entity.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| player.update(cx, |p, cx| p.skip(seconds, cx))
        };
        let toggle_play = {
            let player = player_entity.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| player.update(cx, |p, cx| p.toggle_play(cx))
        };

        let mut bar = div()
            .flex_none()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .py(px(6.))
            .native_font(Font::TITLE3)
            .text_color(theme.label)
            .child(
                div().h(px(PLAYER_BAR_CONTENT_HEIGHT)).flex().items_center().child(
                    borderless("player-back", |_, _, _| sf_symbol("gobackward.10"))
                        .help("Back 10 s (←: 5 s)")
                        .on_click(skip(-10.)),
                ),
            )
            .child(
                borderless("player-play", move |_, _, _| {
                    div().w(px(18.)).flex().justify_center().child(sf_symbol(if playing { "pause.fill" } else { "play.fill" }))
                })
                .help("Play / pause (space)")
                .disabled(player.duration() == 0.)
                .on_click(toggle_play),
            )
            .child(
                borderless("player-forward", |_, _, _| sf_symbol("goforward.10"))
                    .help("Forward 10 s (→: 5 s)")
                    .on_click(skip(10.)),
            )
            .child(
                div().flex_none().child(
                    text(Self::player_clock(player.current_time(), player.duration()))
                        .font(Font::CALLOUT.monospaced_digit())
                        .fg(Fg::Secondary),
                ),
            )
            .child(div().flex_1().min_w(px(8.)));
        if let Some(error) = player.load_error() {
            let message = format!("Audio: {error}");
            bar = bar.child(
                div().min_w_0().flex_shrink_1().child(truncation_tooltip(message, "player-load-error", 1).font(Font::CAPTION).fg(Fg::Red)),
            );
        }
        if player.can_filter_echo() {
            let on = player.echo_filter();
            let color = if on { theme.accent } else { theme.secondary_label };
            let toggle = player_entity.clone();
            let bounds = self.echo_button_bounds.clone();
            bar = bar
                .child(
                    borderless("player-echo", move |_, _, _| {
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(LABEL_TITLE3_GAP))
                            .text_color(color)
                            .child(sf_symbol(if on { "ear.fill" } else { "ear" }))
                            .child(if on { Self::ECHO_ON_TITLE } else { Self::ECHO_OFF_TITLE })
                    })
                    .help(if on { Self::ECHO_ON_HELP } else { Self::ECHO_OFF_HELP })
                    .on_click(move |_, _, cx| toggle.update(cx, |p, cx| p.toggle_echo_filter(cx))),
                )
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .child(canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).absolute().size_full())
                        .child(
                            borderless("player-echo-settings", |_, _, _| sf_symbol("slider.horizontal.3"))
                                // (No hint over the popover that is open under it.)
                                .help(if self.show_echo_settings { "" } else { Self::ECHO_SETTINGS_HELP })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_echo_settings = !this.show_echo_settings;
                                    cx.notify();
                                })),
                        ),
                );
        }
        let no_cuts = workspace.cuts().is_empty();
        let preview = workspace.preview_cuts();
        let ws = self.workspace.clone();
        bar = bar.child(
            title3_checkbox("player-skip-cuts", "Skip cuts", preview, no_cuts, cx, move |on, _, cx| {
                ws.update(cx, |ws, cx| ws.set_preview_cuts(on, cx))
            })
            .help(Self::SKIP_CUTS_HELP),
        );
        let rate = player.rate();
        let rates = PlayerController::AVAILABLE_RATES;
        let set_rate = player_entity.clone();
        bar.child(
            div().flex_none().w(px(70.)).flex().justify_center().child(
                BorderlessPicker::new("player-speed", rates.map(Self::rate_title), rates.iter().position(|r| *r == rate))
                    .on_change(move |index, _, cx| {
                        if let Some(rate) = rates.get(*index) {
                            set_rate.update(cx, |p, cx| p.set_rate(*rate, cx));
                        }
                    }),
            ),
        )
    }
}

/// `Toggle(title, isOn:).toggleStyle(.checkbox)` under `.font(.title3)`
/// (the player bar, and the echo settings that inherit its font): AppKit's
/// box with the title in that font. `native_look`'s checkbox draws its
/// title at 13 pt.
fn title3_checkbox(
    id: &'static str,
    title: &'static str,
    on: bool,
    disabled: bool,
    cx: &App,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let theme = NativeTheme::global(cx);
    let on_toggle = Rc::new(on_toggle);
    let (from_box, from_title) = (on_toggle.clone(), on_toggle);
    div()
        .id(id)
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(CHECKBOX_TITLE_GAP))
        .native_font(Font::TITLE3)
        .child(Toggle::new((id, 0usize), "", on).disabled(disabled).on_toggle(move |on, window, cx| from_box(*on, window, cx)))
        .child(
            div()
                .id((id, 1usize))
                .text_color(if disabled { theme.tertiary_label } else { theme.label })
                .child(title)
                .when(!disabled, |this| {
                    this.on_click(move |event, window, cx| {
                        if event.standard_click() {
                            from_title(!on, window, cx)
                        }
                    })
                }),
        )
}

// MARK: - WaveformStrip, ChannelLane, WaveformLane

/// `WaveformLane`'s drag gesture, as numbers: where the pointer went down
/// in the lane (`g.startLocation.x`), the lane's width and the duration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaneGesture {
    pub start_x: f64,
    pub width: f64,
    pub duration: f64,
}

impl LaneGesture {
    /// The pointer must travel further than this for a drag to select.
    pub const CLICK_SLOP: f64 = 3.;

    /// `max(0, min(duration, x / w * duration))`.
    pub fn time_at(x: f64, width: f64, duration: f64) -> f64 {
        swift_max(0., swift_min(duration, x / width * duration))
    }

    /// `dragStart`.
    pub fn drag_start(&self) -> f64 {
        Self::time_at(self.start_x, self.width, self.duration)
    }

    /// `.onChanged`: the selection to set, once the pointer is more than
    /// 3 pt from where it went down.
    pub fn changed(&self, x: f64) -> Option<CutRange> {
        if !(self.duration > 0.) {
            return None;
        }
        let t = Self::time_at(x, self.width, self.duration);
        if (x - self.start_x).abs() > Self::CLICK_SLOP { Some(CutRange::new(self.drag_start(), t)) } else { None }
    }

    /// `.onEnded`: a click (3 pt or less from the start) clears the
    /// selection and seeks to the returned time.
    pub fn ended(&self, x: f64) -> Option<f64> {
        if !(self.duration > 0.) {
            return None;
        }
        if (x - self.start_x).abs() <= Self::CLICK_SLOP { Some(Self::time_at(x, self.width, self.duration)) } else { None }
    }
}

/// The lane's corner radius (`RoundedRectangle(cornerRadius: 6)`).
pub const LANE_CORNER_RADIUS: f32 = 6.;

/// The `Canvas`'s path — a rect per peak, `max(1, step * 0.8)` wide and at
/// least a point tall around the middle — as the outline of its union:
/// closed polygons in the lane's coordinates. (The rects overlap when there
/// are more peaks than points; Core Graphics fills the union once, and so
/// does one polygon.)
pub fn peak_polygons(peaks: &[f32], width: f32, height: f32) -> Vec<Vec<(f32, f32)>> {
    if peaks.is_empty() || !(width > 0.) {
        return Vec::new();
    }
    let mid = height as f64 / 2.;
    let step = width as f64 / peaks.len() as f64;
    let bar = swift_max(1., step * 0.8);
    let amp = |i: usize| swift_max(0.5, peaks[i] as f64 * (mid - 2.));
    // Columns (from, to, amplitude) of the union, left to right.
    let mut runs: Vec<Vec<(f64, f64, f64)>> = Vec::new();
    let mut current: Vec<(f64, f64, f64)> = Vec::new();
    let n = peaks.len();
    // Rect i covers [i * step, i * step + bar). Starts and ends both rise
    // with i, so the rects over a point are a window of indices.
    let (mut lo, mut hi) = (0usize, 0usize); // rects lo..hi cover the sweep position
    let mut x = 0f64;
    loop {
        // The next place the set of covering rects changes.
        let next_start = if hi < n { Some(hi as f64 * step) } else { None };
        let next_end = if lo < hi { Some(lo as f64 * step + bar) } else { None };
        let next = match (next_start, next_end) {
            (Some(s), Some(e)) => swift_min(s, e),
            (Some(s), None) => s,
            (None, Some(e)) => e,
            (None, None) => break,
        };
        if lo < hi && next > x {
            let top = (lo..hi).map(amp).fold(0f64, swift_max);
            match current.last_mut() {
                Some(last) if last.2 == top => last.1 = next,
                _ => current.push((x, next, top)),
            }
        }
        x = next;
        while lo < hi && lo as f64 * step + bar <= x {
            lo += 1;
        }
        while hi < n && hi as f64 * step <= x {
            hi += 1;
        }
        if lo == hi && !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs.into_iter()
        .map(|run| {
            let mut polygon = Vec::with_capacity(run.len() * 4);
            for (from, to, a) in &run {
                polygon.push((*from as f32, (mid - a) as f32));
                polygon.push((*to as f32, (mid - a) as f32));
            }
            for (from, to, a) in run.iter().rev() {
                polygon.push((*to as f32, (mid + a) as f32));
                polygon.push((*from as f32, (mid + a) as f32));
            }
            polygon
        })
        .collect()
}

/// How far the lane's rounded corners cut in from the top and the bottom
/// at `x` (0 between the corners).
fn corner_inset(x: f32, width: f32, radius: f32) -> f32 {
    let r = radius.min(width / 2.);
    let d = if x < r {
        r - x
    } else if x > width - r {
        x - (width - r)
    } else {
        return 0.;
    };
    r - (r * r - d.min(r) * d.min(r)).sqrt()
}

/// The part of the rect `x0..x1` × `y0..y1` inside the lane's rounded
/// rectangle (`width` × `height`, corner `radius`), as a polygon in the
/// lane's coordinates. Empty when nothing is left.
pub fn clipped_rect(x0: f32, x1: f32, y0: f32, y1: f32, width: f32, height: f32, radius: f32) -> Vec<(f32, f32)> {
    let (x0, x1) = (x0.max(0.), x1.min(width));
    let (y0, y1) = (y0.max(0.), y1.min(height));
    if !(x1 > x0) || !(y1 > y0) {
        return Vec::new();
    }
    let r = radius.min(width / 2.);
    let mut xs = vec![x0];
    // Sample the corner arcs every quarter point.
    let mut sample = |from: f32, to: f32| {
        let mut x = (x0.max(from) * 4.).ceil() / 4.;
        while x < x1.min(to) {
            if x > x0 {
                xs.push(x);
            }
            x += 0.25;
        }
    };
    sample(0., r);
    sample(width - r, width);
    xs.push(x1);
    xs.sort_by(|a, b| a.total_cmp(b));
    xs.dedup();
    let mut polygon = Vec::with_capacity(xs.len() * 2);
    for x in &xs {
        let top = y0.max(corner_inset(*x, width, radius));
        polygon.push((*x, top.min(y1)));
    }
    for x in xs.iter().rev() {
        let bottom = y1.min(height - corner_inset(*x, width, radius));
        polygon.push((*x, bottom.max(y0)));
    }
    polygon
}

fn polygon_path(polygons: &[Vec<(f32, f32)>], origin: gpui::Point<Pixels>) -> Option<Path> {
    let mut builder = PathBuilder::fill();
    let mut any = false;
    for polygon in polygons {
        let mut points = polygon.iter().map(|(x, y)| point(origin.x + px(*x), origin.y + px(*y)));
        let Some(first) = points.next() else { continue };
        builder.move_to(first);
        for p in points {
            builder.line_to(p);
        }
        builder.close();
        any = true;
    }
    if !any {
        return None;
    }
    builder.build().ok()
}

/// A lane's peaks as a path, kept until the peaks or the lane's frame change.
struct LanePath {
    peaks: Rc<[f32]>,
    bounds: Bounds<Pixels>,
    path: Option<Path>,
}

/// What a lane draws over its peaks, in lane coordinates (points).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LaneMarks {
    /// `(x, width)` of the ranges silenced on this channel.
    pub silences: Vec<(f32, f32)>,
    pub cuts: Vec<(f32, f32)>,
    pub selection: Option<(f32, f32)>,
    /// The playhead's leading edge; it is 1.5 pt wide.
    pub playhead: Option<f32>,
}

impl LaneMarks {
    pub const PLAYHEAD_WIDTH: f32 = 1.5;

    /// The overlays of `WaveformLane` for a lane `w` points wide.
    pub fn new(workspace: &RecordingWorkspace, role: LaneRole, current_time: f64, w: f64) -> LaneMarks {
        let duration = workspace.duration();
        if !(duration > 0.) {
            return LaneMarks::default();
        }
        let span = |r: &CutRange| ((r.start / duration * w) as f32, swift_max(1., r.duration() / duration * w) as f32);
        let silences = match role {
            Some(role) => workspace.silence().ranges(role).iter().map(span).collect(),
            None => Vec::new(),
        };
        let cuts = workspace.cuts().iter().map(span).collect();
        let selection = match &workspace.selection {
            Some(s) if workspace.selection_role.is_none() || workspace.selection_role == role => Some(span(s)),
            _ => None,
        };
        let playhead = swift_min(w - Self::PLAYHEAD_WIDTH as f64, current_time / duration * w) as f32;
        LaneMarks { silences, cuts, selection, playhead: Some(playhead) }
    }
}

#[derive(Clone, Copy)]
struct LaneColors {
    background: Hsla,
    peaks: Hsla,
    silence: Hsla,
    silence_line: Hsla,
    cut: Hsla,
    selection: Hsla,
    selection_stroke: Hsla,
    playhead: Hsla,
}

impl LaneColors {
    fn new(cx: &App) -> Self {
        let theme = NativeTheme::global(cx);
        LaneColors {
            // `.quaternary.opacity(0.4)`
            background: theme.quaternary_label.opacity(0.4),
            peaks: theme.accent.opacity(0.55),
            silence: theme.gray.opacity(0.55),
            silence_line: theme.label.opacity(0.5),
            cut: theme.red.opacity(0.28),
            selection: theme.blue.opacity(0.25),
            selection_stroke: theme.blue.opacity(0.6),
            playhead: theme.label,
        }
    }
}

fn paint_lane(
    bounds: Bounds<Pixels>,
    peaks: &Rc<[f32]>,
    marks: &LaneMarks,
    colors: LaneColors,
    cache: &RefCell<HashMap<LaneRole, LanePath>>,
    role: LaneRole,
    window: &mut Window,
) {
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let r = LANE_CORNER_RADIUS;
    let fill = |window: &mut Window, x0: f32, x1: f32, y0: f32, y1: f32, color: Hsla| {
        let polygon = clipped_rect(x0, x1, y0, y1, w, h, r);
        if let Some(path) = polygon_path(&[polygon], bounds.origin) {
            window.paint_path(path, color);
        }
    };
    window.paint_quad(gpui::quad(
        bounds,
        px(r),
        colors.background,
        px(0.),
        gpui::transparent_black(),
        gpui::BorderStyle::default(),
    ));
    {
        let mut cache = cache.borrow_mut();
        let fresh = matches!(cache.get(&role), Some(entry) if entry.bounds == bounds && (Rc::ptr_eq(&entry.peaks, peaks) || entry.peaks[..] == peaks[..]));
        if !fresh {
            let path = polygon_path(&peak_polygons(peaks, w, h), bounds.origin);
            cache.insert(role, LanePath { peaks: peaks.clone(), bounds, path });
        }
        if let Some(path) = cache.get(&role).and_then(|entry| entry.path.clone()) {
            window.paint_path(path, colors.peaks);
        }
    }
    for (x, width) in &marks.silences {
        fill(window, *x, x + width, 0., h, colors.silence);
        fill(window, *x, x + width, h / 2. - 0.5, h / 2. + 0.5, colors.silence_line);
    }
    for (x, width) in &marks.cuts {
        fill(window, *x, x + width, 0., h, colors.cut);
    }
    if let Some((x, width)) = marks.selection {
        fill(window, x, x + width, 0., h, colors.selection);
        // `Rectangle().stroke(…)`: a 1 pt line centred on the edge; the
        // half outside the lane is clipped away.
        fill(window, x - 0.5, x + 0.5, 0., h, colors.selection_stroke);
        fill(window, x + width - 0.5, x + width + 0.5, 0., h, colors.selection_stroke);
        fill(window, x + 0.5, x + width - 0.5, 0., 0.5, colors.selection_stroke);
        fill(window, x + 0.5, x + width - 0.5, h - 0.5, h, colors.selection_stroke);
    }
    if let Some(x) = marks.playhead {
        fill(window, x, x + LaneMarks::PLAYHEAD_WIDTH, 0., h, colors.playhead);
    }
}

impl RecordingDetailView {
    pub const LANE_HELP: &'static str = "Click to jump there; drag to select a range to cut";
    pub const CHANNEL_LANE_HELP: &'static str =
        "Click to jump there; drag to select a range — then cut it, or silence it on this channel (Cut ▸ Silence)";

    /// `ChannelLane.name`.
    pub fn channel_name(role: AudioTrackRole) -> &'static str {
        if role == AudioTrackRole::Microphone { "Mic" } else { "System" }
    }

    /// The mute button's tooltip.
    pub fn channel_help(role: AudioTrackRole, muted: bool) -> String {
        let name = Self::channel_name(role);
        if muted {
            format!("{name} is muted while you listen. Click to hear it again. (The file is not changed.)")
        } else {
            format!("Click to mute {name} while you listen, to hear the other channel alone. (The file is not changed.)")
        }
    }

    /// `WaveformLane`'s `.onChanged`, with the pointer's x in the lane.
    pub fn lane_drag_changed(&mut self, x: f64, cx: &mut Context<Self>) {
        let Some((role, gesture)) = self.lane_drag else { return };
        if let Some(selection) = gesture.changed(x) {
            self.workspace.update(cx, |ws, cx| {
                ws.selection = Some(selection);
                ws.selection_role = role;
                cx.notify();
            });
        }
    }

    /// `WaveformLane`'s `.onEnded`.
    pub fn lane_drag_ended(&mut self, x: f64, cx: &mut Context<Self>) {
        let Some((_, gesture)) = self.lane_drag.take() else { return };
        if let Some(time) = gesture.ended(x) {
            let player = self.workspace.update(cx, |ws, cx| {
                ws.selection = None;
                ws.selection_role = None;
                cx.notify();
                ws.player().clone()
            });
            player.update(cx, |p, cx| p.seek(time, cx));
        }
        cx.notify();
    }

    /// The pointer went down in a lane `width` points wide, `x` from its
    /// leading edge.
    pub fn lane_drag_began(&mut self, role: LaneRole, x: f64, width: f64, cx: &mut Context<Self>) {
        let duration = self.workspace.read(cx).duration();
        self.lane_drag = Some((role, LaneGesture { start_x: x, width, duration }));
        cx.notify();
    }

    fn waveform_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let workspace = self.workspace.read(cx);
        if workspace.can_silence() && !workspace.channel_waveforms().is_empty() {
            div()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(self.channel_lane(AudioTrackRole::System, cx))
                .child(self.channel_lane(AudioTrackRole::Microphone, cx))
                .into_any_element()
        } else {
            let peaks: Rc<[f32]> = workspace.waveform().peaks.as_slice().into();
            self.waveform_lane(peaks, None, cx).into_any_element()
        }
    }

    /// One channel of a split recording: its name, a listen / mute button
    /// and its waveform.
    fn channel_lane(&self, role: AudioTrackRole, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let workspace = self.workspace.read(cx);
        let player = workspace.player().clone();
        let muted = player.read(cx).muted_roles().contains(&role);
        let name = Self::channel_name(role);
        let peaks: Rc<[f32]> = workspace.channel_waveforms().get(&role).map(|w| w.peaks.as_slice()).unwrap_or(&[]).into();
        let theme = NativeTheme::global(cx);
        let (icon_color, name_color) =
            // Inside the borderless button `.primary` is the button's own
            // grey and `.secondary` a step lighter (measured).
            if muted { (theme.orange, theme.tertiary_label) } else { (theme.secondary_label, theme.secondary_label) };
        let id: SharedString = format!("lane-mute-{name}").into();
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .child(
                // (Half a point above the middle, as measured.)
                div().flex_none().w(px(70.)).pb(px(1.)).child(
                    borderless(id, move |_, _, _| {
                        div()
                            .w(px(70.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .child(div().w(px(16.)).flex().justify_center().child(
                                sf_symbol(if muted { "speaker.slash.fill" } else { "speaker.wave.2.fill" })
                                    .font(Font::BODY)
                                    .fg(Fg::Color(icon_color)),
                            ))
                            .child(text(name).font(Font::CAPTION).fg(Fg::Color(name_color)))
                    })
                    .help(Self::channel_help(role, muted))
                    .on_click(move |_, _, cx| player.update(cx, |p, cx| p.toggle_muted(role, cx))),
                ),
            )
            .child(div().flex_1().min_w_0().h_full().when(muted, |lane| lane.opacity(0.45)).child(self.waveform_lane(
                peaks,
                Some(role),
                cx,
            )))
    }

    /// A waveform with the playhead, cuts, the selection and — for a
    /// channel lane — the ranges silenced on that channel.
    fn waveform_lane(&self, peaks: Rc<[f32]>, role: LaneRole, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let workspace_entity = self.workspace.clone();
        let player = self.workspace.read(cx).player().clone();
        let colors = LaneColors::new(cx);
        let cache = self.lane_paths.clone();
        let all_bounds = self.lane_bounds.clone();
        let bounds_for_down = self.lane_bounds.clone();
        let dragging = matches!(self.lane_drag, Some((r, _)) if r == role);
        let view = cx.entity();
        let empty = peaks.is_empty();
        let reading = if self.workspace.read(cx).is_downloading() { RecordingWorkspace::DOWNLOADING } else { "Reading audio…" };
        let id: SharedString = match role {
            None => "waveform-lane".into(),
            Some(role) => format!("waveform-lane-{}", Self::channel_name(role)).into(),
        };
        div()
            .id(id)
            .relative()
            .size_full()
            .child(
                canvas(
                    move |bounds, _, _| {
                        all_bounds.borrow_mut().insert(role, bounds);
                    },
                    move |bounds, _, window, cx| {
                        let marks = LaneMarks::new(
                            workspace_entity.read(cx),
                            role,
                            player.read(cx).current_time(),
                            f32::from(bounds.size.width) as f64,
                        );
                        paint_lane(bounds, &peaks, &marks, colors, &cache, role, window);
                        if dragging {
                            // The drag goes on outside the lane: follow the
                            // pointer wherever it is in the window.
                            let (moved, released) = (view.clone(), view.clone());
                            let left = bounds.left();
                            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble {
                                    let x = f32::from(event.position.x - left) as f64;
                                    moved.update(cx, |this, cx| this.lane_drag_changed(x, cx));
                                }
                            });
                            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                                    let x = f32::from(event.position.x - left) as f64;
                                    released.update(cx, |this, cx| this.lane_drag_ended(x, cx));
                                }
                            });
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .when(empty, |lane| {
                lane.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .child(ProgressView::spinner().control_size(ControlSize::Small))
                        .child(text(reading).font(Font::CAPTION).fg(Fg::Secondary)),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let Some(bounds) = bounds_for_down.borrow().get(&role).copied() else { return };
                    let x = f32::from(event.position.x - bounds.left()) as f64;
                    this.lane_drag_began(role, x, f32::from(bounds.size.width) as f64, cx);
                }),
            )
            .help(if role.is_none() { Self::LANE_HELP } else { Self::CHANNEL_LANE_HELP })
    }
}

// MARK: - EchoSettingsView

/// The echo filter's adjustable settings. Strength, suppression and
/// adaptation are app-wide; the delay override belongs to the recording.
/// They apply while listening and to "Export Copy" with echo removal.
pub struct EchoSettingsView;

impl EchoSettingsView {
    pub const TITLE: &'static str = "Echo filter";
    pub const STRENGTH_NOTE: &'static str =
        "How much of the echo to take out. Lower keeps a little of the original sound, if the voice sounds thin.";
    pub const SUPPRESSION_NOTE: &'static str = "A second stage that also quietens what the main filter leaves (room reverb, speaker distortion). High removes the most but can make voices sound slightly muffled when both sides talk at once.";
    pub const ADAPTATION_NOTE: &'static str = "Fast re-learns within a second when the echo changes (someone moved the laptop). Stable learns more slowly but holds up better in a noisy room. Changing it restarts the learning.";
    pub const DELAY_TOGGLE: &'static str = "Set the echo delay by hand";
    pub const DELAY_MEASURING: &'static str = "Measuring the echo delay…";
    pub const DELAY_NOTE: &'static str = "How long after the other side speaks their voice reaches your mic. Set it by hand only if the echo is still clearly audible; it is saved with this recording.";
    pub const RESET: &'static str = "Reset to Defaults";
    pub const FOOTNOTE: &'static str = "Also used by Remove Echo into a Copy and Export Copy";

    /// `"\(Int((strength * 100).rounded())) %"`.
    pub fn strength_text(strength: f64) -> String {
        format!("{} %", (strength * 100.).round() as i64)
    }

    /// `"\(Int(o * 1000)) ms"`.
    pub fn delay_text(seconds: f64) -> String {
        format!("{} ms", (seconds * 1000.) as i64)
    }

    /// `"Measured for this recording: \(Int($0 * 1000)) ms."`, or the
    /// text shown while the delay is being measured.
    pub fn measured_text(echo_delay: Option<f64>) -> String {
        match echo_delay {
            Some(delay) => format!("Measured for this recording: {} ms.", (delay * 1000.) as i64),
            None => Self::DELAY_MEASURING.to_string(),
        }
    }

    /// The toggle's setter: `on ? (player.echoDelay ?? 0.12) * 1000 : nil`.
    pub fn delay_override_for_toggle(on: bool, echo_delay: Option<f64>) -> Option<f64> {
        if on { Some(echo_delay.unwrap_or(0.12) * 1000.) } else { None }
    }

    pub fn element(workspace: &Entity<RecordingWorkspace>, cx: &App) -> impl IntoElement + use<> {
        let player_entity = workspace.read(cx).player().clone();
        let player = player_entity.read(cx);
        let settings = player.echo_settings();
        let delay_override = player.echo_delay_override();
        let echo_delay = player.echo_delay();
        let set = {
            let player = player_entity.clone();
            move |new: EchoFilterSettings, cx: &mut App| player.update(cx, |p, cx| p.set_echo_settings_and_save(new, cx))
        };
        let note = |content: &'static str| div().w_full().child(text(content).font(Font::CAPTION).fg(Fg::Secondary));
        let group = || div().w_full().flex().flex_col().items_start().gap(px(4.));

        let strength = {
            let set = set.clone();
            group()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .child("Strength")
                        .child(div().flex_1().min_w(px(8.)))
                        .child(text(Self::strength_text(settings.strength)).font(Font::TITLE3.monospaced_digit()).fg(Fg::Secondary)),
                )
                .child(Slider::new("echo-strength", settings.strength, 0.0..=1.0).step(0.05).on_change(move |value, _, cx| {
                    set(EchoFilterSettings::new(*value, settings.suppression, settings.adaptation), cx)
                }))
                .child(note(Self::STRENGTH_NOTE))
        };
        let suppression = {
            let set = set.clone();
            let selected = Suppression::ALL_CASES.iter().position(|s| *s == settings.suppression).unwrap_or(0);
            group()
                .child("Extra suppression")
                .child(Picker::new("echo-suppression", ["Off", "Low", "High"], selected).style(PickerStyle::Segmented).on_change(
                    move |index, _, cx| {
                        if let Some(value) = Suppression::ALL_CASES.get(*index) {
                            set(EchoFilterSettings { suppression: *value, ..settings }, cx);
                        }
                    },
                ))
                .child(note(Self::SUPPRESSION_NOTE))
        };
        let adaptation = {
            let set = set.clone();
            let selected = Adaptation::ALL_CASES.iter().position(|s| *s == settings.adaptation).unwrap_or(0);
            group()
                .child("Adaptation")
                .child(Picker::new("echo-adaptation", ["Stable", "Fast"], selected).style(PickerStyle::Segmented).on_change(
                    move |index, _, cx| {
                        if let Some(value) = Adaptation::ALL_CASES.get(*index) {
                            set(EchoFilterSettings { adaptation: *value, ..settings }, cx);
                        }
                    },
                ))
                .child(note(Self::ADAPTATION_NOTE))
        };
        let delay = {
            let (toggle_ws, slider_ws) = (workspace.clone(), workspace.clone());
            let mut delay = group().child(title3_checkbox(
                "echo-delay-by-hand",
                Self::DELAY_TOGGLE,
                delay_override.is_some(),
                false,
                cx,
                move |on, _, cx| {
                    let value = Self::delay_override_for_toggle(on, echo_delay);
                    toggle_ws.update(cx, |ws, cx| ws.set_echo_delay_override(value, cx));
                },
            ));
            if let Some(o) = delay_override {
                delay = delay.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().child(
                            Slider::new("echo-delay", o * 1000., 0.0..=400.0).step(5.).on_change(move |value, _, cx| {
                                let value = *value;
                                slider_ws.update(cx, |ws, cx| ws.set_echo_delay_override(Some(value), cx));
                            }),
                        ))
                        .child(
                            div().flex_none().w(px(56.)).flex().justify_end().child(
                                text(Self::delay_text(o)).font(Font::TITLE3.monospaced_digit()),
                            ),
                        ),
                );
            }
            delay
                .child(text(Self::measured_text(echo_delay)).font(Font::CAPTION).fg(Fg::Secondary))
                .child(note(Self::DELAY_NOTE))
        };
        let reset_ws = workspace.clone();
        let footer = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(Button::new("echo-reset", Self::RESET).on_click(move |_, _, cx| {
                set(EchoFilterSettings::STANDARD, cx);
                reset_ws.update(cx, |ws, cx| ws.set_echo_delay_override(None, cx));
            }))
            // (Here the `Spacer` gives all its room to the note: measured.)
            .child(div().flex_1())
            .child(div().min_w_0().child(text(Self::FOOTNOTE).font(Font::CAPTION).fg(Fg::Secondary)));

        div()
            .w(px(340.))
            .p(px(16.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(14.))
            // The popover is the player bar's: it inherits `.font(.title3)`.
            .native_font(Font::TITLE3)
            .child(text(Self::TITLE).font(Font::HEADLINE))
            .child(strength)
            .child(suppression)
            .child(adaptation)
            .child(divider(cx))
            .child(delay)
            .child(footer)
    }
}

// MARK: - PaneResizeHandle, body

impl RecordingDetailView {
    /// The handle's grab area is this wide, centred on the divider.
    pub const RESIZE_GRAB_WIDTH: f32 = 9.;
    /// `DragGesture(minimumDistance: 1)`.
    pub const RESIZE_MINIMUM_DISTANCE: f32 = 1.;

    /// A one-point divider with a wider invisible grab area that shows the
    /// column-resize cursor; reports horizontal drag translation.
    fn pane_resize_handle(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let dragging = self.handle_drag;
        let (body, inspector) = (self.body_bounds.clone(), self.inspector_bounds.clone());
        vertical_divider(cx).relative().child(
            // `.zIndex(1)`: over the panes on both sides.
            deferred(
                div()
                    .id("inspector-resize")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-(Self::RESIZE_GRAB_WIDTH - 1.) / 2.))
                    .w(px(Self::RESIZE_GRAB_WIDTH))
                    .cursor_col_resize()
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |_, _, window, _| {
                                let Some(start_x) = dragging else { return };
                                let (moved, released) = (view.clone(), view.clone());
                                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                                    if phase != DispatchPhase::Bubble {
                                        return;
                                    }
                                    let translation = f32::from(event.position.x) - start_x;
                                    let (width, available) =
                                        (f32::from(inspector.get().size.width) as f64, f32::from(body.get().size.width) as f64);
                                    moved.update(cx, |this, cx| {
                                        if this.drag_start_width.is_none() && translation.abs() < Self::RESIZE_MINIMUM_DISTANCE {
                                            return;
                                        }
                                        this.resize_dragged(translation as f64, width, available, cx);
                                    });
                                });
                                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                                        released.update(cx, |this, cx| {
                                            this.handle_drag = None;
                                            this.resize_ended();
                                            cx.notify();
                                        });
                                    }
                                });
                            },
                        )
                        .size_full(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            if event.click_count == 2 {
                                // `.onTapGesture(count: 2, perform: onReset)`
                                this.handle_drag = None;
                                this.resize_reset(cx);
                            } else {
                                this.handle_drag = Some(f32::from(event.position.x));
                                cx.notify();
                            }
                            cx.stop_propagation();
                        }),
                    ),
            ),
        )
    }
}

impl Render for RecordingDetailView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.recording_header(cx);
        let (error, dismissible, can_silence) = {
            let workspace = self.workspace.read(cx);
            (
                workspace.last_error.clone().or_else(|| workspace.metadata_error().map(str::to_string)),
                workspace.last_error.is_some(),
                workspace.can_silence(),
            )
        };
        let (body_bounds, inspector_bounds) = (self.body_bounds.clone(), self.inspector_bounds.clone());
        let mut root = div().size_full().flex().flex_col().child(header);
        if let Some(error) = error {
            let workspace = self.workspace.clone();
            root = root.child(error_banner(
                error,
                move |_, _, cx| {
                    if dismissible {
                        workspace.update(cx, |ws, cx| {
                            ws.last_error = None;
                            cx.notify();
                        });
                    }
                },
                cx,
            ));
        }
        let mut pane_style = StyleRefinement::default();
        pane_style.size.width = Some(gpui::relative(1.).into());
        pane_style.size.height = Some(gpui::relative(1.).into());
        root = root
            .child(self.player_bar(cx))
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .px(px(12.))
                    .pb(px(8.))
                    .child(div().w_full().h(px(Self::waveform_strip_height(can_silence))).child(self.waveform_strip(cx))),
            )
            .child(divider(cx))
            .child(
                // `GeometryReader { HStack(spacing: 0) { … } }`. The flex
                // row does `clampedInspectorWidth`'s arithmetic: the
                // inspector has its stored width, gives way down to its
                // minimum, and the transcript never goes under its own.
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .child(canvas(move |bounds, _, _| body_bounds.set(bounds), |_, _, _, _| {}).absolute().size_full())
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(Self::TRANSCRIPT_MIN_WIDTH as f32))
                            .h_full()
                            .child(AnyView::from(self.transcript.clone()).cached(pane_style)),
                    )
                    .child(self.pane_resize_handle(cx))
                    .child(
                        div()
                            .relative()
                            .flex_shrink_1()
                            .flex_grow_0()
                            .flex_basis(px(swift_max(self.inspector_width, Self::INSPECTOR_MIN_WIDTH) as f32))
                            .min_w(px(Self::INSPECTOR_MIN_WIDTH as f32))
                            .h_full()
                            .overflow_hidden()
                            .child(canvas(move |bounds, _, _| inspector_bounds.set(bounds), |_, _, _, _| {}).absolute().size_full())
                            .child(self.inspector.clone()),
                    ),
            );
        if self.show_echo_settings {
            root = root.child(
                popover(
                    // SwiftUI's popover hangs from an arrow (measured: its
                    // card starts 6 pt further down than `native_look`'s,
                    // which has no arrow).
                    {
                        let mut anchor = self.echo_button_bounds.get();
                        anchor.size.height += px(6.);
                        anchor
                    },
                    cx.listener(|this, _, _, cx| {
                        this.show_echo_settings = false;
                        cx.notify();
                    }),
                )
                .child(EchoSettingsView::element(&self.workspace, cx)),
            );
        }
        root
    }
}
