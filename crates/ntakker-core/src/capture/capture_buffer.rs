//! Port of `Sources/NtakkerCore/Capture/CaptureBuffer.swift` — only
//! `CaptureSourceTag`. The `CaptureBuffer` envelope around a
//! `CMSampleBuffer` belongs to the recorder, which is not ported.

use crate::config::recording_options::raw_enum;

raw_enum! {
    /// Source attribution for a captured buffer.
    ///
    /// Carried so that the aligner and recorders can distinguish
    /// system-audio frames from microphone frames after both streams have
    /// been merged onto the same delivery path.
    CaptureSourceTag { System = "system", Microphone = "microphone" }
}
