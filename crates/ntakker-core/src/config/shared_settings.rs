//! Port of `Sources/NtakkerCore/Config/SharedSettings.swift` — plan-025.
//!
//! One settings file for ntakker, ntakker-cli and untype studio:
//! `~/.tool-agents/ntakker/.env`. Every real setting (provider keys, the
//! recordings folder, format, layout, microphone, transcription, Ask, the
//! studio's echo filter) lives there under one name, so a change in any of
//! the three is seen by the other two. UI state (window sizes, expanded
//! sections, appearance, privacy acknowledgements) stays in each app's own
//! preferences.
//!
//! Before plan-025 the CLI read `~/.tool-agents/ntakker-cli/.env` and the
//! apps kept their recording choices in their preferences; `migrate…`
//! copies those into the shared file once, never overwriting a value the
//! file already has.
//!
//! Not ported: `valuesFromAppPreferences(_:)`, which reads the menu-bar
//! app's `UserDefaults` and is not called by the studio.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::bootstrap::env_file_store::EnvFileStore;
use crate::bootstrap::tool_agents_bootstrap::ToolAgentsBootstrap;
use crate::config::config_resolver;
use crate::errors::ntakker_error::NtakkerError;
use crate::foundation::{self, AnyError};

pub struct SharedSettings;

/// Names of the settings the three tools share. CLI names where the CLI
/// already had one.
pub mod keys {
    use super::config_resolver;

    /// Folder ntakker records into and the studio reads.
    pub const RECORDINGS_DIR: &str = "NTAKKER_RECORDINGS_DIR";
    pub const FORMAT: &str = config_resolver::keys::FORMAT;
    pub const LAYOUT: &str = config_resolver::keys::LAYOUT;
    pub const MIC_DEVICE: &str = config_resolver::keys::MIC_DEVICE;
    pub const MIC_AEC: &str = config_resolver::keys::MIC_AEC;
    /// Provider id, or `none` for no transcription.
    pub const TRANSCRIBE: &str = config_resolver::keys::TRANSCRIBE;
    pub const TRANSCRIBE_SOURCE: &str = config_resolver::keys::TRANSCRIBE_SOURCE;
    pub const TRANSCRIBE_FORMAT: &str = config_resolver::keys::TRANSCRIBE_FORMAT;
    /// Comma-separated BCP-47 list, e.g. `el-GR,en-US`.
    pub const TRANSCRIBE_LANGUAGE: &str = config_resolver::keys::TRANSCRIBE_LANGUAGE;
    pub const STUDIO_ECHO_STRENGTH: &str = "NTAKKER_STUDIO_ECHO_STRENGTH";
    pub const STUDIO_ECHO_SUPPRESSION: &str = "NTAKKER_STUDIO_ECHO_SUPPRESSION";
    pub const STUDIO_ECHO_ADAPTATION: &str = "NTAKKER_STUDIO_ECHO_ADAPTATION";
    /// Shell command line printing calendar JSON for `{from}`…`{to}`
    /// (YYYY-MM-DD); the studio maps recordings to meetings with it.
    pub const CALENDAR_COMMAND: &str = "NTAKKER_CALENDAR_COMMAND";
    /// Comma-separated words of recording names that do not identify a
    /// meeting (e.g. `acme, bank, prep`); added to the studio's own.
    pub const CALENDAR_IGNORED_WORDS: &str = "NTAKKER_CALENDAR_IGNORED_WORDS";
}

impl SharedSettings {
    /// Tool name of the shared folder: `~/.tool-agents/ntakker/`.
    pub const TOOL_NAME: &'static str = "ntakker";
    /// The CLI's folder before plan-025; still holds its pid and log files.
    pub const LEGACY_CLI_TOOL_NAME: &'static str = "ntakker-cli";

    pub fn file_url() -> PathBuf {
        ToolAgentsBootstrap::user_env_path(Self::TOOL_NAME)
    }

    // MARK: - Reading and writing

    /// Every key in the shared file (empty when the file is missing).
    pub fn read_all() -> Result<HashMap<String, String>, NtakkerError> {
        Self::read_all_from(&Self::file_url())
    }

    /// `readAll(file:)`.
    pub fn read_all_from(file: &Path) -> Result<HashMap<String, String>, NtakkerError> {
        EnvFileStore::parse(file)
    }

    /// Write one value to the shared file; an empty value removes the key.
    pub fn write(key: &str, value: &str) -> Result<(), AnyError> {
        Self::write_to(key, value, &Self::file_url())
    }

    /// `write(_:_:file:)`. For the real file this is `EnvFileStore.upsert`
    /// (mode 0600, and the process environment updated); another `file`
    /// (tests) is just rewritten.
    pub fn write_to(key: &str, value: &str, file: &Path) -> Result<(), AnyError> {
        if standardized(file) == standardized(&Self::file_url()) {
            EnvFileStore::upsert(Self::TOOL_NAME, key, value)?;
            return Ok(());
        }
        let original = foundation::string_with_contents_of_file(file).unwrap_or_default();
        let updated = EnvFileStore::rewrite(&original, key, &EnvFileStore::quoted(value)?);
        foundation::write_string_atomically(&updated, file)?;
        Ok(())
    }

