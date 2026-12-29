//! Port of `Sources/untype-studio/Views/TranscriptPane.swift` — plan-024 T9.
//!
//! The transcript, line by line, on the audio timeline. The line being
//! played is highlighted and, with "Follow" on, kept in view. Click a
//! line to play from there; double-click (or the context menu) to fix
//! its text, which is saved back to the transcript file.
//!
//! `TranscriptPane` is the GPUI view entity; `SpeakerFilterMenu` and
//! `TranscriptRow` are its `fn`s. The rows are a `lazy_list` (SwiftUI:
//! `ScrollView { LazyVStack }`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, Hsla, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Render, SharedString, Styled, Subscription, Task, Window, div, prelude::*, px,
};
use native_look::prelude::*;
use ntakker_core::Uuid;
use objc2_app_kit::NSEvent;
use untype_studio_kit::ask::studio_ask::StudioAsk;
use untype_studio_kit::cutting::cut_plan::CutRange;
use untype_studio_kit::transcript::transcript_document::TranscriptEntry;

use crate::model::recording_workspace::RecordingWorkspace;
use crate::views::recording_detail_view::menu_label_title;
use crate::widgets::borderless::borderless;
use crate::widgets::rounded_field::{rounded_field, rounded_text_area};
use crate::widgets::swiftui_text;
use crate::widgets::legacy_scroller::{self, ScrollerGrab, legacy_scroller};

/// Swift's `max(a, b)` for `Double`.
fn swift_max(a: f64, b: f64) -> f64 {
    if b >= a { b } else { a }
}

/// `SpeakerColor`.
pub struct SpeakerColor;

impl SpeakerColor {
    /// `palette`, by name.
    pub const PALETTE: [Fg; 10] =
        [Fg::Blue, Fg::Orange, Fg::Green, Fg::Purple, Fg::Pink, Fg::Teal, Fg::Brown, Fg::Indigo, Fg::Mint, Fg::Red];

    /// The palette index of `color(for:)`.
    pub fn index(key: &str) -> usize {
        if key == "source:microphone" {
            return 0;
        }
        if key == "source:system" {
            return 1;
        }
        // `key.unicodeScalars.reduce(UInt32(0)) { ($0 &* 31) &+ $1.value }`
        let n = key.chars().fold(0u32, |n, scalar| n.wrapping_mul(31).wrapping_add(scalar as u32));
        (n % Self::PALETTE.len() as u32) as usize
    }

    /// `color(for:)`.
    pub fn color(key: &str) -> Fg {
        Self::PALETTE[Self::index(key)]
    }
}

/// One shown line, as the row draws it.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    entry: TranscriptEntry,
    label: String,
    key: String,
    /// The middle of the line lies in a range marked for removal.
    removed: bool,
}

/// How far above the visible part a `LazyVStack` has its lines built.
/// Deduced from the Swift app (macOS 27, a 412 pt high list; see
/// `kept_scroll`): a line whose lower edge is 349 pt above is built, one at
/// 392 pt is not.
const BUILT_ABOVE: f32 = 370.;

/// Where the list is after its lines changed, as SwiftUI's `ScrollView {
/// LazyVStack }` was seen to do it: the first line it had built that is still
/// there keeps its place relative to the visible part, and everything below
/// it moves with what was added or removed. `None`: no built line is left.
///
/// `old` and `new` are the lines and their heights, `top` the line at the top
/// edge and how much of it is above the edge; the result is such a pair.
pub fn kept_scroll<Id: PartialEq>(old: &[(Id, f32)], top: (usize, f32), new: &[(Id, f32)]) -> Option<(usize, f32)> {
    let (mut first, mut above) = (top.0.min(old.len()), top.1);
    while first > 0 && above < BUILT_ABOVE {
        first -= 1;
        above += old[first].1;
    }
    for (id, height) in old.get(first..)? {
        if let Some(mut index) = new.iter().position(|(other, _)| other == id) {
            // From the kept line down to the top edge.
            let mut rest = above;
            while index + 1 < new.len() && rest >= new[index].1 {
                rest -= new[index].1;
                index += 1;
            }
            while rest < 0. && index > 0 {
                index -= 1;
                rest += new[index].1;
            }
            return Some((index, rest.max(0.)));
        }
        above -= height;
    }
    None
}

