//! Swift standard-library string behaviour the providers rely on, where it
//! differs from Rust's. No Swift file is behind this module.

use ntakker_core::foundation;

/// `s.lowercased()`: every scalar's lowercase mapping, without regard to
/// its neighbours (Rust's `to_lowercase` writes a final `Σ` as `ς`).
pub fn lowercased(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

/// `s.uppercased()`.
pub fn uppercased(s: &str) -> String {
    s.chars().flat_map(char::to_uppercase).collect()
}

/// `String(s[..<s.firstIndex(where: { $0 == "-" || $0 == "_" })])`: the
/// text before the first `-` or `_` `Character`, or `None` when there is
/// none. A `-` that carries a combining mark is another `Character`.
pub fn prefix_before_dash_or_underscore(s: &str) -> Option<&str> {
    let mut offset = 0usize;
    for character in foundation::characters(s) {
        if character == "-" || character == "_" {
            return Some(&s[..offset]);
        }
        offset += character.len();
    }
    None
}

/// `stripBCP47Region(_:)` of the Azure and ElevenLabs providers: the hint
/// without its region tag (`en-US` → `en`), lowercased; `None` for a blank
/// hint.
pub fn strip_bcp47_region(hint: &str) -> Option<String> {
    let trimmed = foundation::trimming_whitespaces(hint);
    if trimmed.is_empty() {
        return None;
    }
    match prefix_before_dash_or_underscore(trimmed) {
        Some(prefix) => Some(lowercased(prefix)),
        None => Some(lowercased(trimmed)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_mapping_ignores_context() {
        assert_eq!(lowercased("ΟΔΟΣ"), "οδοσ");
        assert_eq!(lowercased("EN"), "en");
        assert_eq!(uppercased("straße"), "STRASSE");
    }

    #[test]
    fn region_stripping() {
        assert_eq!(strip_bcp47_region("en-US").as_deref(), Some("en"));
        assert_eq!(strip_bcp47_region(" EL_gr ").as_deref(), Some("el"));
        assert_eq!(strip_bcp47_region("el").as_deref(), Some("el"));
        assert_eq!(strip_bcp47_region("  "), None);
        assert_eq!(strip_bcp47_region("-US").as_deref(), Some(""));
        // "-" followed by a combining acute accent is one Character, not "-".
        assert_eq!(strip_bcp47_region("en-\u{301}us").as_deref(), Some("en-\u{301}us"));
    }
}
