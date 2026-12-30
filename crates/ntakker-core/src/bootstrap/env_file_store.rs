//! Port of `Sources/NtakkerCore/Bootstrap/EnvFileStore.swift`.
//!
//! Round-trip-safe reader/writer for the per-tool `.env` file at
//! `~/.tool-agents/<toolName>/.env`. Three responsibilities:
//!
//!   1. `load_into_process(tool_name)` — parse the file once at app
//!      startup and `setenv()` every KEY=VALUE pair into the current
//!      process's environment. User-`.env` values win over shell-exported
//!      values (`setenv(..., overwrite=1)`), matching the canonical chain
//!      order where the user `.env` (tier 2) sits above the shell env
//!      (tier 1).
//!
//!   2. `read(tool_name, key)` — the current value of a single key from
//!      the on-disk file, or `None` if absent.
//!
//!   3. `upsert(tool_name, key, value)` — write a single key, creating or
//!      replacing the matching line in-place. All other lines (comments,
//!      blank lines, unrelated keys) are preserved verbatim. The file is
//!      re-chmod'd to 0600 after the write. The new value is also
//!      `setenv`'d into the running process.
//!
//! Parsing is delegated to `DotEnvParser`, the parser the CLI's
//! `ConfigResolver` uses, so both surfaces read the file identically, a
//! malformed file is reported instead of ignored, and `upsert` quotes
//! values that would otherwise be read back differently.

use std::collections::HashMap;
use std::path::Path;

use crate::bootstrap::tool_agents_bootstrap::ToolAgentsBootstrap;
use crate::config::dot_env_parser::{self, DotEnvParser};
use crate::errors::ntakker_error::NtakkerError;
use crate::foundation;

pub struct EnvFileStore;

impl EnvFileStore {
    // MARK: - Public API

    /// Load every `KEY=VALUE` from `~/.tool-agents/<toolName>/.env` into
    /// the running process's environment via `setenv`, **overriding any
    /// shell-exported value with the same key**. Missing file is a silent
    /// no-op.
    ///
    /// Fails with `NtakkerError::DotEnvParseError` / `IoError` when the
    /// file exists but cannot be read or parsed. Nothing is loaded in that
    /// case.
    pub fn load_into_process(tool_name: &str) -> Result<HashMap<String, String>, NtakkerError> {
        let url = ToolAgentsBootstrap::user_env_path(tool_name);
        let parsed = Self::parse(&url)?;
        for (k, v) in &parsed {
            foundation::set_environment_variable(k, v);
        }
        Ok(parsed)
    }

    /// Snapshot the current value of `key` from the on-disk file (NOT from
    /// the process environment). `None` if the key is missing OR the file
    /// does not exist OR the value is empty.
    pub fn read(tool_name: &str, key: &str) -> Option<String> {
        let url = ToolAgentsBootstrap::user_env_path(tool_name);
        let parsed = Self::parse(&url).ok()?;
        lookup(&parsed, key).filter(|v| !v.is_empty())
    }

    /// Write `key=value` to the file, replacing the existing line in-place
    /// if `key` already exists or appending a fresh line at the end
    /// otherwise. Preserves all other lines verbatim. Empty `value`
    /// removes the key entirely. Also `setenv`'s the new value into the
    /// running process (overwriting any prior value).
    ///
    /// Fails with `NtakkerError::IoError` on filesystem failure (parent
    /// directory missing, write denied, chmod failure).
    pub fn upsert(tool_name: &str, key: &str, value: &str) -> Result<(), NtakkerError> {
        let dir = ToolAgentsBootstrap::ensure(tool_name)?;
        Self::upsert_in(&dir, key, value)
    }

