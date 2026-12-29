//! Port of `Sources/NtakkerSettingsUI/Panes/AzureRealtimeSettingsView.swift` —
//! settings panel for the Azure OpenAI Realtime (WebSocket) provider —
//! plan-007 Phase A2.

use ntakker_core::foundation;

use crate::panes::scroll_pane::{PaneItem, ScrollPane};
use crate::settings_file::SettingsFile;
use crate::settings_row_helpers::{PickerOption, SettingsFloatRow, SettingsIntRow, SettingsPickerRow, SettingsToggleRow};

pub struct AzureRealtimeSettingsView;

impl AzureRealtimeSettingsView {
    pub fn pane(file: &SettingsFile) -> ScrollPane {
        let mut pane = ScrollPane::new(file);
        pane.push(PaneItem::Title("Azure OpenAI — realtime".into()));
        pane.push(PaneItem::HelperText(
            "Used when the popover picker is set to 'Azure OpenAI Realtime (cloud, streaming)'. Sessions cap at 60 minutes; the provider transparently reconnects at 58 min with a 5 s audio replay so longer recordings continue uninterrupted. Close codes 1006 / 1001 / 1011 trigger the same reconnect-with-replay path with up to 3 attempts.".into(),
        ));

        pane.push(PaneItem::SectionHeader("Authentication & resource".into()));
        pane.push(PaneItem::HelperText("These four values are shared with the Azure batch provider — change them once and both surfaces use the new values. Edit them under 'Azure OpenAI — batch'.".into()));
        pane.push(Self::key_value_row(file, "API key", "AZURE_OPENAI_API_KEY", true, None));
        pane.push(Self::key_value_row(file, "Endpoint", "AZURE_OPENAI_ENDPOINT", false, None));
        pane.push(Self::key_value_row(file, "Deployment", "AZURE_OPENAI_DEPLOYMENT", false, None));
        pane.push(Self::key_value_row(file, "API version", "AZURE_OPENAI_API_VERSION", false, Some("2025-04-01-preview (default)")));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Voice activity detection".into()));
        pane.push(PaneItem::FloatRow(SettingsFloatRow::new(
            file,
            "VAD threshold",
            "AZURE_OPENAI_REALTIME_VAD_THRESHOLD",
            0.0..=1.0,
            Some("0.0..1.0 (default 0.5). Raise (e.g. 0.7) when recording desktop audio with background noise; lower (0.3) for quiet environments."),
            Some(0.5),
        )));
        pane.push(PaneItem::IntRow(SettingsIntRow::new(
            file,
            "Prefix padding (ms)",
            "AZURE_OPENAI_REALTIME_VAD_PREFIX_PADDING_MS",
            0..=5_000,
            Some("Audio retained before detected speech start (default 300 ms). Avoids clipping sentence beginnings."),
            Some(300),
        )));
        pane.push(PaneItem::IntRow(SettingsIntRow::new(
            file,
            "Silence duration (ms)",
            "AZURE_OPENAI_REALTIME_VAD_SILENCE_MS",
            0..=5_000,
            Some("Silence window to mark end of turn (default 200 ms). Raise to ~500 ms for slower speakers."),
            Some(200),
        )));

        pane.push(PaneItem::Divider);

        pane.push(PaneItem::SectionHeader("Noise reduction & extras".into()));
        pane.push(PaneItem::PickerRow(SettingsPickerRow::new(
            file,
            "Noise reduction",
            "AZURE_OPENAI_REALTIME_NOISE_REDUCTION",
            vec![
                PickerOption::new("near_field", "Near field (default — headset / built-in mic)"),
                PickerOption::new("far_field", "Far field — laptop mic at distance"),
                PickerOption::new("none", "None — omit the field"),
            ],
            Some("Profile applied by Azure before transcription."),
            "near_field",
        )));
        pane.push(PaneItem::ToggleRow(SettingsToggleRow::new(
            file,
            "Include logprobs",
            "AZURE_OPENAI_REALTIME_INCLUDE_LOGPROBS",
            Some("Diagnostic-only — adds per-token logprobs on delta / completed events. The provider does not currently surface them to the sidecar."),
            false,
        )));
        pane.push(PaneItem::ToggleRow(SettingsToggleRow::new(
            file,
            "Append &deployment= to URL",
            "AZURE_OPENAI_REALTIME_DEPLOYMENT_IN_URL",
            Some("ON by default — most Azure tenants reject the parameter-less URL with an immediate WebSocket close (close=1000, 'Socket is not connected'). Flip OFF only if your tenant requires the deployment-less form (rare, matches the early TechCommunity sample)."),
            true,
        )));
        pane
    }

    /// Read-only mirror row for values owned by the batch panel.
    fn key_value_row(file: &SettingsFile, label: &str, env_var_name: &str, redact: bool, fallback: Option<&str>) -> PaneItem {
        PaneItem::KeyValueRow {
            label: label.to_string(),
            value: Self::display_value(file, env_var_name, redact, fallback),
        }
    }

    /// `displayValue(for:redact:fallback:)`.
    pub fn display_value(file: &SettingsFile, env_var_name: &str, redact: bool, fallback: Option<&str>) -> String {
        // Prefer the `.env`-stored value over the process environment so this
        // panel mirrors the Settings → Azure OpenAI batch panel
        // exactly (single source of truth for the four shared fields).
        let env_file_value = file.read(env_var_name).filter(|v| !v.is_empty());
        let process_value = foundation::process_environment().get(env_var_name).filter(|v| !v.is_empty()).cloned();
        let Some(raw) = env_file_value.or(process_value) else {
            return fallback.unwrap_or("(not set)").to_string();
        };
        if redact {
            let characters = foundation::characters(&raw);
            let count = characters.len();
            if count < 10 {
                return format!("(set, {count} chars)");
            }
            return format!("{}…{} ({count} chars)", characters[..6].concat(), characters[count - 4..].concat());
        }
        raw
    }
}
