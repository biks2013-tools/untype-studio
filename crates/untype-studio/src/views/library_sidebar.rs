//! Port of `Sources/untype-studio/Views/LibrarySidebar.swift` — plan-024 T9.
//!
//! Recordings grouped by month. While the search field has text, the
//! list shows the matching recordings and, below them, the transcript
//! lines that match across the whole library; clicking a line opens its
//! recording at that moment.
//!
//! 2026-10-27: right-click a recording to rename it, show it in Finder or
//! move it to the Trash (also the Delete key and the File menu).
//!
//! 2026-11-21: Remove Echo into a Copy (split recordings; also the File
//! menu), with its progress in the footer.
//!
//! 2026-11-27: Meetings and Videos (the videos untype digested) are listed
//! apart, chosen at the top of the sidebar; search looks in the list shown.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    App, AppContext, Context, Entity, IntoElement, ParentElement, Render, SharedString, Styled, Window, div,
    prelude::*, px,
};
use native_look::prelude::*;
use ntakker_core::foundation::{self as nf, date as nfdate};
use untype_studio_kit::ask::studio_ask::StudioAsk;
use untype_studio_kit::foundation_ext as fx;
use untype_studio_kit::library::recording::{Recording, RecordingKind};
use untype_studio_kit::search::transcript_search_index::SearchHit;

use crate::foundation_bridge as fb;
use crate::model::library_store::{LibraryStore, MinutesRowState, RenameSource};
use crate::views::truncation_tooltip::truncation_tooltip;
use crate::widgets::sidebar_look::SidebarText;
use gpui_lib::source_list::ListColors;

pub struct LibrarySidebar {
    library: Entity<LibraryStore>,
    list: Entity<ListState<String>>,
    /// `.sheet(item: $library.renameRequest)`.
    rename_sheet: Option<Entity<RenameRecordingSheet>>,
    /// The confirmation dialog / the alert is on screen.
    trash_dialog_shown: bool,
    error_alert_shown: bool,
    /// The heights of the picker row and of the footer, as last laid out:
    /// the list scrolls under both (`.safeAreaInset`).
    inset_heights: (Rc<Cell<f32>>, Rc<Cell<f32>>),
}