pub struct TranscriptPane {
    workspace: Entity<RecordingWorkspace>,
    /// `TextField("Filter lines", text: $workspace.filterText)`.
    filter: Entity<InputState>,
    list: LazyListState,
    rows: Vec<Row>,
    long_form: bool,
    /// The row being edited: its `@State draft`.
    editor: Option<(Uuid, Entity<TextareaState>, Subscription)>,
    /// `workspace.activeEntryID`, as last seen (`.onChange(of: active)`).
    active: Option<Uuid>,
    /// A single tap waiting to know that no second one follows.
    pending_tap: Option<Task<()>>,
    scroller_grab: ScrollerGrab,
    legacy_scroller: bool,
    /// Whether the scroller's gutter is there now: with legacy scrollers,
    /// and only while the lines do not fit (AppKit hides the scroller of
    /// content that fits, and the lines get its width).
    gutter: bool,
    /// The list's width at its last layout (0 before the first).
    list_width: Rc<Cell<f32>>,
}

impl TranscriptPane {
    pub const FILTER_PROMPT: &'static str = "Filter lines";
    pub const FOLLOW_HELP: &'static str = "Keep the line being played in view";
    pub const NO_TRANSCRIPT_TITLE: &'static str = "No transcript";
    pub const NO_TRANSCRIPT_DESCRIPTION: &'static str =
        "This recording was made without transcription. Use Re-transcribe on the right to create one.";
    pub const LOADING: &'static str = "Loading transcript…";
    /// A row of one line of text: 5 + 2 + 13 + 2 + 16 + 5.
    const ESTIMATED_ROW_HEIGHT: f32 = 43.;

