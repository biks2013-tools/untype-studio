//! Port of `Sources/NtakkerCore/Transcription/TranscriptSegment.swift`.

use jiff::Timestamp;

use crate::foundation::Uuid;
use crate::transcription::source_tag::SourceTag;

#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptSegment {
    pub id: Uuid,
    pub timestamp: Timestamp,
    pub last_updated: Timestamp,
    pub text: String,
    pub source: SourceTag,
    pub confidence: Option<f32>,
    pub model: Option<String>,
    pub duration_sec: Option<f64>,
    pub language: Option<String>,
    /// Speaker label populated by providers that perform diarization
    /// (currently Soniox when `enable_speaker_diarization=true`).
    /// Provider-opaque string (Soniox emits `"spk:1"`, `"spk:2"`, …).
    /// `None` for non-diarized providers.
    pub speaker: Option<String>,
}

impl TranscriptSegment {
    /// `TranscriptSegment(timestamp:text:source:)`: a fresh `id`,
    /// `last_updated` equal to `timestamp`, and every optional field
    /// `None` — the defaults of the Swift initializer. Set the public
    /// fields (struct-update syntax) for the others.
    pub fn new(timestamp: Timestamp, text: impl Into<String>, source: SourceTag) -> Self {
        TranscriptSegment {
            id: Uuid::new(),
            timestamp,
            last_updated: timestamp,
            text: text.into(),
            source,
            confidence: None,
            model: None,
            duration_sec: None,
            language: None,
            speaker: None,
        }
    }
}
