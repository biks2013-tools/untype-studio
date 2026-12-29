//! Port of `Sources/NtakkerSettingsUI/ApiKeyStatusRow.swift` — plan-008 Unit D.
//!
//! Reusable API-key sub-row. Renders the locked-in design from v1.6:
//!
//! ```text
//!   <PROVIDER> API KEY                         ● Configured
//!   ┌──────────────────────────────────┐ ┌─────────┐
//!   │ ••••••••••••••••••••••••••       │ │Replace…│
//!   └──────────────────────────────────┘ └─────────┘
//! ```
//!
//! When the user clicks `Replace…` the field becomes an editable
//! secure field and the trailing button area shows `Save` + `Cancel`.
//! After Save the row collapses back to the dotted/Replace state.
//!
//! This is the row's state (`@State isEditing`, `draftKey`) and texts; it
//! is drawn by `settings_row_views`.

use ntakker_core::foundation;

/// Two visual states:
/// - Collapsed (default when a key exists): "•••••••••• [Replace…]"
/// - Editing (after Replace tapped): editable secure field + Save + Cancel
///   buttons.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApiKeyStatusRow {
    is_editing: bool,
    draft_key: String,
}

impl ApiKeyStatusRow {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_editing(&self) -> bool {
        self.is_editing
    }

    pub fn draft_key(&self) -> &str {
        &self.draft_key
    }

    /// `(resolvedKey?.isEmpty == false)`.
    pub fn is_present(resolved_key: Option<&str>) -> bool {
        resolved_key.is_some_and(|key| !key.is_empty())
    }

    /// `"\(providerDisplayName.uppercased()) API KEY"`.
    pub fn header(provider_display_name: &str) -> String {
        format!("{} API KEY", provider_display_name.to_uppercase())
    }

    /// What the collapsed field shows. The dots do not reveal the key's length.
    pub fn collapsed_text(resolved_key: Option<&str>) -> String {
        if Self::is_present(resolved_key) { "•".repeat(26) } else { "No key configured".to_string() }
    }

    /// The title of the collapsed state's button.
    pub fn collapsed_button(resolved_key: Option<&str>) -> &'static str {
        if Self::is_present(resolved_key) { "Replace…" } else { "Add…" }
    }

    /// `Replace…` / `Add…`.
    pub fn begin_editing(&mut self) {
        self.draft_key.clear();
        self.is_editing = true;
    }

    /// The secure field's text changed.
    pub fn set_draft(&mut self, draft: &str) {
        self.draft_key = draft.to_string();
    }

    /// Whether `Save` is enabled.
    pub fn can_save(&self) -> bool {
        !foundation::trimming_whitespaces_and_newlines(&self.draft_key).is_empty()
    }

    /// `Save`: the trimmed key to hand to `onSave`, or `None` when the draft
    /// is blank (nothing happens).
    pub fn save(&mut self) -> Option<String> {
        let trimmed = foundation::trimming_whitespaces_and_newlines(&self.draft_key).to_string();
        if trimmed.is_empty() {
            return None;
        }
        self.draft_key.clear();
        self.is_editing = false;
        Some(trimmed)
    }

    /// `Cancel`.
    pub fn cancel(&mut self) {
        self.draft_key.clear();
        self.is_editing = false;
    }
}