    pub fn new(workspace: Entity<RecordingWorkspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(Self::FILTER_PROMPT)
                .default_value(workspace.read(cx).filter_text.clone())
        });
        cx.subscribe_in(&filter, window, |this, state, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                let value = state.read(cx).value().to_string();
                this.workspace.update(cx, |ws, cx| {
                    if ws.filter_text != value {
                        ws.filter_text = value;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.observe_in(&workspace, window, |this, _, window, cx| {
            this.active_changed(window, cx);
            cx.notify();
        })
        .detach();
        let player = workspace.read(cx).player().clone();
        cx.observe_in(&player, window, |this, _, window, cx| this.active_changed(window, cx)).detach();
        let active = workspace.read(cx).active_entry_id(cx);
        let mut this = TranscriptPane {
            workspace,
            filter,
            list: LazyListState::new(0, px(Self::ESTIMATED_ROW_HEIGHT)),
            rows: Vec::new(),
            long_form: false,
            editor: None,
            active,
            pending_tap: None,
            scroller_grab: ScrollerGrab::default(),
            legacy_scroller: legacy_scroller::legacy_scrollers_preferred(),
            gutter: false,
            list_width: Rc::default(),
        };
        this.sync_rows(cx);
        this
    }

    /// The filter field's state (tests type into it).
    pub fn filter(&self) -> &Entity<InputState> {
        &self.filter
    }

    /// The editor of the line being edited, if any (tests type into it).
    pub fn editor(&self) -> Option<&Entity<TextareaState>> {
        self.editor.as_ref().map(|(_, state, _)| state)
    }

    pub fn list(&self) -> &LazyListState {
        &self.list
    }

    /// The ids of the shown lines, top to bottom.
    pub fn shown_ids(&self) -> Vec<Uuid> {
        self.rows.iter().map(|row| row.entry.id()).collect()
    }

    /// `.onChange(of: active)`: with Follow on and no line being edited,
    /// the line that became active is scrolled to the middle.
    fn active_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (active, follow) = {
            let ws = self.workspace.read(cx);
            (ws.active_entry_id(cx), ws.follow_playback && ws.editing_id.is_none())
        };
        if active == self.active {
            return;
        }
        self.active = active;
        cx.notify();
        let Some(id) = active.filter(|_| follow) else { return };
        if let Some(index) = self.rows.iter().position(|row| row.entry.id() == id) {
            self.list.scroll_to_item(index, ScrollAnchor::Center, Some(Duration::from_millis(250)), window, cx);
        }
    }

    /// Brings the rows in line with `workspace.shownEntries`.
    fn sync_rows(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let plan = ws.cut_plan();
        let rows: Vec<Row> = ws
            .shown_entries()
            .into_iter()
            .map(|entry| Row {
                label: ws.speaker_label(&entry.segment),
                key: ws.speaker_key(&entry.segment),
                removed: plan.is_removed((entry.start + entry.end) / 2.),
                entry,
            })
            .collect();
        self.long_form = ws.duration() >= 3600.;
        let same_lines =
            rows.len() == self.rows.len() && rows.iter().zip(&self.rows).all(|(new, old)| new.entry.id() == old.entry.id());
        if same_lines {
            for (index, (new, old)) in rows.iter().zip(&self.rows).enumerate() {
                if new != old {
                    self.list.remeasure_items(index..index + 1);
                }
            }
        } else {
            // Other lines (a filter, a hidden speaker, another transcript).
            // A list at its top stays there; a scrolled one keeps the place
            // of the first line it had built (see `kept_scroll`).
            let top = self.list.gpui_state().logical_scroll_top();
            let at_top = top.item_ix == 0 && top.offset_in_item <= px(0.);
            let kept = (!at_top).then(|| {
                let lines = |rows: &[Row]| rows.iter().map(|row| (row.entry.id(), self.row_height(row))).collect::<Vec<_>>();
                kept_scroll(&lines(&self.rows), (top.item_ix, f32::from(top.offset_in_item)), &lines(&rows))
            });
            self.list.reset(rows.len());
            if let Some((index, offset)) = kept.flatten() {
                self.list.gpui_state().scroll_to(gpui::ListOffset { item_ix: index, offset_in_item: px(offset) });
            }
        }
        self.rows = rows;
    }

    /// The height of a line that is not being edited, without the list's own
    /// padding: 27 pt and 16 for every line of text.
    fn row_height(&self, row: &Row) -> f32 {
        27. + 16. * self.broken_text(&row.entry.segment.text).lines().count().max(1) as f32
    }

    /// Makes the editor follow `workspace.editingID`: a new field with the
    /// line's text, focused (`.onAppear { draft = …; focused = true }`).
    fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editing = self.workspace.read(cx).editing_id;
        let current = self.editor.as_ref().map(|(id, _, _)| *id);
        if editing == current {
            return;
        }
        for id in [editing, current].into_iter().flatten() {
            if let Some(index) = self.rows.iter().position(|row| row.entry.id() == id) {
                self.list.remeasure_items(index..index + 1);
            }
        }
        self.editor = None;
        let Some(id) = editing else { return };
        let Some(row) = self.rows.iter().find(|row| row.entry.id() == id) else { return };
        let draft = row.entry.segment.text.clone();
        let state = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 1000).placeholder("Text").submit_on_enter(true));
        state.update(cx, |state, cx| {
            state.set_value(draft, window, cx);
            state.focus(window, cx);
            // AppKit selects a field's whole text when it is given the focus
            // (seen in the reference); the field is in the tree a frame later.
            window.on_next_frame(|window, _| {
                window.on_next_frame(|window, cx| window.dispatch_action(Box::new(gpui_component::input::SelectAll), cx));
            });
        });
        let subscription = cx.subscribe_in(&state, window, move |this, _, event: &InputEvent, _, cx| match event {
            // `.onSubmit(commit)`
            InputEvent::PressEnter { secondary: false, shift: false } => this.commit(id, cx),
            // The field grows with its text.
            InputEvent::Change => {
                if let Some(index) = this.rows.iter().position(|row| row.entry.id() == id) {
                    this.list.remeasure_items(index..index + 1);
                }
                cx.notify();
            }
            _ => {}
        });
        self.editor = Some((id, state, subscription));
    }

    /// `TranscriptRow.commit()`.
    pub fn commit(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some((editing, state, _)) = &self.editor else { return };
        if *editing != id {
            return;
        }
        let draft = state.read(cx).value().to_string();
        let Some(entry) = self.rows.iter().find(|row| row.entry.id() == id).map(|row| row.entry.clone()) else { return };
        self.workspace.update(cx, |ws, cx| {
            ws.update_text(&entry, &draft, cx);
            ws.editing_id = None;
            cx.notify();
        });
    }

    /// `workspace.editingID = nil` (Cancel, Escape).
    pub fn cancel_editing(&mut self, cx: &mut Context<Self>) {
        self.workspace.update(cx, |ws, cx| {
            ws.editing_id = None;
            cx.notify();
        });
    }

    /// `.onTapGesture(count: 2) { … }.onTapGesture { … }`: the single tap
    /// acts once the double-click time has passed without a second one.
    fn row_tapped(&mut self, entry: &TranscriptEntry, click_count: usize, cx: &mut Context<Self>) {
        let id = entry.id();
        if click_count >= 2 {
            self.pending_tap = None;
            self.workspace.update(cx, |ws, cx| {
                ws.editing_id = Some(id);
                cx.notify();
            });
            return;
        }
        let start = entry.start;
        let wait = Duration::from_secs_f64(NSEvent::doubleClickInterval());
        self.pending_tap = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                this.pending_tap = None;
                this.seek_unless_editing(id, start, cx);
            })
            .ok();
        }));
    }

    /// The row's single tap: `if !isEditing { workspace.player.seek(to: entry.start) }`.
    pub fn seek_unless_editing(&mut self, id: Uuid, start: f64, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        if ws.editing_id == Some(id) {
            return;
        }
        let player = ws.player().clone();
        player.update(cx, |p, cx| p.seek(start, cx));
    }

    /// "Play from Here" and the time button.
    fn play_from(workspace: &Entity<RecordingWorkspace>, start: f64, cx: &mut App) {
        let player = workspace.read(cx).player().clone();
        player.update(cx, |p, cx| {
            p.seek(start, cx);
            p.play(cx);
        });
    }

    /// "Cut This Line": `CutRange(start: entry.start, end: max(entry.end, entry.start + 0.5))`.
    pub fn cut_for_line(entry: &TranscriptEntry) -> CutRange {
        CutRange::new(entry.start, swift_max(entry.end, entry.start + 0.5))
    }

    /// "Start Selection Here".
    pub fn selection_starting_at(entry: &TranscriptEntry, selection: Option<CutRange>) -> CutRange {
        let end = selection.map(|s| s.end).unwrap_or_else(|| swift_max(entry.end, entry.start + 1.));
        CutRange::new(entry.start, swift_max(end, entry.start))
    }

    /// "End Selection Here".
    pub fn selection_ending_at(entry: &TranscriptEntry, selection: Option<CutRange>) -> CutRange {
        let start = selection.map(|s| s.start).unwrap_or(entry.start);
        CutRange::new(start, swift_max(entry.end, entry.start + 0.5))
    }

    /// "Copy with Time": `[<time>] <speaker>: <text>`.
    pub fn copy_with_time(entry: &TranscriptEntry, label: &str, long_form: bool) -> String {
        format!("[{}] {}: {}", StudioAsk::timecode(entry.start, long_form), label, entry.segment.text)
    }

    /// The row's `.contextMenu`.
    fn row_menu(workspace: &Entity<RecordingWorkspace>, row: &Row, long_form: bool) -> NativeMenu {
        let entry = row.entry.clone();
        let id = entry.id();
        let ws = || workspace.clone();
        let set_selection = |workspace: Entity<RecordingWorkspace>, entry: TranscriptEntry, starting: bool| {
            move |_: &mut Window, cx: &mut App| {
                workspace.update(cx, |ws, cx| {
                    ws.selection = Some(if starting {
                        Self::selection_starting_at(&entry, ws.selection)
                    } else {
                        Self::selection_ending_at(&entry, ws.selection)
                    });
                    cx.notify();
                })
            }
        };
        let (start, text_copy) = (entry.start, entry.segment.text.clone());
        let timed_copy = Self::copy_with_time(&entry, &row.label, long_form);
        let cut = Self::cut_for_line(&entry);
        NativeMenu::new()
            .item("Play from Here", {
                let ws = ws();
                move |_, cx| Self::play_from(&ws, start, cx)
            })
            .item("Edit Text", {
                let ws = ws();
                move |_, cx| {
                    ws.update(cx, |ws, cx| {
                        ws.editing_id = Some(id);
                        cx.notify();
                    })
                }
            })
            .separator()
            .item("Cut This Line", {
                let ws = ws();
                move |_, cx| ws.update(cx, |ws, cx| ws.add_cut(cut, cx))
            })
            .item("Start Selection Here", set_selection(ws(), entry.clone(), true))
            .item("End Selection Here", set_selection(ws(), entry.clone(), false))
            .separator()
            .item("Copy Text", move |_, _| native_look::dialogs::copy_to_pasteboard(&text_copy))
            .item("Copy with Time", move |_, _| native_look::dialogs::copy_to_pasteboard(&timed_copy))
    }

    /// `rowBackground`.
    fn row_background(removed: bool, active: bool, cx: &App) -> Option<Hsla> {
        let theme = NativeTheme::global(cx);
        if removed {
            Some(theme.red.opacity(0.10))
        } else if active {
            Some(theme.accent.opacity(0.16))
        } else {
            None
        }
    }

    /// The width a line's text has to itself, from the list's last layout:
    /// the row less its paddings, the time column and the stack's two gaps.
    fn text_width(&self) -> f32 {
        let list = self.list_width.get();
        let hideout = if self.gutter { Self::OVERLAY_SCROLLER_HIDEOUT } else { 0. };
        list - hideout - 12. - Self::time_width(self.long_form) - 10. - 10. - 12.
    }

    /// The line's text with SwiftUI's line breaks for the present width.
    fn broken_text(&self, content: &str) -> String {
        let width = self.text_width();
        if width > 0. { swiftui_text::with_line_breaks(content, 13., swiftui_text::REGULAR, width as f64) } else { content.to_string() }
    }

    /// The width of the time column: `longForm ? 70 : 48`.
    pub fn time_width(long_form: bool) -> f32 {
        if long_form { 70. } else { 48. }
    }

    /// `TranscriptRow`.
    fn transcript_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(index).cloned() else { return div().into_any_element() };
        let id = row.entry.id();
        let long_form = self.long_form;
        let theme = NativeTheme::global(cx);
        let label_color = SpeakerColor::color(&row.key);
        let editor = self.editor.as_ref().filter(|(editing, _, _)| *editing == id).map(|(_, state, _)| state.clone());
        let workspace = self.workspace.clone();
        let start = row.entry.start;

        let time = div().flex_none().w(px(Self::time_width(long_form))).flex().justify_start().child(
            borderless(("transcript-time", index), move |_, _, _| {
                text(StudioAsk::timecode(start, long_form)).font(Font::CALLOUT.monospaced_digit())
            })
            .help("Play from here")
            .on_click({
                let workspace = workspace.clone();
                move |event: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if !event.standard_click() {
                        return;
                    }
                    Self::play_from(&workspace, start, cx)
                }
            }),
        );

        // `HStack(alignment: .firstTextBaseline)`: the time (callout) and
        // the speaker (caption) share a baseline, so the caption starts 2 pt lower.
        let mut texts = div()
            .flex_1()
            .min_w_0()
            .mt(px(1.5))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.5))
            // (Drawn by GPUI, the semibold weight looks like SwiftUI's `.caption.bold()`.)
            .child(text(row.label.clone()).font(Font::CAPTION.weight(gpui::FontWeight::SEMIBOLD)).fg(label_color));
        if let Some(editor) = editor {
            texts = texts
                .child(
                    div()
                        .w_full()
                        // `.onExitCommand { workspace.editingID = nil }`
                        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if event.keystroke.key == "escape" {
                                this.cancel_editing(cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(rounded_text_area(&editor, window, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            Button::new(("transcript-save", index), "Save")
                                .control_size(ControlSize::Small)
                                .default_action()
                                .on_click(cx.listener(move |this, _, _, cx| this.commit(id, cx))),
                        )
                        .child(
                            Button::new(("transcript-cancel", index), "Cancel")
                                .control_size(ControlSize::Small)
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_editing(cx))),
                        ),
                );
        } else {
            // `.textSelection(.enabled)`: the text takes the clicks on
            // it (they select; they neither seek nor start editing).
            texts = texts.child(
                Font::BODY
                    .apply(div().id(("transcript-text", index)).max_w_full().min_w_0().whitespace_nowrap())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        gpui_component::label::Label::new(SharedString::from(self.broken_text(&row.entry.segment.text)))
                            .selectable(true)
                            .text_color(theme.label)
                            .line_height(Font::BODY.line_height()),
                    ),
            );
        }

        let entry = row.entry.clone();
        let menu_row = row.clone();
        let last = index + 1 == self.rows.len();
        let line = div()
            .id(("transcript-row", index))
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(10.))
            .px(px(12.))
            .py(px(5.))
            .when_some(Self::row_background(row.removed, self.active == Some(id), cx), |line, color| line.bg(color))
            .child(time)
            .child(texts)
            // `Spacer(minLength: 0)`, after the stack's spacing.
            .child(div().flex_none().w(px(0.)))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                // (GPUI reports a click of any mouse button; the row's tap is the left one.)
                if event.standard_click() {
                    this.row_tapped(&entry, event.click_count(), cx);
                }
            }))
            .context_menu(move |_, _| Self::row_menu(&workspace, &menu_row, long_form));
        // `LazyVStack { … }.padding(.vertical, 6)`
        div()
            .w_full()
            .when(index == 0, |d| d.pt(px(6.)))
            .when(last, |d| d.pb(px(6.)))
            .when(self.gutter, |d| d.pr(px(Self::OVERLAY_SCROLLER_HIDEOUT)))
            .child(line)
            .into_any_element()
    }

    /// With the legacy scroller the list is laid out this much wider than
    /// its clipped frame, so `lazy_list`'s own overlay scroller stays out
    /// of sight; the rows give the width back as padding.
    const OVERLAY_SCROLLER_HIDEOUT: f32 = 24.;

    /// `SpeakerFilterMenu`'s label.
    pub fn speaker_filter_title(speakers: usize, hidden: usize) -> String {
        if hidden == 0 { "All speakers".to_string() } else { format!("{} of {} speakers", speakers - hidden, speakers) }
    }

    /// `SpeakerFilterMenu`: shown when there is more than one speaker.
    fn speaker_filter_menu(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let ws = self.workspace.read(cx);
        let speakers = ws.speakers();
        if speakers.len() <= 1 {
            return None;
        }
        let title = Self::speaker_filter_title(speakers.len(), ws.hidden_speakers.len());
        let workspace = self.workspace.clone();
        Some(MenuButton::new("speaker-filter", menu_label_title(&title)).symbol("person.2").menu(move |_, cx| {
            let ws = workspace.read(cx);
            let mut menu = NativeMenu::new();
            for speaker in ws.speakers() {
                let shown = !ws.hidden_speakers.contains(&speaker.key);
                let workspace = workspace.clone();
                let key = speaker.key.clone();
                menu = menu.checked_item(format!("{} ({})", speaker.label, speaker.count), shown, move |_, cx| {
                    workspace.update(cx, |ws, cx| {
                        if shown {
                            ws.hidden_speakers.insert(key.clone());
                        } else {
                            ws.hidden_speakers.remove(&key);
                        }
                        cx.notify();
                    })
                });
            }
            let workspace = workspace.clone();
            menu.separator().item("Show everyone", move |_, cx| {
                workspace.update(cx, |ws, cx| {
                    ws.hidden_speakers.clear();
                    cx.notify();
                })
            })
        }))
    }

    fn toolbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let follow = self.workspace.read(cx).follow_playback;
        let workspace = self.workspace.clone();
        // The field takes the room up to 260 pt before the `Spacer` grows.
        let mut field = div().min_w_0().max_w(px(260.)).flex_basis(px(0.)).child(rounded_field(&self.filter, window, cx));
        field.style().flex_grow = Some(10000.);
        div()
            .flex_none()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            // The row is as high as SwiftUI's button-style toggle, 25.5 pt.
            .h(px(41.5))
            .child(div().flex_none().child(sf_symbol("line.3.horizontal.decrease").font(Font::BODY).fg(Fg::Secondary)))
            .child(field)
            .children(self.speaker_filter_menu(cx))
            .child(div().flex_1().min_w(px(8.)))
            .child(
                Toggle::new("follow-playback", "Follow", follow)
                    .style(ToggleStyle::Button)
                    .symbol("scope")
                    .help(Self::FOLLOW_HELP)
                    .on_toggle(move |on, _, cx| {
                        let on = *on;
                        workspace.update(cx, |ws, cx| {
                            ws.follow_playback = on;
                            cx.notify();
                        })
                    }),
            )
    }

    fn lines(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let width = self.list_width.clone();
        let view = cx.entity();
        let rows = lazy_list(&self.list, cx.processor(|this, index: usize, window, cx| this.transcript_row(index, window, cx)))
            // The rows break their text for the list's width: note it, and
            // draw again when it changes.
            .child(
                gpui::canvas(
                    move |bounds, window, _| {
                        let now = f32::from(bounds.size.width);
                        if width.replace(now) != now {
                            let view = view.clone();
                            window.on_next_frame(move |_, cx| view.update(cx, |this, cx| {
                                this.list.remeasure();
                                cx.notify();
                            }));
                        }
                    },
                    {
                        let (list, view) = (self.list.gpui_state().clone(), cx.entity());
                        let (legacy, shown) = (self.legacy_scroller, self.gutter);
                        move |_, _, window, _| {
                            // After the list's layout: do the lines overflow?
                            let wanted = legacy && list.max_offset_for_scrollbar().y > px(0.);
                            if wanted != shown {
                                let view = view.clone();
                                window.on_next_frame(move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        // (No flip-flopping: lines that overflow
                                        // overflow in the narrower list too, and
                                        // lines that fit beside the gutter fit
                                        // without it.)
                                        if this.gutter != wanted {
                                            this.gutter = wanted;
                                            this.list.remeasure();
                                            cx.notify();
                                        }
                                    })
                                });
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            );
        let mut lines = div().relative().size_full().overflow_hidden();
        lines = if self.gutter {
            lines
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .right(px(legacy_scroller::GUTTER_WIDTH))
                        .overflow_hidden()
                        .child(rows.absolute().top_0().bottom_0().left_0().right(px(-Self::OVERLAY_SCROLLER_HIDEOUT))),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(legacy_scroller::GUTTER_WIDTH))
                        .child(legacy_scroller(self.list.gpui_state(), &self.scroller_grab)),
                )
        } else {
            lines.child(rows.size_full())
        };
        if self.rows.is_empty() {
            // `.overlay { if shown.isEmpty { ContentUnavailableView.search(text:) } }`
            let query = self.workspace.read(cx).filter_text.clone();
            lines = lines.child(div().absolute().size_full().child(ContentUnavailable::search(&query)));
        }
        lines
    }
}

