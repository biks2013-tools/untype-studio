//! What the eight provider panes have in common. In Swift each is
//!
//! ```swift
//! ScrollView {
//!     VStack(alignment: .leading, spacing: 16) { … rows … Spacer(minLength: 24) }
//!         .padding(20)
//!         .frame(maxWidth: .infinity, alignment: .leading)
//! }
//! ```
//!
//! over the rows of `SettingsRowHelpers.swift`. Here a pane is a
//! [`ScrollPane`]: the list of its items in view order, with the rows'
//! state. It has no GPUI in it; `scroll_pane_view` draws it.
//!
//! Opening a pane: SwiftUI calls the rows' `.onAppear` bottom-up, so the
//! values written on opening (see `settings_row_helpers`) reach the file in
//! reverse view order. That order is visible in the file (new keys are
//! appended) and is reproduced by [`ScrollPane::appear`].

use crate::provider_key_field::ProviderKeyField;
use crate::settings_file::SettingsFile;
use crate::settings_row_helpers::{
    RowEffects, SettingsFloatRow, SettingsIntRow, SettingsPickerRow, SettingsTextRow, SettingsToggleRow,
};

/// One element of a pane's `VStack`.
#[derive(Clone, Debug)]
pub enum PaneItem {
    /// `Text(…).font(.title2).bold().padding(.bottom, 4)`.
    Title(String),
    /// `Text(…).font(.callout).foregroundStyle(.secondary)`.
    Callout(String),
    /// `SettingsHelperText`.
    HelperText(String),
    /// `Text(…).font(.caption).foregroundStyle(.secondary)` (no padding).
    Caption(String),
    /// `SettingsSectionHeader`.
    SectionHeader(String),
    /// `Divider().padding(.vertical, 4)`.
    Divider,
    TextRow(SettingsTextRow),
    ToggleRow(SettingsToggleRow),
    PickerRow(SettingsPickerRow),
    IntRow(SettingsIntRow),
    FloatRow(SettingsFloatRow),
    KeyField(ProviderKeyField),
    /// `AzureRealtimeSettingsView.keyValueRow`: a read-only mirror of a value
    /// owned by another pane.
    KeyValueRow { label: String, value: String },
    /// `AskingSettingsView.keyStatusRow`: whether a value owned by another
    /// pane is set.
    KeyStatusRow { label: String, configured: bool, hint: Option<String> },
    /// The Asking pane's "LLM provider" picker (its state is in
    /// `AskingSettingsView`).
    ProviderPicker,
}

/// An item with an identity that survives a rebuild of the items around it
/// (SwiftUI keeps a row's `@State` while the row stays in the view).
#[derive(Clone, Debug)]
pub struct PaneEntry {
    pub id: u64,
    pub item: PaneItem,
}

/// A timer the view must start for a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingEffect {
    pub row: u64,
    pub effects: RowEffects,
}

#[derive(Clone, Debug)]
pub struct ScrollPane {
    file: SettingsFile,
    entries: Vec<PaneEntry>,
    next_id: u64,
}

impl ScrollPane {
    pub fn new(file: &SettingsFile) -> Self {
        ScrollPane { file: file.clone(), entries: Vec::new(), next_id: 0 }
    }

    pub fn file(&self) -> &SettingsFile {
        &self.file
    }

    pub fn entries(&self) -> &[PaneEntry] {
        &self.entries
    }