impl LibrarySidebar {
    pub fn new(library: Entity<LibraryStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&library, window, |this, _, window, cx| {
            this.present(window, cx);
            cx.notify();
        })
        .detach();
        let list = cx.new(ListState::new);
        LibrarySidebar {
            library,
            list,
            rename_sheet: None,
            trash_dialog_shown: false,
            error_alert_shown: false,
            inset_heights: (Rc::new(Cell::new(0.)), Rc::new(Cell::new(0.))),
        }
    }

    /// The list's focus (the main window starts with it).
    pub fn list_state(&self) -> &Entity<ListState<String>> {
        &self.list
    }

    /// Follows `renameRequest`, `trashRequest` and `fileOpError`: the
    /// sheet, the confirmation dialog and the alert.
    fn present(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (request, trash, error) = {
            let library = self.library.read(cx);
            (library.rename_request.clone(), library.trash_request.clone(), library.file_op_error.clone())
        };
        match request {
            Some(recording) => {
                let same = self.rename_sheet.as_ref().map(|s| s.read(cx).recording.id()) == Some(recording.id());
                if !same {
                    let library = self.library.clone();
                    self.rename_sheet = Some(cx.new(|cx| RenameRecordingSheet::new(library, recording, window, cx)));
                }
            }
            None => self.rename_sheet = None,
        }
        if !trash.is_empty() && !self.trash_dialog_shown {
            self.trash_dialog_shown = true;
            let (library, this) = (self.library.clone(), cx.entity().downgrade());
            Alert::new(Self::trash_title(&trash))
                .message(Self::trash_message(&trash))
                .button("Move to Trash", ButtonRole::Destructive)
                .button("Cancel", ButtonRole::Cancel)
                .show(window, cx, move |index, _, cx| {
                    let _ = this.update(cx, |this, _| this.trash_dialog_shown = false);
                    library.update(cx, |library, cx| {
                        let recs = std::mem::take(&mut library.trash_request);
                        if index == 0 {
                            library.move_to_trash(&recs, cx).detach();
                        }
                        cx.notify();
                    });
                });
        }
        if let Some(error) = error
            && !self.error_alert_shown
        {
            self.error_alert_shown = true;
            let (library, this) = (self.library.clone(), cx.entity().downgrade());
            Alert::new("Couldn't change the recording").message(error).button("OK", ButtonRole::Cancel).show(
                window,
                cx,
                move |_, _, cx| {
                    let _ = this.update(cx, |this, _| this.error_alert_shown = false);
                    library.update(cx, |library, cx| {
                        library.file_op_error = None;
                        cx.notify();
                    });
                },
            );
        }
    }

    /// `trashTitle`.
    pub fn trash_title(recs: &[Recording]) -> String {
        if recs.len() == 1 {
            format!("Move “{}” to the Trash?", recs[0].display_name())
        } else {
            format!("Move {} recordings to the Trash?", recs.len())
        }
    }

    /// `trashMessage`.
    pub fn trash_message(recs: &[Recording]) -> String {
        let bytes = recs.iter().fold(0i64, |sum, r| sum + r.byte_size);
        let size = fb::byte_count_file(bytes);
        let whose = if recs.len() == 1 { "Its" } else { "Their" };
        format!("{whose} audio ({size}), transcripts, minutes and notes go to the Trash. Finder's Put Back restores them.")
    }

    /// `footer`.
    pub fn footer(library: &LibraryStore) -> String {
        if let Some(p) = library.job_progress() {
            // `Int(p * 100)` truncates.
            return format!("{}… {} %", library.job_label().unwrap_or("Working"), (p * 100.0) as i64);
        }
        let known = format!(
            "{} {} · {} lines indexed",
            library.shown_recordings().len(),
            if library.shown_kind() == RecordingKind::Video { "videos" } else { "recordings" },
            library.indexed_lines()
        );
        match library.not_indexed() {
            0 => known,
            missing => format!("{known} · {missing} in iCloud"),
        }
    }

    /// `months`: the shown recordings under their month's title, in the
    /// order the months first appear.
    pub fn months(recordings: &[Recording]) -> Vec<(String, Vec<Recording>)> {
        // `Date.distantPast`.
        let undated = nfdate::from_time_interval_since_reference_date(-63_114_076_800.0);
        let mut groups: Vec<(String, Vec<Recording>)> = Vec::new();
        for r in recordings {
            let key = if r.created_at == undated { "Undated".to_string() } else { fb::date_string(r.created_at, "LLLL yyyy") };
            match groups.iter_mut().find(|(title, _)| nf::string_equal(title, &key)) {
                Some(group) => group.1.push(r.clone()),
                None => groups.push((key, vec![r.clone()])),
            }
        }
        groups
    }

    /// The header of the transcript hits' section.
    pub fn hits_header(all_hits: usize, shown_hits: usize) -> String {
        if all_hits >= 300 { "In transcripts (first 300)".to_string() } else { format!("In transcripts ({shown_hits})") }
    }

    /// The line shown while no transcript hit is.
    pub fn no_hits_text(searching: bool, query: &str) -> &'static str {
        if searching {
            "Searching…"
        } else if nf::character_count(query) < 2 {
            "Type at least 2 letters"
        } else {
            "No transcript lines match"
        }
    }

    /// The context menu's last item.
    pub fn trash_menu_title(count: usize) -> String {
        if count == 1 { "Move to Trash".to_string() } else { format!("Move {count} Recordings to Trash") }
    }

    /// `.contextMenu(forSelectionType: String.self) { ids in … }`.
    fn context_menu(library: &Entity<LibraryStore>, ids: &BTreeSet<String>, cx: &App) -> NativeMenu {
        let mut menu = NativeMenu::new();
        if ids.is_empty() {
            return menu;
        }
        let store = library.read(cx);
        let with = |f: fn(&mut LibraryStore, &BTreeSet<String>, &mut Context<LibraryStore>)| {
            let (library, ids) = (library.clone(), ids.clone());
            move |_: &mut Window, cx: &mut App| library.update(cx, |library, cx| f(library, &ids, cx))
        };
        menu = menu.item_enabled("Rename…", ids.len() == 1, with(|l, ids, cx| l.request_rename(Some(ids), cx)));
        for source in RenameSource::ALL_CASES {
            let (library, ids_for) = (library.clone(), ids.clone());
            menu = menu.item_enabled(source.menu_title(), store.can_rename(Some(ids), source), move |_, cx| {
                library.update(cx, |l, cx| l.request_rename_from(Some(&ids_for), source, cx))
            });
        }
        menu.item("Show in Finder", with(|l, ids, _| l.reveal_in_finder(ids)))
            .separator()
            .item_enabled(
                "Remove Echo into a Copy",
                store.can_remove_echo(Some(ids)),
                with(|l, ids, cx| l.remove_echo_into_copy(Some(ids), cx)),
            )
            .separator()
            .item(Self::trash_menu_title(ids.len()), with(|l, ids, cx| l.request_trash(Some(ids), cx)))
    }
}

