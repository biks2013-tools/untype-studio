//! Port of `Sources/NtakkerCore/Transcription/Providers/GeminiRESTTranscriptionProvider.swift`.

use std::collections::HashSet;

use ntakker_core::{
    AnyError, AudioWAVEncoder, Logger, NtakkerError, SourceTag, StreamingTranscriptionSession, TranscriptionMode,
    TranscriptionOptions, TranscriptionProvider, Url, foundation,
};

use crate::net::http_retry_policy::{HTTPRetryError, HTTPRetryPolicy};
use crate::net::url_session::{HTTPURLResponse, URLRequest, URLSession};
use crate::providers::gemini_rest_schema as gemini_rest;

/// REST-batch transcription provider for Google Gemini.
/// One request per `transcribe` call. Stateless across calls.
#[derive(Debug, Clone)]
pub struct GeminiRESTTranscriptionProvider {
    api_key: String,
    model_id: String,
    url_session: URLSession,
    logger: Logger,
}

impl GeminiRESTTranscriptionProvider {
    /// Default model id for the REST `generateContent` endpoint.
    ///
    /// Was originally `gemini-3.1-flash-live-preview` per user direction
    /// during the plan-004 brainstorming session (2026-04-28). Empirical
    /// confirmation that same day: that model id returns HTTP 404 on the
    /// REST endpoint — it is the Live (WebSocket) API SKU, not a REST SKU.
    /// PEND-LT-6 was closed on 2026-04-28 by switching the default to
    /// `gemini-3-flash-preview`, the documented Google REST audio model
    /// per <https://ai.google.dev/gemini-api/docs/audio>. Override via
    /// `UNTYPE_STUDIO_TRANSCRIBE_MODEL` if a different model is needed.
    pub const DEFAULT_MODEL_ID: &'static str = "gemini-3-flash-preview";

    /// Same value as `DEFAULT_MODEL_ID` since we already moved to it; kept
    /// as a separate symbol for the error-mapping callsites that
    /// historically printed it as the suggested override target.
    pub const KNOWN_GOOD_FALLBACK: &'static str = "gemini-3-flash-preview";

    /// Allowed list checked at resolver time. Anything outside is logged
    /// as a warning at start but still sent through (so newer GA models
    /// can be opted into without a code change).
    pub const ALLOWED_MODEL_IDS: [&'static str; 5] = [
        "gemini-3.1-flash-live-preview",
        "gemini-3-flash-preview",
        "gemini-2.5-flash",
        "gemini-2.5-pro",
        "gemini-2.0-flash",
    ];

    /// The label of the logger the Swift initializer makes when none is
    /// given.
    pub const DEFAULT_LOGGER_LABEL: &'static str = "ntakker-cli.transcription.gemini";

    pub fn new(api_key: impl Into<String>, model_id: impl Into<String>, url_session: URLSession, logger: Logger) -> Self {
        GeminiRESTTranscriptionProvider { api_key: api_key.into(), model_id: model_id.into(), url_session, logger }
    }

    // MARK: - Retry (F13 / F31)

    /// The shared REST retry policy (F31). Gemini backs off from 0.5 s;
    /// `Retry-After` is honoured up to
    /// `HTTPRetryPolicy::MAX_RETRY_AFTER_SECONDS`.
    fn retry_policy() -> HTTPRetryPolicy {
        HTTPRetryPolicy::new("gemini", [429, 500, 502, 503, 504]).base_delay(0.5)
    }

    /// POST with retries. Before F13 a single network blip cost the whole
    /// chunk — over a long session that measurably degraded transcript
    /// completeness.
    fn post_with_retries(&self, request: &URLRequest) -> Result<(Vec<u8>, HTTPURLResponse), NtakkerError> {
        match Self::retry_policy().send(request, &self.url_session, &self.logger) {
            Ok(result) => Ok(result),
            Err(HTTPRetryError::NonHTTPResponse) => {
                Err(NtakkerError::TranscriptionProviderUnavailable { reason: "non-HTTP response".to_string() })
            }
            Err(error) => Err(NtakkerError::TranscriptionProviderUnavailable {
                reason: format!(
                    "URLSession error: {error}. Try setting UNTYPE_STUDIO_TRANSCRIBE_MODEL={}.",
                    Self::KNOWN_GOOD_FALLBACK
                ),
            }),
        }
    }

    fn transcribe_impl(&self, samples: &[f32], options: &TranscriptionOptions) -> Result<String, NtakkerError> {
        let wav = AudioWAVEncoder::encode(samples);
        let base64 = base64_encoded_string(&wav);

        let mut prompt = "You are a verbatim audio transcriber. Output only the spoken text from the audio, with no preamble, no narration, no labels, no timestamps. If the audio contains no speech, output an empty string. Preserve the speaker's wording exactly.".to_string();
        if let Some(lang) = options.language_hints.first()
            && !lang.is_empty()
        {
            prompt.push_str(&format!(" Audio language: {lang}."));
        }

        let body = gemini_rest::Request {
            contents: vec![gemini_rest::Content {
                parts: vec![
                    gemini_rest::Part::Text(prompt),
                    gemini_rest::Part::InlineAudio { mime_type: "audio/wav".to_string(), base64_data: base64 },
                ],
            }],
            generation_config: gemini_rest::GenerationConfig { temperature: 0.0, candidate_count: 1 },
        };

        let Some(url) = Url::from_string(&format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
            self.model_id
        )) else {
            return Err(NtakkerError::TranscriptionProviderUnavailable {
                reason: format!("could not build URL for model {}", self.model_id),
            });
        };

