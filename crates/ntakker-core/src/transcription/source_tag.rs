//! Port of `Sources/NtakkerCore/Transcription/SourceTag.swift`.
//!
//! Transcription namespace alias for the existing capture-side enum. We
//! deliberately reuse `CaptureSourceTag` instead of introducing a parallel
//! transcription enum, so a chunk's source label is a single source of
//! truth across the audio pipeline and the transcription pipeline.

use crate::capture::capture_buffer::CaptureSourceTag;

/// Source attribution for a transcription chunk. Aliased to the existing
/// capture-side `CaptureSourceTag` so that audio frames and the
/// transcripts derived from them share the same labels (`system`,
/// `microphone`).
pub type SourceTag = CaptureSourceTag;
