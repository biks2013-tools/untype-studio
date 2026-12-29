//! Port of `Sources/NtakkerSettingsUI/Panes/WhisperKitSettingsView.swift` —
//! settings panel for the on-device WhisperKit provider (added 2026-05-02).
//!
//! All five rows persist to `~/.tool-agents/ntakker/.env`
//! (`EnvFileStore`, mode 0600) using the existing
//! `Settings*Row` helpers — same auto-save + status-badge UX as every
//! cloud-provider section. The four-tier env resolution chain
//! (shell env → ~/.tool-agents/ntakker/.env → local .env → CLI flags)
//! means a value the user picks here is picked up by the next
//! `RecordingSession` start without any app restart.
//!
//! Each row binds to the matching `NTAKKER_WHISPERKIT_*` env-var key
//! declared on `ConfigResolver.Keys`. The resolver validates them
//! eagerly and surfaces typos / out-of-range values as
//! `NtakkerError.invalidConfigValue(...)` at config-load time (CLAUDE.md
//! no-fallback rule). Absent values pass `nil` to the provider, which
//! applies its own pinned defaults at construction time.

use crate::panes::scroll_pane::{PaneItem, ScrollPane};
use crate::settings_file::SettingsFile;
use crate::settings_row_helpers::{PickerOption, SettingsFloatRow, SettingsPickerRow, SettingsTextRow, SettingsToggleRow};

pub struct WhisperKitSettingsView;

impl WhisperKitSettingsView {
    /// Curated WhisperKit model variants. Each id matches the
    /// HuggingFace model-name convention WhisperKit's loader expects.
    /// The `displayName` is the abbreviated label users actually pick.
    /// Sizes are approximate as published by Argmax.
    pub fn model_options() -> Vec<PickerOption> {
        vec![
            PickerOption::new("openai_whisper-tiny", "tiny (~75 MB, fastest, lowest quality)"),
            PickerOption::new("openai_whisper-base", "base (~140 MB)"),
            PickerOption::new("openai_whisper-small", "small (~460 MB)"),
            PickerOption::new("openai_whisper-medium", "medium (~1.5 GB)"),
            PickerOption::new("openai_whisper-large-v3-v20240930_626MB", "large-v3 (~620 MB, default — best quality)"),
            PickerOption::new("distil-whisper_distil-large-v3", "distil-large-v3 (~1 GB, faster than large-v3)"),
        ]
    }

    pub fn task_options() -> Vec<PickerOption> {
        vec![
            PickerOption::new("transcribe", "transcribe (text in source language)"),
            PickerOption::new("translate", "translate (translate to English)"),
        ]
    }

    pub fn pane(file: &SettingsFile) -> ScrollPane {
        let mut pane = ScrollPane::new(file);
        pane.push(PaneItem::Title("WhisperKit (on-device)".into()));
        pane.push(PaneItem::Callout("On-device transcription via Argmax WhisperKit (OpenAI Whisper, multilingual). The first run downloads the chosen model to ~/Documents/huggingface/ and caches it. No API key required; no audio leaves the device.".into()));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Model".into()));
        pane.push(PaneItem::PickerRow(SettingsPickerRow::new(
            file,
            "Variant",
            "NTAKKER_WHISPERKIT_MODEL",
            Self::model_options(),
            Some("Smaller variants are faster and use less RAM but produce lower-quality transcripts. Larger variants are slower / heavier but more accurate. Multilingual coverage is comparable across all variants. Takes precedence over the shared NTAKKER_TRANSCRIBE_MODEL for the WhisperKit provider only."),
            "openai_whisper-large-v3-v20240930_626MB",
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Language".into()));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Language code",
            "NTAKKER_WHISPERKIT_LANGUAGE",
            "auto-detect",
            Some("Bare ISO-639-1 (e.g. 'en', 'el', 'tr', 'de'). NOT a BCP-47 tag (Whisper's tokenizer uses the bare 2-letter form). Leave empty to let Whisper auto-detect per chunk."),
            None,
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Decoding task".into()));
        pane.push(PaneItem::PickerRow(SettingsPickerRow::new(
            file,
            "Task",
            "NTAKKER_WHISPERKIT_TASK",
            Self::task_options(),
            Some("'transcribe' returns text in the source language; 'translate' converts the audio to English text regardless of source language."),
            "transcribe",
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Decoding tunables".into()));
        pane.push(PaneItem::FloatRow(SettingsFloatRow::new(
            file,
            "Temperature",
            "NTAKKER_WHISPERKIT_TEMPERATURE",
            0.0..=1.0,
            Some("0 (default) = deterministic / verbatim. Higher values diversify decoding. Only useful when the model produces repeated or degenerate text on a tricky chunk."),
            Some(0.0),
        )));
        pane.push(PaneItem::ToggleRow(SettingsToggleRow::new(
            file,
            "Word timestamps",
            "NTAKKER_WHISPERKIT_WORD_TIMESTAMPS",
            Some("Request per-word timestamps. Adds ~10-20% extra compute per chunk. Required for accurate SRT / VTT sidecars."),
            false,
        )));
        pane
    }
}