        let mut request = URLRequest::new(url.absolute_string());
        request.http_method = "POST".to_string();
        request.set_value("application/json", "Content-Type");
        // F13 (EVAL 2026-06-12): the API key rides a header instead of the
        // query string — query-string keys leak into proxy logs and the
        // URL-bearing error strings this provider throws.
        request.set_value(self.api_key.as_str(), "x-goog-api-key");
        // F13: bound each attempt — the URLSession default of 60 s let one
        // stuck request pin an in-flight slot for a minute.
        request.timeout_interval = 30.0;
        request.http_body = Some(body.encode());

        let (data, http) = self.post_with_retries(&request)?;

        // TR-10: an auth failure is a configuration error no retry can
        // fix — map it so the circuit breaker trips permanently.
        if http.status_code == 401 {
            return Err(NtakkerError::TranscriptionApiKeyMissing { provider: "gemini".to_string() });
        }
        if http.status_code == 403 {
            return Err(NtakkerError::TranscriptionPermissionDenied { provider: "gemini".to_string() });
        }
        if !(200..300).contains(&http.status_code) {
            let body_text = String::from_utf8(data.clone()).unwrap_or_else(|_| "(non-utf8 body)".to_string());
            let parsed = gemini_rest::Response::decode(&data).ok();
            let google = parsed
                .and_then(|p| p.error)
                .map(|e| {
                    format!(
                        " ({} {}: {})",
                        e.status.as_deref().unwrap_or("UNKNOWN"),
                        e.code.map(|c| c.to_string()).unwrap_or_else(|| "-".to_string()),
                        e.message.as_deref().unwrap_or("no message")
                    )
                })
                .unwrap_or_default();
            let prefix: String = foundation::characters(&body_text).into_iter().take(200).collect();
            return Err(NtakkerError::TranscriptionProviderUnavailable {
                reason: format!(
                    "HTTP {}{google}. Body: {prefix}. Try setting UNTYPE_STUDIO_TRANSCRIBE_MODEL={} (per https://ai.google.dev/gemini-api/docs/audio).",
                    http.status_code,
                    Self::KNOWN_GOOD_FALLBACK
                ),
            });
        }

        let parsed = match gemini_rest::Response::decode(&data) {
            Ok(parsed) => parsed,
            Err(error) => {
                return Err(NtakkerError::TranscriptionProviderUnavailable {
                    reason: format!("response decode failed: {}", error.localized_description()),
                });
            }
        };

        let raw = parsed
            .candidates
            .as_ref()
            .and_then(|c| c.first())
            .and_then(|c| c.content.as_ref())
            .and_then(|c| c.parts.as_ref())
            .and_then(|p| p.first())
            .and_then(|p| p.text.clone())
            .unwrap_or_default();
        Ok(foundation::trimming_whitespaces_and_newlines(&raw).to_string())
    }
}

impl TranscriptionProvider for GeminiRESTTranscriptionProvider {
    fn id(&self) -> &str {
        "gemini"
    }

    fn display_name(&self) -> &str {
        "Gemini"
    }

    fn supported_modes(&self) -> HashSet<TranscriptionMode> {
        HashSet::from([TranscriptionMode::Batch])
    }

    fn transcribe(&self, samples: &[f32], _source: SourceTag, options: &TranscriptionOptions) -> Result<String, AnyError> {
        Ok(self.transcribe_impl(samples, options)?)
    }

    /// Gemini REST is a batch-only provider. Plan-005 routes streaming
    /// requests to `--transcribe apple` (Apple Speech). Any attempt to
    /// open a streaming session here surfaces a configuration-conflict
    /// error so the user is told exactly which provider to switch to.
    fn open_streaming_session(
        &self,
        _source: SourceTag,
        _options: &TranscriptionOptions,
    ) -> Result<Box<dyn StreamingTranscriptionSession>, AnyError> {
        Err(Box::new(NtakkerError::TranscriptionConfigConflict {
            reason: "Gemini REST provider does not support streaming; use --transcribe apple for streaming".to_string(),
        }))
    }
}

/// `data.base64EncodedString()`: the standard alphabet, padded, on one
/// line.
pub(crate) fn base64_encoded_string(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(ALPHABET[(b0 >> 2) as usize] as char);
        out.push(ALPHABET[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(b2 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_rfc4648_vectors() {
        for (input, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64_encoded_string(input.as_bytes()), expected);
        }
        assert_eq!(base64_encoded_string(&[0xFB, 0xFF, 0xFE]), "+//+");
    }

    #[test]
    fn constants() {
        assert_eq!(GeminiRESTTranscriptionProvider::DEFAULT_MODEL_ID, "gemini-3-flash-preview");
        assert_eq!(GeminiRESTTranscriptionProvider::KNOWN_GOOD_FALLBACK, "gemini-3-flash-preview");
        assert!(GeminiRESTTranscriptionProvider::ALLOWED_MODEL_IDS.contains(&"gemini-2.5-pro"));
        let policy = GeminiRESTTranscriptionProvider::retry_policy();
        assert_eq!(policy.base_delay, 0.5);
        assert_eq!(policy.max_attempts, 3);
        assert_eq!(policy.retryable_statuses, HashSet::from([429, 500, 502, 503, 504]));
        assert!(policy.honours_retry_after);
    }
}