    /// The body of `upsert` once the tool's folder is known; split out so
    /// the tests can run it on a folder that is not under the home directory.
    pub(crate) fn upsert_in(dir: &Path, key: &str, value: &str) -> Result<(), NtakkerError> {
        let url = dir.join(".env");
        let path = foundation::path_string(&url);

        let original = if foundation::file_exists(&url) {
            foundation::string_with_contents_of_file(&url).unwrap_or_default()
        } else {
            String::new()
        };

        let updated = Self::rewrite(&original, key, &Self::quoted(value)?);
        foundation::write_string_atomically(&updated, &url)
            .map_err(|e| NtakkerError::IoError(format!("failed to write {path}: {e}")))?;
        foundation::set_posix_permissions(&url, 0o600)
            .map_err(|e| NtakkerError::IoError(format!("failed to chmod 0600 on {path}: {e}")))?;
        // Also push into the running process so the UI's next read of the
        // environment returns the new value without an app restart.
        if value.is_empty() {
            foundation::unset_environment_variable(key);
        } else {
            foundation::set_environment_variable(key, value);
        }
        Ok(())
    }

    // MARK: - Parsing helpers (internal in Swift — exposed for tests)

    /// Parse the file at `url` into a `[KEY: VALUE]` dictionary with
    /// `DotEnvParser`. Empty if the file is missing; an error if it exists
    /// but cannot be read or parsed.
    pub fn parse(url: &Path) -> Result<HashMap<String, String>, NtakkerError> {
        DotEnvParser::parse_file(url)
    }

    /// `value` as it must be written so `DotEnvParser` reads it back
    /// unchanged. Plain values are written as-is. A value with leading or
    /// trailing whitespace, a `#`, or a leading quote is wrapped in double
    /// quotes, or in single quotes when it contains a double quote. A
    /// value containing both quote kinds and needing quotes cannot be
    /// represented and is an error.
    pub fn quoted(value: &str) -> Result<String, NtakkerError> {
        let characters = foundation::characters(value);
        let contains = |needle: &str| characters.contains(&needle);
        let first = characters.first().copied();
        let needs_quotes = value != foundation::trimming_whitespaces(value)
            || contains("#")
            || first == Some("\"")
            || first == Some("'");
        if !needs_quotes {
            return Ok(value.to_string());
        }
        if !contains("\"") {
            return Ok(format!("\"{value}\""));
        }
        if !contains("'") {
            return Ok(format!("'{value}'"));
        }
        Err(NtakkerError::InvalidConfigValue {
            key: "(.env value)".to_string(),
            value: "<redacted>".to_string(),
            expected: "a value without both single and double quotes (it needs quoting)".to_string(),
        })
    }

    /// Pure-string transform: take the original file content and produce
    /// the updated content with `key` set to `value`. If `value` is empty,
    /// removes any existing line for `key`. Idempotent and order-preserving.
    pub fn rewrite(source: &str, key: &str, value: &str) -> String {
        let mut lines: Vec<String> = dot_env_parser::split_lines(source).into_iter().map(str::to_string).collect();
        let mut replaced = false;
        let new_line = format!("{key}={value}");

        for line in lines.iter_mut() {
            let trimmed = foundation::trimming_whitespaces(line);
            let characters = foundation::characters(trimmed);
            if characters.is_empty() || characters[0] == "#" {
                continue;
            }
            let Some(eq) = characters.iter().position(|c| *c == "=") else { continue };
            let line_key = characters[..eq].concat();
            let line_key = foundation::trimming_whitespaces(&line_key);
            if foundation::string_equal(line_key, key) {
                // An empty line marks the removal for the pass below.
                // No `break`: duplicate lines for the same key are all
                // rewritten.
                *line = if value.is_empty() { String::new() } else { new_line.clone() };
                replaced = true;
            }
        }

        if !replaced && !value.is_empty() {
            // Append. Make sure there is exactly one blank line of
            // separation between any pre-existing content and the new key.
            if !lines.last().expect("split gives at least one line").is_empty() {
                lines.push(String::new());
            }
            lines.push(new_line);
        }

        // Collapse the "" markers that came from key-removal so the file
        // does not accumulate blank gaps.
        if value.is_empty() {
            let mut collapsed: Vec<String> = Vec::with_capacity(lines.len());
            let mut prev_blank = false;
            for line in lines {
                let is_blank = foundation::trimming_whitespaces(&line).is_empty();
                if is_blank && prev_blank {
                    continue;
                }
                collapsed.push(line);
                prev_blank = is_blank;
            }
            lines = collapsed;
        }

        // Always end with a newline. Without it a line appended later by
        // hand, or with `echo … >>`, is glued onto the last value
        // (2026-10-18: `UNTYPE_STUDIO_RECORDINGS_DIR=…/RecordingsUNTYPE_STUDIO_…`).
        let mut result = lines.join("\n");
        if !result.is_empty() && !ends_with_newline_character(&result) {
            result.push('\n');
        }
        result
    }
}

