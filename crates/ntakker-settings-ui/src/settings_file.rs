//! Where the shared settings file is.
//!
//! In Swift the location is fixed: `SharedSettings.fileURL`, that is
//! `FileManager.default.homeDirectoryForCurrentUser` +
//! `.tool-agents/untype-studio/.env`, and the Settings rows call
//! `EnvFileStore.read / upsert(toolName: "untype-studio", …)` on it directly. The
//! port keeps that as [`SettingsFile::shared`] and adds one thing Swift does
//! not have: the same file under another home folder
//! ([`SettingsFile::in_home`]), so tests and the example window never touch
//! the user's real settings. (The Swift reference is redirected with the
//! environment variable `CFFIXED_USER_HOME`, which
//! `homeDirectoryForCurrentUser` follows; `HOME` it does not.)

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ntakker_core::config::shared_settings::SharedSettings;
use ntakker_core::{EnvFileStore, NtakkerError, ToolAgentsBootstrap, foundation};

/// The shared settings file, at its real place or under a substitute home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsFile {
    /// `None`: the account's home (`SharedSettings.fileURL`).
    home: Option<PathBuf>,
}

impl SettingsFile {
    /// `~/.tool-agents/untype-studio/.env` of the current user.
    pub fn shared() -> Self {
        SettingsFile { home: None }
    }

    /// `<home>/.tool-agents/untype-studio/.env`, for tests and examples.
    pub fn in_home(home: impl Into<PathBuf>) -> Self {
        SettingsFile { home: Some(home.into()) }
    }

    /// Whether this is the user's real file.
    pub fn is_shared(&self) -> bool {
        self.home.is_none()
    }

    /// `SharedSettings.fileURL`.
    pub fn path(&self) -> PathBuf {
        match &self.home {
            None => SharedSettings::file_url(),
            Some(home) => home.join(".tool-agents").join(SharedSettings::TOOL_NAME).join(".env"),
        }
    }

    /// The folder the file is in (`fileURL.deletingLastPathComponent()`).
    pub fn folder(&self) -> PathBuf {
        foundation::deleting_last_path_component(&self.path())
    }

    /// `SharedSettings.fileURL.path.replacingOccurrences(of: NSHomeDirectory(), with: "~")`.
    pub fn display_path(&self) -> String {
        let home = match &self.home {
            None => foundation::path_string(&foundation::home_directory_for_current_user()),
            Some(home) => foundation::path_string(home),
        };
        foundation::replacing_occurrences(&foundation::path_string(&self.path()), &home, "~")
    }

    /// `ToolAgentsBootstrap.ensure(toolName: SharedSettings.toolName)`: the
    /// folder at mode 0700 with a seed `.env` at mode 0600.
    pub fn ensure(&self) -> Result<PathBuf, NtakkerError> {
        match &self.home {
            None => ToolAgentsBootstrap::ensure(SharedSettings::TOOL_NAME),
            Some(home) => ToolAgentsBootstrap::ensure_in(SharedSettings::TOOL_NAME, home),
        }
    }

    /// `SharedSettings.readAll()`: every key (empty when the file is
    /// missing); an error when it exists but cannot be read or parsed.
    pub fn read_all(&self) -> Result<HashMap<String, String>, NtakkerError> {
        EnvFileStore::parse(&self.path())
    }

    /// `EnvFileStore.read(toolName:key:)`: the value on disk, `None` when the
    /// key is missing, empty, or the file cannot be parsed.
    pub fn read(&self, key: &str) -> Option<String> {
        match &self.home {
            None => EnvFileStore::read(SharedSettings::TOOL_NAME, key),
            Some(_) => {
                let parsed = EnvFileStore::parse(&self.path()).ok()?;
                lookup(&parsed, key).filter(|v| !v.is_empty())
            }
        }
    }

    /// `EnvFileStore.upsert(toolName:key:value:)`: replaces the key's line in
    /// place or appends it, removes it for an empty value, keeps every other
    /// line, writes atomically at mode 0600 and updates the process
    /// environment.
    pub fn upsert(&self, key: &str, value: &str) -> Result<(), NtakkerError> {
        match &self.home {
            None => EnvFileStore::upsert(SharedSettings::TOOL_NAME, key, value),
            Some(home) => {
                let dir = ToolAgentsBootstrap::ensure_in(SharedSettings::TOOL_NAME, home)?;
                upsert_in(&dir, key, value)
            }
        }
    }
}

/// `dictionary[key]` on a Swift `[String: String]`: canonically equivalent
/// spellings of a key are the same key (as `EnvFileStore.read` in the core).
fn lookup(map: &HashMap<String, String>, key: &str) -> Option<String> {
    if let Some(v) = map.get(key) {
        return Some(v.clone());
    }
    if key.is_ascii() {
        return None;
    }
    map.iter().find(|(k, _)| foundation::string_equal(k, key)).map(|(_, v)| v.clone())
}

/// The body of `EnvFileStore.upsert` for a folder that is not under the
/// account's home: the same steps as `ntakker_core`'s crate-private
/// `EnvFileStore::upsert_in`, from the same public pieces.
fn upsert_in(dir: &Path, key: &str, value: &str) -> Result<(), NtakkerError> {
    let url = dir.join(".env");
    let path = foundation::path_string(&url);
    let original = if foundation::file_exists(&url) {
        foundation::string_with_contents_of_file(&url).unwrap_or_default()
    } else {
        String::new()
    };
    let updated = EnvFileStore::rewrite(&original, key, &EnvFileStore::quoted(value)?);
    foundation::write_string_atomically(&updated, &url)
        .map_err(|e| NtakkerError::IoError(format!("failed to write {path}: {e}")))?;
    foundation::set_posix_permissions(&url, 0o600)
        .map_err(|e| NtakkerError::IoError(format!("failed to chmod 0600 on {path}: {e}")))?;
    if value.is_empty() {
        foundation::unset_environment_variable(key);
    } else {
        foundation::set_environment_variable(key, value);
    }
    Ok(())
}
