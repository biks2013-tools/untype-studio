//! Port of `Sources/NtakkerSettingsUI/Panes/GeminiSettingsView.swift` —
//! settings panel for the Google Gemini REST batch provider.

use crate::panes::scroll_pane::{PaneItem, ScrollPane};
use crate::provider_key_field::ProviderKeyField;
use crate::settings_file::SettingsFile;
use crate::settings_row_helpers::SettingsTextRow;

pub struct GeminiSettingsView;

impl GeminiSettingsView {
    pub fn pane(file: &SettingsFile) -> ScrollPane {
        let mut pane = ScrollPane::new(file);
        pane.push(PaneItem::Title("Gemini".into()));

        pane.push(PaneItem::SectionHeader("API key".into()));
        pane.push(PaneItem::KeyField(ProviderKeyField::new(
            file,
            "gemini",
            "GOOGLE_API_KEY",
            "Google API key",
            Some("https://aistudio.google.com/app/apikey"),
        )));
        pane.push(PaneItem::HelperText("Stored at ~/.tool-agents/untype-studio/.env (mode 0600). Used for both Gemini batch and Gemini Live (deprecated alias).".into()));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Model".into()));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Model id",
            "UNTYPE_STUDIO_TRANSCRIBE_MODEL",
            "gemini-3-flash-preview",
            Some("Optional override. Default: gemini-3-flash-preview. Allowed: gemini-3.1-flash-live-preview, gemini-3-flash-preview, gemini-2.5-flash, gemini-2.5-pro, gemini-2.0-flash."),
            Some("gemini-3-flash-preview"),
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Key expiry (optional)".into()));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Expires at",
            "UNTYPE_STUDIO_TRANSCRIBE_KEY_EXPIRES_AT",
            "2026-12-31",
            Some("ISO-8601 date. A warning is logged 7 days before expiry; recording is NOT blocked. Shared across providers; per-provider overrides exist for Soniox / Azure / ElevenLabs."),
            None,
        )));
        pane
    }
}
