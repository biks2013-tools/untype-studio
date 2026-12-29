//! Port of `Sources/NtakkerCore/Transcription/Providers/ElevenLabs/ElevenLabsConfig.swift`
//! — plan-007 Phase B §B.2.

use std::collections::HashSet;

use jiff::Timestamp;
use ntakker_core::{NtakkerError, foundation};

use crate::providers::swift_strings;

#[derive(Debug, Clone, PartialEq)]
pub struct ElevenLabsConfig {
    /// `ELEVENLABS_API_KEY`. Sent in the `xi-api-key` header.
    pub api_key: String,

    /// Model id (`scribe_v2` default; `scribe_v1` accepted for older
    /// accounts).
    pub model_id: String,

    /// Optional ISO-639-1 (`en`) or ISO-639-3 (`eng`) language code.
    /// `None` lets ElevenLabs auto-detect.
    pub language_code: Option<String>,

    /// Plan-007 §B.7 — speaker-attribution toggle.
    pub diarize: bool,

    /// Plan-007 §B.7 — tag non-speech audio events (`(laughter)` etc.).
    pub tag_audio_events: bool,

    /// Plan-007 §B.7 — optional 1..32 speaker count hint.
    pub num_speakers: Option<i64>,

    /// Plan-007 §B.7 — `pcm_s16le_16` (low-latency fast-path) or `other`.
    /// Always-on `pcm_s16le_16` per §13 EL-3 because `AudioWAVEncoder`
    /// always produces matching bytes.
    pub file_format: String,

    /// Plan-007 §B.7 — entity-detection mode (`pii` | `phi` | `pci` |
    /// `all`). `None` = off (+30% surcharge applies when set, which is why
    /// §13 EL-2 picks off as the v1 default).
    pub entity_detection: Option<String>,

    /// 2026-05-01 — `keyterms[]` form-field added by ElevenLabs on
    /// 2026-01-12. Each value biases the model toward the supplied
    /// vocabulary; useful for disambiguating a bilingual recording (Greek
    /// + English) where the model would otherwise drift into neighbouring
    /// languages (Italian, French) on phonetic confusion. Hard limits per
    /// the keyterm-prompting guide: at most 50 entries, each at most 20
    /// characters. An empty list means "no keyterms" (the form-field is
    /// simply not sent).
    pub keyterms: Vec<String>,

    /// Plan-007 §B.7 — optional ISO-8601 expiry for the API key.
    pub api_key_expires_at: Option<Timestamp>,
}

impl ElevenLabsConfig {
    pub const DEFAULT_MODEL_ID: &'static str = "scribe_v2";
    pub const MAX_KEYTERMS: usize = 50;
    pub const MAX_KEYTERM_LENGTH: usize = 20;

