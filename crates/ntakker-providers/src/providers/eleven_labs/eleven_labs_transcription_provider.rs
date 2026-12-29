//! Port of `Sources/NtakkerCore/Transcription/Providers/ElevenLabs/ElevenLabsTranscriptionProvider.swift`
//! — plan-007 Phase B §B.3.

use std::collections::{HashMap, HashSet};

use ntakker_core::{
    AnyError, AudioWAVEncoder, Logger, NtakkerError, SourceTag, StreamingTranscriptionSession, TranscriptionMode,
    TranscriptionOptions, TranscriptionProvider, foundation,
};

use crate::net::http_retry_policy::{HTTPRetryError, HTTPRetryPolicy};
use crate::net::multipart_form_data_builder::MultipartFormDataBuilder;
use crate::net::url_session::{HTTPURLResponse, URLRequest, URLSession};
use crate::providers::eleven_labs::eleven_labs_config::ElevenLabsConfig;
use crate::providers::eleven_labs::eleven_labs_response::{ElevenLabsResponse, Word};
use crate::providers::eleven_labs::eleven_labs_stt_error::{ElevenLabsErrorEnvelope, ElevenLabsSTTError};
use crate::providers::swift_strings;

#[derive(Debug, Clone)]
pub struct ElevenLabsTranscriptionProvider {
    config: ElevenLabsConfig,
    url_session: URLSession,
    logger: Logger,
}

impl ElevenLabsTranscriptionProvider {
    /// 3 GB hard cap per research §9.3. Pre-flight before sending so the
    /// user gets a clear error rather than an opaque HTTP 413.
    pub const MAX_PAYLOAD_BYTES: usize = 3 * 1024 * 1024 * 1024;

    /// 100 ms minimum per research §9.3 (`audio_too_short`).
    pub const MIN_DURATION_SECONDS: f64 = 0.1;

    /// 4.5 hour maximum per research §9.3 (`audio_too_long`).
    pub const MAX_DURATION_SECONDS: f64 = 4.5 * 3600.0;

    /// Endpoint URL — fixed; ElevenLabs has no per-region routing today.
    pub const ENDPOINT: &'static str = "https://api.elevenlabs.io/v1/speech-to-text";

    /// The label of the logger the Swift initializer makes when none is
    /// given.
    pub const DEFAULT_LOGGER_LABEL: &'static str = "ntakker-cli.transcription.elevenlabs";

    pub fn new(config: ElevenLabsConfig, url_session: URLSession, logger: Logger) -> Self {
        ElevenLabsTranscriptionProvider { config, url_session, logger }
    }

