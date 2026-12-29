//! Port of `Sources/NtakkerCore/Transcription/Providers/ElevenLabs/ElevenLabsSTTError.swift`
//! — plan-007 Phase B §B.4.

use ntakker_core::NtakkerError;

use crate::providers::json_decoding as json;

#[derive(Debug, Clone, PartialEq)]
pub enum ElevenLabsSTTError {
    /// 401
    InvalidApiKey,
    /// 402
    InsufficientCredits,
    /// 403
    PlanFeatureGate { feature: String },
    /// 413 (> 3 GB)
    FileTooLarge,
    /// 422 audio_too_long
    AudioTooLong,
    /// 400 audio_too_short
    AudioTooShort,
    /// 400/422 invalid_audio_format
    UnsupportedFormat,
    /// 422 invalid_parameters
    InvalidParameter { field: String, message: String },
    /// 429 rate_limit_exceeded / system_busy
    RateLimited { retry_after_sec: Option<f64> },
    /// 429 concurrent_limit_exceeded (no retry)
    ConcurrentLimitExceeded,
    /// 500 / 503
    ServerError { code: i64 },
    /// URLError — the underlying error's `localizedDescription`.
    NetworkFailure { underlying: String },
    /// JSONDecoder — the underlying error's `localizedDescription`.
    DecodingFailure { underlying: String },
}

impl ElevenLabsSTTError {
    pub fn to_ntakker_error(&self) -> NtakkerError {
        let unavailable = |reason: String| NtakkerError::TranscriptionProviderUnavailable { reason };
        match self {
            ElevenLabsSTTError::InvalidApiKey => {
                NtakkerError::TranscriptionApiKeyMissing { provider: "elevenlabs".to_string() }
            }
            ElevenLabsSTTError::InsufficientCredits => unavailable(
                "ElevenLabs account out of credits; top up at https://elevenlabs.io/app/billing".to_string(),
            ),
            ElevenLabsSTTError::PlanFeatureGate { feature } => {
                unavailable(format!("ElevenLabs '{feature}' requires plan upgrade"))
            }
            ElevenLabsSTTError::FileTooLarge => unavailable("Audio chunk exceeds ElevenLabs 3 GB limit".to_string()),
            ElevenLabsSTTError::AudioTooLong => {
                unavailable("Audio exceeds ElevenLabs 4.5 hr per-request limit".to_string())
            }
            // The provider short-circuits sub-100 ms chunks before the
            // network call; this case is here for completeness if the
            // server ever surfaces it directly.
            ElevenLabsSTTError::AudioTooShort => unavailable("Audio shorter than ElevenLabs 100 ms minimum".to_string()),
            ElevenLabsSTTError::UnsupportedFormat => unavailable(
                "Audio format not accepted by ElevenLabs (CAF must be converted to WAV/M4A first)".to_string(),
            ),
            ElevenLabsSTTError::InvalidParameter { field, message } => NtakkerError::TranscriptionConfigConflict {
                reason: format!("ElevenLabs rejected '{field}': {message}"),
            },
            ElevenLabsSTTError::RateLimited { .. } => unavailable("ElevenLabs rate-limited; backoff exhausted".to_string()),
            ElevenLabsSTTError::ConcurrentLimitExceeded => unavailable(
                "ElevenLabs concurrent-request limit reached on your plan; reduce concurrency or upgrade".to_string(),
            ),
            ElevenLabsSTTError::ServerError { code } => unavailable(format!("ElevenLabs server error {code}; transient")),
            ElevenLabsSTTError::NetworkFailure { underlying } => {
                unavailable(format!("ElevenLabs unreachable: {underlying}"))
            }
            ElevenLabsSTTError::DecodingFailure { underlying } => {
                unavailable(format!("ElevenLabs response malformed: {underlying}"))
            }
        }
    }
}

/// `{ "detail": { "status": "...", "message": "..." } }` envelope per
/// research §7.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElevenLabsErrorEnvelope {
    pub detail: Inner,
}

/// Swift `ElevenLabsErrorEnvelope.Inner`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inner {
    pub status: Option<String>,
    pub message: Option<String>,
}

impl ElevenLabsErrorEnvelope {
    pub fn decode(data: &[u8]) -> Option<ElevenLabsErrorEnvelope> {
        let value = json::parse(data).ok()?;
        let map = json::keyed(&value).ok()?;
        let detail = json::decode_nested(map, "detail", |inner| {
            let inner = json::keyed(inner)?;
            Ok(Inner {
                status: json::decode_string_if_present(inner, "status")?,
                message: json::decode_string_if_present(inner, "message")?,
            })
        })
        .ok()?;
        Some(ElevenLabsErrorEnvelope { detail })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope() {
        let e = ElevenLabsErrorEnvelope::decode(br#"{"detail":{"status":"audio_too_short","message":"m"}}"#).unwrap();
        assert_eq!(e.detail.status.as_deref(), Some("audio_too_short"));
        assert_eq!(e.detail.message.as_deref(), Some("m"));
        assert_eq!(
            ElevenLabsErrorEnvelope::decode(br#"{"detail":{}}"#),
            Some(ElevenLabsErrorEnvelope { detail: Inner { status: None, message: None } })
        );
        // FastAPI validation errors carry a list.
        assert_eq!(ElevenLabsErrorEnvelope::decode(br#"{"detail":[{"msg":"x"}]}"#), None);
        assert_eq!(ElevenLabsErrorEnvelope::decode(br#"{"detail":"text"}"#), None);
        assert_eq!(ElevenLabsErrorEnvelope::decode(b"oops"), None);
    }

    #[test]
    fn mapping() {
        let p = "transcription provider unavailable: ";
        assert_eq!(
            ElevenLabsSTTError::PlanFeatureGate { feature: "diarize".into() }.to_ntakker_error().to_string(),
            format!("{p}ElevenLabs 'diarize' requires plan upgrade")
        );
        assert_eq!(
            ElevenLabsSTTError::InvalidParameter { field: "f".into(), message: "m".into() }.to_ntakker_error().to_string(),
            "transcription configuration conflict: ElevenLabs rejected 'f': m"
        );
        assert_eq!(
            ElevenLabsSTTError::RateLimited { retry_after_sec: None }.to_ntakker_error().to_string(),
            format!("{p}ElevenLabs rate-limited; backoff exhausted")
        );
        assert_eq!(
            ElevenLabsSTTError::ServerError { code: 503 }.to_ntakker_error().to_string(),
            format!("{p}ElevenLabs server error 503; transient")
        );
    }
}
