//! Port of `Sources/NtakkerCore/Transcription/Providers/Azure` — the batch
//! (REST) provider. The realtime WebSocket provider (`Azure/Realtime`) is
//! not part of untype studio 2.

pub mod azure_language_hints;
pub mod azure_open_ai_config;
pub mod azure_open_ai_response;
pub mod azure_open_ai_stt_error;
pub mod azure_open_ai_transcription_provider;
