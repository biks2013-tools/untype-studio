//! Port of `Sources/NtakkerCore/Transcription/Providers/TranscriptionProviderFactory.swift`.
//!
//! Deviation from Swift, on purpose: the streaming providers (`apple`,
//! `apple-cloud`, `soniox`, `azure-openai-realtime`) are not part of
//! untype studio 2 — the studio's `Retranscriber` refuses them before it
//! builds anything. Where the Swift factory would return one of them, this
//! one fails with `NtakkerError::TranscriptionProviderUnavailable`. The
//! checks the Swift factory makes before building them (API key, endpoint,
//! deployment) are kept, with their errors.

use jiff::Timestamp;
use ntakker_core::{CancelFlag, Logger, NtakkerError, TranscriptionProvider, Url};

use crate::net::url_session::URLSession;
use crate::providers::azure::azure_open_ai_config::{AzureOpenAIConfig, url_host};
use crate::providers::azure::azure_open_ai_transcription_provider::AzureOpenAITranscriptionProvider;
use crate::providers::eleven_labs::eleven_labs_config::ElevenLabsConfig;
use crate::providers::eleven_labs::eleven_labs_transcription_provider::ElevenLabsTranscriptionProvider;
use crate::providers::gemini_rest_transcription_provider::GeminiRESTTranscriptionProvider;
use crate::providers::no_op_transcription_provider::NoOpTranscriptionProvider;
use crate::providers::parakeet_transcription_provider::ParakeetTranscriptionProvider;
use crate::providers::whisper_kit_transcription_provider::WhisperKitTranscriptionProvider;

#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptionProviderFactoryInput {
    pub provider_id: String,
    pub api_key: Option<String>,
    pub model_id: Option<String>,
    pub language_hints: Vec<String>,
    pub logger: Logger,
    pub key_expires_at: Option<Timestamp>,

    // -- Plan-007 Phase A1 / A2 §A.6 / §A2.4 — Azure OpenAI fields --
    /// Azure resource endpoint (e.g.
    /// `https://my-resource.openai.azure.com`). Required when
    /// `provider_id == "azure"` or `"azure-openai-realtime"`.
    pub azure_open_ai_endpoint: Option<Url>,
    /// Azure deployment name (NOT model name). Required for both Azure
    /// surfaces.
    pub azure_open_ai_deployment: Option<String>,
    /// Azure api-version. Optional; the factory applies the documented
    /// starter (`AzureOpenAIConfig::DEFAULT_API_VERSION`) when `None`.
    pub azure_open_ai_api_version: Option<String>,
    /// Per-provider expiry override (falls back to `key_expires_at`).
    pub azure_open_ai_api_key_expires_at: Option<Timestamp>,
    /// Realtime-only — VAD threshold (0.0..1.0; default 0.5).
    pub azure_open_ai_realtime_vad_threshold: Option<f32>,
    /// Realtime-only — VAD prefix-padding ms (default 300).
    pub azure_open_ai_realtime_vad_prefix_padding_ms: Option<i64>,
    /// Realtime-only — VAD silence ms (default 200).
    pub azure_open_ai_realtime_vad_silence_ms: Option<i64>,
    /// Realtime-only — `near_field` / `far_field` / `none` (default
    /// `near_field`).
    pub azure_open_ai_realtime_noise_reduction: Option<String>,
    /// Realtime-only — request logprobs (default false).
    pub azure_open_ai_realtime_include_logprobs: Option<bool>,
    /// Realtime-only — append `&deployment={name}` to URL (default true).
    pub azure_open_ai_realtime_deployment_in_url: Option<bool>,

    // -- Plan-007 Phase B §B.7 — ElevenLabs fields --
    pub eleven_labs_model_id: Option<String>,
    pub eleven_labs_language_code: Option<String>,
    pub eleven_labs_diarize: Option<bool>,
    pub eleven_labs_tag_audio_events: Option<bool>,
    pub eleven_labs_num_speakers: Option<i64>,
    pub eleven_labs_file_format: Option<String>,
    pub eleven_labs_entity_detection: Option<String>,
    pub eleven_labs_keyterms: Option<Vec<String>>,
    pub eleven_labs_api_key_expires_at: Option<Timestamp>,

    // -- Soniox (cloud) fields (plan-012 Phase A5) --
    /// Optional Soniox speaker-diarization toggle.
    pub soniox_diarize: Option<bool>,

    // -- WhisperKit (on-device) fields (added 2026-05-02) --
    /// WhisperKit-only model id override. Takes precedence over the shared
    /// `model_id` for the WhisperKit dispatch arm only. `None` → provider
    /// default.
    pub whisper_kit_model: Option<String>,
    /// Whisper bare ISO-639-1 language code. `None` → auto-detect.
    pub whisper_kit_language: Option<String>,
    /// `transcribe` (default) or `translate`. `None` → `transcribe`.
    pub whisper_kit_task: Option<String>,
    /// Decoding temperature `0.0...1.0`. `None` → 0.
    pub whisper_kit_temperature: Option<f32>,
    /// Word-level timestamps toggle. `None` → false.
    pub whisper_kit_word_timestamps: Option<bool>,

    // -- Parakeet (on-device, multilingual) fields (plan-012 Phase B3) --
    /// Parakeet-only model id override. Wins over the shared `model_id`.
    /// `None` → provider default (`parakeet-tdt-0.6b-v3`).
    pub parakeet_model: Option<String>,
    /// Optional language hint (bare ISO-639-1, e.g. `el`). Informational
    /// only — FluidAudio v0.8.x has no per-call language hint API; the
    /// multilingual TDT V3 model auto-detects.
    pub parakeet_language: Option<String>,
}

