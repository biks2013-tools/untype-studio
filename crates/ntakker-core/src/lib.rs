//! Port of `Sources/NtakkerCore` — the parts of ntakker's engine that
//! untype studio reaches: the shared settings file, the error type, the
//! transcript types and their JSONL persistence, and small audio helpers.
//!
//! One module per Swift file, in folders named after the Swift folders.
//! [`foundation`] holds the Foundation / Swift standard-library behaviour
//! those files depend on.

pub mod bootstrap;
pub mod capture;
pub mod config;
pub mod devices;
pub mod errors;
pub mod foundation;
pub mod logging;
pub mod transcription;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub use bootstrap::env_file_store::EnvFileStore;
pub use bootstrap::tool_agents_bootstrap::ToolAgentsBootstrap;
pub use capture::capture_buffer::CaptureSourceTag;
pub use config::config_resolver::ConfigResolver;
pub use config::dot_env_parser::DotEnvParser;
pub use config::recording_options::{
    LogLevel, MicChannel, OutputFormat, RawRepresentable, RecordingOptions, RunMode, StereoChannel,
    TrackLayout, TranscriptFormat, TranscriptionProviderId,
};
pub use config::shared_settings::SharedSettings;
pub use devices::audio_device_enumerator::AudioDeviceEnumerator;
pub use devices::audio_input_device::AudioInputDevice;
pub use errors::ntakker_error::{NtakkerError, SplitPreviousSegmentError};
pub use foundation::{AnyError, FoundationError, Url, Uuid};
pub use logging::logger_factory::{Logger, LoggerFactory, LoggerFactoryError, StandardErrorLogHandler};
pub use transcription::audio_wav_encoder::AudioWAVEncoder;
pub use transcription::fake_transcription_provider::FakeTranscriptionProvider;
pub use transcription::pcm_convert::PCMConvert;
pub use transcription::persistence::jsonl_transcript_reader::JSONLTranscriptReader;
pub use transcription::persistence::jsonl_transcript_writer::JSONLTranscriptWriter;
pub use transcription::persistence::rewritable_segment_file::RewritableSegmentFile;
pub use transcription::persistence::transcript_format_writer::TranscriptFormatWriter;
pub use transcription::source_buffer::ChunkPolicy;
pub use transcription::source_tag::SourceTag;
pub use transcription::streaming_transcription_session::{
    StreamingProviderMetrics, StreamingTranscriptionEvent, StreamingTranscriptionSession,
    TranscriptionMode,
};
pub use transcription::transcript_sanitizer::TranscriptSanitizer;
pub use transcription::transcript_segment::TranscriptSegment;
pub use transcription::transcription_options::TranscriptionOptions;
pub use transcription::transcription_provider::TranscriptionProvider;
pub use transcription::transcription_source::TranscriptionSource;

/// Swift task cancellation, as a value: the ported form of
/// `Task.isCancelled` / `Task.checkCancellation()` / `task.cancel()`.
/// Clones share one flag.
#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }

    /// `task.cancel()`.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// `Task.isCancelled`.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::CancelFlag;

    #[test]
    fn cancel_flag_is_shared_between_clones() {
        let flag = CancelFlag::new();
        let other = flag.clone();
        assert!(!other.is_cancelled());
        flag.cancel();
        assert!(other.is_cancelled());
    }
}
