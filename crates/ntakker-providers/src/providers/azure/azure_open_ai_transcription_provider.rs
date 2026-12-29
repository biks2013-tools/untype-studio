//! Port of `Sources/NtakkerCore/Transcription/Providers/Azure/AzureOpenAITranscriptionProvider.swift`
//! — plan-007 Phase A1 §A.3.
//!
//! `TranscriptionProvider` for Azure OpenAI's REST batch
//! `gpt-4o-mini-transcribe` deployment: `MultipartFormDataBuilder` (Phase
//! 0.5) for the body, `AudioWAVEncoder` for the 16 kHz mono Int16 WAV the
//! deployment accepts.
//!
//! `supported_modes = [Batch]`. Streaming attempts fail with a
//! `TranscriptionConfigConflict` pointing the user at
//! `--transcribe azure-openai-realtime` (the Phase A2 sibling) or
//! `--transcribe apple` for the on-device option.

use std::collections::HashSet;

use ntakker_core::{
    AnyError, AudioWAVEncoder, Logger, NtakkerError, SourceTag, StreamingTranscriptionSession, TranscriptionMode,
    TranscriptionOptions, TranscriptionProvider, foundation,
};
use objc2_foundation::{NSArray, NSString, NSURL, NSURLComponents, NSURLQueryItem};

use crate::net::http_retry_policy::{HTTPRetryError, HTTPRetryPolicy};
use crate::net::multipart_form_data_builder::MultipartFormDataBuilder;
use crate::net::url_session::{HTTPURLResponse, URLRequest, URLSession};
use crate::providers::azure::azure_language_hints::AzureLanguageHints;
use crate::providers::azure::azure_open_ai_config::{AzureOpenAIConfig, url_host};
use crate::providers::azure::azure_open_ai_response::AzureOpenAIResponse;
use crate::providers::azure::azure_open_ai_stt_error::{AzureOpenAIErrorEnvelope, AzureOpenAISTTError};
use crate::providers::swift_strings;

#[derive(Debug, Clone)]
pub struct AzureOpenAITranscriptionProvider {
    config: AzureOpenAIConfig,
    url_session: URLSession,
    logger: Logger,
}

impl AzureOpenAITranscriptionProvider {
    /// 25 MB hard cap per research §5. We pre-flight before sending so the
    /// user gets a clear error instead of an opaque HTTP 413.
    pub const MAX_PAYLOAD_BYTES: usize = 25 * 1024 * 1024;

    /// The label of the logger the Swift initializer makes when none is
    /// given.
    pub const DEFAULT_LOGGER_LABEL: &'static str = "ntakker-cli.transcription.azure";

    pub fn new(config: AzureOpenAIConfig, url_session: URLSession, logger: Logger) -> Self {
        AzureOpenAITranscriptionProvider { config, url_session, logger }
    }

    fn transcribe_impl(&self, samples: &[f32], options: &TranscriptionOptions) -> Result<String, NtakkerError> {
        // 1. Encode audio (16 kHz mono Int16 WAV per `AudioWAVEncoder`).
        let wav_data = AudioWAVEncoder::encode(samples);

        // 2. Pre-flight size check (research §5).
        if wav_data.len() > Self::MAX_PAYLOAD_BYTES {
            return Err(self.map_error(AzureOpenAISTTError::FileTooLarge));
        }

        // 3. Build URL: {endpoint}/openai/deployments/{deployment}/audio/transcriptions?api-version=...
        let url = self.request_url()?;

        // 4. Build multipart body (research §3 — `model` field MUST equal
        //    deployment name on Azure).
        let mut multipart = MultipartFormDataBuilder::new();
        multipart.append_file("file", "audio.wav", "audio/wav", &wav_data);
        multipart.append_field("model", &self.config.deployment);
        multipart.append_field("response_format", "json");
        // Plan-007 follow-up (2026-04-30): map the project's `[String]`
        // hint array into Azure's single-string `language` + free-form
        // `prompt` shape. Two hints (e.g. "en,el") fold into a
        // prompt-based code-switching nudge per the OpenAI guide's
        // recommended workaround.
        let (language, prompt) =
            AzureLanguageHints::resolve(&options.language_hints, options.custom_system_instruction.as_deref());
        if let Some(lang) = language {
            multipart.append_field("language", &lang);
        }
        if let Some(prompt) = prompt
            && !prompt.is_empty()
        {
            multipart.append_field("prompt", &prompt);
        }
        let (content_type, body) = multipart.build();

        // 5. Build request.
        let mut request = URLRequest::new(url);
        request.http_method = "POST".to_string();
        request.set_value(content_type, "Content-Type");
        request.set_value(self.config.api_key.as_str(), "api-key"); // raw key, not "Bearer"
        request.timeout_interval = 60.0;

        // 6. POST with retry (research §9).
        let (data, http) = self.post_with_retries(request, body)?;

        // 7. Log diagnostic headers (research §10).
        self.log_response_headers(&http);

        // 8. Map status → AzureOpenAISTTError → NtakkerError if not 2xx.
        if !(200..300).contains(&http.status_code) {
            return Err(self.error_for_status(&http, &data));
        }

        // 9. Decode { "text": "..." }.
        match AzureOpenAIResponse::decode(&data) {
            Ok(decoded) => Ok(foundation::trimming_whitespaces_and_newlines(&decoded.text).to_string()),
            Err(_) => Err(self.map_error(AzureOpenAISTTError::UnexpectedResponse {
                status_code: http.status_code,
                body: data,
            })),
        }
    }

