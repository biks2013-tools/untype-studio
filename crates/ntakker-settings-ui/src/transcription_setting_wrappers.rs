//! Port of `Sources/NtakkerSettingsUI/TranscriptionSettingWrappers.swift` — plan-025.
//!
//! ntakker's popover keeps "transcription on/off", "which provider" and
//! three language slots; the shared file has one `UNTYPE_STUDIO_TRANSCRIBE`
//! (provider id, or `none` = off) and one comma-separated
//! `UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE`, the names the CLI reads. These wrappers
//! present the file in the popover's shape. Unset `UNTYPE_STUDIO_TRANSCRIBE`
//! means Apple on-device, as in the CLI.
//!
//! The Swift property wrappers read `SharedSettingsStore.shared` and
//! `UserDefaults.standard`; here both are arguments.

use ntakker_core::config::shared_settings::keys;
use ntakker_core::foundation;
use ntakker_core::{RawRepresentable, TranscriptionProviderId};

use crate::shared_settings_store::SharedSettingsStore;
use crate::user_defaults::UserDefaults;

pub struct TranscriptionChoice;

impl TranscriptionChoice {
    pub fn default_provider() -> &'static str {
        TranscriptionProviderId::Apple.raw_value()
    }

    /// The provider to restore when transcription is switched back on
    /// (UI memory, not a setting: kept in the app's preferences).
    pub const LAST_PROVIDER_KEY: &'static str = "com.ntakker-cli.ui.lastTranscribeProvider";

    pub fn raw(store: &SharedSettingsStore) -> String {
        store.string(keys::TRANSCRIBE).unwrap_or_else(|| Self::default_provider().to_string())
    }

    pub fn enabled(store: &SharedSettingsStore) -> bool {
        Self::raw(store).to_lowercase() != "none"
    }

    pub fn provider(store: &SharedSettingsStore, defaults: &UserDefaults) -> String {
        if Self::enabled(store) {
            Self::raw(store)
        } else {
            defaults.string(Self::LAST_PROVIDER_KEY).unwrap_or_else(|| Self::default_provider().to_string())
        }
    }

    /// Returns whether the store changed.
    pub fn set_enabled(store: &mut SharedSettingsStore, defaults: &UserDefaults, on: bool) -> bool {
        if on == Self::enabled(store) {
            return false;
        }
        if on {
            let provider = Self::provider(store, defaults);
            store.set(keys::TRANSCRIBE, Some(&provider))
        } else {
            defaults.set_string(Self::LAST_PROVIDER_KEY, &Self::raw(store));
            store.set(keys::TRANSCRIBE, Some("none"))
        }
    }

    /// Returns whether the store changed.
    pub fn set_provider(store: &mut SharedSettingsStore, defaults: &UserDefaults, id: &str) -> bool {
        if Self::enabled(store) {
            store.set(keys::TRANSCRIBE, Some(id))
        } else {
            defaults.set_string(Self::LAST_PROVIDER_KEY, id);
            false
        }
    }
}

/// `@SharedTranscriptionEnabled`: transcription on/off (`UNTYPE_STUDIO_TRANSCRIBE`
/// is not `none`).
pub struct SharedTranscriptionEnabled;

impl SharedTranscriptionEnabled {
    pub fn get(store: &SharedSettingsStore) -> bool {
        TranscriptionChoice::enabled(store)
    }
    pub fn set(store: &mut SharedSettingsStore, defaults: &UserDefaults, value: bool) -> bool {
        TranscriptionChoice::set_enabled(store, defaults, value)
    }
}

/// `@SharedTranscriptionProvider`: the chosen provider, kept while
/// transcription is off.
pub struct SharedTranscriptionProvider;

impl SharedTranscriptionProvider {
    pub fn get(store: &SharedSettingsStore, defaults: &UserDefaults) -> String {
        TranscriptionChoice::provider(store, defaults)
    }
    pub fn set(store: &mut SharedSettingsStore, defaults: &UserDefaults, value: &str) -> bool {
        TranscriptionChoice::set_provider(store, defaults, value)
    }
}

/// `@SharedLanguageSlot`: slot `index` (0, 1, 2) of the comma-separated
/// language list.
pub struct SharedLanguageSlot {
    index: usize,
}

impl SharedLanguageSlot {
    /// `index` must be 0, 1 or 2 (Swift traps on any other when read).
    pub fn new(index: usize) -> Self {
        SharedLanguageSlot { index }
    }

    pub fn slots(store: &SharedSettingsStore) -> [String; 3] {
        let text = store.string(keys::TRANSCRIBE_LANGUAGE).unwrap_or_default();
        let list: Vec<&str> =
            foundation::split_character(&text, ",", true).into_iter().map(foundation::trimming_whitespaces).collect();
        std::array::from_fn(|i| list.get(i).map(|s| s.to_string()).unwrap_or_default())
    }

    pub fn get(&self, store: &SharedSettingsStore) -> String {
        Self::slots(store)[self.index].clone()
    }

    /// Returns whether the store changed.
    pub fn set(&self, store: &mut SharedSettingsStore, new_value: &str) -> bool {
        let mut slots = Self::slots(store);
        slots[self.index] = foundation::trimming_whitespaces(new_value).to_string();
        let mut seen: Vec<&str> = Vec::new();
        let mut list: Vec<&str> = Vec::new();
        for slot in &slots {
            if !slot.is_empty() && !seen.iter().any(|s| foundation::string_equal(s, slot)) {
                seen.push(slot);
                list.push(slot);
            }
        }
        store.set(keys::TRANSCRIBE_LANGUAGE, Some(&list.join(",")))
    }
}