impl Render for TranscriptPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_rows(cx);
        self.sync_editor(window, cx);
        let (no_transcripts, loaded) = {
            let ws = self.workspace.read(cx);
            (ws.recording().transcripts.is_empty(), ws.is_loaded())
        };
        let waiting_for = if self.workspace.read(cx).is_downloading() {
            RecordingWorkspace::DOWNLOADING
        } else {
            Self::LOADING
        };
        let content = if no_transcripts {
            content_unavailable("text.quote", Self::NO_TRANSCRIPT_TITLE, Self::NO_TRANSCRIPT_DESCRIPTION).into_any_element()
        } else if !loaded {
            // `ProgressView("Loading transcript…")`
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .child(ProgressView::spinner())
                .child(text(waiting_for).font(Font::BODY).fg(Fg::Secondary))
                .into_any_element()
        } else {
            self.lines(cx).into_any_element()
        };
        let column = div().size_full().flex().flex_col().child(self.toolbar(window, cx)).child(divider(cx));
        if no_transcripts {
            // A `ContentUnavailableView` in a `VStack` keeps its own height, so
            // SwiftUI centres the whole stack: the filter bar sits right above
            // it, in the middle of the pane (TranscriptPane.swift:16-21).
            // Measured in the Swift app with the description on two lines.
            const UNAVAILABLE_HEIGHT: f32 = 170.5;
            return column.justify_center().child(div().flex_none().h(px(UNAVAILABLE_HEIGHT)).w_full().child(content));
        }
        column.child(div().flex_1().min_h_0().w_full().child(content))
    }
}
