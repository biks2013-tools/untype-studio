//! Port of `Sources/NtakkerCore/Transcription/TranscriptionSource.swift`.
//!
//! The **session-level** routing decision for the transcription
//! side-channel. Distinct from `SourceTag` (the per-chunk attribution
//! `system | microphone`):
//!
//!   * `SourceTag` — per-buffer label produced by the capture layer;
//!     values `system | microphone`.
//!   * `TranscriptionSource` — per-session routing choice; values
//!     `system | mic | mixed | both`.

use crate::config::recording_options::raw_enum;

raw_enum! {
    /// Session-level routing decision for live transcription.
    TranscriptionSource {
        /// Transcribe only the system-audio side (apps playing through the
        /// default output device).
        System = "system",
        /// Transcribe only the microphone side.
        Mic = "mic",
        /// Transcribe the mix of system + mic. Default for v1 (one
        /// transcript per recording).
        Mixed = "mixed",
        /// Transcribe BOTH sides independently, each writing its own
        /// sidecar with the matching source label.
        Both = "both",
    }
}