    fn transcribe_impl(&self, samples: &[f32], options: &TranscriptionOptions) -> Result<String, NtakkerError> {
        let label = self.logger.label();

        // 1. Encode 16 kHz mono Int16 WAV (matches `pcm_s16le_16`
        //    fast-path contract per §13 EL-3).
        let wav_data = AudioWAVEncoder::encode(samples);

        // 2. Pre-flight (research §9.3).
        if wav_data.len() > Self::MAX_PAYLOAD_BYTES {
            return Err(ElevenLabsSTTError::FileTooLarge.to_ntakker_error());
        }
        let duration_sec = samples.len() as f64 / 16_000.0;
        if duration_sec < Self::MIN_DURATION_SECONDS {
            // Sub-100 ms chunk — short-circuit to empty transcript per
            // §B.3 step 2; do not waste a request.
            return Ok(String::new());
        }
        if duration_sec > Self::MAX_DURATION_SECONDS {
            return Err(ElevenLabsSTTError::AudioTooLong.to_ntakker_error());
        }

        // 3. Build multipart body (research §3 + §B.3).
        let mut multipart = MultipartFormDataBuilder::new();
        multipart.append_field("model_id", &self.config.model_id);
        multipart.append_field("file_format", &self.config.file_format);
        multipart.append_file("file", "audio.wav", "audio/wav", &wav_data);
        // Language-code policy — research note 2026-05 (see
        // `docs/reference/elevenlabs-scribe-multilang-diarization-2026-05.md`):
        //   * ElevenLabs has NO multi-language allow-list — `language_code`
        //     is a single string and acts as a SOFT hint.
        //   * Setting `language_code=el` for bilingual Greek+English audio
        //     biases the model so heavily it sometimes drops the English
        //     turns. Our user wants both.
        //   * The official guidance for code-switching content is to omit
        //     `language_code` and let auto-detect handle it.
        // Therefore:
        //   * Explicit `ELEVENLABS_LANGUAGE_CODE` env override (carried in
        //     `config.language_code`) ALWAYS wins.
        //   * Otherwise: send `language_code` only when the user picked
        //     EXACTLY ONE language hint; ≥2 hints → omit (auto-detect
        //     code-switching mode).
        let single_hint = if options.language_hints.len() == 1 {
            options.language_hints.first().and_then(|hint| Self::strip_bcp47_region(hint))
        } else {
            None
        };
        if let Some(lang_config) = self.config.language_code.as_deref().filter(|code| !code.is_empty()) {
            multipart.append_field("language_code", lang_config);
            log::info!(target: label, "elevenlabs: pinning language_code='{lang_config}' (explicit env override)");
        } else if let Some(single) = single_hint {
            multipart.append_field("language_code", &single);
            log::info!(target: label, "elevenlabs: pinning language_code='{single}' (single hint)");
        } else if options.language_hints.len() >= 2 {
            let stripped = options
                .language_hints
                .iter()
                .filter_map(|hint| Self::strip_bcp47_region(hint))
                .collect::<Vec<_>>()
                .join(",");
            log::info!(
                target: label,
                "elevenlabs: omitting language_code — {} hints ({stripped}) → auto-detect code-switching mode (ElevenLabs has no hard language allow-list).",
                options.language_hints.len()
            );
        }
        if self.config.diarize {
            multipart.append_field("diarize", "true");
        }
        if let Some(n) = self.config.num_speakers {
            multipart.append_field("num_speakers", &n.to_string());
        }
        // `keyterms` form-field — bias the model toward target vocabulary
        // (added 2026-01-12 to Scribe v2). Limits per the keyterm-prompting
        // guide: ≤50 entries, each ≤20 chars. `ElevenLabsConfig` already
        // enforces those limits at construction time.
        for term in &self.config.keyterms {
            multipart.append_field("keyterms", term);
        }
        multipart.append_field("tag_audio_events", if self.config.tag_audio_events { "true" } else { "false" });
        if let Some(entity_det) = &self.config.entity_detection {
            multipart.append_field("entity_detection", entity_det);
        }
        let (content_type, body) = multipart.build();

        // 4. Build request (research §2 — `xi-api-key` header).
        let mut request = URLRequest::new(Self::ENDPOINT);
        request.http_method = "POST".to_string();
        request.set_value(content_type, "Content-Type");
        request.set_value(self.config.api_key.as_str(), "xi-api-key");
        request.timeout_interval = 120.0; // batch transcripts can run several minutes

        // 5. POST with retry policy (research §8).
        let (data, http) = self.post_with_retries(request, body)?;

        // 6. Diagnostic headers (research §9.1).
        self.log_response_headers(&http);

        // 7. Map status → typed error → NtakkerError.
        if !(200..300).contains(&http.status_code) {
            return Err(Self::error_for_status(&http, &data));
        }

        // 8. Decode response.
        match ElevenLabsResponse::decode(&data) {
            Ok(decoded) => {
                // When diarization is on AND the response actually carried
                // per-word `speaker_id`s, format the transcript as
                // `[Speaker N] …` turns instead of returning the flat
                // `decoded.text` (which discards the speaker information
                // entirely — the visible "wall of text" bug from
                // 2026-05-01).
                if self.config.diarize
                    && let Some(words) = &decoded.words
                    && words.iter().any(|word| word.speaker_id.is_some())
                {
                    return Ok(Self::format_diarized_transcript(words));
                }
                Ok(foundation::trimming_whitespaces_and_newlines(&decoded.text).to_string())
            }
            Err(error) => Err(ElevenLabsSTTError::DecodingFailure {
                underlying: error.localized_description().to_string(),
            }
            .to_ntakker_error()),
        }
    }