impl Render for LibrarySidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let library_entity = self.library.clone();
        let library = self.library.read(cx);
        let shown = library.shown_recordings();
        let query = library.query().to_string();

        let ink = native_look::theme::ink(window, cx);
        // `List(selection: $library.selection)`: the selection is the library's.
        let mut list = SidebarList::new("library", &self.list, &ink)
            .bound(library.selection().iter().cloned())
            .colors(ListColors { title: SidebarText::primary(cx), header: SidebarText::header(cx) });
        let row = |list: SidebarList<String>, rec: &Recording, library: &LibraryStore, cx: &App| {
            let (rec, minutes) = (rec.clone(), library.minutes_row_state(&rec.id(), cx));
            list.row(rec.id(), move |row, _, _| RecordingRow { recording: rec, minutes, row })
        };
        if query.is_empty() {
            for (title, recordings) in Self::months(&shown) {
                list = list.header(title);
                for rec in &recordings {
                    list = row(list, rec, library, cx);
                }
            }
        } else {
            let recs = library.filtered_recordings();
            if !recs.is_empty() {
                list = list.header("Recordings");
                for rec in &recs {
                    list = row(list, rec, library, cx);
                }
            }
            let hits = library.shown_hits();
            list = list.header(Self::hits_header(library.hits().len(), hits.len()));
            if hits.is_empty() {
                let line = Self::no_hits_text(library.searching(), &query);
                list = list.plain_row(move |_, _| text(line).fg(Fg::Secondary), None);
            }
            for hit in hits {
                let (open_library, open_hit) = (library_entity.clone(), hit.clone());
                list = list.plain_row(
                    move |_, _| SearchHitRow { hit },
                    Some(Rc::new(move |_: &mut Window, cx: &mut App| open_library.update(cx, |l, cx| l.open(&open_hit, cx)))),
                );
            }
        }
        let menu_delete = library_entity.clone();
        let (change_library, menu_library, delete_library) =
            (library_entity.clone(), library_entity.clone(), library_entity.clone());
        let list = list
            .on_selection_change(move |keys: &Vec<String>, _, cx| {
                change_library.update(cx, |l, cx| l.set_selection(keys.iter().cloned().collect(), cx))
            })
            .selection_menu(move |ids, at, window, cx| {
                let menu = Self::context_menu(&menu_library, &ids.iter().cloned().collect(), cx);
                if !menu.is_empty() {
                    menu.show_at(at, window, cx);
                }
            })
            .on_delete(move |_, _, cx| delete_library.update(cx, |l, cx| l.request_trash(None, cx)));

        // `.overlay { … }`
        let overlay = if shown.is_empty() && library.root().is_some() && !library.is_scanning() {
            Some(if library.shown_kind() == RecordingKind::Video {
                content_unavailable(
                    "play.rectangle",
                    "No videos",
                    "Videos digested by untype (untype → Video digest) appear here once their folder is in the library.",
                )
            } else {
                let folder = library
                    .focus_folders()
                    .first()
                    .map(|f| f.as_path())
                    .or(library.root())
                    .map(fx::last_path_component)
                    .unwrap_or_default();
                content_unavailable("tray", "No recordings", format!("Nothing ntakker recorded was found in {folder}."))
            })
        } else {
            None
        };

        // `.safeAreaInset(edge: .top)`
        let kinds = [RecordingKind::Meeting, RecordingKind::Video];
        let kind_library = library_entity.clone();
        let picker = div().flex_none().px(px(12.)).py(px(6.)).flex().justify_center().child(
            Picker::new(
                "shown-kind",
                [
                    format!("Meetings ({})", library.count(RecordingKind::Meeting)),
                    format!("Videos ({})", library.count(RecordingKind::Video)),
                ],
                kinds.iter().position(|k| *k == library.shown_kind()).unwrap_or(0),
            )
            .style(PickerStyle::Segmented)
            .on_change(move |index: &usize, _, cx| {
                if let Some(kind) = kinds.get(*index) {
                    kind_library.update(cx, |l, cx| l.set_shown_kind(*kind, cx));
                }
            }),
        );

        // `.safeAreaInset(edge: .bottom)`
        let footer = Self::footer(library);
        let (rescan_library, choose_library) = (library_entity.clone(), library_entity.clone());
        let mut bottom = hstack().flex_none().gap(px(6.)).px(px(12.)).py(px(6.));
        if let Some(p) = library.job_progress() {
            bottom = bottom.child(ProgressView::circular(p as f32).control_size(ControlSize::Small));
        } else if library.is_scanning() {
            bottom = bottom.child(ProgressView::spinner().control_size(ControlSize::Small));
        }
        let bottom = bottom
            .child(div().flex_1().min_w_0().child(truncation_tooltip(footer, "library-footer", 1).font(Font::CAPTION).fg(Fg::Secondary)))
            .child(
                Button::icon("rescan", "arrow.clockwise")
                    .style(ButtonStyle::Borderless)
                    .help("Rescan the library")
                    .on_click(move |_, _, cx| rescan_library.update(cx, |l, cx| l.rescan(cx).detach())),
            )
            .child(
                Button::icon("choose-folder", "folder")
                    .style(ButtonStyle::Borderless)
                    .help("Choose the library folder")
                    .on_click(move |_, window, cx| choose_library.update(cx, |l, cx| l.choose_folder(window, cx))),
            );

        let sheet_view = self.rename_sheet.clone();
        // The list fills the sidebar and scrolls under the picker and the
        // footer, which have no background of their own (`.safeAreaInset`).
        let (top_height, bottom_height) = self.inset_heights.clone();
        let (seen_top, seen_bottom) = (top_height.get(), bottom_height.get());
        let measured = |cell: Rc<Cell<f32>>, seen: f32| {
            gpui::canvas(
                move |bounds, window, _| {
                    let height = f32::from(bounds.size.height);
                    if (height - seen).abs() > 0.25 {
                        cell.set(height);
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        };
        let scroller = self.list.read(cx).legacy_scroller(&ink);
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    // Edit ▸ Delete, with the list focused.
                    .on_action(move |_: &crate::untype_studio_app::Delete, _, cx| {
                        menu_delete.update(cx, |l, cx| l.request_trash(None, cx))
                    })
                    .child(list.insets(seen_top, seen_bottom))
                    .when_some(scroller, |this, scroller| this.child(scroller)),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .child(picker.relative().child(measured(top_height, seen_top)))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .when_some(overlay, |this, overlay| this.child(div().absolute().inset_0().child(overlay))),
                    )
                    .child(bottom.relative().child(measured(bottom_height, seen_bottom))),
            )
            .when_some(sheet_view, |this, sheet_view| {
                let library = library_entity.clone();
                this.child(
                    sheet(move |_: &(), _, cx| {
                        library.update(cx, |l, cx| {
                            l.rename_request = None;
                            cx.notify();
                        })
                    })
                    .child(sheet_view),
                )
            })
    }
}

