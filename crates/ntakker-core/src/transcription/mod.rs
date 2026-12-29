//! Port of `Sources/NtakkerCore/Transcription` — the transcript types, the
//! provider protocol and the helpers the studio reaches.

pub mod audio_wav_encoder;
pub mod fake_transcription_provider;
pub mod pcm_convert;
pub mod persistence;
pub mod source_buffer;
pub mod source_tag;
pub mod streaming_transcription_session;
pub mod transcript_sanitizer;
pub mod transcript_segment;
pub mod transcription_options;
pub mod transcription_provider;
pub mod transcription_source;
