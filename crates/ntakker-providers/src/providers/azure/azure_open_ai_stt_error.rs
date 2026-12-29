//! Port of `Sources/NtakkerCore/Transcription/Providers/Azure/AzureOpenAISTTError.swift`
//! — plan-007 Phase A1 §A.4.
//!
//! Provider-internal error enum mapped to `NtakkerError` at the call site
//! (so the `NtakkerError` surface stays unchanged — see plan-007 §4.4 /
//! §A.4 mapping table).

use ntakker_core::NtakkerError;

use crate::net::http_retry_policy::c_format_fixed;
use crate::net::url_session::URLError;
use crate::providers::json_decoding as json;

#[derive(Debug, Clone, PartialEq)]
pub enum AzureOpenAISTTError {
    /// 401
    InvalidApiKey,
    /// 403
    PermissionDenied,
    /// 404 / DeploymentNotFound
    DeploymentNotFound,
    /// 413 or 400/file_too_large
    FileTooLarge,
    /// 415 or 400/invalid_audio_format
    UnsupportedAudioFormat,
    /// other 400s
    InvalidRequest { message: String },
    /// 429
    RateLimited { retry_after_sec: Option<f64> },
    /// 408
    NetworkTimeout,
    /// 500, 503
    ServerError { status_code: i64 },
    /// URLError
    NetworkError { underlying: URLError },
    UnexpectedResponse { status_code: i64, body: Vec<u8> },
}

impl AzureOpenAISTTError {
    /// Translate to the project's user-facing `NtakkerError`. Lives on the
    /// provider-internal type so the cross-walk is colocated with the
    /// cases. Plan-007 §A.4 mapping.
    pub fn to_ntakker_error(&self, deployment: &str, host: &str) -> NtakkerError {
        let unavailable = |reason: String| NtakkerError::TranscriptionProviderUnavailable { reason };
        match self {
            AzureOpenAISTTError::InvalidApiKey => {
                NtakkerError::TranscriptionApiKeyMissing { provider: "azure".to_string() }
            }
            AzureOpenAISTTError::PermissionDenied => {
                NtakkerError::TranscriptionPermissionDenied { provider: "azure".to_string() }
            }
            AzureOpenAISTTError::DeploymentNotFound => NtakkerError::TranscriptionConfigConflict {
                reason: format!(
                    "Azure deployment '{deployment}' not found in resource '{host}' (verify the deployment name in the Azure portal)"
                ),
            },
            AzureOpenAISTTError::FileTooLarge => {
                unavailable("Audio chunk exceeds Azure's 25 MB limit (chunk longer than ~25 min)".to_string())
            }
            AzureOpenAISTTError::UnsupportedAudioFormat => unavailable(
                "Audio format not accepted by Azure (CAF must be converted to WAV/M4A first)".to_string(),
            ),
            AzureOpenAISTTError::InvalidRequest { message } => unavailable(format!("Azure rejected request: {message}")),
            AzureOpenAISTTError::RateLimited { retry_after_sec } => {
                let retry_str = retry_after_sec.map(|v| c_format_fixed(v, 1)).unwrap_or_else(|| "unknown".to_string());
                unavailable(format!(
                    "Azure rate-limited (retry after {retry_str}s); reduce concurrency or upgrade tier"
                ))
            }
            AzureOpenAISTTError::NetworkTimeout => unavailable("Azure read timeout; transient".to_string()),
            AzureOpenAISTTError::ServerError { status_code } => {
                unavailable(format!("Azure server error {status_code}; transient"))
            }
            AzureOpenAISTTError::NetworkError { underlying } => {
                unavailable(format!("Azure unreachable: {}", underlying.localized_description))
            }
            AzureOpenAISTTError::UnexpectedResponse { status_code, .. } => {
                unavailable(format!("Unexpected Azure response (HTTP {status_code})"))
            }
        }
    }
}

/// Decodable Azure error envelope. Two variants per research §7:
///   * Format A — API layer: `{ "error": { "code", "message", … } }`
///   * Format B — APIM layer: `{ "statusCode", "message" }`
///
/// `decode` tries A first then falls back to B; either yields a
/// `(code, message)` pair for the call site to inspect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AzureOpenAIErrorEnvelope {
    pub code: Option<String>,
    pub message: String,
}

