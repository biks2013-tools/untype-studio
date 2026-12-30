//! Port of `Sources/UntypeStudioKit/Audio/EchoFilterSettings+Defaults.swift`.
//!
//! The echo filter's strength, suppression and adaptation live in the
//! shared ~/.tool-agents/untype-studio/.env (`UNTYPE_STUDIO_ECHO_*`), so they
//! show in both apps' Settings windows. The echo delay override is per
//! recording, in `<stem>.studio.json`. Unset keys mean
//! `EchoFilterSettings.standard` (full strength, high suppression, fast).

use std::collections::HashMap;

use ntakker_core::SharedSettings;
use ntakker_core::config::shared_settings::keys;
use ntakker_core::foundation::parse_double;

use crate::audio::echo_processor::{Adaptation, EchoFilterSettings, Suppression};

impl EchoFilterSettings {
    /// The settings in `values` (the shared file's contents).
    pub fn from(values: &HashMap<String, String>) -> EchoFilterSettings {
        let std = EchoFilterSettings::STANDARD;
        EchoFilterSettings::new(
            values.get(keys::STUDIO_ECHO_STRENGTH).and_then(|v| parse_double(v)).unwrap_or(std.strength),
            values
                .get(keys::STUDIO_ECHO_SUPPRESSION)
                .and_then(|v| Suppression::from_raw_value(v))
                .unwrap_or(std.suppression),
            values.get(keys::STUDIO_ECHO_ADAPTATION).and_then(|v| Adaptation::from_raw_value(v)).unwrap_or(std.adaptation),
        )
    }

    /// The settings in the shared file now.
    pub fn load() -> EchoFilterSettings {
        // `(try? SharedSettings.readAll()) ?? [:]`, as in Swift.
        Self::from(&SharedSettings::read_all().unwrap_or_default())
    }

    /// The shared-file values for these settings.
    pub fn file_values(&self) -> HashMap<String, String> {
        HashMap::from([
            // String(format: "%.2f", strength)
            (keys::STUDIO_ECHO_STRENGTH.to_string(), format!("{:.2}", self.strength)),
            (keys::STUDIO_ECHO_SUPPRESSION.to_string(), self.suppression.raw_value().to_string()),
            (keys::STUDIO_ECHO_ADAPTATION.to_string(), self.adaptation.raw_value().to_string()),
        ])
    }
}
