//! Port of `Sources/NtakkerCore/Transcription/StreamingTranscriptionSession.swift`
//! — `TranscriptionMode` and the types the provider protocol names.
//!
//! The streaming providers themselves (Apple Speech, Soniox, Azure
//! realtime) are not ported; the session protocol is here because
//! `TranscriptionProvider::open_streaming_session` returns it.

use std::ops::RangeInclusive;

use jiff::Timestamp;

use crate::foundation::Uuid;

/// Mode declared by a `TranscriptionProvider` to indicate which
/// programmatic surfaces it supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TranscriptionMode {
    /// Batch: caller hands the full chunk to `transcribe(...)` and awaits
    /// one verbatim string.
    Batch,

    /// Streaming: caller opens a session via `open_streaming_session(...)`,
    /// pushes samples through `ingest`, and consumes
    /// `StreamingTranscriptionEvent` values from `events`.
    Streaming,
}

/// Per-session streaming surface. One session per source per recording.
/// Implementations must internally serialise concurrent `ingest` and
/// `finish` calls.
pub trait StreamingTranscriptionSession: Send + Sync {
    /// Append samples to the session. Returns once the samples are queued
    /// internally.
    fn ingest(&self, samples: &[f32]);

    /// Stream of streaming-side events. Ends when the provider signals
    /// end-of-stream OR when `finish()` has returned and all in-flight
    /// finals have drained.
    fn events(&self) -> Box<dyn Iterator<Item = StreamingTranscriptionEvent> + Send>;

    /// Drain remaining buffered audio, wait for any in-flight final
    /// results, then close `events`. Idempotent.
    fn finish(&self);
}

/// Events emitted by a `StreamingTranscriptionSession`.
///
/// `Partial` events are volatile updates for an in-flight utterance — they
/// may be revised arbitrarily until the matching `Final` arrives. A
/// `Final` is the stable form of the utterance with the same
/// `utterance_id`; it carries the wall-clock time range, the resolved
/// language tag (BCP-47), and any provider-supplied confidence.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamingTranscriptionEvent {
    /// Volatile partial for an in-flight utterance. `speaker` carries the
    /// diarisation label when the provider supports it.
    Partial { utterance_id: Uuid, text: String, confidence: Option<f32>, speaker: Option<String> },

    /// Stable final for `utterance_id`.
    Final {
        utterance_id: Uuid,
        text: String,
        confidence: Option<f32>,
        range: RangeInclusive<Timestamp>,
        language: String,
        speaker: Option<String>,
    },

    /// Snapshot of the per-session streaming metrics.
    Metrics(StreamingProviderMetrics),

    /// Non-fatal provider/transport error. The session may keep running
    /// after these — only the end of the `events` stream signals "done".
    Error { detail: String },
}

/// Per-session streaming metrics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StreamingProviderMetrics {
    /// Cumulative number of `partial` events emitted on this session.
    pub partials_emitted: i64,
    /// Cumulative number of `final` events emitted on this session.
    pub finals_emitted: i64,
    /// Latency between the most recent `ingest` call that contained the
    /// underlying audio and the resulting `partial`. Zero until the first
    /// partial lands.
    pub last_partial_latency_ms: i64,
    /// The same for the resulting `final`.
    pub last_final_latency_ms: i64,
    /// Cumulative count of `error` events emitted on this session.
    pub error_count: i64,
}

impl StreamingProviderMetrics {
    pub fn new() -> Self {
        Self::default()
    }
}
