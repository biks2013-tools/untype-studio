//! Port of `Sources/NtakkerCore/Config/SharedSettings.swift` — plan-025.
//!
//! The studio's settings file: `~/.tool-agents/untype-studio/.env`. Every
//! real setting (provider keys, the recordings folder, transcription, Ask,
//! the echo filter) lives there. UI state (window sizes, expanded
//! sections, appearance, privacy acknowledgements) stays in each app's own
//! preferences.
//!
//! Before plan-025 the CLI read `~/.tool-agents/ntakker-cli/.env` and the
//! apps kept their recording choices in their preferences; `migrate…`
//! copies those into the shared file once, never overwriting a value the
//! file already has.
//!
//! Up to 0.12 (and in Swift) the studio shared the file of a recorder,
//! `~/.tool-agents/ntakker/.env`, whose names began with `NTAKKER_`.
//! [`SharedSettings::adopt_recorders_file`] copies it once.
//!
//! Not ported: `valuesFromAppPreferences(_:)`, which reads the menu-bar
//! app's `UserDefaults` and is not called by the studio.

use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::bootstrap::env_file_store::EnvFileStore;
use crate::bootstrap::tool_agents_bootstrap::ToolAgentsBootstrap;
use crate::config::config_resolver;
use crate::errors::ntakker_error::NtakkerError;
use crate::foundation::{self, AnyError};

pub struct SharedSettings;

/// Names of the settings.
pub mod keys {
    use super::config_resolver;

    /// The folder whose recordings the studio shows.
    pub const RECORDINGS_DIR: &str = "UNTYPE_STUDIO_RECORDINGS_DIR";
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
    pub const STUDIO_ECHO_STRENGTH: &str = "UNTYPE_STUDIO_ECHO_STRENGTH";
    pub const STUDIO_ECHO_SUPPRESSION: &str = "UNTYPE_STUDIO_ECHO_SUPPRESSION";
    pub const STUDIO_ECHO_ADAPTATION: &str = "UNTYPE_STUDIO_ECHO_ADAPTATION";
    /// Shell command line printing calendar JSON for `{from}`…`{to}`
    /// (YYYY-MM-DD); the studio maps recordings to meetings with it.
    pub const CALENDAR_COMMAND: &str = "UNTYPE_STUDIO_CALENDAR_COMMAND";
    /// Comma-separated words of recording names that do not identify a
    /// meeting (e.g. `acme, bank, prep`); added to the studio's own.
    pub const CALENDAR_IGNORED_WORDS: &str = "UNTYPE_STUDIO_CALENDAR_IGNORED_WORDS";
}

impl SharedSettings {
    /// Folder of the file of the recorder the studio shared settings with.
    const RECORDERS_TOOL_NAME: &'static str = "ntakker";
    /// Name of the settings folder: `~/.tool-agents/untype-studio/`.
    pub const TOOL_NAME: &'static str = "untype-studio";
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

    /// Copies the recorder's settings file to the studio's own, under the
    /// studio's names, when the studio's has no setting yet. The recorder's
    /// file stays as it is. Returns whether it was copied.
    pub fn adopt_recorders_file() -> Result<bool, NtakkerError> {
        let old = ToolAgentsBootstrap::user_env_path(Self::RECORDERS_TOOL_NAME);
        Self::adopt_recorders_file_in(&old, &Self::file_url())
    }

    fn adopt_recorders_file_in(old: &Path, file: &Path) -> Result<bool, NtakkerError> {
        if !old.exists() || (file.exists() && !Self::read_all_from(file)?.is_empty()) {
            return Ok(false);
        }
        // Not copied when it cannot be read as settings.
        if Self::read_all_from(old)?.is_empty() {
            return Ok(false);
        }
        let failed = |what: &str, path: &Path, e: std::io::Error| {
            NtakkerError::IoError(format!("failed to {what} {}: {e}", foundation::path_string(path)))
        };
        let text = std::fs::read_to_string(old).map_err(|e| failed("read", old, e))?;
        let folder = foundation::deleting_last_path_component(file);
        foundation::create_directory_with_intermediates(&folder, 0o700)
            .and_then(|()| foundation::set_posix_permissions(&folder, 0o700))
            .map_err(|e| NtakkerError::IoError(format!("failed to create {}: {e}", foundation::path_string(&folder))))?;
        // Whole or not at all, and never readable by others: it holds keys.
        let partial = folder.join(".env.adopting");
        let _ = std::fs::remove_file(&partial);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&partial)
            .and_then(|mut out| out.write_all(renamed_settings(&text).as_bytes()).and_then(|()| out.sync_all()))
            .map_err(|e| failed("write", &partial, e))?;
        std::fs::rename(&partial, file).map_err(|e| failed("write", file, e))?;
        Ok(true)
    }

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

/// The text of a recorder's settings file with the studio's names: the name
/// before `=`, and any name in a comment. Values are left as they are.
fn renamed_settings(text: &str) -> String {
    let rename = |part: &str| part.replace("NTAKKER_STUDIO_", "UNTYPE_STUDIO_").replace("NTAKKER_", "UNTYPE_STUDIO_");
    text.split_inclusive('\n')
        .map(|line| match line.split_once('=') {
            _ if line.trim_start().starts_with('#') => rename(line),
            Some((name, value)) => format!("{}={value}", rename(name)),
            None => line.to_string(),
        })
        .collect()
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
    fn the_recorders_file_is_copied_once_under_the_studios_names() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("recorder/.env");
        let file = dir.path().join("studio/.env");
        let adopt = || SharedSettings::adopt_recorders_file_in(&old, &file).unwrap();
        assert!(!adopt(), "nothing to copy");
        std::fs::create_dir(old.parent().unwrap()).unwrap();
        let text = "# NTAKKER_ASK_MODEL: the model\nexport NTAKKER_ASK_MODEL=m\nNTAKKER_STUDIO_ECHO_STRENGTH=0.5\n\nGOOGLE_API_KEY=k=NTAKKER_X\n";
        std::fs::write(&old, text).unwrap();
        // A file without a setting (the seed) does not stand in the way.
        std::fs::create_dir(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "# untype studio settings\n").unwrap();
        assert!(adopt());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "# UNTYPE_STUDIO_ASK_MODEL: the model\nexport UNTYPE_STUDIO_ASK_MODEL=m\nUNTYPE_STUDIO_ECHO_STRENGTH=0.5\n\nGOOGLE_API_KEY=k=NTAKKER_X\n"
        );
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(file.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(std::fs::read_to_string(&old).unwrap(), text, "the recorder's file stays");
        // Afterwards the studio's own file counts.
        std::fs::write(&file, "UNTYPE_STUDIO_ASK_MODEL=mine\n").unwrap();
        assert!(!adopt());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "UNTYPE_STUDIO_ASK_MODEL=mine\n");
    }

    #[test]
    fn names() {
        assert_eq!(SharedSettings::TOOL_NAME, "untype-studio");
        assert!(SharedSettings::file_url().ends_with(".tool-agents/untype-studio/.env"));
        assert_eq!(keys::FORMAT, "UNTYPE_STUDIO_FORMAT");
        assert_eq!(keys::TRANSCRIBE_LANGUAGE, "UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE");
    }
}
