//! Port of `Sources/NtakkerSettingsUI/Panes/SonioxSettingsView.swift` —
//! settings panel for the Soniox cloud streaming provider (plan-006).

use crate::panes::scroll_pane::{PaneItem, ScrollPane};
use crate::provider_key_field::ProviderKeyField;
use crate::settings_file::SettingsFile;
use crate::settings_row_helpers::{PickerOption, SettingsPickerRow, SettingsTextRow, SettingsToggleRow};

pub struct SonioxSettingsView;

impl SonioxSettingsView {
    pub fn pane(file: &SettingsFile) -> ScrollPane {
        let mut pane = ScrollPane::new(file);
        pane.push(PaneItem::Title("Soniox".into()));

        pane.push(PaneItem::SectionHeader("API key".into()));
        pane.push(PaneItem::KeyField(ProviderKeyField::new(
            file,
            "soniox",
            "SONIOX_API_KEY",
            "Soniox API key",
            Some("https://console.soniox.com"),
        )));
        pane.push(PaneItem::HelperText("Stored at ~/.tool-agents/untype-studio/.env (mode 0600). Get a key at https://console.soniox.com.".into()));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Model".into()));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Model id",
            "UNTYPE_STUDIO_TRANSCRIBE_MODEL",
            "stt-rt-v4",
            Some("Optional override. Default: stt-rt-v4."),
            Some("stt-rt-v4"),
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Diarization".into()));
        pane.push(PaneItem::ToggleRow(SettingsToggleRow::new(
            file,
            "Diarize speakers",
            "UNTYPE_STUDIO_SONIOX_DIARIZE",
            Some("Tag each transcript segment with the Soniox-detected speaker (S1, S2, …). On by default; turn off for monologue recordings."),
            true,
        )));
        pane.push(PaneItem::HelperText("Speaker labels appear in JSONL (raw 'spk:N'), TXT ([S1] prefix), SRT ('S1:' prefix), and VTT (<v S1>...</v>). Sidecar files for non-Soniox providers are unaffected.".into()));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Endpoint (regional)".into()));
        pane.push(PaneItem::PickerRow(SettingsPickerRow::new(
            file,
            "WebSocket endpoint",
            "UNTYPE_STUDIO_SONIOX_ENDPOINT",
            vec![
                PickerOption::new("", "Default (US)"),
                PickerOption::new("wss://stt-rt.soniox.com/transcribe-websocket", "US — wss://stt-rt.soniox.com"),
                PickerOption::new("wss://stt-rt.eu.soniox.com/transcribe-websocket", "EU — wss://stt-rt.eu.soniox.com"),
                PickerOption::new("wss://stt-rt.jp.soniox.com/transcribe-websocket", "Japan — wss://stt-rt.jp.soniox.com"),
            ],
            Some("Pin to a region for data residency. Empty = vendor default (US)."),
            "",
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Key expiry (optional)".into()));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Expires at",
            "UNTYPE_STUDIO_SONIOX_KEY_EXPIRES_AT",
            "2026-12-31",
            Some("ISO-8601 date. Per-provider override; falls back to UNTYPE_STUDIO_TRANSCRIBE_KEY_EXPIRES_AT when unset."),
            None,
        )));
        pane
    }
}
