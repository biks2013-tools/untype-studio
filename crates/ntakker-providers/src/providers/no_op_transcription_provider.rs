//! Port of `Sources/NtakkerCore/Transcription/NoOpTranscriptionProvider.swift`
//! — see project-design.md §LT-3 / §LT-2.
//!
//! Phase C (plan-004 rest-batch) — concrete provider used when
//! `--transcribe none` (the default, FR-45). Returns the empty string for
//! every call and performs no I/O.
//!
//! Phase A (plan-005) — declares `supported_modes = [Batch]` and provides
//! an `open_streaming_session` that returns a no-op streaming session. The
//! no-op streaming session yields zero events and finishes immediately, so
//! any caller that opens it gets a clean drained stream.

use std::collections::HashSet;

use ntakker_core::{
    AnyError, SourceTag, StreamingTranscriptionEvent, StreamingTranscriptionSession, TranscriptionMode,
    TranscriptionOptions, TranscriptionProvider,
};

/// Default provider for `--transcribe none`. Returns "" for every call and
/// does no I/O.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoOpTranscriptionProvider;

impl NoOpTranscriptionProvider {
    pub fn new() -> Self {
        NoOpTranscriptionProvider
    }
}

impl TranscriptionProvider for NoOpTranscriptionProvider {
    fn id(&self) -> &str {
        "none"
    }

    fn display_name(&self) -> &str {
        "None"
    }

    fn supported_modes(&self) -> HashSet<TranscriptionMode> {
        HashSet::from([TranscriptionMode::Batch])
    }

    fn transcribe(&self, _samples: &[f32], _source: SourceTag, _options: &TranscriptionOptions) -> Result<String, AnyError> {
        Ok(String::new())
    }

    fn open_streaming_session(
        &self,
        _source: SourceTag,
        _options: &TranscriptionOptions,
    ) -> Result<Box<dyn StreamingTranscriptionSession>, AnyError> {
        Ok(Box::new(NoOpStreamingSession))
    }
}

/// No-op streaming session: emits no events and finishes immediately. Used
/// by `NoOpTranscriptionProvider` so any caller that opens a streaming
/// session gets a cleanly-drained empty stream.
struct NoOpStreamingSession;

impl StreamingTranscriptionSession for NoOpStreamingSession {
    fn ingest(&self, _samples: &[f32]) {}

    fn events(&self) -> Box<dyn Iterator<Item = StreamingTranscriptionEvent> + Send> {
        Box::new(std::iter::empty())
    }

    fn finish(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use ntakker_core::ChunkPolicy;

    #[test]
    fn returns_nothing_and_does_nothing() {
        let provider = NoOpTranscriptionProvider::new();
        let options = TranscriptionOptions::new("none", None, None, Vec::new(), None, None);
        assert_eq!(provider.id(), "none");
        assert_eq!(provider.display_name(), "None");
        assert_eq!(provider.supported_modes(), HashSet::from([TranscriptionMode::Batch]));
        assert_eq!(provider.chunk_policy(), ChunkPolicy::DrainAll);
        provider.prepare().unwrap();
        assert_eq!(provider.transcribe(&[0.5; 32_000], SourceTag::System, &options).unwrap(), "");
        let session = provider.open_streaming_session(SourceTag::Microphone, &options).ok().unwrap();
        session.ingest(&[0.1]);
        assert_eq!(session.events().count(), 0);
        session.finish();
    }
}
