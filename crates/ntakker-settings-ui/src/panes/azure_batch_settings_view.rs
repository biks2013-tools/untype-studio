//! Port of `Sources/NtakkerSettingsUI/Panes/AzureBatchSettingsView.swift` —
//! settings panel for the Azure OpenAI batch (REST) provider — plan-007 Phase A1.
//!
//! All fields persist to ~/.tool-agents/untype-studio/.env (mode 0600) via
//! EnvFileStore so the next Start (CLI or UI) picks them up through the
//! standard four-tier resolution chain.

use crate::panes::scroll_pane::{PaneItem, ScrollPane};
use crate::provider_key_field::ProviderKeyField;
use crate::settings_file::SettingsFile;
use crate::settings_row_helpers::SettingsTextRow;

pub struct AzureBatchSettingsView;

impl AzureBatchSettingsView {
    pub fn pane(file: &SettingsFile) -> ScrollPane {
        let mut pane = ScrollPane::new(file);
        pane.push(PaneItem::Title("Azure OpenAI — batch".into()));
        pane.push(PaneItem::HelperText(
            "Used when the popover picker is set to 'Azure OpenAI (cloud, batch)'. The deployment must be backed by gpt-4o-mini-transcribe (or gpt-4o-transcribe) in the Azure portal — chat models like gpt-5.1 are NOT compatible.".into(),
        ));

        pane.push(PaneItem::SectionHeader("Authentication".into()));
        pane.push(PaneItem::KeyField(ProviderKeyField::new(
            file,
            "azure",
            "AZURE_OPENAI_API_KEY",
            "Azure OpenAI API key",
            Some("https://learn.microsoft.com/en-us/azure/ai-services/openai/"),
        )));
        pane.push(PaneItem::HelperText("Same key is shared with the Azure realtime provider.".into()));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Resource".into()));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Endpoint",
            "AZURE_OPENAI_ENDPOINT",
            "https://my-resource.openai.azure.com",
            Some("Resource endpoint URL (no trailing slash). Find it in Azure portal → Resource → Keys & Endpoint."),
            None,
        )));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Deployment",
            "AZURE_OPENAI_DEPLOYMENT",
            "gpt-4o-mini-transcribe",
            Some("User-chosen deployment name (NOT the model name). Find it in Azure Foundry → Models + endpoints. Must be backed by gpt-4o-mini-transcribe or gpt-4o-transcribe."),
            None,
        )));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "API version",
            "AZURE_OPENAI_API_VERSION",
            "2025-04-01-preview",
            Some("Optional. Documented starter: 2025-04-01-preview (covers both batch and realtime). Older versions like 2024-12-01-preview do NOT support realtime transcription."),
            Some("2025-04-01-preview"),
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Key expiry (optional)".into()));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Expires at",
            "AZURE_OPENAI_API_KEY_EXPIRES_AT",
            "2026-12-31",
            Some("ISO-8601 date. A warning is logged 7 days before expiry; recording is NOT blocked."),
            None,
        )));
        pane
    }
}
