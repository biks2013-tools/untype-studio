//! Port of `Sources/NtakkerCore/Transcription/Providers/ParakeetTranscriptionProvider.swift`
//! as an adapter: the Swift provider itself (FluidAudio's Parakeet TDT V3,
//! the model cache, the inference gate) runs inside
//! `libUntypeOnDevice.dylib`; this type is the `TranscriptionProvider` the
//! Rust side sees.
//!
//! On-device transcription via FluidAudio's port of NVIDIA's Parakeet TDT
//! V3 multilingual model (~25 European languages incl. Greek). Plan-012
//! Phase B. Batch-only; a ~600 MB model download on the first call.

use std::collections::HashSet;

use ntakker_core::{
    AnyError, CancelFlag, ChunkPolicy, NtakkerError, SourceTag, StreamingTranscriptionSession, TranscriptionMode,
    TranscriptionOptions, TranscriptionProvider,
};
use ondevice_bridge::ProviderKind;

use crate::providers::on_device_adapter::OnDeviceAdapter;
use crate::providers::transcription_provider_factory::TranscriptionProviderFactoryInput;
use crate::providers::whisper_kit_transcription_provider::on_device_config;

pub struct ParakeetTranscriptionProvider {
    adapter: OnDeviceAdapter,
}

impl ParakeetTranscriptionProvider {
    /// Default Parakeet model version (multilingual TDT-0.6B v3 — supports
    /// the 25 European languages including Greek). The
    /// `NTAKKER_PARAKEET_MODEL` knob is informational only in v1 because
    /// FluidAudio's loader picks the model from the `AsrModelVersion`
    /// enum, not from a free-form string.
    pub const DEFAULT_MODEL_NAME: &'static str = "parakeet-tdt-0.6b-v3";

    /// FluidAudio needs at least one second of 16 kHz audio; below that
    /// `transcribe` returns `""`. (The check itself runs in the Swift
    /// provider.)
    pub const MINIMUM_SAMPLES: usize = 16_000;

    /// The Swift provider the Swift factory builds from `input` (the
    /// `parakeet` arm: `parakeetModel ?? modelId ?? defaultModelName`, and
    /// the language hint). `cancel`, when given, cancels the Swift task of
    /// a running call.
    ///
    /// Fails with `TranscriptionProviderUnavailable` when
    /// `libUntypeOnDevice.dylib` cannot be loaded; the reason names the
    /// paths tried.
    pub fn from_factory_input(input: &TranscriptionProviderFactoryInput, cancel: Option<CancelFlag>) -> Result<Self, NtakkerError> {
        let config = on_device_config(input);
        Ok(ParakeetTranscriptionProvider {
            adapter: OnDeviceAdapter::create(ProviderKind::Parakeet, "Parakeet", &config, cancel)?,
        })
    }

    /// The Swift `displayName` for `model_name`.
    pub fn display_name_for(model_name: &str) -> String {
        format!("Parakeet ({model_name})")
    }

    /// The model name the Swift factory resolved.
    pub fn model_name(&self) -> &str {
        self.adapter.bridge().model_name().unwrap_or_default()
    }

    /// Cancel the Swift task of every call running on this provider.
    pub fn cancel(&self) {
        self.adapter.bridge().cancel();
    }
}

impl TranscriptionProvider for ParakeetTranscriptionProvider {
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
    fn display_name() {
        assert_eq!(
            ParakeetTranscriptionProvider::display_name_for(ParakeetTranscriptionProvider::DEFAULT_MODEL_NAME),
            "Parakeet (parakeet-tdt-0.6b-v3)"
        );
    }
}