    // MARK: - Migrations

    /// Copy `values` into the shared file for every key it does not have
    /// yet. Returns the keys written.
    pub fn adopt(values: &HashMap<String, String>, file: &Path) -> Result<Vec<String>, AnyError> {
        let existing = Self::read_all_from(file)?;
        let mut written = Vec::new();
        let mut sorted: Vec<(&String, &String)> = values.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        for (key, value) in sorted {
            if !value.is_empty() && existing.get(key).map(String::as_str).unwrap_or("").is_empty() {
                Self::write_to(key, value, file)?;
                written.push(key.clone());
            }
        }
        Ok(written)
    }

    /// Merge the CLI's old `~/.tool-agents/ntakker-cli/.env` into the
    /// shared file (keys the shared file lacks), then rename it to
    /// `.env.merged-into-ntakker` so it is not merged twice and nobody is
    /// misled into editing it. A missing or empty old file is left alone.
    pub fn migrate_legacy_cli_file() -> Result<Vec<String>, AnyError> {
        Self::migrate_legacy_cli_file_from(
            &ToolAgentsBootstrap::user_env_path(Self::LEGACY_CLI_TOOL_NAME),
            &Self::file_url(),
        )
    }

    /// `migrateLegacyCLIFile(from:into:)`.
    pub fn migrate_legacy_cli_file_from(old: &Path, file: &Path) -> Result<Vec<String>, AnyError> {
        if !foundation::file_exists(old) {
            return Ok(Vec::new());
        }
        let values = EnvFileStore::parse(old)?;
        if values.is_empty() {
            return Ok(Vec::new());
        }
        if standardized(file) == standardized(&Self::file_url()) {
            ToolAgentsBootstrap::ensure(Self::TOOL_NAME)?;
        }
        let written = Self::adopt(&values, file)?;
        let done = foundation::deleting_last_path_component(old).join(".env.merged-into-ntakker");
        let _ = std::fs::remove_file(&done).or_else(|_| std::fs::remove_dir_all(&done));
        std::fs::rename(old, &done).map_err(|e| {
            // `FileManager.moveItem` reports a CocoaError; the write-side
            // mapping of the errno gives its code.
            let code = match e.raw_os_error() {
                Some(2) => 4,
                Some(1) | Some(13) => 513,
                Some(17) => 516,
                _ => 512,
            };
            foundation::FoundationError::cocoa(code, Some(&foundation::path_string(old)))
        })?;
        Ok(written)
    }
}

/// `url.standardizedFileURL.path`: `.` and `..` components resolved
/// textually (no symlinks followed).
fn standardized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_and_read_another_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.env");
        SharedSettings::write_to("K", "v # x", &file).unwrap();
        SharedSettings::write_to("EMPTY", "", &file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "\nK=\"v # x\"\n");
        assert_eq!(SharedSettings::read_all_from(&file).unwrap()["K"], "v # x");
        SharedSettings::write_to("K", "", &file).unwrap();
        assert!(SharedSettings::read_all_from(&file).unwrap().is_empty());
    }

    #[test]
    fn adopt_only_fills_missing_keys() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.env");
        std::fs::write(&file, "A=1\nB=\n").unwrap();
        let values: HashMap<String, String> = [("A", "9"), ("B", "2"), ("C", "3"), ("D", "")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert_eq!(SharedSettings::adopt(&values, &file).unwrap(), vec!["B", "C"]);
        let back = SharedSettings::read_all_from(&file).unwrap();
        assert_eq!(back["A"], "1");
        assert_eq!(back["B"], "2");
        assert_eq!(back["C"], "3");
        assert!(!back.contains_key("D"));
    }

    #[test]
    fn migrate_legacy_file_renames_it() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old.env");
        let file = dir.path().join("new.env");
        assert!(SharedSettings::migrate_legacy_cli_file_from(&old, &file).unwrap().is_empty());
        std::fs::write(&old, "A=1\n").unwrap();
        assert_eq!(SharedSettings::migrate_legacy_cli_file_from(&old, &file).unwrap(), vec!["A"]);
        assert!(!old.exists());
        assert!(dir.path().join(".env.merged-into-ntakker").exists());
        assert_eq!(SharedSettings::read_all_from(&file).unwrap()["A"], "1");
    }

    #[test]
    fn names() {
        assert_eq!(SharedSettings::TOOL_NAME, "ntakker");
        assert!(SharedSettings::file_url().ends_with(".tool-agents/ntakker/.env"));
        assert_eq!(keys::FORMAT, "NTAKKER_FORMAT");
        assert_eq!(keys::TRANSCRIBE_LANGUAGE, "NTAKKER_TRANSCRIBE_LANGUAGE");
    }
}