    /// The Swift initializer. (Its argument defaults — `scribe_v2`, no
    /// language, `diarize: false`, `tagAudioEvents: true`, `pcm_s16le_16`,
    /// no keyterms — are not used by the factory, which passes every
    /// argument.)
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        api_key: &str,
        model_id: &str,
        language_code: Option<String>,
        diarize: bool,
        tag_audio_events: bool,
        num_speakers: Option<i64>,
        file_format: &str,
        entity_detection: Option<String>,
        keyterms: &[String],
        api_key_expires_at: Option<Timestamp>,
    ) -> Result<Self, NtakkerError> {
        let conflict = |reason: String| NtakkerError::TranscriptionConfigConflict { reason };
        if api_key.is_empty() {
            return Err(NtakkerError::TranscriptionApiKeyMissing { provider: "elevenlabs".to_string() });
        }
        let trimmed_model = foundation::trimming_whitespaces(model_id);
        if trimmed_model.is_empty() {
            return Err(conflict("ElevenLabs requires a model id (e.g. scribe_v2)".to_string()));
        }
        if let Some(n) = num_speakers
            && !(1..=32).contains(&n)
        {
            return Err(conflict(format!("ELEVENLABS_NUM_SPEAKERS must be in 1..32 (got {n})")));
        }
        let normalised_file_format = swift_strings::lowercased(file_format);
        if !["pcm_s16le_16", "other"].contains(&normalised_file_format.as_str()) {
            return Err(conflict(format!(
                "ELEVENLABS_FILE_FORMAT must be 'pcm_s16le_16' or 'other' (got '{file_format}')"
            )));
        }
        if let Some(entity_det) = &entity_detection {
            let lower = swift_strings::lowercased(entity_det);
            if !["pii", "phi", "pci", "all"].contains(&lower.as_str()) {
                return Err(conflict(format!(
                    "ELEVENLABS_ENTITY_DETECTION must be one of: pii, phi, pci, all (got '{entity_det}')"
                )));
            }
        }

        // Validate keyterms: trim each entry, drop empties, dedupe in
        // first-appearance order. Cap at MAX_KEYTERMS entries; cap each
        // entry at MAX_KEYTERM_LENGTH characters. Per ElevenLabs'
        // keyterm-prompting guide.
        let mut seen_keyterms: HashSet<String> = HashSet::new();
        let mut sanitised_keyterms: Vec<String> = Vec::new();
        for raw in keyterms {
            let trimmed = foundation::trimming_whitespaces_and_newlines(raw);
            if trimmed.is_empty() {
                continue;
            }
            let count = foundation::character_count(trimmed);
            if count > Self::MAX_KEYTERM_LENGTH {
                return Err(conflict(format!(
                    "ELEVENLABS_KEYTERMS entries must be at most {} characters (got '{trimmed}' = {count} chars)",
                    Self::MAX_KEYTERM_LENGTH
                )));
            }
            if seen_keyterms.insert(foundation::canonical_key(trimmed)) {
                sanitised_keyterms.push(trimmed.to_string());
            }
        }
        if sanitised_keyterms.len() > Self::MAX_KEYTERMS {
            return Err(conflict(format!(
                "ELEVENLABS_KEYTERMS must contain at most {} entries (got {})",
                Self::MAX_KEYTERMS,
                sanitised_keyterms.len()
            )));
        }

        Ok(ElevenLabsConfig {
            api_key: api_key.to_string(),
            model_id: trimmed_model.to_string(),
            language_code,
            diarize,
            tag_audio_events,
            num_speakers,
            file_format: normalised_file_format,
            entity_detection: entity_detection.as_deref().map(swift_strings::lowercased),
            keyterms: sanitised_keyterms,
            api_key_expires_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(
        num_speakers: Option<i64>,
        file_format: &str,
        entity_detection: Option<&str>,
        keyterms: &[&str],
    ) -> Result<ElevenLabsConfig, NtakkerError> {
        let keyterms: Vec<String> = keyterms.iter().map(|s| s.to_string()).collect();
        ElevenLabsConfig::new(
            "k",
            " scribe_v2 ",
            None,
            true,
            true,
            num_speakers,
            file_format,
            entity_detection.map(str::to_string),
            &keyterms,
            None,
        )
    }

    #[test]
    fn normalises() {
        let c = config(Some(32), "PCM_S16LE_16", Some("PII"), &[" Ntakker ", "", "Ntakker", "Αθήνα"]).unwrap();
        assert_eq!(c.model_id, "scribe_v2");
        assert_eq!(c.file_format, "pcm_s16le_16");
        assert_eq!(c.entity_detection.as_deref(), Some("pii"));
        assert_eq!(c.keyterms, ["Ntakker", "Αθήνα"]);
    }

    #[test]
    fn validation_messages() {
        let err = |r: Result<ElevenLabsConfig, NtakkerError>| r.unwrap_err().to_string();
        let p = "transcription configuration conflict: ";
        assert_eq!(err(config(Some(0), "other", None, &[])), format!("{p}ELEVENLABS_NUM_SPEAKERS must be in 1..32 (got 0)"));
        assert_eq!(err(config(Some(33), "other", None, &[])), format!("{p}ELEVENLABS_NUM_SPEAKERS must be in 1..32 (got 33)"));
        assert_eq!(
            err(config(None, "MP3", None, &[])),
            format!("{p}ELEVENLABS_FILE_FORMAT must be 'pcm_s16le_16' or 'other' (got 'MP3')")
        );
        assert_eq!(
            err(config(None, "other", Some("None"), &[])),
            format!("{p}ELEVENLABS_ENTITY_DETECTION must be one of: pii, phi, pci, all (got 'None')")
        );
        assert_eq!(
            err(config(None, "other", None, &["123456789012345678901"])),
            format!("{p}ELEVENLABS_KEYTERMS entries must be at most 20 characters (got '123456789012345678901' = 21 chars)")
        );
        let many: Vec<String> = (0..51).map(|i| format!("t{i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(
            err(config(None, "other", None, &many)),
            format!("{p}ELEVENLABS_KEYTERMS must contain at most 50 entries (got 51)")
        );
        assert_eq!(
            ElevenLabsConfig::new("", "m", None, true, true, None, "other", None, &[], None).unwrap_err(),
            NtakkerError::TranscriptionApiKeyMissing { provider: "elevenlabs".to_string() }
        );
        assert_eq!(
            err(ElevenLabsConfig::new("k", "  ", None, true, true, None, "other", None, &[], None)),
            format!("{p}ElevenLabs requires a model id (e.g. scribe_v2)")
        );
    }
}
