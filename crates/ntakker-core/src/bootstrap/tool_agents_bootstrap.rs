//! Port of `Sources/NtakkerCore/Bootstrap/ToolAgentsBootstrap.swift`.
//!
//! Materializes the `~/.tool-agents/<toolName>/` directory at mode `0700`
//! and seeds an empty `.env` file at mode `0600`. Idempotent — safe to
//! call on every invocation.

use std::path::{Path, PathBuf};

use crate::errors::ntakker_error::NtakkerError;
use crate::foundation;

pub struct ToolAgentsBootstrap;

/// Default content of the seed `.env` file. Intentionally minimal so the
/// user notices it is meant to be edited.
const SEED_ENV_CONTENTS: &str = "# ntakker-cli environment overrides\n# Format: KEY=value";

impl ToolAgentsBootstrap {
    /// Ensures `~/.tool-agents/<toolName>/` exists at mode `0700` and
    /// contains an `.env` file at mode `0600`. Returns the directory.
    ///
    /// Fails with `NtakkerError::IoError` on filesystem failure.
    pub fn ensure(tool_name: &str) -> Result<PathBuf, NtakkerError> {
        let home = foundation::home_directory_for_current_user();
        Self::ensure_in(tool_name, &home)
    }

    /// Test-friendly variant that uses an injected root directory in place
    /// of the home directory (`ensure(toolName:rootDirectory:)`).
    pub fn ensure_in(tool_name: &str, root_directory: &Path) -> Result<PathBuf, NtakkerError> {
        let tool_agents = root_directory.join(".tool-agents");
        let dir = tool_agents.join(tool_name);
        ensure_directory(&dir)?;
        ensure_seed_env(&dir)?;
        Ok(dir)
    }

    /// Convenience: path to the per-user `.env` for `toolName`. Does NOT
    /// touch the filesystem — call `ensure` first if you need it to exist.
    pub fn user_env_path(tool_name: &str) -> PathBuf {
        foundation::home_directory_for_current_user()
            .join(".tool-agents")
            .join(tool_name)
            .join(".env")
    }

    /// Convenience: `./.env` resolved against the current working directory.
    pub fn local_env_path() -> PathBuf {
        foundation::file_url_with_path(&foundation::current_directory_path()).join(".env")
    }
}

// MARK: - Internals

fn ensure_directory(url: &Path) -> Result<(), NtakkerError> {
    let path = foundation::path_string(url);
    let exists = url.exists();

    if !exists {
        foundation::create_directory_with_intermediates(url, 0o700)
            .map_err(|e| NtakkerError::IoError(format!("failed to create {path}: {e}")))?;
    } else if !url.is_dir() {
        return Err(NtakkerError::IoError(format!("path exists but is not a directory: {path}")));
    }

    // Defensive re-chmod: APFS / iCloud-backed homes occasionally ignore
    // the create-time `posixPermissions` attribute.
    foundation::set_posix_permissions(url, 0o700)
        .map_err(|e| NtakkerError::IoError(format!("failed to chmod 0700 on {path}: {e}")))
}

fn ensure_seed_env(dir: &Path) -> Result<(), NtakkerError> {
    let env_file = dir.join(".env");
    let path = foundation::path_string(&env_file);
    if !foundation::file_exists(&env_file) {
        let created = foundation::create_file(&env_file, Some(SEED_ENV_CONTENTS.as_bytes()), Some(0o600));
        if !created {
            return Err(NtakkerError::IoError(format!("failed to create seed .env at {path}")));
        }
    }
    // Defensive re-chmod regardless of whether we just created the file or
    // it was already present.
    foundation::set_posix_permissions(&env_file, 0o600)
        .map_err(|e| NtakkerError::IoError(format!("failed to chmod 0600 on {path}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn ensure_creates_directory_and_seed_file() {
        let root = tempfile::tempdir().unwrap();
        let dir = ToolAgentsBootstrap::ensure_in("t", root.path()).unwrap();
        assert_eq!(dir, root.path().join(".tool-agents/t"));
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(".env")), 0o600);
        assert_eq!(
            std::fs::read_to_string(dir.join(".env")).unwrap(),
            "# ntakker-cli environment overrides\n# Format: KEY=value"
        );
    }

    #[test]
    fn ensure_is_idempotent_and_repairs_modes() {
        let root = tempfile::tempdir().unwrap();
        let dir = ToolAgentsBootstrap::ensure_in("t", root.path()).unwrap();
        std::fs::write(dir.join(".env"), "A=1\n").unwrap();
        std::fs::set_permissions(dir.join(".env"), std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        ToolAgentsBootstrap::ensure_in("t", root.path()).unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(".env")), 0o600);
        assert_eq!(std::fs::read_to_string(dir.join(".env")).unwrap(), "A=1\n");
    }

    #[test]
    fn a_file_in_the_way_is_an_error() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join(".tool-agents")).unwrap();
        std::fs::write(root.path().join(".tool-agents/t"), "").unwrap();
        let err = ToolAgentsBootstrap::ensure_in("t", root.path()).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "I/O error: path exists but is not a directory: {}",
                root.path().join(".tool-agents/t").display()
            )
        );
    }

    #[test]
    fn paths() {
        assert!(ToolAgentsBootstrap::user_env_path("ntakker").ends_with(".tool-agents/ntakker/.env"));
        assert!(ToolAgentsBootstrap::local_env_path().ends_with(".env"));
    }
}
