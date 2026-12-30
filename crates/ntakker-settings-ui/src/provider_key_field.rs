//! Port of `Sources/NtakkerSettingsUI/ProviderKeyField.swift` —
//! plan-007 Phase 0 / Task 0.4, updated for plan-008 Unit D
//! (API-key field redesign).
//!
//! Generic secure field + Save row for any provider's API key.
//!
//! Storage: `EnvFileStore.upsert(toolName: "untype-studio", key: <envVarName>,
//! value: <typed>)` — writes to `~/.tool-agents/untype-studio/.env` at mode 0600
//! AND `setenv`'s the new value into the running process. No app restart
//! needed.
//!
//! This is the field's state and behaviour; `settings_row_views` draws it
//! as an [`ApiKeyStatusRow`].

use ntakker_core::foundation;

use crate::api_key_status_row::ApiKeyStatusRow;
use crate::settings_file::SettingsFile;

#[derive(Clone, Debug)]
pub struct ProviderKeyField {
    /// The provider this field belongs to (e.g. `"azure"`, `"elevenlabs"`).
    /// Used only for identifiers — the env-var name is the authoritative
    /// identifier.
    pub provider_id: String,
    /// The well-known env-var the rest of the codebase reads
    /// (e.g. `"AZURE_OPENAI_API_KEY"`, `"ELEVENLABS_API_KEY"`).
    pub env_var_name: String,
    /// Label (e.g. "Azure OpenAI API key"). The leading provider name
    /// (everything before " API key") is used as the chip header.
    pub display_label: String,
    /// Optional vendor sign-up URL. (Swift stores it and never shows it.)
    pub help_url: Option<String>,
    file: SettingsFile,
    /// Cached on-disk value used to decide "Configured" vs "Not
    /// configured". Refreshed on appear and after every Save / Clear.
    resolved_key: Option<String>,
    pub row: ApiKeyStatusRow,
}

impl ProviderKeyField {
    pub fn new(file: &SettingsFile, provider_id: &str, env_var_name: &str, display_label: &str, help_url: Option<&str>) -> Self {
        ProviderKeyField {
            provider_id: provider_id.to_string(),
            env_var_name: env_var_name.to_string(),
            display_label: display_label.to_string(),
            help_url: help_url.map(str::to_string),
            file: file.clone(),
            resolved_key: None,
            row: ApiKeyStatusRow::new(),
        }
    }

    pub fn resolved_key(&self) -> Option<&str> {
        self.resolved_key.as_deref()
    }

    /// `"Paste \(envVarName) value"`.
    pub fn edit_placeholder(&self) -> String {
        format!("Paste {} value", self.env_var_name)
    }

    /// `"ProviderKeyField.\(providerId).row"`.
    pub fn accessibility_identifier(&self) -> String {
        format!("ProviderKeyField.{}.row", self.provider_id)
    }

    /// Strip the trailing "API key" / "API Key" suffix from
    /// `displayLabel` so the chip header (which appends "API KEY"
    /// itself) does not double up.
    pub fn provider_display_name(&self) -> String {
        let trimmed = foundation::trimming_whitespaces(&self.display_label);
        let lower = trimmed.to_lowercase();
        if lower.ends_with(" api key") {
            let characters = foundation::characters(trimmed);
            let keep = characters.len().saturating_sub(" api key".len());
            return foundation::trimming_whitespaces(&characters[..keep].concat()).to_string();
        }
        trimmed.to_string()
    }

    /// `.onAppear { refreshFromDisk() }`.
    pub fn appear(&mut self) {
        self.refresh_from_disk();
    }

    /// Read the on-disk value to refresh `resolvedKey`. The actual
    /// value is held only in memory so the chip can show
    /// "Configured" / "Not configured"; it is never echoed back into
    /// any visible text field.
    fn refresh_from_disk(&mut self) {
        self.resolved_key = self.file.read(&self.env_var_name);
    }

    /// The row's `Save` button: stores the trimmed draft.
    pub fn save_draft(&mut self) {
        if let Some(trimmed) = self.row.save() {
            self.save(&trimmed);
        }
    }

    fn save(&mut self, trimmed: &str) {
        match self.file.upsert(&self.env_var_name, trimmed) {
            Ok(()) => self.resolved_key = Some(trimmed.to_string()),
            Err(_) => self.refresh_from_disk(),
        }
    }

    /// `onClear` (no control calls it in v1.6; kept as in Swift).
    pub fn clear(&mut self) {
        match self.file.upsert(&self.env_var_name, "") {
            Ok(()) => self.resolved_key = None,
            Err(_) => self.refresh_from_disk(),
        }
    }
}