impl AzureOpenAIErrorEnvelope {
    pub fn decode(data: &[u8]) -> Option<AzureOpenAIErrorEnvelope> {
        let value = json::parse(data).ok()?;
        // Format A
        let format_a = || -> json::Decoded<AzureOpenAIErrorEnvelope> {
            let map = json::keyed(&value)?;
            json::decode_nested(map, "error", |inner| {
                let inner = json::keyed(inner)?;
                let code = json::decode_string_if_present(inner, "code")?;
                let message = json::decode_string_if_present(inner, "message")?;
                json::decode_string_if_present(inner, "type")?;
                json::decode_string_if_present(inner, "param")?;
                Ok(AzureOpenAIErrorEnvelope { code, message: message.unwrap_or_default() })
            })
        };
        if let Ok(parsed) = format_a() {
            return Some(parsed);
        }
        // Format B
        let format_b = || -> json::Decoded<AzureOpenAIErrorEnvelope> {
            let map = json::keyed(&value)?;
            let status_code = json::decode_int_if_present(map, "statusCode")?;
            let message = json::decode_string(map, "message")?;
            Ok(AzureOpenAIErrorEnvelope { code: status_code.map(|c| c.to_string()), message })
        };
        format_b().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope(code: Option<&str>, message: &str) -> Option<AzureOpenAIErrorEnvelope> {
        Some(AzureOpenAIErrorEnvelope { code: code.map(str::to_string), message: message.to_string() })
    }

    #[test]
    fn format_a() {
        assert_eq!(
            AzureOpenAIErrorEnvelope::decode(br#"{"error":{"code":"DeploymentNotFound","message":"nope","type":null}}"#),
            envelope(Some("DeploymentNotFound"), "nope")
        );
        assert_eq!(AzureOpenAIErrorEnvelope::decode(br#"{"error":{}}"#), envelope(None, ""));
    }

    #[test]
    fn format_b() {
        assert_eq!(
            AzureOpenAIErrorEnvelope::decode(br#"{"statusCode":401,"message":"Access denied"}"#),
            envelope(Some("401"), "Access denied")
        );
        assert_eq!(AzureOpenAIErrorEnvelope::decode(br#"{"message":"m"}"#), envelope(None, "m"));
        // A fails on the type of `code`, B takes the top-level message.
        assert_eq!(
            AzureOpenAIErrorEnvelope::decode(br#"{"error":{"code":429},"message":"slow down"}"#),
            envelope(None, "slow down")
        );
    }

    #[test]
    fn neither_format() {
        assert_eq!(AzureOpenAIErrorEnvelope::decode(b"<html>"), None);
        assert_eq!(AzureOpenAIErrorEnvelope::decode(br#"{"error":"text"}"#), None);
        assert_eq!(AzureOpenAIErrorEnvelope::decode(br#"{"statusCode":"401","message":"m"}"#), None);
        assert_eq!(AzureOpenAIErrorEnvelope::decode(b"[]"), None);
    }

    #[test]
    fn mapping() {
        let text = |e: AzureOpenAISTTError| e.to_ntakker_error("dep", "r.openai.azure.com").to_string();
        assert_eq!(
            text(AzureOpenAISTTError::DeploymentNotFound),
            "transcription configuration conflict: Azure deployment 'dep' not found in resource 'r.openai.azure.com' (verify the deployment name in the Azure portal)"
        );
        assert_eq!(
            text(AzureOpenAISTTError::RateLimited { retry_after_sec: Some(2.25) }),
            "transcription provider unavailable: Azure rate-limited (retry after 2.2s); reduce concurrency or upgrade tier"
        );
        assert_eq!(
            text(AzureOpenAISTTError::RateLimited { retry_after_sec: None }),
            "transcription provider unavailable: Azure rate-limited (retry after unknowns); reduce concurrency or upgrade tier"
        );
        assert_eq!(
            text(AzureOpenAISTTError::NetworkError { underlying: URLError::new(URLError::TIMED_OUT) }),
            "transcription provider unavailable: Azure unreachable: The request timed out."
        );
        assert_eq!(
            text(AzureOpenAISTTError::UnexpectedResponse { status_code: -1, body: Vec::new() }),
            "transcription provider unavailable: Unexpected Azure response (HTTP -1)"
        );
    }
}