    /// Appends an item and returns its id.
    pub fn push(&mut self, item: PaneItem) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.entries.push(PaneEntry { id, item });
        id
    }

    /// Removes the items from position `len` on (the Asking pane's
    /// credentials, when the provider changes).
    pub fn truncate(&mut self, len: usize) {
        self.entries.truncate(len);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn item(&self, id: u64) -> Option<&PaneItem> {
        self.entries.iter().find(|e| e.id == id).map(|e| &e.item)
    }

    pub fn item_mut(&mut self, id: u64) -> Option<&mut PaneItem> {
        self.entries.iter_mut().find(|e| e.id == id).map(|e| &mut e.item)
    }

    /// The pane came on screen: every row's `.onAppear`, bottom-up.
    pub fn appear(&mut self) -> Vec<PendingEffect> {
        self.appear_from(0)
    }

    /// `.onAppear` of the rows from position `start` on, bottom-up (rows
    /// that have just been added).
    pub fn appear_from(&mut self, start: usize) -> Vec<PendingEffect> {
        let mut pending = Vec::new();
        for entry in self.entries[start..].iter_mut().rev() {
            let effects = match &mut entry.item {
                PaneItem::TextRow(row) => row.appear(),
                PaneItem::IntRow(row) => row.appear(),
                PaneItem::FloatRow(row) => row.appear(),
                PaneItem::ToggleRow(row) => {
                    row.appear();
                    RowEffects::default()
                }
                PaneItem::PickerRow(row) => {
                    row.appear();
                    RowEffects::default()
                }
                PaneItem::KeyField(field) => {
                    field.appear();
                    RowEffects::default()
                }
                _ => RowEffects::default(),
            };
            if effects != RowEffects::default() {
                pending.push(PendingEffect { row: entry.id, effects });
            }
        }
        pending
    }

    /// The text of a text / number row's field changed.
    pub fn text_changed(&mut self, id: u64, text: &str) -> RowEffects {
        match self.item_mut(id) {
            Some(PaneItem::TextRow(row)) => row.typed_changed(text),
            Some(PaneItem::IntRow(row)) => row.raw_changed(text),
            Some(PaneItem::FloatRow(row)) => row.raw_changed(text),
            Some(PaneItem::KeyField(field)) => {
                field.row.set_draft(text);
                RowEffects::default()
            }
            _ => RowEffects::default(),
        }
    }

    /// Return was pressed in a text / number row's field (`.onSubmit`).
    pub fn submit(&mut self, id: u64) -> RowEffects {
        match self.item_mut(id) {
            Some(PaneItem::TextRow(row)) => row.commit(),
            Some(PaneItem::IntRow(row)) => row.commit(),
            Some(PaneItem::FloatRow(row)) => row.commit(),
            _ => RowEffects::default(),
        }
    }

    pub fn debounce_elapsed(&mut self, id: u64, token: u64) -> RowEffects {
        match self.item_mut(id) {
            Some(PaneItem::TextRow(row)) => row.debounce_elapsed(token),
            Some(PaneItem::IntRow(row)) => row.debounce_elapsed(token),
            Some(PaneItem::FloatRow(row)) => row.debounce_elapsed(token),
            _ => RowEffects::default(),
        }
    }

    pub fn feedback_clear_elapsed(&mut self, id: u64, snapshot: &Option<String>) {
        if let Some(PaneItem::TextRow(row)) = self.item_mut(id) {
            row.feedback_clear_elapsed(snapshot);
        }
    }

    pub fn saved_flash_elapsed(&mut self, id: u64) {
        match self.item_mut(id) {
            Some(PaneItem::IntRow(row)) => row.saved_flash_elapsed(),
            Some(PaneItem::FloatRow(row)) => row.saved_flash_elapsed(),
            _ => {}
        }
    }

    /// The user flipped a toggle row.
    pub fn toggle(&mut self, id: u64, value: bool) {
        if let Some(PaneItem::ToggleRow(row)) = self.item_mut(id) {
            row.set(value);
        }
    }

    /// The user chose option `index` of a picker row.
    pub fn select(&mut self, id: u64, index: usize) {
        if let Some(PaneItem::PickerRow(row)) = self.item_mut(id) {
            if let Some(option) = row.options.get(index).map(|o| o.id.clone()) {
                row.select(&option);
            }
        }
    }

    /// Lets every pending debounce run out, as time does (for tests and the
    /// recorded "what opening a pane writes" comparison). Returns the
    /// follow-up effects (feedback clears, flashes).
    pub fn elapse_debounces(&mut self, pending: Vec<PendingEffect>) -> Vec<PendingEffect> {
        let mut after = Vec::new();
        for effect in pending {
            if let Some(token) = effect.effects.debounce {
                let effects = self.debounce_elapsed(effect.row, token);
                if effects != RowEffects::default() {
                    after.push(PendingEffect { row: effect.row, effects });
                }
            }
        }
        after
    }
}
