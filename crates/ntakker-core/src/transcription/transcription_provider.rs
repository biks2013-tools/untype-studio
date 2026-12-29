//! Port of `Sources/NtakkerCore/Transcription/TranscriptionProvider.swift`.
//!
//! The protocol every concrete transcription provider conforms to: the
//! provider receives a fixed-format audio buffer and returns the verbatim
//! transcription as a string. State (HTTP session reuse, model warm-up)
//! belongs to the implementation, not the protocol.
//!
//! Swift `async throws` functions are blocking functions returning
//! `Result` here (project convention).

use std::collections::HashSet;

use crate::foundation::AnyError;
use crate::transcription::source_buffer::ChunkPolicy;
use crate::transcription::source_tag::SourceTag;
use crate::transcription::streaming_transcription_session::{StreamingTranscriptionSession, TranscriptionMode};
use crate::transcription::transcription_options::TranscriptionOptions;

/// A speech-to-text backend that takes a fixed-format audio buffer and
/// returns its verbatim transcription.
///
/// Implementations are stateless per call. Implementations MUST be safe
/// for concurrent calls.
///
/// Audio contract: `samples` is 16 kHz mono Float32 in `[-1, 1]`.
/// Returns `""` for non-speech input — does NOT fail.
/// Fails only on transport, auth, or decode failures.
pub trait TranscriptionProvider: Send + Sync {
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    fn supported_modes(&self) -> HashSet<TranscriptionMode>;

    fn transcribe(&self, samples: &[f32], source: SourceTag, options: &TranscriptionOptions) -> Result<String, AnyError>;

    fn open_streaming_session(
        &self,
        source: SourceTag,
        options: &TranscriptionOptions,
    ) -> Result<Box<dyn StreamingTranscriptionSession>, AnyError>;

    /// Load whatever the first `transcribe` would otherwise wait for (an
    /// on-device model). Called once when the batch pipeline starts, so
    /// the first chunks are not stuck behind a model load. Default:
    /// nothing to do.
    fn prepare(&self) -> Result<(), AnyError> {
        Ok(())
    }

    /// `prepare`, telling what takes long (a first download) and how much
    /// of it is done. Not in Swift, where nothing is said meanwhile.
    fn prepare_reporting(&self, _report: &mut dyn FnMut(&str)) -> Result<(), AnyError> {
        self.prepare()
    }

    /// How the batch pipeline cuts audio into chunks for this provider.
    /// Default: `DrainAll`, the short chunks the cloud batch APIs want.
    fn chunk_policy(&self) -> ChunkPolicy {
        ChunkPolicy::DrainAll
    }
}