/// `dictionary[key]` on a Swift `[String: String]`: canonically equivalent
/// spellings of a key are the same key.
fn lookup(map: &HashMap<String, String>, key: &str) -> Option<String> {
    if let Some(v) = map.get(key) {
        return Some(v.clone());
    }
    if key.is_ascii() {
        return None;
    }
    map.iter().find(|(k, _)| foundation::string_equal(k, key)).map(|(_, v)| v.clone())
}

/// `result.hasSuffix("\n")`: the last `Character` is a line feed (a
/// trailing `"\r\n"` is one `Character` and is not).
fn ends_with_newline_character(text: &str) -> bool {
    foundation::characters(text).last().copied() == Some("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn quoted_values() {
        assert_eq!(EnvFileStore::quoted("plain").unwrap(), "plain");
        assert_eq!(EnvFileStore::quoted("").unwrap(), "");
        assert_eq!(EnvFileStore::quoted(" a").unwrap(), "\" a\"");
        assert_eq!(EnvFileStore::quoted("a b").unwrap(), "a b");
        assert_eq!(EnvFileStore::quoted("a#b").unwrap(), "\"a#b\"");
        assert_eq!(EnvFileStore::quoted("'x").unwrap(), "\"'x\"");
        assert_eq!(EnvFileStore::quoted("\"x").unwrap(), "'\"x'");
        assert_eq!(EnvFileStore::quoted("say \"hi\"").unwrap(), "say \"hi\"");
        let err = EnvFileStore::quoted("\"a' #").unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid value for (.env value): '<redacted>' (expected: a value without both single and double quotes (it needs quoting))"
        );
    }

    #[test]
    fn quoted_values_read_back_unchanged() {
        for value in ["plain", " lead", "trail ", "a # b", "#", "'q", "\"q", "it's # here", "tab\t"] {
            let line = format!("K={}", EnvFileStore::quoted(value).unwrap());
            assert_eq!(DotEnvParser::parse(&line).unwrap()["K"], value, "{line}");
        }
    }

    #[test]
    fn rewrite_replaces_appends_and_removes() {
        assert_eq!(EnvFileStore::rewrite("", "A", "1"), "\nA=1\n");
        assert_eq!(EnvFileStore::rewrite("A=1", "B", "2"), "A=1\n\nB=2\n");
        assert_eq!(EnvFileStore::rewrite("A=1\n", "B", "2"), "A=1\n\nB=2\n");
        assert_eq!(EnvFileStore::rewrite(" A = 1\n# c\nB=2\n", "A", "9"), "A=9\n# c\nB=2\n");
        assert_eq!(EnvFileStore::rewrite("A=1\nB=2", "B", ""), "A=1\n");
        assert_eq!(EnvFileStore::rewrite("A=1\n\n\nB=2\n\n\nC=3\n", "B", ""), "A=1\n\nC=3\n");
        assert_eq!(EnvFileStore::rewrite("A=1", "A", ""), "");
        assert_eq!(EnvFileStore::rewrite("A=1\nA=2\n#A=3\n", "A", "x"), "A=x\nA=x\n#A=3\n");
    }

    #[test]
    fn upsert_writes_mode_0600_and_sets_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        let key = "UNTYPE_STUDIO_CORE_TEST_UPSERT_KEY";
        EnvFileStore::upsert_in(dir.path(), key, "v 1").unwrap();
        let file = dir.path().join(".env");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("\n{key}=v 1\n"));
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::env::var(key).unwrap(), "v 1");
        EnvFileStore::upsert_in(dir.path(), key, "").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        assert!(std::env::var(key).is_err());
    }
}
