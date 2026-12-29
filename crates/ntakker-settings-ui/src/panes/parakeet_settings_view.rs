//! Port of `Sources/NtakkerSettingsUI/Panes/ParakeetSettingsView.swift` —
//! settings panel for the on-device Parakeet provider (plan-012 Phase B4).
//!
//! Mirrors WhisperKitSettingsView's pattern: rows persist into
//! `~/.tool-agents/ntakker/.env` (`EnvFileStore`, mode 0600) using
//! the project's `Settings*Row` helpers, so values land in the
//! four-tier resolution chain alongside CLI / shell-env settings.
//!
//! FluidAudio v0.8.x exposes the model via the `AsrModelVersion` enum,
//! not a free-form string, so the model row is informational/free-form
//! for forward-compat — the provider clamps to v3 internally regardless.

use crate::panes::scroll_pane::{PaneItem, ScrollPane};
use crate::settings_file::SettingsFile;
use crate::settings_row_helpers::SettingsTextRow;

pub struct ParakeetSettingsView;

impl ParakeetSettingsView {
    pub fn pane(file: &SettingsFile) -> ScrollPane {
        let mut pane = ScrollPane::new(file);
        pane.push(PaneItem::Title("Parakeet (on-device, multilingual)".into()));
        pane.push(PaneItem::Callout("On-device transcription via FluidAudio's port of NVIDIA Parakeet TDT V3. Multilingual — supports ~25 European languages including Greek. The first run downloads the model (~600 MB) to Application Support and caches it. No API key required; no audio leaves the device.".into()));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Model".into()));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Model id",
            "NTAKKER_PARAKEET_MODEL",
            "parakeet-tdt-0.6b-v3",
            Some("FluidAudio v0.8.x ships the multilingual TDT V3 model. The id is informational — leaving this empty selects the v3 multilingual model. Takes precedence over the shared NTAKKER_TRANSCRIBE_MODEL for the Parakeet provider only."),
            Some("parakeet-tdt-0.6b-v3"),
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Language".into()));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Language hint",
            "NTAKKER_PARAKEET_LANGUAGE",
            "auto-detect",
            Some("Bare ISO-639-1 (e.g. 'en', 'el', 'tr', 'de'). Informational only — the multilingual TDT V3 model auto-detects per chunk. Kept for parity with WhisperKit and for forward-compat with future FluidAudio versions that surface a per-call language API."),
            None,
        )));
        pane
    }
}