impl TranscriptionProviderFactoryInput {
    /// The Swift initializer with only its required arguments: no language
    /// hints and every provider-specific field `nil`. Set the public
    /// fields for the rest.
    pub fn new(
        provider_id: impl Into<String>,
        api_key: Option<String>,
        model_id: Option<String>,
        logger: Logger,
        key_expires_at: Option<Timestamp>,
    ) -> Self {
        TranscriptionProviderFactoryInput {
            provider_id: provider_id.into(),
            api_key,
            model_id,
            language_hints: Vec::new(),
            logger,
            key_expires_at,
            azure_open_ai_endpoint: None,
            azure_open_ai_deployment: None,
            azure_open_ai_api_version: None,
            azure_open_ai_api_key_expires_at: None,
            azure_open_ai_realtime_vad_threshold: None,
            azure_open_ai_realtime_vad_prefix_padding_ms: None,
            azure_open_ai_realtime_vad_silence_ms: None,
            azure_open_ai_realtime_noise_reduction: None,
            azure_open_ai_realtime_include_logprobs: None,
            azure_open_ai_realtime_deployment_in_url: None,
            eleven_labs_model_id: None,
            eleven_labs_language_code: None,
            eleven_labs_diarize: None,
            eleven_labs_tag_audio_events: None,
            eleven_labs_num_speakers: None,
            eleven_labs_file_format: None,
            eleven_labs_entity_detection: None,
            eleven_labs_keyterms: None,
            eleven_labs_api_key_expires_at: None,
            soniox_diarize: None,
            whisper_kit_model: None,
            whisper_kit_language: None,
            whisper_kit_task: None,
            whisper_kit_temperature: None,
            whisper_kit_word_timestamps: None,
            parakeet_model: None,
            parakeet_language: None,
        }
    }
}

pub struct TranscriptionProviderFactory;

impl TranscriptionProviderFactory {
    /// The message of the error a streaming provider's id ends in (see the
    /// module's note).
    pub fn not_part_of_studio_reason(provider_id: &str) -> String {
        format!("the '{provider_id}' provider transcribes live audio only and is not part of untype studio 2")
    }

    /// Build a concrete `TranscriptionProvider` from resolved options.
    /// Honours the `gemini-live` deprecation alias for one release.
    ///
    /// The cloud providers get `URLSession.shared`, as in Swift.
    pub fn build(input: &TranscriptionProviderFactoryInput) -> Result<Box<dyn TranscriptionProvider>, NtakkerError> {
        Self::build_with_session(input, URLSession::shared())
    }

    /// [`build`](Self::build) for a caller that cancels: when `cancel` is
    /// set, a running or later `transcribe` / `prepare` ends as the Swift
    /// call does when its task is cancelled (the cloud providers fail with
    /// their "cancelled" network error; the Swift task of an on-device
    /// call is cancelled).
    pub fn build_cancellable(
        input: &TranscriptionProviderFactoryInput,
        cancel: CancelFlag,
    ) -> Result<Box<dyn TranscriptionProvider>, NtakkerError> {
        Self::build_with_session(input, URLSession::shared().with_cancel_flag(cancel))
    }

