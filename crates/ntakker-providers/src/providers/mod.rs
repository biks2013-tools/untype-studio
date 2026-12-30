//! Port of `Sources/NtakkerCore/Transcription/Providers` — the batch
//! providers and the factory — and of `NoOpTranscriptionProvider.swift`.
//!
//! [`on_device`] is not in ntakker: a provider of this app only.
//!
//! Two more modules have no Swift file behind them: [`json_decoding`]
//! (`JSONDecoder`) and [`swift_strings`] (standard-library string behaviour).

pub mod azure;
pub mod on_device;
pub mod eleven_labs;
pub mod gemini_rest_schema;
pub mod gemini_rest_transcription_provider;
pub mod inference_gate;
pub mod json_decoding;
pub mod no_op_transcription_provider;
pub mod on_device_model_cache;
pub mod swift_strings;
pub mod transcription_provider_factory;
pub mod transcription_provider_factory_input_options;