    /// Group consecutive `words[]` entries by `speaker_id` and emit a
    /// `[Speaker N] …` line per turn. Re-numbers ElevenLabs' opaque
    /// speaker labels (`speaker_0`, `speaker_1`, …) into 1-based,
    /// human-friendly indices in first-appearance order. Words with no
    /// `speaker_id` (e.g. `audio_event` rows or rare untagged segments)
    /// attach to the most recent speaker rather than breaking the turn.
    /// Spacing rows ("type":"spacing") are preserved to keep punctuation
    /// natural.
    pub fn format_diarized_transcript(words: &[Word]) -> String {
        struct Turn {
            speaker_label: String,
            pieces: Vec<String>,
        }
        let mut turns: Vec<Turn> = Vec::new();
        let mut label_by_raw_speaker: HashMap<String, String> = HashMap::new();
        let mut next_label_number = 1;

        // Convert ElevenLabs' opaque `speaker_0` → `Speaker 1`, etc., in
        // first-appearance order so the user sees consistent numbering
        // across recordings.
        let mut label = |raw: Option<&str>| -> Option<String> {
            let raw = raw?;
            let key = foundation::canonical_key(raw);
            if let Some(existing) = label_by_raw_speaker.get(&key) {
                return Some(existing.clone());
            }
            let label = format!("Speaker {next_label_number}");
            next_label_number += 1;
            label_by_raw_speaker.insert(key, label.clone());
            Some(label)
        };

        for word in words {
            let resolved = label(word.speaker_id.as_deref());
            match (turns.last_mut(), resolved) {
                (None, Some(lbl)) => turns.push(Turn { speaker_label: lbl, pieces: vec![word.text.clone()] }),
                // First word has no speaker_id — bucket under "Unknown" so
                // we don't drop it.
                (None, None) => {
                    turns.push(Turn { speaker_label: "Speaker ?".to_string(), pieces: vec![word.text.clone()] })
                }
                (Some(last), Some(lbl)) => {
                    if last.speaker_label == lbl {
                        last.pieces.push(word.text.clone());
                    } else {
                        turns.push(Turn { speaker_label: lbl, pieces: vec![word.text.clone()] });
                    }
                }
                (Some(last), None) => last.pieces.push(word.text.clone()),
            }
        }

        let lines: Vec<String> = turns
            .iter()
            .map(|turn| {
                let joined = turn.pieces.concat();
                let body = foundation::trimming_whitespaces_and_newlines(&joined);
                format!("[{}] {body}", turn.speaker_label)
            })
            .collect();
        lines.join("\n")
    }

    // MARK: - Internals

    pub fn strip_bcp47_region(hint: &str) -> Option<String> {
        swift_strings::strip_bcp47_region(hint)
    }

    /// Swift `throwForStatus`.
    fn error_for_status(http: &HTTPURLResponse, body: &[u8]) -> NtakkerError {
        let envelope = ElevenLabsErrorEnvelope::decode(body);
        let status =
            envelope.as_ref().and_then(|e| e.detail.status.as_deref()).map(swift_strings::lowercased).unwrap_or_default();
        let message =
            envelope.as_ref().and_then(|e| e.detail.message.clone()).unwrap_or_else(|| "(no message)".to_string());

        let error = match http.status_code {
            400 => match status.as_str() {
                "audio_too_short" => ElevenLabsSTTError::AudioTooShort,
                "invalid_audio_format" | "invalid_file_type" => ElevenLabsSTTError::UnsupportedFormat,
                _ => ElevenLabsSTTError::InvalidParameter { field: status, message },
            },
            401 => ElevenLabsSTTError::InvalidApiKey,
            402 => ElevenLabsSTTError::InsufficientCredits,
            403 => ElevenLabsSTTError::PlanFeatureGate { feature: status },
            413 => ElevenLabsSTTError::FileTooLarge,
            422 => match status.as_str() {
                "audio_too_long" => ElevenLabsSTTError::AudioTooLong,
                "invalid_audio_format" => ElevenLabsSTTError::UnsupportedFormat,
                _ => ElevenLabsSTTError::InvalidParameter { field: status, message },
            },
            429 => {
                if status == "concurrent_limit_exceeded" {
                    ElevenLabsSTTError::ConcurrentLimitExceeded
                } else {
                    ElevenLabsSTTError::RateLimited { retry_after_sec: None }
                }
            }
            500 | 503 => ElevenLabsSTTError::ServerError { code: http.status_code },
            _ => ElevenLabsSTTError::InvalidParameter {
                field: status,
                message: format!("HTTP {}: {message}", http.status_code),
            },
        };
        error.to_ntakker_error()
    }

    /// Plan-007 §B.3 retry policy, via the shared `HTTPRetryPolicy` (F31):
    /// 3 attempts max, exponential backoff with ±20 % jitter (1, 2, 4 s).
    /// ElevenLabs does NOT return `Retry-After` headers (research §8
    /// footnote). Retry only on 429 (`rate_limit_exceeded`,
    /// `system_busy`), 500, 503, and transient `URLError`. **Never** retry
    /// `concurrent_limit_exceeded` — surface immediately.
    fn retry_policy() -> HTTPRetryPolicy {
        HTTPRetryPolicy::new("elevenlabs", [429, 500, 503]).honours_retry_after(false).should_retry(|http, data| {
            if http.status_code != 429 {
                return true;
            }
            let envelope = ElevenLabsErrorEnvelope::decode(data);
            envelope.and_then(|e| e.detail.status).map(|s| swift_strings::lowercased(&s)).as_deref()
                != Some("concurrent_limit_exceeded")
        })
    }