    /// [`build`](Self::build) with the session the cloud providers send
    /// through (its cancel flag, if any, also reaches the on-device
    /// providers).
    pub fn build_with_session(
        input: &TranscriptionProviderFactoryInput,
        url_session: URLSession,
    ) -> Result<Box<dyn TranscriptionProvider>, NtakkerError> {
        let label = input.logger.label();
        let normalized: &str = match input.provider_id.as_str() {
            "gemini-live" => {
                // Swift logs this at `notice`.
                log::info!(target: label, "NTAKKER_TRANSCRIBE=gemini-live is deprecated; use 'gemini'. Resolving to 'gemini'.");
                "gemini"
            }
            other => other,
        };
        let non_empty_key = |provider: &str| -> Result<&str, NtakkerError> {
            match input.api_key.as_deref() {
                Some(key) if !key.is_empty() => Ok(key),
                _ => Err(NtakkerError::TranscriptionApiKeyMissing { provider: provider.to_string() }),
            }
        };
        let not_part_of_studio = |provider_id: &str| NtakkerError::TranscriptionProviderUnavailable {
            reason: Self::not_part_of_studio_reason(provider_id),
        };

        match normalized {
            "none" | "" => Ok(Box::new(NoOpTranscriptionProvider::new())),
            "gemini" => {
                let key = non_empty_key("gemini")?;
                let model = input.model_id.as_deref().unwrap_or(GeminiRESTTranscriptionProvider::DEFAULT_MODEL_ID);
                if !GeminiRESTTranscriptionProvider::ALLOWED_MODEL_IDS.contains(&model) {
                    log::warn!(
                        target: label,
                        "NTAKKER_TRANSCRIBE_MODEL='{model}' is not in the allowed list; sending it through as-is. If you see HTTP 4xx errors, fall back to '{}'.",
                        GeminiRESTTranscriptionProvider::KNOWN_GOOD_FALLBACK
                    );
                }
                Ok(Box::new(GeminiRESTTranscriptionProvider::new(key, model, url_session, input.logger.clone())))
            }
            // plan-005 Phase G — Apple's on-device SpeechAnalyzer streaming
            // provider; 2026-05-01 — Apple's cloud Speech-to-Text path via
            // `SFSpeechRecognizer`. Swift builds both without any check.
            "apple" | "apple-cloud" => Err(not_part_of_studio(normalized)),
            "whisperkit" => {
                // On-device, multilingual fallback for locales whose Apple
                // Speech asset is not downloadable. No API key required.
                //
                // Model resolution precedence (added 2026-05-02):
                //   1. WhisperKit-specific override `whisper_kit_model`
                //      (`NTAKKER_WHISPERKIT_MODEL`).
                //   2. Shared `model_id` (`NTAKKER_TRANSCRIBE_MODEL`).
                //   3. Provider default.
                //
                // The four other tunables (`language`, `task`,
                // `temperature`, `word_timestamps`) are forwarded as-is —
                // the provider applies its own defaults when each is
                // `None`. All of this happens in the Swift factory inside
                // the on-device library, which is given the same input.
                Ok(Box::new(WhisperKitTranscriptionProvider::from_factory_input(input, url_session.cancel_flag().cloned())?))
            }
            "parakeet" => {
                // plan-012 Phase B — On-device multilingual ASR via
                // FluidAudio's Parakeet TDT V3 wrapper. No API key.
                // Model-resolution precedence mirrors WhisperKit:
                //   1. Parakeet-specific override `parakeet_model`.
                //   2. Shared `model_id`.
                //   3. Provider default (`parakeet-tdt-0.6b-v3`).
                //
                // Language hint is informational only — see provider doc.
                Ok(Box::new(ParakeetTranscriptionProvider::from_factory_input(input, url_session.cancel_flag().cloned())?))
            }
            "soniox" => {
                // plan-006 Phase D / Unit D2 — Soniox cloud streaming
                // provider. Requires a non-empty API key.
                non_empty_key("soniox")?;
                Err(not_part_of_studio(normalized))
            }
            "azure" => {
                // plan-007 Phase A1 §A.6 — Azure OpenAI batch (REST)
                // provider. All four required fields enforce the
                // no-fallback rule at construction time.
                let key = non_empty_key("azure")?;
                let Some(endpoint) = &input.azure_open_ai_endpoint else {
                    return Err(NtakkerError::TranscriptionConfigConflict {
                        reason: "Azure provider requires AZURE_OPENAI_ENDPOINT (e.g. https://my-resource.openai.azure.com)"
                            .to_string(),
                    });
                };
                let deployment = match input.azure_open_ai_deployment.as_deref() {
                    Some(deployment) if !deployment.is_empty() => deployment,
                    _ => {
                        return Err(NtakkerError::TranscriptionConfigConflict {
                            reason: "Azure provider requires AZURE_OPENAI_DEPLOYMENT (the deployment name backing gpt-4o-mini-transcribe)"
                                .to_string(),
                        });
                    }
                };
                let api_version =
                    input.azure_open_ai_api_version.as_deref().unwrap_or(AzureOpenAIConfig::DEFAULT_API_VERSION);
                log::info!(
                    target: label,
                    "azure: building provider for deployment '{deployment}' on {} (api-version={api_version})",
                    url_host(endpoint).as_deref().unwrap_or("?")
                );
                let config = AzureOpenAIConfig::new(
                    endpoint.clone(),
                    deployment,
                    api_version,
                    key,
                    input.azure_open_ai_api_key_expires_at.or(input.key_expires_at),
                )?;
                Ok(Box::new(AzureOpenAITranscriptionProvider::new(config, url_session, input.logger.clone())))
            }
            "azure-openai-realtime" => {
                // plan-007 Phase A2 §A2 — Azure OpenAI realtime WebSocket
                // (`intent=transcription`). Same auth + endpoint +
                // deployment surface as the batch path.
                non_empty_key("azure-openai-realtime")?;
                if input.azure_open_ai_endpoint.is_none() {
                    return Err(NtakkerError::TranscriptionConfigConflict {
                        reason: "Azure realtime provider requires AZURE_OPENAI_ENDPOINT (e.g. https://my-resource.openai.azure.com)"
                            .to_string(),
                    });
                }
                if input.azure_open_ai_deployment.as_deref().is_none_or(str::is_empty) {
                    return Err(NtakkerError::TranscriptionConfigConflict {
                        reason: "Azure realtime provider requires AZURE_OPENAI_DEPLOYMENT (the deployment name backing gpt-4o-mini-transcribe)"
                            .to_string(),
                    });
                }
                Err(not_part_of_studio(normalized))
            }
            "elevenlabs" => {
                // plan-007 Phase B §B.6 — ElevenLabs Scribe v2 batch.
                let key = non_empty_key("elevenlabs")?;
                let model_id = input.eleven_labs_model_id.as_deref().unwrap_or(ElevenLabsConfig::DEFAULT_MODEL_ID);
                log::info!(target: label, "elevenlabs: building provider for model '{model_id}'");
                // 2026-05-01 — `diarize` default flipped to true so the
                // user gets per-speaker turn markers out of the box; the
                // visible "wall of text" bug was the dominant complaint.
                // Users on a deployment that does not support diarization
                // can opt out via `ELEVENLABS_DIARIZE=false`.
                let el_config = ElevenLabsConfig::new(
                    key,
                    model_id,
                    input.eleven_labs_language_code.clone(),
                    input.eleven_labs_diarize.unwrap_or(true),
                    input.eleven_labs_tag_audio_events.unwrap_or(true),
                    input.eleven_labs_num_speakers,
                    input.eleven_labs_file_format.as_deref().unwrap_or("pcm_s16le_16"),
                    input.eleven_labs_entity_detection.clone(),
                    input.eleven_labs_keyterms.as_deref().unwrap_or(&[]),
                    input.eleven_labs_api_key_expires_at.or(input.key_expires_at),
                )?;
                Ok(Box::new(ElevenLabsTranscriptionProvider::new(el_config, url_session, input.logger.clone())))
            }
            _ => Err(NtakkerError::TranscriptionConfigConflict {
                reason: format!(
                    "transcribe value '{normalized}' invalid (allowed: 'none', 'apple', 'apple-cloud', 'gemini', 'whisperkit', 'parakeet', 'soniox', 'azure', 'azure-openai-realtime', 'elevenlabs')"
                ),
            }),
        }
    }
}