    /// Step 3 of `transcribe`: `URLComponents` over the endpoint, with the
    /// path and the query replaced.
    fn request_url(&self) -> Result<String, NtakkerError> {
        let endpoint = self.config.endpoint.absolute_string();
        let components = NSURL::URLWithString(&NSString::from_str(endpoint))
            .and_then(|url| NSURLComponents::componentsWithURL_resolvingAgainstBaseURL(&url, false));
        let Some(components) = components else {
            return Err(self.map_error(AzureOpenAISTTError::InvalidRequest {
                message: format!("Invalid endpoint URL: {endpoint}"),
            }));
        };
        components.setPath(Some(&NSString::from_str(&format!(
            "/openai/deployments/{}/audio/transcriptions",
            self.config.deployment
        ))));
        let item = NSURLQueryItem::queryItemWithName_value(
            &NSString::from_str("api-version"),
            Some(&NSString::from_str(&self.config.api_version)),
        );
        components.setQueryItems(Some(&NSArray::from_retained_slice(&[item])));
        match components.URL().and_then(|url| url.absoluteString()) {
            Some(url) => Ok(url.to_string()),
            None => Err(self.map_error(AzureOpenAISTTError::InvalidRequest {
                message: "Could not build Azure URL from components".to_string(),
            })),
        }
    }

    // MARK: - Internals

    /// Strip a BCP-47 region tag (`en-US` → `en`) so the form field
    /// matches Azure's ISO-639-1 expectation. Returns `None` for empty
    /// hints so the call site can skip appending the field entirely.
    /// Retained for back-compat with any direct callers; new code should
    /// use `AzureLanguageHints::resolve` instead.
    pub fn strip_bcp47_region(hint: &str) -> Option<String> {
        swift_strings::strip_bcp47_region(hint)
    }

    fn map_error(&self, azure_err: AzureOpenAISTTError) -> NtakkerError {
        azure_err.to_ntakker_error(
            &self.config.deployment,
            url_host(&self.config.endpoint).as_deref().unwrap_or("unknown"),
        )
    }

    /// Inspect the response and name the right `AzureOpenAISTTError`
    /// (Swift `throwForStatus`).
    fn error_for_status(&self, http: &HTTPURLResponse, body: &[u8]) -> NtakkerError {
        let envelope = AzureOpenAIErrorEnvelope::decode(body);
        let code = envelope.as_ref().and_then(|e| e.code.as_deref()).map(swift_strings::lowercased).unwrap_or_default();
        let message = envelope.as_ref().map(|e| e.message.clone()).unwrap_or_else(|| "(no message)".to_string());

        let error = match http.status_code {
            400 => {
                if code == "file_too_large" {
                    AzureOpenAISTTError::FileTooLarge
                } else if code == "invalid_audio_format" || code == "unsupported_format" {
                    AzureOpenAISTTError::UnsupportedAudioFormat
                } else {
                    AzureOpenAISTTError::InvalidRequest { message }
                }
            }
            401 => AzureOpenAISTTError::InvalidApiKey,
            403 => AzureOpenAISTTError::PermissionDenied,
            404 => AzureOpenAISTTError::DeploymentNotFound,
            408 => AzureOpenAISTTError::NetworkTimeout,
            413 => AzureOpenAISTTError::FileTooLarge,
            415 => AzureOpenAISTTError::UnsupportedAudioFormat,
            429 => AzureOpenAISTTError::RateLimited { retry_after_sec: Self::parse_retry_after_seconds(http) },
            500 | 503 => AzureOpenAISTTError::ServerError { status_code: http.status_code },
            _ => AzureOpenAISTTError::UnexpectedResponse { status_code: http.status_code, body: body.to_vec() },
        };
        self.map_error(error)
    }

