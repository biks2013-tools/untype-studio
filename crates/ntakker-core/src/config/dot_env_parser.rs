//! Port of `Sources/NtakkerCore/Config/DotEnvParser.swift`.
//!
//! Pure parser for `.env`-style files.
//!
//! Accepted syntax (project-design.md §5.3):
//!
//! ```text
//! KEY=VALUE                  whitespace around `=` trimmed.
//! KEY="value with spaces"    one matched pair of `"` stripped.
//! KEY='value with spaces'    one matched pair of `'` stripped.
//! KEY=value # trailing       trailing `# ...` is dropped, but ONLY for
//!                            unquoted values.
//! # comment line             skipped.
//! blank lines                skipped.
//! ```
//!
//! Behavior:
//!   - Duplicate keys: last write wins.
//!   - No `$VAR` interpolation in v1.
//!   - No multi-line values (line endings split on `\n` and `\r\n`).
//!
//! Errors:
//!   - Lines without `=` or with an empty key give
//!     `NtakkerError::DotEnvParseError`.
//!   - Unterminated quoted values give `NtakkerError::DotEnvParseError`.
//!
//! The Swift parser works on `Character`s (grapheme clusters) and trims
//! with `CharacterSet.whitespaces`; so does this one, which is why a `=`
//! or `#` carrying a combining mark is not a separator here either.

use std::collections::HashMap;
use std::path::Path;

use crate::errors::ntakker_error::NtakkerError;
use crate::foundation;

/// Strongly typed parse error surface for callers that want the raw
/// `(line, reason)` pair without unwrapping a `NtakkerError`. Always
/// carries a path string for parity with the design — empty when the
/// input is a raw string with no on-disk origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub line: i64,
    pub reason: String,
    pub path: String,
}

impl ParseError {
    pub fn new(line: i64, reason: impl Into<String>, path: impl Into<String>) -> Self {
        ParseError { line, reason: reason.into(), path: path.into() }
    }
}

pub struct DotEnvParser;

impl DotEnvParser {
    /// Parses a `.env`-format string. Fails with
    /// `NtakkerError::DotEnvParseError` on malformed input.
    pub fn parse(contents: &str) -> Result<HashMap<String, String>, NtakkerError> {
        Self::parse_with_path(contents, "")
    }

    /// Parses a `.env`-format string and tags any error with the supplied
    /// `path`. Used by `parse_file` to attribute the error to a specific
    /// on-disk file.
    pub fn parse_with_path(contents: &str, path: &str) -> Result<HashMap<String, String>, NtakkerError> {
        let mut result: HashMap<String, String> = HashMap::new();
        // A Swift dictionary treats canonically equivalent keys as one key
        // and keeps the spelling it saw first.
        let mut spelling: HashMap<String, String> = HashMap::new();

        // Normalize CRLF → LF so the line counter matches what the user
        // sees in their editor.
        let normalized = foundation::replacing_occurrences(contents, "\r\n", "\n");
        let error = |line: usize, reason: &str| NtakkerError::DotEnvParseError {
            path: path.to_string(),
            line: line as i64,
            reason: reason.to_string(),
        };

        for (idx, raw) in split_lines(&normalized).into_iter().enumerate() {
            let line_number = idx + 1;
            let trimmed = foundation::trimming_whitespaces(raw);
            if trimmed.is_empty() {
                continue;
            }
            let chars = foundation::characters(trimmed);
            if chars[0] == "#" {
                continue;
            }

            let Some(eq) = chars.iter().position(|c| *c == "=") else {
                return Err(error(line_number, "missing '=' separator"));
            };

            let raw_key = foundation::trimming_whitespaces(&chars[..eq].concat()).to_string();
            if raw_key.is_empty() {
                return Err(error(line_number, "empty key"));
            }

            // Leading whitespace between `=` and the value is dropped.
            // Trailing whitespace handling depends on quoting (see below).
            let after_eq = &chars[eq + 1..];
            let skip = after_eq.iter().take_while(|c| **c == " " || **c == "\t").count();
            let leading_trimmed = &after_eq[skip..];

            let value: String = match leading_trimmed.first() {
                Some(&quote) if quote == "\"" || quote == "'" => {
                    // Quoted value. Search for the matching closing quote.
                    let body = &leading_trimmed[1..];
                    let Some(closing) = body.iter().position(|c| *c == quote) else {
                        let kind = if quote == "\"" { "double" } else { "single" };
                        return Err(error(line_number, &format!("unterminated {kind} quote")));
                    };
                    // Anything after the closing quote (other than whitespace
                    // or a `#`-comment) is tolerated but not required to be
                    // diagnosed in v1.
                    body[..closing].concat()
                }
                _ => {
                    // Unquoted value. A `#` introduces a trailing comment ONLY
                    // when preceded by whitespace.
                    let mut end = leading_trimmed.len();
                    for (i, c) in leading_trimmed.iter().enumerate() {
                        if *c == "#" {
                            // (At i == 0 the value is "#..."; treat that as a
                            // comment too.)
                            if i == 0 {
                                end = i;
                                break;
                            }
                            let prev = leading_trimmed[i - 1];
                            if prev == " " || prev == "\t" {
                                end = i;
                                break;
                            }
                        }
                    }
                    foundation::trimming_whitespaces(&leading_trimmed[..end].concat()).to_string()
                }
            };

            let canonical = foundation::canonical_key(&raw_key);
            let key = spelling.entry(canonical).or_insert(raw_key).clone();
            result.insert(key, value);
        }
        Ok(result)
    }