    fn post_with_retries(&self, request: URLRequest, body: Vec<u8>) -> Result<(Vec<u8>, HTTPURLResponse), NtakkerError> {
        let mut send_request = request;
        send_request.http_body = Some(body);
        match Self::retry_policy().send(&send_request, &self.url_session, &self.logger) {
            Ok(result) => Ok(result),
            // `NSError(domain: "ElevenLabs", code: -1).localizedDescription`.
            Err(HTTPRetryError::NonHTTPResponse) => Err(ElevenLabsSTTError::NetworkFailure {
                underlying: "The operation couldn’t be completed. (ElevenLabs error -1.)".to_string(),
            }
            .to_ntakker_error()),
            Err(HTTPRetryError::URLError(err)) => {
                Err(ElevenLabsSTTError::NetworkFailure { underlying: err.localized_description }.to_ntakker_error())
            }
        }
    }

    fn log_response_headers(&self, http: &HTTPURLResponse) {
        let interesting = ["current-concurrent-requests", "maximum-concurrent-requests", "request-id"];
        let mut pieces: Vec<String> = Vec::new();
        for key in interesting {
            if let Some(value) = http.value(key) {
                pieces.push(format!("{key}={value}"));
            }
        }
        if !pieces.is_empty() {
            log::debug!(target: self.logger.label(), "elevenlabs: response headers {}", pieces.join(" "));
        }
    }
}

impl TranscriptionProvider for ElevenLabsTranscriptionProvider {
    fn id(&self) -> &str {
        "elevenlabs"
    }

    fn display_name(&self) -> &str {
        "ElevenLabs Scribe v2"
    }

    fn supported_modes(&self) -> HashSet<TranscriptionMode> {
        HashSet::from([TranscriptionMode::Batch])
    }

    fn transcribe(&self, samples: &[f32], _source: SourceTag, options: &TranscriptionOptions) -> Result<String, AnyError> {
        Ok(self.transcribe_impl(samples, options)?)
    }

    fn open_streaming_session(
        &self,
        _source: SourceTag,
        _options: &TranscriptionOptions,
    ) -> Result<Box<dyn StreamingTranscriptionSession>, AnyError> {
        Err(Box::new(NtakkerError::TranscriptionConfigConflict {
            reason: "ElevenLabs provider does not support streaming in v1 (scribe_v2_realtime is deferred to a future plan). Use --transcribe apple for streaming.".to_string(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, kind: &str, speaker: Option<&str>) -> Word {
        Word { text: text.to_string(), start: 0.0, end: 0.0, r#type: kind.to_string(), speaker_id: speaker.map(str::to_string) }
    }

    #[test]
    fn turns_are_numbered_in_first_appearance_order() {
        let words = [
            word("Hello", "word", Some("speaker_1")),
            word(" ", "spacing", Some("speaker_1")),
            word("there.", "word", Some("speaker_1")),
            word(" ", "spacing", Some("speaker_0")),
            word("Γειά", "word", Some("speaker_0")),
            word(" ", "spacing", None),
            word("(laughter)", "audio_event", None),
            word(" ", "spacing", Some("speaker_1")),
            word("Bye.", "word", Some("speaker_1")),
        ];
        assert_eq!(
            ElevenLabsTranscriptionProvider::format_diarized_transcript(&words),
            "[Speaker 1] Hello there.\n[Speaker 2] Γειά (laughter)\n[Speaker 1] Bye."
        );
    }

    #[test]
    fn leading_words_without_a_speaker() {
        let words = [word("(music)", "audio_event", None), word(" ", "spacing", None), word("Hi", "word", Some("a"))];
        assert_eq!(
            ElevenLabsTranscriptionProvider::format_diarized_transcript(&words),
            "[Speaker ?] (music)\n[Speaker 1] Hi"
        );
        assert_eq!(ElevenLabsTranscriptionProvider::format_diarized_transcript(&[]), "");
    }

    #[test]
    fn constants() {
        assert_eq!(ElevenLabsTranscriptionProvider::MAX_PAYLOAD_BYTES, 3_221_225_472);
        assert_eq!(ElevenLabsTranscriptionProvider::MIN_DURATION_SECONDS, 0.1);
        assert_eq!(ElevenLabsTranscriptionProvider::MAX_DURATION_SECONDS, 16_200.0);
        let policy = ElevenLabsTranscriptionProvider::retry_policy();
        assert_eq!(policy.retryable_statuses, HashSet::from([429, 500, 503]));
        assert_eq!((policy.max_attempts, policy.base_delay, policy.honours_retry_after), (3, 1.0, false));
        let response = |status| HTTPURLResponse { status_code: status, header_fields: Vec::new() };
        let concurrent = br#"{"detail":{"status":"Concurrent_Limit_Exceeded","message":"m"}}"#;
        assert!(!(policy.should_retry)(&response(429), concurrent));
        assert!((policy.should_retry)(&response(429), br#"{"detail":{"status":"system_busy"}}"#));
        assert!((policy.should_retry)(&response(429), b"not json"));
        assert!((policy.should_retry)(&response(503), concurrent));
    }
}
