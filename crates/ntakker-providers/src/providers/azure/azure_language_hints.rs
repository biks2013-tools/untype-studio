//! Port of `Sources/NtakkerCore/Transcription/Providers/Azure/AzureLanguageHints.swift`
//! — Plan-007 follow-up (2026-04-30): shared resolver that maps the
//! project's `[String]` language-hint array into the `(language, prompt)`
//! pair the Azure transcription APIs accept.
//!
//! Why this exists: Azure's `gpt-4o-mini-transcribe` (batch and realtime)
//! defines `language` as a single ISO-639-1 string — there is no array
//! form, no comma-separated form, and no documented multi-language switch.
//! The OpenAI guide explicitly recommends using the `prompt` field for
//! language steering when no single code captures the audio (e.g.
//! code-switching between English and Greek):
//! <https://platform.openai.com/docs/guides/speech-to-text>.
//!
//! Resolution rules:
//!   * 0 hints → `(language: None, prompt: custom_instruction)` — full
//!     auto-detect, no language nudge.
//!   * 1 hint  → `(language: <stripped, lower-cased>, prompt: custom_instruction)`
//!     — pin the language for accuracy and latency.
//!   * 2+ hints → `(language: None, prompt: custom_instruction + "\n\n" +
//!     <auto-built multi-language hint>)` — omit `language` so the model
//!     auto-detects per utterance, and append a verbatim instruction
//!     telling the model to transcribe each utterance in its native script.
//!
//! The auto-built multi-language hint uses English language names
//! (regardless of the UI locale) so the model's prompt is consistent.

use std::collections::HashSet;

use ntakker_core::foundation;
use objc2_foundation::{NSLocale, NSString};

use crate::providers::swift_strings;

pub struct AzureLanguageHints;

impl AzureLanguageHints {
    /// Resolve a hint list + optional caller-provided prompt into the
    /// shape Azure accepts. The output `language` is always either a
    /// single ISO-639-1 code or `None`. The output `prompt` may merge the
    /// caller's custom instruction with an auto-built multi-language hint
    /// when 2+ hints are supplied.
    pub fn resolve(hints: &[String], custom_instruction: Option<&str>) -> (Option<String>, Option<String>) {
        let normalised = Self::canonicalise(hints);

        let base_instruction = custom_instruction
            .map(foundation::trimming_whitespaces_and_newlines)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        match normalised.len() {
            0 => (None, base_instruction),
            1 => (Some(normalised[0].clone()), base_instruction),
            _ => {
                let multilingual_hint = Self::make_multilingual_prompt(&normalised);
                let combined_prompt = match base_instruction {
                    Some(base_instruction) => format!("{base_instruction}\n\n{multilingual_hint}"),
                    None => multilingual_hint,
                };
                (None, Some(combined_prompt))
            }
        }
    }

    /// Strip BCP-47 region tags (`en-US` → `en`), lowercase, drop blank
    /// entries, dedupe while preserving order.
    pub fn canonicalise(hints: &[String]) -> Vec<String> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut out: Vec<String> = Vec::new();
        for hint in hints {
            let trimmed = foundation::trimming_whitespaces(hint);
            if trimmed.is_empty() {
                continue;
            }
            let stripped = swift_strings::lowercased(
                swift_strings::prefix_before_dash_or_underscore(trimmed).unwrap_or(trimmed),
            );
            if stripped.is_empty() {
                continue;
            }
            if seen.insert(foundation::canonical_key(&stripped)) {
                out.push(stripped);
            }
        }
        out
    }

    /// Compose the verbatim multi-language hint text. Uses English names
    /// regardless of UI locale so the prompt is consistent for the model.
    pub fn make_multilingual_prompt(codes: &[String]) -> String {
        let names: Vec<String> = codes.iter().map(|code| Self::display_name(code)).collect();
        let joined = match names.len() {
            0 => String::new(),
            1 => names[0].clone(),
            2 => format!("{} and {}", names[0], names[1]),
            _ => {
                let head = names[..names.len() - 1].join(", ");
                format!("{head}, and {}", names[names.len() - 1])
            }
        };
        format!(
            "The audio contains speech in {joined}. Transcribe each utterance in its original language using the original script — do not translate."
        )
    }

    /// Map an ISO-639-1 / ISO-639-3 code to its English display name.
    /// Falls back to the upper-cased code when the locale lookup returns
    /// nothing (e.g. unknown / non-standard code).
    pub fn display_name(for_code: &str) -> String {
        let english_locale = NSLocale::localeWithLocaleIdentifier(&NSString::from_str("en"));
        if let Some(name) = english_locale.localizedStringForLanguageCode(&NSString::from_str(for_code)) {
            let name = name.to_string();
            if !name.is_empty() {
                return name;
            }
        }
        swift_strings::uppercased(for_code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hints(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_hints() {
        assert_eq!(AzureLanguageHints::resolve(&[], None), (None, None));
        assert_eq!(AzureLanguageHints::resolve(&[], Some("  be exact \n")), (None, Some("be exact".to_string())));
        assert_eq!(AzureLanguageHints::resolve(&hints(&["", "  "]), Some(" \n ")), (None, None));
    }

    #[test]
    fn one_hint_pins_the_language() {
        assert_eq!(AzureLanguageHints::resolve(&hints(&["el-GR"]), None), (Some("el".to_string()), None));
        assert_eq!(
            AzureLanguageHints::resolve(&hints(&["EN_us", "en-GB"]), Some("x")),
            (Some("en".to_string()), Some("x".to_string()))
        );
    }

    #[test]
    fn several_hints_become_a_prompt() {
        assert_eq!(
            AzureLanguageHints::resolve(&hints(&["en-US", "el-GR"]), None),
            (
                None,
                Some(
                    "The audio contains speech in English and Greek. Transcribe each utterance in its original language using the original script — do not translate."
                        .to_string()
                )
            )
        );
        let (language, prompt) = AzureLanguageHints::resolve(&hints(&["en", "el", "de"]), Some("Names: Ntakker."));
        assert_eq!(language, None);
        assert_eq!(
            prompt.unwrap(),
            "Names: Ntakker.\n\nThe audio contains speech in English, Greek, and German. Transcribe each utterance in its original language using the original script — do not translate."
        );
    }

    #[test]
    fn canonicalise_dedupes_in_order() {
        assert_eq!(AzureLanguageHints::canonicalise(&hints(&[" el-GR", "EL", "en_US", "-x", "el"])), ["el", "en"]);
    }
}
