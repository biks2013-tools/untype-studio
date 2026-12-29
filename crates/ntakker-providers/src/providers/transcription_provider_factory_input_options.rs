//! Port of `Sources/NtakkerCore/Transcription/Providers/TranscriptionProviderFactoryInput+Options.swift`.
//!
//! plan-024 T7 — the mapping from resolved `RecordingOptions` to the
//! provider factory's input. It lived inline in
//! `RecordingSession.resolveTranscriptionProvider()`; untype-studio's
//! re-transcription builds providers from the same options, so it is
//! shared here.

use ntakker_core::{Logger, RecordingOptions};

use crate::providers::transcription_provider_factory::TranscriptionProviderFactoryInput;

impl TranscriptionProviderFactoryInput {
    /// `TranscriptionProviderFactoryInput(options:logger:)`.
    pub fn from_options(options: &RecordingOptions, logger: Logger) -> Self {
        TranscriptionProviderFactoryInput {
            provider_id: options.transcription_provider_id.clone().unwrap_or_else(|| "none".to_string()),
            api_key: options.transcription_api_key.clone(),
            model_id: options.transcription_model_id.clone(),
            language_hints: options.transcription_language_hints.clone(),
            logger,
            key_expires_at: options.transcription_key_expires_at,
            // Plan-007 Phase A1 / A2 — Azure OpenAI fields.
            azure_open_ai_endpoint: options.azure_open_ai_endpoint.clone(),
            azure_open_ai_deployment: options.azure_open_ai_deployment.clone(),
            azure_open_ai_api_version: options.azure_open_ai_api_version.clone(),
            azure_open_ai_api_key_expires_at: options.azure_open_ai_api_key_expires_at,
            azure_open_ai_realtime_vad_threshold: options.azure_open_ai_realtime_vad_threshold,
            azure_open_ai_realtime_vad_prefix_padding_ms: options.azure_open_ai_realtime_vad_prefix_padding_ms,
            azure_open_ai_realtime_vad_silence_ms: options.azure_open_ai_realtime_vad_silence_ms,
            azure_open_ai_realtime_noise_reduction: options.azure_open_ai_realtime_noise_reduction.clone(),
            azure_open_ai_realtime_include_logprobs: options.azure_open_ai_realtime_include_logprobs,
            azure_open_ai_realtime_deployment_in_url: options.azure_open_ai_realtime_deployment_in_url,
            // Plan-007 Phase B — ElevenLabs fields.
            eleven_labs_model_id: options.eleven_labs_model_id.clone(),
            eleven_labs_language_code: options.eleven_labs_language_code.clone(),
            eleven_labs_diarize: options.eleven_labs_diarize,
            eleven_labs_tag_audio_events: options.eleven_labs_tag_audio_events,
            eleven_labs_num_speakers: options.eleven_labs_num_speakers,
            eleven_labs_file_format: options.eleven_labs_file_format.clone(),
            eleven_labs_entity_detection: options.eleven_labs_entity_detection.clone(),
            eleven_labs_keyterms: options.eleven_labs_keyterms.clone(),
            eleven_labs_api_key_expires_at: options.eleven_labs_api_key_expires_at,
            // Plan-012 Phase A5 — Soniox speaker-diarization toggle.
            soniox_diarize: options.soniox_diarize,
            // WhisperKit on-device tunables (added 2026-05-02).
            whisper_kit_model: options.whisper_kit_model.clone(),
            whisper_kit_language: options.whisper_kit_language.clone(),
            whisper_kit_task: options.whisper_kit_task.clone(),
            whisper_kit_temperature: options.whisper_kit_temperature,
            whisper_kit_word_timestamps: options.whisper_kit_word_timestamps,
            // Parakeet on-device tunables (plan-012 Phase B3).
            parakeet_model: options.parakeet_model.clone(),
            parakeet_language: options.parakeet_language.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ntakker_core::Url;

    #[test]
    fn default_options_name_the_none_provider() {
        let input = TranscriptionProviderFactoryInput::from_options(&RecordingOptions::new("/tmp/o.m4a"), Logger::new("l"));
        assert_eq!(input, TranscriptionProviderFactoryInput::new("none", None, None, Logger::new("l"), None));
    }

    #[test]
    fn every_field_is_carried() {
        let mut o = RecordingOptions::new("/tmp/o.m4a");
        o.transcription_provider_id = Some("azure".into());
        o.transcription_api_key = Some("k".into());
        o.transcription_model_id = Some("m".into());
        o.transcription_language_hints = vec!["el-GR".into(), "en-US".into()];
        o.azure_open_ai_endpoint = Url::from_string("https://r.openai.azure.com");
        o.azure_open_ai_deployment = Some("d".into());
        o.azure_open_ai_api_version = Some("v".into());
        o.azure_open_ai_realtime_vad_threshold = Some(0.4);
        o.azure_open_ai_realtime_vad_prefix_padding_ms = Some(1);
        o.azure_open_ai_realtime_vad_silence_ms = Some(2);
        o.azure_open_ai_realtime_noise_reduction = Some("none".into());
        o.azure_open_ai_realtime_include_logprobs = Some(true);
        o.azure_open_ai_realtime_deployment_in_url = Some(false);
        o.eleven_labs_model_id = Some("scribe_v1".into());
        o.eleven_labs_language_code = Some("el".into());
        o.eleven_labs_diarize = Some(false);
        o.eleven_labs_tag_audio_events = Some(false);
        o.eleven_labs_num_speakers = Some(3);
        o.eleven_labs_file_format = Some("other".into());
        o.eleven_labs_entity_detection = Some("pii".into());
        o.eleven_labs_keyterms = Some(vec!["a".into()]);
        o.soniox_diarize = Some(false);
        o.whisper_kit_model = Some("w".into());
        o.whisper_kit_language = Some("el".into());
        o.whisper_kit_task = Some("translate".into());
        o.whisper_kit_temperature = Some(0.2);
        o.whisper_kit_word_timestamps = Some(true);
        o.parakeet_model = Some("p".into());
        o.parakeet_language = Some("el".into());
        let i = TranscriptionProviderFactoryInput::from_options(&o, Logger::new("l"));
        assert_eq!(i.provider_id, "azure");
        assert_eq!(i.api_key, o.transcription_api_key);
        assert_eq!(i.model_id, o.transcription_model_id);
        assert_eq!(i.language_hints, o.transcription_language_hints);
        assert_eq!(i.azure_open_ai_endpoint, o.azure_open_ai_endpoint);
        assert_eq!(i.azure_open_ai_deployment, o.azure_open_ai_deployment);
        assert_eq!(i.azure_open_ai_api_version, o.azure_open_ai_api_version);
        assert_eq!(i.azure_open_ai_realtime_vad_threshold, Some(0.4));
        assert_eq!(i.azure_open_ai_realtime_vad_prefix_padding_ms, Some(1));
        assert_eq!(i.azure_open_ai_realtime_vad_silence_ms, Some(2));
        assert_eq!(i.azure_open_ai_realtime_noise_reduction.as_deref(), Some("none"));
        assert_eq!(i.azure_open_ai_realtime_include_logprobs, Some(true));
        assert_eq!(i.azure_open_ai_realtime_deployment_in_url, Some(false));
        assert_eq!(i.eleven_labs_model_id.as_deref(), Some("scribe_v1"));
        assert_eq!(i.eleven_labs_language_code.as_deref(), Some("el"));
        assert_eq!(i.eleven_labs_diarize, Some(false));
        assert_eq!(i.eleven_labs_tag_audio_events, Some(false));
        assert_eq!(i.eleven_labs_num_speakers, Some(3));
        assert_eq!(i.eleven_labs_file_format.as_deref(), Some("other"));
        assert_eq!(i.eleven_labs_entity_detection.as_deref(), Some("pii"));
        assert_eq!(i.eleven_labs_keyterms, Some(vec!["a".to_string()]));
        assert_eq!(i.soniox_diarize, Some(false));
        assert_eq!(i.whisper_kit_model.as_deref(), Some("w"));
        assert_eq!(i.whisper_kit_language.as_deref(), Some("el"));
        assert_eq!(i.whisper_kit_task.as_deref(), Some("translate"));
        assert_eq!(i.whisper_kit_temperature, Some(0.2));
        assert_eq!(i.whisper_kit_word_timestamps, Some(true));
        assert_eq!(i.parakeet_model.as_deref(), Some("p"));
        assert_eq!(i.parakeet_language.as_deref(), Some("el"));
    }
}
