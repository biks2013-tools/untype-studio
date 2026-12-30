//! Port of `Sources/NtakkerCore/Transcription/Providers` and
//! `Sources/NtakkerCore/Transcription/Net`: the batch transcription
//! providers untype studio re-transcribes with, and the factory that
//! builds them from ntakker's settings.
//!
//! * Cloud: [`GeminiRESTTranscriptionProvider`],
//!   [`AzureOpenAITranscriptionProvider`],
//!   [`ElevenLabsTranscriptionProvider`] — the same URLs, header fields,
//!   bodies, timeouts, retries and error messages as the Swift providers.
//! * On-device, of this app only: [`CohereTranscribeProvider`].
//! * [`TranscriptionProviderFactory`] and its input.
//!
//! The streaming providers of ntakker (Apple Speech, Apple cloud, Soniox,
//! Azure realtime) are not part of untype studio; the factory refuses
//! their ids, and those of WhisperKit and Parakeet, whose place on this Mac
//! Cohere Transcribe 2 took on 2026-12-30.

pub mod net;
pub mod providers;

pub use net::http_retry_policy::{HTTPRetryError, HTTPRetryPolicy};
pub use net::multipart_form_data_builder::MultipartFormDataBuilder;
pub use net::url_session::{HTTPURLResponse, URLError, URLRequest, URLSession};
pub use providers::azure::azure_language_hints::AzureLanguageHints;
pub use providers::azure::azure_open_ai_config::AzureOpenAIConfig;
pub use providers::azure::azure_open_ai_transcription_provider::AzureOpenAITranscriptionProvider;
pub use providers::cohere::cohere_transcribe_provider::CohereTranscribeProvider;
pub use providers::cohere::model::{CohereModel, CohereModelStatus};
pub use providers::eleven_labs::eleven_labs_config::ElevenLabsConfig;
pub use providers::eleven_labs::eleven_labs_transcription_provider::ElevenLabsTranscriptionProvider;
pub use providers::gemini_rest_transcription_provider::GeminiRESTTranscriptionProvider;
pub use providers::no_op_transcription_provider::NoOpTranscriptionProvider;
pub use providers::transcription_provider_factory::{TranscriptionProviderFactory, TranscriptionProviderFactoryInput};
