//! Port of `Sources/NtakkerCore/Transcription/Persistence/TranscriptFormatWriter.swift`.
//!
//! Contract for a per-format transcript sidecar writer. One instance per
//! sidecar file; the lifecycle is create → 0..N `append_segment` /
//! `update_segment` → `close`.
//!
//! Implementations MUST:
//!   - produce a syntactically valid file after EVERY `append_segment` call
//!     (no end-of-file metadata that only gets written on `close`);
//!   - support `update_segment` so the rolling consolidator can rewrite the
//!     most recent segment in place when a chunk continues the previous
//!     utterance.

use std::path::Path;

use crate::foundation::AnyError;
use crate::transcription::transcript_segment::TranscriptSegment;

pub trait TranscriptFormatWriter {
    /// The on-disk path this writer is committed to.
    fn url(&self) -> &Path;

    /// Append `segment` as a new entry in the transcript file.
    fn append_segment(&mut self, segment: &TranscriptSegment) -> Result<(), AnyError>;

    /// Rewrite the entry whose `id == segment.id` so its content reflects
    /// the new `segment.text` and `segment.last_updated`. If the id is
    /// unknown to this writer, behaves like `append_segment`.
    fn update_segment(&mut self, segment: &TranscriptSegment) -> Result<(), AnyError>;

    /// Flush any pending bytes and release the file handle.
    fn close(&mut self) -> Result<(), AnyError>;
}
