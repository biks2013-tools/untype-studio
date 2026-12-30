//! Port of `Sources/NtakkerSettingsUI/Panes/ElevenLabsSettingsView.swift` —
//! settings panel for the ElevenLabs Scribe v2 batch (REST) provider —
//! plan-007 Phase B.

use crate::panes::scroll_pane::{PaneItem, ScrollPane};
use crate::provider_key_field::ProviderKeyField;
use crate::settings_file::SettingsFile;
use crate::settings_row_helpers::{PickerOption, SettingsIntRow, SettingsPickerRow, SettingsTextRow, SettingsToggleRow};

pub struct ElevenLabsSettingsView;

impl ElevenLabsSettingsView {
    pub fn pane(file: &SettingsFile) -> ScrollPane {
        let mut pane = ScrollPane::new(file);
        pane.push(PaneItem::Title("ElevenLabs Scribe v2".into()));
        pane.push(PaneItem::HelperText(
            "Used when the popover picker is set to 'ElevenLabs Scribe v2 (cloud)'. Free / Starter plans cap concurrent STT requests at 8 — see configuration-guide.md §LT-EL for the per-tier table.".into(),
        ));

        pane.push(PaneItem::SectionHeader("API key".into()));
        pane.push(PaneItem::KeyField(ProviderKeyField::new(
            file,
            "elevenlabs",
            "ELEVENLABS_API_KEY",
            "ElevenLabs API key",
            Some("https://elevenlabs.io/app/settings/api-keys"),
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Model & language".into()));
        pane.push(PaneItem::PickerRow(SettingsPickerRow::new(
            file,
            "Model",
            "ELEVENLABS_MODEL_ID",
            vec![
                PickerOption::new("scribe_v2", "scribe_v2 (recommended)"),
                PickerOption::new("scribe_v1", "scribe_v1 (older accounts)"),
            ],
            Some("Use scribe_v2 for all new integrations."),
            "scribe_v2",
        )));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Language code",
            "ELEVENLABS_LANGUAGE_CODE",
            "(auto-detect)",
            Some("ISO-639-1 (en, el) or ISO-639-3 (eng, ell). Empty = auto-detect. Setting a value here ALWAYS wins over the popover language picker."),
            None,
        )));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Keyterms",
            "ELEVENLABS_KEYTERMS",
            "Marinos, Athens, Kubernetes",
            Some("Comma-separated bias terms (≤50 entries, ≤20 chars each). Use to nudge Scribe toward your target vocabulary — names, jargon, brand words. Mitigates the model drifting into Italian / French phonetic confusion when transcribing bilingual Greek+English audio. ElevenLabs has no hard language allow-list, so this is the closest available control."),
            None,
        )));
        pane.push(PaneItem::HelperText("ElevenLabs has no multi-language allow-list. Pick 1 language → it's sent as a soft hint. Pick 2 or 3 in the popover → the hint is omitted and Scribe v2 auto-detects code-switching across languages it knows.".into()));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Diarisation & audio events".into()));
        pane.push(PaneItem::ToggleRow(SettingsToggleRow::new(
            file,
            "Diarize",
            "ELEVENLABS_DIARIZE",
            Some("ON by default 2026-05-01 — produces a [Speaker N] turn-tagged transcript instead of one wall of text. Set OFF only if your deployment doesn't support diarization."),
            true,
        )));
        pane.push(PaneItem::IntRow(SettingsIntRow::new(
            file,
            "Number of speakers",
            "ELEVENLABS_NUM_SPEAKERS",
            1..=32,
            Some("Optional 1..32 hint when speaker count is known. Empty = model default."),
            None,
        )));
        pane.push(PaneItem::ToggleRow(SettingsToggleRow::new(
            file,
            "Tag audio events",
            "ELEVENLABS_TAG_AUDIO_EVENTS",
            Some("When ON, non-speech events appear inline as (laughter), (music), (footsteps), etc."),
            true,
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Advanced".into()));
        pane.push(PaneItem::PickerRow(SettingsPickerRow::new(
            file,
            "File format",
            "ELEVENLABS_FILE_FORMAT",
            vec![
                PickerOption::new("pcm_s16le_16", "pcm_s16le_16 (low-latency fast-path, default)"),
                PickerOption::new("other", "other (any other supported format)"),
            ],
            Some("pcm_s16le_16 enables ElevenLabs' lower-latency processing path. Default matches AudioWAVEncoder output exactly."),
            "pcm_s16le_16",
        )));
        pane.push(PaneItem::PickerRow(SettingsPickerRow::new(
            file,
            "Entity detection",
            "ELEVENLABS_ENTITY_DETECTION",
            vec![
                PickerOption::new("", "Off (no surcharge)"),
                PickerOption::new("pii", "PII (+30%)"),
                PickerOption::new("phi", "PHI (+30%)"),
                PickerOption::new("pci", "PCI (+30%)"),
                PickerOption::new("all", "All categories (+30%)"),
            ],
            Some("Enabling entity detection adds +30% to ElevenLabs' per-hour pricing. OFF by default to avoid surprise costs."),
            "",
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Key expiry (optional)".into()));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Expires at",
            "ELEVENLABS_API_KEY_EXPIRES_AT",
            "2026-12-31",
            Some("ISO-8601 date. Per-provider override; falls back to UNTYPE_STUDIO_TRANSCRIBE_KEY_EXPIRES_AT when unset."),
            None,
        )));
        pane
    }
}
