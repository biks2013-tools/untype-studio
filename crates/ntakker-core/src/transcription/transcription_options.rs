//! Port of `Sources/NtakkerCore/Transcription/TranscriptionOptions.swift`.
//!
//! Runtime options passed into a provider call. The fields are
//! deliberately the minimum any provider needs to configure a session.
//!
//! Project rule: NO defaults / fallback values for required configuration.
//! All fields are explicit at the call site.

use jiff::Timestamp;

/// The resolved per-session configuration handed to a
/// `TranscriptionProvider`.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptionOptions {
    /// Wire-protocol id of the provider that will be run with these
    /// options (e.g. `"noop"`, `"fake"`, `"gemini"`).
    pub provider_id: String,
    /// Resolved API key (already looked up through the four-tier env
    /// chain). `None` for providers that need none.
    pub api_key: Option<String>,
    /// Vendor-specific model identifier override. `None` means "use the
    /// provider's pinned default model".
    pub model_id: Option<String>,
    /// BCP-47 language hints passed to the provider when supported. Empty
    /// lets the provider auto-detect.
    pub language_hints: Vec<String>,
    /// Provider-specific system / context instruction passed verbatim.
    /// `None` means no custom prompt.
    pub custom_system_instruction: Option<String>,
    /// Optional expiration timestamp captured for the API key. `None`
    /// means no expiry is known.
    pub key_expires_at: Option<Timestamp>,
}

impl TranscriptionOptions {
    /// The Swift memberwise initializer (where `languageHints` alone has a
    /// default, `[]`).
    pub fn new(
        provider_id: impl Into<String>,
        api_key: Option<String>,
        model_id: Option<String>,
        language_hints: Vec<String>,
        custom_system_instruction: Option<String>,
        key_expires_at: Option<Timestamp>,
    ) -> Self {
        TranscriptionOptions {
            provider_id: provider_id.into(),
            api_key,
            model_id,
            language_hints,
            custom_system_instruction,
            key_expires_at,
        }
    }
}
