//! Every setting of the settings file, as data: its name, what it may hold
//! and the pane that shows it. The command line lists and checks settings
//! with it. The provider panes are read from their own rows, so a setting
//! added to one of them is here too.

use std::ops::RangeInclusive;

use ntakker_core::config::shared_settings::keys;
use ntakker_core::foundation;

use crate::panes::asking_settings_view::AskingSettingsView;
use crate::panes::azure_batch_settings_view::AzureBatchSettingsView;
use crate::panes::azure_realtime_settings_view::AzureRealtimeSettingsView;
use crate::panes::eleven_labs_settings_view::ElevenLabsSettingsView;
use crate::panes::gemini_settings_view::GeminiSettingsView;
use crate::panes::scroll_pane::{PaneItem, ScrollPane};
use crate::panes::shared_core_panes::{Choice, RecordingSettings, StudioSettings, TranscriptionSettings};
use crate::panes::soniox_settings_view::SonioxSettingsView;
use crate::settings_file::SettingsFile;
use crate::settings_row_helpers::float_description;

#[derive(Debug, Clone, PartialEq)]
pub enum SettingKind {
    Text,
    /// An API key: its value is never shown.
    Secret,
    /// An existing folder.
    Folder,
    /// Values separated by commas.
    List,
    Bool,
    Choice(Vec<Choice>),
    Int(RangeInclusive<i64>),
    Float(RangeInclusive<f64>),
}