    /// Reads `url` and parses it. Returns an empty dictionary if the file
    /// does not exist (NOT an error — a missing user/local `.env` is the
    /// common case).
    pub fn parse_file(url: &Path) -> Result<HashMap<String, String>, NtakkerError> {
        if !foundation::file_exists(url) {
            return Ok(HashMap::new());
        }
        let path = foundation::path_string(url);
        let data = foundation::string_with_contents_of_file(url)
            .map_err(|e| NtakkerError::IoError(format!("failed to read .env at {path}: {e}")))?;
        Self::parse_with_path(&data, &path)
    }
}

/// `text.split(separator: "\n", omittingEmptySubsequences: false)`: the
/// separator is the `Character` `"\n"`, so a `"\r\n"` pair — one
/// `Character` — does not split.
pub(crate) fn split_lines(text: &str) -> Vec<&str> {
    foundation::split_character(text, "\n", false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> HashMap<String, String> {
        DotEnvParser::parse(s).unwrap()
    }

    fn reason(s: &str) -> (i64, String) {
        match DotEnvParser::parse_with_path(s, "/p/.env").unwrap_err() {
            NtakkerError::DotEnvParseError { path, line, reason } => {
                assert_eq!(path, "/p/.env");
                (line, reason)
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn plain_values_and_whitespace() {
        let r = parse("A=1\n  B  =  v v  \n\n# c\n   \nC=3");
        assert_eq!(r.len(), 3);
        assert_eq!(r["A"], "1");
        assert_eq!(r["B"], "v v");
        assert_eq!(r["C"], "3");
    }

    #[test]
    fn quotes_and_comments() {
        assert_eq!(parse("A=\"a b\" # c")["A"], "a b");
        assert_eq!(parse("A='a # b'")["A"], "a # b");
        assert_eq!(parse("A=x # c")["A"], "x");
        assert_eq!(parse("A=x#y")["A"], "x#y");
        assert_eq!(parse("A=#y")["A"], "");
        assert_eq!(parse("A=x\t#y")["A"], "x");
        assert_eq!(parse("A=\"x\"y")["A"], "x");
        assert_eq!(parse("A=\"a\\\"b\"")["A"], "a\\");
        assert_eq!(parse("A=")["A"], "");
        assert_eq!(parse("A==1")["A"], "=1");
    }

    #[test]
    fn duplicate_keys_last_wins_and_crlf() {
        assert_eq!(parse("A=1\r\nA=2\r\n")["A"], "2");
        // A lone CR is not a line ending and stays in the value.
        assert_eq!(parse("A=v\r")["A"], "v\r");
    }

    #[test]
    fn errors() {
        assert_eq!(reason("A=1\nB"), (2, "missing '=' separator".to_string()));
        assert_eq!(reason("=1"), (1, "empty key".to_string()));
        assert_eq!(reason("A=\"x"), (1, "unterminated double quote".to_string()));
        assert_eq!(reason("\n\nA='x"), (3, "unterminated single quote".to_string()));
    }

    #[test]
    fn missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(DotEnvParser::parse_file(&dir.path().join("nope.env")).unwrap().is_empty());
    }

    #[test]
    fn file_with_byte_order_mark() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bom.env");
        std::fs::write(&file, b"\xEF\xBB\xBFA=1\nB=2").unwrap();
        let r = DotEnvParser::parse_file(&file).unwrap();
        assert_eq!(r["A"], "1");
        assert_eq!(r["B"], "2");
    }
}
