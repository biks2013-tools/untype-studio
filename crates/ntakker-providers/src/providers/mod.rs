//! Port of `Sources/NtakkerCore/Transcription/Providers` — the batch
//! providers and the factory — and of `NoOpTranscriptionProvider.swift`.
//!
//! Three modules have no Swift file behind them: [`json_decoding`]
//! (`JSONDecoder`), [`swift_strings`] (standard-library string behaviour)
//! and [`on_device_adapter`] (the bridge to the Swift on-device providers).

pub mod azure;
pub mod eleven_labs;
pub mod gemini_rest_schema;
pub mod gemini_rest_transcription_provider;
pub mod json_decoding;
pub mod no_op_transcription_provider;
pub mod on_device_adapter;
pub mod parakeet_transcription_provider;
pub mod swift_strings;
pub mod transcription_provider_factory;
pub mod transcription_provider_factory_input_options;
pub mod whisper_kit_transcription_provider;