impl SettingKind {
    pub fn name(&self) -> &'static str {
        match self {
            SettingKind::Text => "text",
            SettingKind::Secret => "secret",
            SettingKind::Folder => "folder",
            SettingKind::List => "list",
            SettingKind::Bool => "bool",
            SettingKind::Choice(_) => "choice",
            SettingKind::Int(_) => "integer",
            SettingKind::Float(_) => "number",
        }
    }

    /// `text` as the Settings window would store it, or what is expected.
    pub fn normalized(&self, text: &str) -> Result<String, String> {
        let text = foundation::trimming_whitespaces_and_newlines(text);
        if text.is_empty() {
            return Err("a value (unset removes a setting)".to_string());
        }
        if text.contains(['\n', '\r']) {
            return Err("one line".to_string());
        }
        match self {
            SettingKind::Text | SettingKind::Secret => Ok(text.to_string()),
            SettingKind::List => match TranscriptionSettings::normalized(text) {
                list if list.is_empty() => Err("values separated by commas".to_string()),
                list => Ok(list),
            },
            SettingKind::Folder => {
                let path = match text.strip_prefix('~') {
                    Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                        foundation::home_directory_for_current_user().join(rest.trim_start_matches('/'))
                    }
                    _ => text.into(),
                };
                if path.is_absolute() && path.is_dir() {
                    Ok(foundation::path_string(&path))
                } else {
                    Err("the full path of a folder that exists".to_string())
                }
            }
            SettingKind::Bool => match text.to_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => Ok("true".to_string()),
                "0" | "false" | "no" | "off" => Ok("false".to_string()),
                _ => Err("true or false".to_string()),
            },
            SettingKind::Choice(choices) => {
                if choices.iter().any(|c| c.tag == text) {
                    Ok(text.to_string())
                } else {
                    Err(format!("one of {}", choices.iter().map(|c| c.tag.as_str()).collect::<Vec<_>>().join(", ")))
                }
            }
            SettingKind::Int(range) => match text.parse::<i64>() {
                Ok(n) if range.contains(&n) => Ok(n.to_string()),
                _ => Err(format!("a whole number from {} to {}", range.start(), range.end())),
            },
            SettingKind::Float(range) => match text.parse::<f32>() {
                Ok(x) if range.contains(&f64::from(x)) => Ok(float_description(x)),
                _ => Err(format!("a number from {} to {}", range.start(), range.end())),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingInfo {
    pub name: String,
    /// The id of the pane that shows it; the first one, when several do.
    pub pane: &'static str,
    pub label: String,
    pub help: Option<String>,
    pub kind: SettingKind,
    /// What the application does when it is not set, where that is a value.
    pub default: Option<String>,
}

impl SettingInfo {
    fn new(name: &str, pane: &'static str, label: &str, help: Option<&str>, kind: SettingKind, default: Option<&str>) -> Self {
        SettingInfo {
            name: name.to_string(),
            pane,
            label: label.to_string(),
            help: help.map(str::to_string),
            kind,
            default: default.filter(|d| !d.is_empty()).map(str::to_string),
        }
    }

    fn of_row(item: &PaneItem, pane: &'static str) -> Option<Self> {
        Some(match item {
            PaneItem::TextRow(row) => Self::new(
                &row.env_var_name,
                pane,
                &row.label,
                row.help_text.as_deref(),
                SettingKind::Text,
                row.default_value.as_deref(),
            ),
            PaneItem::ToggleRow(row) => Self::new(
                &row.env_var_name,
                pane,
                &row.label,
                row.help_text.as_deref(),
                SettingKind::Bool,
                Some(if row.default_value { "true" } else { "false" }),
            ),
            PaneItem::PickerRow(row) => {
                // The empty choice is "not set".
                let choices = row.options.iter().filter(|o| !o.id.is_empty());
                Self::new(
                    &row.env_var_name,
                    pane,
                    &row.label,
                    row.help_text.as_deref(),
                    SettingKind::Choice(choices.map(|o| Choice::new(o.id.clone(), o.display_name.clone())).collect()),
                    Some(&row.default_value),
                )
            }
            PaneItem::IntRow(row) => Self::new(
                &row.env_var_name,
                pane,
                &row.label,
                row.help_text.as_deref(),
                SettingKind::Int(row.range.clone()),
                row.default_value.map(|n| n.to_string()).as_deref(),
            ),
            PaneItem::FloatRow(row) => Self::new(
                &row.env_var_name,
                pane,
                &row.label,
                row.help_text.as_deref(),
                SettingKind::Float(f64::from(*row.range.start())..=f64::from(*row.range.end())),
                row.default_value.map(|n| n.to_string()).as_deref(),
            ),
            PaneItem::KeyField(field) => Self::new(
                &field.env_var_name,
                pane,
                &field.display_label,
                field.help_url.as_deref(),
                SettingKind::Secret,
                None,
            ),
            _ => return None,
        })
    }
}

/// The settings, in the order of the Settings window, each name once.
/// Nothing is read or written.
pub fn settings(file: &SettingsFile) -> Vec<SettingInfo> {
    let choice = |choices: Vec<Choice>| SettingKind::Choice(choices.into_iter().filter(|c| !c.tag.is_empty()).collect());
    let mut all = vec![
        SettingInfo::new(
            RecordingSettings::FOLDER.key,
            "recording",
            RecordingSettings::FOLDER_HEADER,
            Some(RecordingSettings::FOLDER_NOTE),
            SettingKind::Folder,
            None,
        ),
        SettingInfo::new(
            RecordingSettings::FORMAT.key,
            "recording",
            RecordingSettings::FORMAT_LABEL,
            None,
            choice(RecordingSettings::format_choices()),
            Some(RecordingSettings::FORMAT.default_value),
        ),
        SettingInfo::new(
            RecordingSettings::LAYOUT.key,
            "recording",
            RecordingSettings::LAYOUT_LABEL,
            Some(RecordingSettings::LAYOUT_NOTE),
            choice(RecordingSettings::layout_choices()),
            Some(RecordingSettings::LAYOUT.default_value),
        ),
        SettingInfo::new(
            RecordingSettings::MIC.key,
            "recording",
            RecordingSettings::DEVICE_LABEL,
            Some("The UID of the microphone; unset is the system's default."),
            SettingKind::Text,
            None,
        ),
        SettingInfo::new(
            RecordingSettings::MIC_AEC.key,
            "recording",
            RecordingSettings::AEC_LABEL,
            Some(RecordingSettings::AEC_NOTE),
            SettingKind::Bool,
            Some("false"),
        ),
        SettingInfo::new(
            TranscriptionSettings::PROVIDER.key,
            "transcription",
            "Live transcription provider",
            None,
            choice(TranscriptionSettings::provider_choices("")),
            Some(TranscriptionSettings::PROVIDER.default_value),
        ),
        SettingInfo::new(
            TranscriptionSettings::SOURCE.key,
            "transcription",
            TranscriptionSettings::SOURCE_LABEL,
            None,
            choice(TranscriptionSettings::source_choices()),
            Some(TranscriptionSettings::SOURCE.default_value),
        ),
        SettingInfo::new(
            TranscriptionSettings::FORMAT.key,
            "transcription",
            TranscriptionSettings::FORMAT_LABEL,
            None,
            choice(TranscriptionSettings::format_choices()),
            Some(TranscriptionSettings::FORMAT.default_value),
        ),
        SettingInfo::new(
            TranscriptionSettings::LANGUAGES.key,
            "transcription",
            TranscriptionSettings::LANGUAGES_LABEL,
            Some(TranscriptionSettings::NOTE),
            SettingKind::List,
            None,
        ),
        SettingInfo::new(
            ASK_PROVIDER,
            "asking",
            "LLM provider",
            Some("Who answers questions and writes minutes. Required for both."),
            choice(AskingSettingsView::provider_options().iter().map(|(id, name)| Choice::new(*id, *name)).collect()),
            None,
        ),
    ];
    let mut add = |pane: ScrollPane, id: &'static str| {
        for entry in pane.entries() {
            if let Some(info) = SettingInfo::of_row(&entry.item, id) {
                match all.iter_mut().find(|known| known.name == info.name) {
                    // One name for several providers, each with its own default.
                    Some(known) if known.default != info.default => {
                        known.default = None;
                        known.help = match (known.help.take(), info.help) {
                            (Some(a), Some(b)) => Some(format!("{}: {a} {id}: {b}", known.pane)),
                            (a, b) => a.or(b),
                        };
                    }
                    Some(_) => {}
                    None => all.push(info),
                }
            }
        }
    };
    add(GeminiSettingsView::pane(file), "gemini");
    add(SonioxSettingsView::pane(file), "soniox");
    add(AzureBatchSettingsView::pane(file), "azure");
    add(AzureRealtimeSettingsView::pane(file), "azureRealtime");
    add(ElevenLabsSettingsView::pane(file), "elevenlabs");
    for (id, _) in AskingSettingsView::provider_options() {
        if let Some(provider) = ntakker_asking::AskProvider::from_env_value(id) {
            add(AskingSettingsView::rows_with(file, provider), "asking");
        }
    }
    add(StudioSettings::calendar_rows(file), "studio");
    let echo = [
        (StudioSettings::STRENGTH, StudioSettings::STRENGTH_LABEL, SettingKind::Float(0.0..=1.0)),
        (StudioSettings::SUPPRESSION, StudioSettings::SUPPRESSION_LABEL, choice(StudioSettings::suppression_choices())),
        (StudioSettings::ADAPTATION, StudioSettings::ADAPTATION_LABEL, choice(StudioSettings::adaptation_choices())),
    ];
    for (setting, label, kind) in echo {
        all.push(SettingInfo::new(
            setting.key,
            "studio",
            &format!("Echo filter: {}", label.to_lowercase()),
            Some(StudioSettings::ECHO_NOTE),
            kind,
            Some(setting.default_value),
        ));
    }
    if let Some(words) = all.iter_mut().find(|s| s.name == keys::CALENDAR_IGNORED_WORDS) {
        words.kind = SettingKind::List;
    }
    all
}