/// Rename a recording: its session folder, or its files when it shares
/// its folder.
pub struct RenameRecordingSheet {
    library: Entity<LibraryStore>,
    recording: Recording,
    name: Entity<InputState>,
    working: bool,
    error: Option<String>,
    /// The names the minutes and the linked meeting propose, read once.
    proposals: Vec<(RenameSource, Option<String>)>,
}

impl RenameRecordingSheet {
    pub fn new(library: Entity<LibraryStore>, recording: Recording, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // `.onAppear`
        let (initial, proposals) = {
            let store = library.read(cx);
            let initial = store.rename_suggestion.clone().unwrap_or_else(|| store.rename_name(&recording));
            let proposals =
                RenameSource::ALL_CASES.map(|source| (source, store.rename_proposal(&recording, source))).to_vec();
            (initial, proposals)
        };
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name").default_value(initial));
        cx.subscribe_in(&name, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => this.save(cx),
            _ => {}
        })
        .detach();
        name.update(cx, |state, cx| state.focus(window, cx));
        // An AppKit text field selects its text when it takes the focus.
        // (The action reaches the field once a frame holding it has been drawn.)
        cx.on_next_frame(window, |_, window, cx| {
            cx.on_next_frame(window, |_, window, cx| {
                window.dispatch_action(Box::new(gpui_component::input::SelectAll), cx)
            });
        });
        RenameRecordingSheet { library, recording, name, working: false, error: None, proposals }
    }

    pub fn recording(&self) -> &Recording {
        &self.recording
    }

    fn trimmed(&self, cx: &App) -> String {
        nf::trimming_whitespaces_and_newlines(self.name.read(cx).value().as_ref()).to_string()
    }

    fn proposal(&self, source: RenameSource) -> Option<String> {
        self.proposals.iter().find(|(s, _)| *s == source).and_then(|(_, p)| p.clone())
    }

    fn use_proposal(&mut self, source: RenameSource, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(proposed) = self.proposal(source) {
            self.name.update(cx, |state, cx| state.set_value(proposed, window, cx));
        }
        self.name.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// `note`.
    pub fn note(library: &LibraryStore, recording: &Recording) -> String {
        if library.rename_renames_session(recording) {
            return "Renames the session folder, so every part of the session takes the new name.".to_string();
        }
        if recording.shares_folder {
            format!(
                "Renames the recording's files (audio, transcripts, minutes and notes) in {}.",
                fx::last_path_component(&recording.folder)
            )
        } else {
            "Renames the recording's folder.".to_string()
        }
    }

    /// The tooltip of a "Name it after" button.
    pub fn proposal_help(source: RenameSource, proposal: Option<&str>) -> String {
        match (proposal, source) {
            (Some(name), _) => format!("Use “{name}”"),
            (None, RenameSource::Minutes) => "This recording has no minutes with a title".to_string(),
            (None, RenameSource::Meeting) => {
                "This recording is not linked to a calendar meeting (Info ▸ Meeting)".to_string()
            }
        }
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.library.update(cx, |l, cx| {
            l.rename_request = None;
            cx.notify();
        });
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let trimmed = self.trimmed(cx);
        if self.working || trimmed.is_empty() {
            return;
        }
        self.working = true;
        self.error = None;
        cx.notify();
        let recording = self.recording.clone();
        let rename = self.library.update(cx, |l, cx| l.rename(&recording, &trimmed, cx));
        cx.spawn(async move |this, cx| {
            let error = rename.await;
            let _ = this.update(cx, |this, cx| {
                this.error = error;
                this.working = false;
                if this.error.is_none() {
                    this.dismiss(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for RenameRecordingSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trimmed = self.trimmed(cx);
        let library = self.library.read(cx);
        let unchanged = trimmed == library.rename_name(&self.recording);
        let note = Self::note(library, &self.recording);
        let source_button = |id: &'static str, title: &'static str, source: RenameSource, this: &Self, cx: &mut Context<Self>| {
            let proposal = this.proposal(source);
            Button::new(id, title)
                .control_size(ControlSize::Small)
                .disabled(proposal.is_none())
                .help(Self::proposal_help(source, proposal.as_deref()))
                .on_click(cx.listener(move |this, _, window, cx| this.use_proposal(source, window, cx)))
        };
        vstack()
            .gap(px(12.))
            .p(px(20.))
            // Measured: the Swift sheet is 470 pt wide (the content alone would be 400).
            .w(px(470.))
            .child(text("Rename Recording").font(Font::HEADLINE))
            .child(TextField::new(&self.name))
            .child(
                hstack()
                    .gap(px(8.))
                    .child(text("Name it after").font(Font::CALLOUT).fg(Fg::Secondary))
                    .child(source_button("rename-minutes", "Minutes", RenameSource::Minutes, self, cx))
                    .child(source_button("rename-meeting", "Linked Meeting", RenameSource::Meeting, self, cx))
                    .child(spacer()),
            )
            .child(text(note).font(Font::CAPTION).fg(Fg::Secondary))
            .when_some(self.error.clone(), |this, error| this.child(text(error).font(Font::CAPTION).fg(Fg::Red)))
            .child(
                hstack()
                    .w_full()
                    .child(spacer())
                    .child(Button::new("rename-cancel", "Cancel").on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))))
                    .child(
                        Button::new("rename-save", "Rename")
                            .default_action()
                            .disabled(self.working || trimmed.is_empty() || unchanged)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            )
    }
}

/// `RecordingRow`.
#[derive(IntoElement)]
pub struct RecordingRow {
    pub recording: Recording,
    pub minutes: MinutesRowState,
    pub row: RowState,
}

impl RecordingRow {
    /// Whether the row shows the "has minutes" mark.
    pub fn has_minutes(recording: &Recording) -> bool {
        recording.attachments.iter().any(|a| fx::has_suffix(&fx::last_path_component(a), ".minutes.md"))
    }

    /// The row's date: day, abbreviated month, hour and minute, as the
    /// user's locale writes them.
    pub fn date_text(recording: &Recording) -> String {
        fb::day_month_hour_minute(recording.created_at)
    }
}

impl RenderOnce for RecordingRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let recording = &self.recording;
        let id: SharedString = recording.id().into();
        let secondary = if self.row.emphasized { Fg::OnSelection } else { Fg::Color(SidebarText::secondary(cx)) };
        // The height each symbol takes in the row, measured on the Swift
        // app (the row grows by half of what exceeds the caption line).
        let symbol = |name: &'static str| {
            let height = match name {
                "person.2.wave.2" => 13.5,
                "list.bullet.clipboard" => 14.5,
                _ => 13.,
            };
            div().flex_none().h(px(height)).flex().items_center().child(sf_symbol(name).font(Font::CAPTION).fg(secondary))
        };
        // Beside a symbol taller than the caption line the text sits one
        // device pixel lower (measured on the Swift app).
        let tall_symbol = recording.tracks.len() > 1 || Self::has_minutes(recording);
        let label = move |text: String| div().flex_none().when(tall_symbol, |d| d.pt(px(0.5))).child(text);
        let mut details = hstack()
            .gap(px(6.))
            .native_font(Font::CAPTION)
            .fg(secondary, cx)
            .when(self.row.emphasized, |d| d.opacity(0.8))
            .child(label(Self::date_text(recording)));
        if recording.tracks.len() > 1 {
            details = details.child(symbol("person.2.wave.2"));
        }
        if recording.transcripts.is_empty() {
            details = details.child(label("no transcript".to_string()));
        } else {
            details = details.child(symbol("text.quote"));
            if recording.transcripts.len() > 1 {
                details = details.child(label(recording.transcripts.len().to_string()));
            }
        }
        if Self::has_minutes(recording) {
            details = details.child(
                div().id(gpui::ElementId::Name(format!("minutes-{id}").into())).child(symbol("list.bullet.clipboard")).help("Has minutes"),
            );
        }
        match self.minutes {
            MinutesRowState::None => {}
            MinutesRowState::Running => {
                details = details
                    .child(
                        div()
                            .id(gpui::ElementId::Name(format!("minutes-running-{id}").into()))
                            .child(ProgressView::spinner().control_size(ControlSize::Mini))
                            .help("Minutes are being written"),
                    )
                    .child(div().flex_none().child("minutes…"));
            }
            MinutesRowState::Failed => {
                details = details.child(
                    div()
                        .id(gpui::ElementId::Name(format!("minutes-failed-{id}").into()))
                        .child(sf_symbol("exclamationmark.triangle.fill").font(Font::CAPTION).fg(Fg::Red))
                        .help("Writing the minutes failed (see the Minutes tab)"),
                );
            }
        }
        vstack()
            .gap(px(1.5))
            .pt(px(2.))
            .pb(px(2.5))
            .child(truncation_tooltip(recording.display_name(), gpui::ElementId::Name(format!("row-{id}").into()), 1))
            .child(details)
    }
}

/// `SearchHitRow`. (Its `query` member is not used by the Swift view.)
#[derive(IntoElement)]
pub struct SearchHitRow {
    pub hit: SearchHit,
}

impl SearchHitRow {
    pub fn timecode_text(hit: &SearchHit) -> String {
        StudioAsk::timecode(hit.start, hit.start >= 3600.0)
    }

    pub fn line_text(hit: &SearchHit) -> String {
        format!("{}: {}", hit.speaker, hit.text)
    }
}

impl RenderOnce for SearchHitRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.hit.id();
        // Measured on the Swift app: the name line sits half a point higher
        // than `spacing: 2` + `.padding(.vertical, 2)` give with GPUI's text.
        vstack()
            .gap(px(2.5))
            .pt(px(1.5))
            .pb(px(2.))
            .child(
                hstack()
                    .w_full()
                    .child(
                        div().flex_1().min_w_0().child(
                            truncation_tooltip(
                                self.hit.recording_name.clone(),
                                gpui::ElementId::Name(format!("hit-name-{id}").into()),
                                1,
                            )
                            // SwiftUI draws `.caption.bold()` with the medium weight.
                            .font(Font::CAPTION.weight(gpui::FontWeight::MEDIUM))
                            .fg(Fg::Color(SidebarText::primary(cx))),
                        ),
                    )
                    .child(
                        div().flex_none().child(
                            text(Self::timecode_text(&self.hit))
                                .font(Font::CAPTION.monospaced_digit())
                                .fg(Fg::Color(SidebarText::secondary(cx))),
                        ),
                    ),
            )
            .child(
                truncation_tooltip(Self::line_text(&self.hit), gpui::ElementId::Name(format!("hit-line-{id}").into()), 3)
                    .font(Font::CALLOUT)
                    .fg(Fg::Color(SidebarText::primary(cx))),
            )
    }
}