    /// Plan-007 §A.3 / research §9 retry policy, via the shared
    /// `HTTPRetryPolicy` (F31): up to 3 attempts, `Retry-After` on 429
    /// (capped, TR-16), exponential backoff with ±20 % jitter on 408 / 500
    /// / 503 / transient `URLError`s.
    fn retry_policy() -> HTTPRetryPolicy {
        HTTPRetryPolicy::new("azure", [408, 429, 500, 503])
    }

    fn post_with_retries(&self, request: URLRequest, body: Vec<u8>) -> Result<(Vec<u8>, HTTPURLResponse), NtakkerError> {
        let mut send_request = request;
        send_request.http_body = Some(body);
        match Self::retry_policy().send(&send_request, &self.url_session, &self.logger) {
            Ok(result) => Ok(result),
            Err(HTTPRetryError::NonHTTPResponse) => {
                Err(self.map_error(AzureOpenAISTTError::UnexpectedResponse { status_code: -1, body: Vec::new() }))
            }
            Err(HTTPRetryError::URLError(err)) => Err(self.map_error(AzureOpenAISTTError::NetworkError { underlying: err })),
        }
    }

    fn parse_retry_after_seconds(http: &HTTPURLResponse) -> Option<f64> {
        foundation::parse_double(http.value("Retry-After")?)
    }

    /// Surface the response headers research §10 calls out as
    /// support-correlation values. Logged at debug level so they don't
    /// noise up the default log volume.
    fn log_response_headers(&self, http: &HTTPURLResponse) {
        let interesting =
            ["apim-request-id", "x-request-id", "x-ms-region", "x-ratelimit-remaining-requests", "x-ratelimit-remaining-tokens"];
        let mut pieces: Vec<String> = Vec::new();
        for key in interesting {
            if let Some(value) = http.value(key) {
                pieces.push(format!("{key}={value}"));
            }
        }
        if !pieces.is_empty() {
            log::debug!(target: self.logger.label(), "azure: response headers {}", pieces.join(" "));
        }
    }
}

impl TranscriptionProvider for AzureOpenAITranscriptionProvider {
    fn id(&self) -> &str {
        "azure"
    }

    fn display_name(&self) -> &str {
        "Azure OpenAI"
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
            reason: "Azure provider does not support streaming in batch mode (use --transcribe azure-openai-realtime for the realtime WebSocket variant, or --transcribe apple for on-device streaming)".to_string(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ntakker_core::Url;

    fn provider(endpoint: &str, deployment: &str, version: &str) -> AzureOpenAITranscriptionProvider {
        let config = AzureOpenAIConfig::new(Url::from_string(endpoint).unwrap(), deployment, version, "k", None).unwrap();
        AzureOpenAITranscriptionProvider::new(config, URLSession::shared(), Logger::new("t"))
    }

    #[test]
    fn url_has_the_deployment_in_the_path() {
        assert_eq!(
            provider("https://r.openai.azure.com", "gpt-4o-mini-transcribe", "2025-04-01-preview").request_url().unwrap(),
            "https://r.openai.azure.com/openai/deployments/gpt-4o-mini-transcribe/audio/transcriptions?api-version=2025-04-01-preview"
        );
    }

    #[test]
    fn endpoint_path_and_query_are_replaced() {
        assert_eq!(
            provider("https://r.openai.azure.com:8443/base/?x=1", "d", "v").request_url().unwrap(),
            "https://r.openai.azure.com:8443/openai/deployments/d/audio/transcriptions?api-version=v"
        );
    }

    #[test]
    fn constants() {
        assert_eq!(AzureOpenAITranscriptionProvider::MAX_PAYLOAD_BYTES, 26_214_400);
        let policy = AzureOpenAITranscriptionProvider::retry_policy();
        assert_eq!(policy.retryable_statuses, HashSet::from([408, 429, 500, 503]));
        assert_eq!((policy.max_attempts, policy.base_delay, policy.honours_retry_after), (3, 1.0, true));
    }
}