const ASK_PROVIDER: &str = "UNTYPE_STUDIO_ASK_PROVIDER";

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<SettingInfo> {
        settings(&SettingsFile::in_home("/nonexistent-untype-studio"))
    }

    fn kind(name: &str) -> SettingKind {
        all().into_iter().find(|s| s.name == name).unwrap_or_else(|| panic!("{name} is not in the catalogue")).kind
    }

    #[test]
    fn every_setting_the_panes_name_is_there_once() {
        let all = all();
        let mut names: Vec<&str> = all.iter().map(|s| s.name.as_str()).collect();
        for key in RecordingSettings::FOOTNOTE_KEYS
            .iter()
            .chain(&TranscriptionSettings::FOOTNOTE_KEYS)
            .chain(&StudioSettings::FOOTNOTE_KEYS)
        {
            assert!(names.contains(key), "{key}");
        }
        for key in ["GOOGLE_API_KEY", "LITELLM_PROXY_URL", "UNTYPE_STUDIO_ASK_MODEL", "ELEVENLABS_DIARIZE"] {
            assert!(names.contains(&key), "{key}");
        }
        // The panes' sources name no setting that is missing here.
        let sources = [
            include_str!("panes/asking_settings_view.rs"),
            include_str!("panes/azure_batch_settings_view.rs"),
            include_str!("panes/azure_realtime_settings_view.rs"),
            include_str!("panes/eleven_labs_settings_view.rs"),
            include_str!("panes/gemini_settings_view.rs"),
            include_str!("panes/soniox_settings_view.rs"),
        ];
        for word in sources.iter().flat_map(|s| s.split('"')) {
            let is_name = word.len() > 5
                && word.contains('_')
                && word.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
            assert!(!is_name || names.contains(&word), "{word}");
        }
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn keys_are_secret_and_defaults_are_allowed_values() {
        for setting in all() {
            if setting.name.ends_with("_KEY") {
                assert_eq!(setting.kind, SettingKind::Secret, "{}", setting.name);
            }
            if let Some(default) = &setting.default {
                assert!(setting.kind.normalized(default).is_ok(), "{} = {default}", setting.name);
            }
        }
        assert_eq!(
            all().iter().find(|s| s.name == "UNTYPE_STUDIO_TRANSCRIBE_MODEL").unwrap().default,
            None,
            "its default depends on the provider"
        );
    }

    /// What a row writes for `typed`, `None` when it refuses it.
    fn written_by_the_row(name: &str, typed: &str) -> Option<String> {
        let home = tempfile::tempdir().unwrap();
        let file = SettingsFile::in_home(home.path());
        file.ensure().unwrap();
        for mut pane in [AzureRealtimeSettingsView::pane(&file), ElevenLabsSettingsView::pane(&file)] {
            let found = pane.entries().iter().find(|e| SettingInfo::of_row(&e.item, "").is_some_and(|s| s.name == name));
            let Some((id, item)) = found.map(|e| (e.id, e.item.clone())) else { continue };
            match item {
                PaneItem::ToggleRow(_) => {
                    // A toggle writes when it is flipped.
                    pane.toggle(id, typed != "true");
                    pane.toggle(id, typed == "true");
                }
                PaneItem::PickerRow(row) => {
                    if let Some(index) = row.options.iter().position(|o| o.id == typed) {
                        pane.select(id, index);
                    }
                }
                _ => {
                    pane.text_changed(id, typed);
                    pane.submit(id);
                }
            }
        }
        file.read(name)
    }

    #[test]
    fn a_value_is_stored_as_the_settings_window_stores_it() {
        for (name, typed) in [
            ("AZURE_OPENAI_REALTIME_VAD_THRESHOLD", "0.123"),
            ("AZURE_OPENAI_REALTIME_VAD_THRESHOLD", " 1 "),
            ("AZURE_OPENAI_REALTIME_VAD_THRESHOLD", "1.5"),
            ("AZURE_OPENAI_REALTIME_VAD_THRESHOLD", "x"),
            ("AZURE_OPENAI_REALTIME_VAD_SILENCE_MS", "500"),
            ("AZURE_OPENAI_REALTIME_VAD_SILENCE_MS", "5001"),
            ("AZURE_OPENAI_REALTIME_VAD_SILENCE_MS", "1.5"),
            ("AZURE_OPENAI_REALTIME_NOISE_REDUCTION", "far_field"),
            ("AZURE_OPENAI_REALTIME_NOISE_REDUCTION", "other"),
            ("ELEVENLABS_DIARIZE", "true"),
            ("ELEVENLABS_DIARIZE", "false"),
            ("ELEVENLABS_KEYTERMS", "  Athens, #1  "),
        ] {
            assert_eq!(kind(name).normalized(typed).ok(), written_by_the_row(name, typed), "{name} = {typed}");
        }
    }

    #[test]
    fn values_are_checked() {
        let provider = kind(keys::TRANSCRIBE);
        assert_eq!(provider.normalized(" soniox ").as_deref(), Ok("soniox"));
        // The application's own models are not for live transcription.
        assert!(provider.normalized("cohere").is_err());
        assert!(provider.normalized("whisper").is_err());
        assert_eq!(kind(keys::MIC_AEC).normalized("On").as_deref(), Ok("true"));
        assert!(kind(keys::MIC_AEC).normalized("maybe").is_err());
        assert_eq!(kind(keys::STUDIO_ECHO_STRENGTH).normalized("0.5").as_deref(), Ok("0.5"));
        assert!(kind(keys::STUDIO_ECHO_STRENGTH).normalized("1.5").is_err());
        assert!(kind(keys::STUDIO_ECHO_STRENGTH).normalized("nan").is_err());
        assert!(kind("UNTYPE_STUDIO_ASK_CONTEXT_MINUTES").normalized("31").is_err());
        assert_eq!(kind(keys::TRANSCRIBE_LANGUAGE).normalized("el-GR , en-US,").as_deref(), Ok("el-GR,en-US"));
        assert!(kind(keys::RECORDINGS_DIR).normalized("/nonexistent-untype-studio").is_err());
        assert!(kind(keys::RECORDINGS_DIR).normalized("relative").is_err());
        assert!(kind(keys::CALENDAR_COMMAND).normalized("a\nB=c").is_err(), "a second line would be another setting");
        assert!(SettingKind::Text.normalized("  ").is_err());
    }
}
