//! Port of `Sources/NtakkerCore/Transcription/TranscriptSanitizer.swift`.

use crate::foundation;

pub struct TranscriptSanitizer;

/// Common Whisper / Parakeet / Gemini hallucinations on silent or
/// non-speech input that are never a real utterance on their own — always
/// dropped.
const KNOWN_HALLUCINATIONS: [&str; 8] = [
    "thanks for watching",
    "thank you for watching",
    "thanks so much for watching",
    "you",
    "hmm",
    "uh",
    "um",
    "subtitles by the amara.org community",
];

/// Hallucinations that are ALSO genuine short replies ("yeah", "ok",
/// "thanks"). EVAL-2026-10-16 TR-7: these are dropped only when the chunk
/// was quiet (peak below `PLAUSIBLE_REPLY_MIN_PEAK`) or its level is
/// unknown; a clearly voiced chunk keeps them.
const PLAUSIBLE_REPLIES: [&str; 9] =
    ["thank you", "thanks", "bye", "bye bye", "bye-bye", "goodbye", "yeah", "okay", "ok"];

/// Leading punctuation that opens real content (`[Speaker 1]`, `(laughs)`,
/// a quotation, Spanish `¿` / `¡`) — kept by `clean` (EVAL-2026-10-16
/// TR-6). Other leading punctuation (`- `, `...`, `, `) is stripped.
const OPENING_PUNCTUATION: &str = "([{\"'«“‘¿¡";

impl TranscriptSanitizer {
    /// Energy gate threshold (≈ −40 dBFS). Samples whose peak amplitude is
    /// below this value are skipped without calling the provider — avoids
    /// billing for silence and avoids common Whisper-family hallucinations
    /// on near-silent input.
    pub const SILENCE_THRESHOLD: f32 = 0.01;

    /// Peak (≈ −26 dBFS) above which a chunk is treated as clearly voiced
    /// for the plausible replies. Well above the −40 dBFS energy gate, so
    /// near-silent chunks that slip through the gate still have their
    /// "thank you"-style hallucinations removed.
    pub const PLAUSIBLE_REPLY_MIN_PEAK: f32 = 0.05;

    /// Returns the maximum absolute value across `samples`. Returns 0 for
    /// an empty array.
    pub fn peak(samples: &[f32]) -> f32 {
        let mut p: f32 = 0.0;
        for v in samples {
            let a = v.abs();
            if a > p {
                p = a;
            }
        }
        p
    }

    /// `chunk_peak`: peak amplitude of the audio the text was transcribed
    /// from (`peak`), or `None` when unknown.
    pub fn clean(raw: &str, chunk_peak: Option<f32>) -> String {
        let mut s: &str = foundation::trimming_whitespaces_and_newlines(raw);
        // The test looks at the first unicode scalar; what goes is the
        // first `Character`.
        while let Some(first) = s.chars().next() {
            let strip = (foundation::is_punctuation(first) && !OPENING_PUNCTUATION.contains(first))
                || foundation::is_whitespace(first);
            if !strip {
                break;
            }
            let first_character = foundation::characters(s)[0];
            s = &s[first_character.len()..];
        }
        let s = foundation::trimming_whitespaces_and_newlines(s);
        let has_meaning = s.chars().any(|c| foundation::is_letter(c) || foundation::is_decimal_digit(c));
        if !has_meaning {
            return String::new();
        }

        let lowered = s.to_lowercase();
        let mut key: &str = &lowered;
        while let Some(last) = key.chars().next_back() {
            if !(foundation::is_punctuation(last) || foundation::is_whitespace(last)) {
                break;
            }
            let characters = foundation::characters(key);
            let last_character = characters[characters.len() - 1];
            key = &key[..key.len() - last_character.len()];
        }
        if KNOWN_HALLUCINATIONS.iter().any(|h| foundation::string_equal(h, key)) {
            return String::new();
        }
        if PLAUSIBLE_REPLIES.iter().any(|h| foundation::string_equal(h, key)) {
            let voiced = chunk_peak.map(|p| p >= Self::PLAUSIBLE_REPLY_MIN_PEAK).unwrap_or(false);
            if !voiced {
                return String::new();
            }
        }

        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_is_max_absolute_value() {
        assert_eq!(TranscriptSanitizer::peak(&[]), 0.0);
        assert_eq!(TranscriptSanitizer::peak(&[0.1, -0.7, 0.3]), 0.7);
        assert_eq!(TranscriptSanitizer::peak(&[f32::NAN, 0.2]), 0.2);
    }

    #[test]
    fn strips_leading_punctuation_but_keeps_openers() {
        assert_eq!(TranscriptSanitizer::clean("  - hello there. ", None), "hello there.");
        assert_eq!(TranscriptSanitizer::clean("... , so", None), "so");
        assert_eq!(TranscriptSanitizer::clean("[Speaker 1] hi", None), "[Speaker 1] hi");
        assert_eq!(TranscriptSanitizer::clean("(laughs) well", None), "(laughs) well");
        assert_eq!(TranscriptSanitizer::clean("¿Qué tal?", None), "¿Qué tal?");
        assert_eq!(TranscriptSanitizer::clean("\"quoted\"", None), "\"quoted\"");
    }

    #[test]
    fn text_without_letters_or_digits_is_dropped() {
        assert_eq!(TranscriptSanitizer::clean("", None), "");
        assert_eq!(TranscriptSanitizer::clean(" ... ", None), "");
        assert_eq!(TranscriptSanitizer::clean("(…)", None), "");
        assert_eq!(TranscriptSanitizer::clean("42", None), "42");
    }

    #[test]
    fn hallucinations() {
        assert_eq!(TranscriptSanitizer::clean("Thanks for watching!", Some(0.9)), "");
        assert_eq!(TranscriptSanitizer::clean(" You. ", Some(0.9)), "");
        assert_eq!(TranscriptSanitizer::clean("Thank you.", None), "");
        assert_eq!(TranscriptSanitizer::clean("Thank you.", Some(0.049)), "");
        assert_eq!(TranscriptSanitizer::clean("Thank you.", Some(0.05)), "Thank you.");
        assert_eq!(TranscriptSanitizer::clean("OK", Some(0.2)), "OK");
        assert_eq!(TranscriptSanitizer::clean("Thank you very much.", None), "Thank you very much.");
    }
}
