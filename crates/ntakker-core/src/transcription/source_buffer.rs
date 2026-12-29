//! Port of `Sources/NtakkerCore/Transcription/SourceBuffer.swift` — only
//! `ChunkPolicy` and its preset. The `SourceBuffer` actor belongs to the
//! live transcription pipeline, which is not ported.

/// How a `SourceBuffer` decides when its audio is ready to send.
///
/// EVAL-2026-10-16 TR-2 (plan-022 T6): cloud batch APIs bill and answer
/// per request, so short chunks keep the transcript close to live. The
/// on-device models are the opposite: Parakeet pads every call to a 15 s
/// encoder window and Whisper to 30 s, so a 2.5 s chunk wasted 6–12× the
/// encoder work, and a fixed cut split words at chunk edges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChunkPolicy {
    /// Send everything accumulated (at least `minSamples`) on each
    /// process-loop tick. The cloud batch providers use this.
    DrainAll,

    /// Wait for `target_seconds` of audio, then cut at the first quiet
    /// 50 ms frame between `target_seconds` and `max_seconds`; with no
    /// quiet frame, cut at the quietest one once `max_seconds` is
    /// buffered. The audio after the cut stays for the next chunk.
    SilenceCut { target_seconds: f64, max_seconds: f64 },
}

impl ChunkPolicy {
    /// The policy the on-device batch models use: 10–14 s fits one
    /// Parakeet window and keeps the live transcript within ~15 s.
    pub const ON_DEVICE: ChunkPolicy = ChunkPolicy::SilenceCut { target_seconds: 10.0, max_seconds: 14.0 };
}

#[cfg(test)]
mod tests {
    use super::ChunkPolicy;

    #[test]
    fn on_device_preset() {
        assert_eq!(ChunkPolicy::ON_DEVICE, ChunkPolicy::SilenceCut { target_seconds: 10.0, max_seconds: 14.0 });
        assert_ne!(ChunkPolicy::ON_DEVICE, ChunkPolicy::DrainAll);
    }
}
