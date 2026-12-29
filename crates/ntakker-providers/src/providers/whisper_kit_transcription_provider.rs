//! Port of `Sources/NtakkerCore/Transcription/Providers/WhisperKitTranscriptionProvider.swift`
//! as an adapter: the Swift provider itself (WhisperKit, the model cache,
//! the inference gate, the decoding options) runs inside
//! `libUntypeOnDevice.dylib`; this type is the `TranscriptionProvider` the
//! Rust side sees.
//!
//! Why this provider exists alongside Apple Speech: Apple's on-device
//! model is not available for some locales (confirmed 2026-04-29 with
//! `el-GR`); Whisper large-v3 is multilingual and runs entirely on-device
//! once the model is downloaded.
//!
//! Mode: BATCH ONLY. First-call cost: the default model is ~620 MB and is
//! downloaded by WhisperKit on first use.

use std::collections::HashSet;

use ntakker_core::{
    AnyError, CancelFlag, ChunkPolicy, NtakkerError, SourceTag, StreamingTranscriptionSession, TranscriptionMode,
    TranscriptionOptions, TranscriptionProvider,
};
use ondevice_bridge::{ProviderConfig, ProviderKind};

use crate::providers::on_device_adapter::OnDeviceAdapter;
use crate::providers::transcription_provider_factory::TranscriptionProviderFactoryInput;

/// `TranscriptionProvider` backed by WhisperKit (multilingual, on-device).
/// `display_name` includes the model id so the UI can surface which exact
/// variant is in use without an extra accessor.
pub struct WhisperKitTranscriptionProvider {
    adapter: OnDeviceAdapter,
}

impl WhisperKitTranscriptionProvider {
    /// Default model name. `large-v3` is the multilingual flagship (~99
    /// languages); the date-stamped suffix matches the canonical CoreML
    /// export Argmax ships in their HuggingFace model repo.
    pub const DEFAULT_MODEL_NAME: &'static str = "openai_whisper-large-v3-v20240930_626MB";

    /// WhisperKit needs at least ~400 ms of 16 kHz audio (6 400 samples)
    /// to produce anything meaningful; below that `transcribe` returns
    /// `""`. (The check itself runs in the Swift provider.)
    pub const MINIMUM_SAMPLES: usize = 6_400;

    /// The Swift provider the Swift factory builds from `input` (the
    /// `whisperkit` arm: `whisperKitModel ?? modelId ?? defaultModelName`,
    /// and the four other tunables as they are). `cancel`, when given,
    /// cancels the Swift task of a running call.
    ///
    /// Fails with `TranscriptionProviderUnavailable` when
    /// `libUntypeOnDevice.dylib` cannot be loaded; the reason names the
    /// paths tried.
    pub fn from_factory_input(input: &TranscriptionProviderFactoryInput, cancel: Option<CancelFlag>) -> Result<Self, NtakkerError> {
        let config = on_device_config(input);
        Ok(WhisperKitTranscriptionProvider {
            adapter: OnDeviceAdapter::create(ProviderKind::WhisperKit, "WhisperKit", &config, cancel)?,
        })
    }

    /// The Swift `displayName` for `model_name`: the long date-stamp+size
    /// suffix is stripped for a friendlier surface label
    /// (`openai_whisper-large-v3-v20240930_626MB` →
    /// `openai_whisper-large-v3`).
    pub fn display_name_for(model_name: &str) -> String {
        match model_name.find("-v2024") {
            Some(index) => format!("WhisperKit ({})", &model_name[..index]),
            None => format!("WhisperKit ({model_name})"),
        }
    }

    /// The model the Swift factory resolved.
    pub fn model_name(&self) -> &str {
        self.adapter.bridge().model_name().unwrap_or_default()
    }

    /// Cancel the Swift task of every call running on this provider.
    pub fn cancel(&self) {
        self.adapter.bridge().cancel();
    }
}

/// The factory input as the bridge carries it to the Swift factory.
pub(crate) fn on_device_config(input: &TranscriptionProviderFactoryInput) -> ProviderConfig {
    ProviderConfig {
        logger_label: input.logger.label().to_string(),
        model_id: input.model_id.clone(),
        language_hints: input.language_hints.clone(),
        whisper_kit_model: input.whisper_kit_model.clone(),
        whisper_kit_language: input.whisper_kit_language.clone(),
        whisper_kit_task: input.whisper_kit_task.clone(),
        whisper_kit_temperature: input.whisper_kit_temperature,
        whisper_kit_word_timestamps: input.whisper_kit_word_timestamps,
        parakeet_model: input.parakeet_model.clone(),
        parakeet_language: input.parakeet_language.clone(),
    }
}

impl TranscriptionProvider for WhisperKitTranscriptionProvider {
    fn id(&self) -> &str {
        self.adapter.bridge().id()
    }

    fn display_name(&self) -> &str {
        self.adapter.bridge().display_name()
    }

    fn supported_modes(&self) -> HashSet<TranscriptionMode> {
        self.adapter.supported_modes().iter().copied().collect()
    }

    fn transcribe(&self, samples: &[f32], source: SourceTag, options: &TranscriptionOptions) -> Result<String, AnyError> {
        self.adapter.transcribe(samples, source, options)
    }

    /// Streaming is not supported; the Swift provider throws
    /// `transcriptionConfigConflict`.
    fn open_streaming_session(
        &self,
        source: SourceTag,
        options: &TranscriptionOptions,
    ) -> Result<Box<dyn StreamingTranscriptionSession>, AnyError> {
        Err(self.adapter.open_streaming_session_error(source, options))
    }

    /// Load the model now so the first chunk does not wait for it (F28).
    fn prepare(&self) -> Result<(), AnyError> {
        self.adapter.prepare()
    }

    /// TR-2: 10–14 s chunks cut at a pause instead of ~2.5 s fixed cuts,
    /// which the model padded to its full encoder window.
    fn chunk_policy(&self) -> ChunkPolicy {
        self.adapter.chunk_policy()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names() {
        assert_eq!(
            WhisperKitTranscriptionProvider::display_name_for(WhisperKitTranscriptionProvider::DEFAULT_MODEL_NAME),
            "WhisperKit (openai_whisper-large-v3)"
        );
        assert_eq!(WhisperKitTranscriptionProvider::display_name_for("openai_whisper-small"), "WhisperKit (openai_whisper-small)");
        assert_eq!(WhisperKitTranscriptionProvider::display_name_for("x-v2024-v2024"), "WhisperKit (x)");
    }
}
