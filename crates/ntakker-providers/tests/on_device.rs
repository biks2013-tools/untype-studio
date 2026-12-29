//! The two on-device adapters.
//!
//! With `UNTYPE_ONDEVICE_DYLIB` naming `libUntypeOnDevice.dylib`, the
//! providers are built through the dylib (the real Swift factory and
//! providers) and their properties are checked — against the Swift
//! constants the dylib reports, against the recorded `swiftref
//! provider-factory` results, and against this crate's ports of the
//! display-name rules. Nothing here loads a model: `transcribe` is only
//! called with fewer samples than the Swift providers accept.
//!
//! Without it, the factory must fail with
//! `TranscriptionProviderUnavailable` naming the paths tried.

use std::collections::HashSet;

use ntakker_core::{ChunkPolicy, Logger, NtakkerError, SourceTag, TranscriptionMode, TranscriptionOptions};
use ntakker_providers::{
    ParakeetTranscriptionProvider, TranscriptionProviderFactory, TranscriptionProviderFactoryInput,
    WhisperKitTranscriptionProvider,
};

fn dylib_configured() -> bool {
    std::env::var_os(ondevice_bridge::DYLIB_ENV).is_some_and(|path| std::path::Path::new(&path).is_file())
}

fn input(provider_id: &str) -> TranscriptionProviderFactoryInput {
    TranscriptionProviderFactoryInput::new(provider_id, None, None, Logger::new("untype-studio.retranscribe.provider"), None)
}

fn options(provider_id: &str) -> TranscriptionOptions {
    TranscriptionOptions::new(provider_id, None, None, vec!["el-GR".to_string()], None, None)
}

fn swift_fixture(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/provider_factory.json");
    let all: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    all[name].clone()
}

#[test]
fn missing_dylib_is_an_unavailable_provider() {
    if dylib_configured() {
        return;
    }
    for (id, name) in [("whisperkit", "WhisperKit"), ("parakeet", "Parakeet")] {
        let Err(error) = TranscriptionProviderFactory::build(&input(id)) else {
            panic!("{id}: built without the dylib");
        };
        let NtakkerError::TranscriptionProviderUnavailable { reason } = &error else {
            panic!("{id}: {error:?}");
        };
        let tried = ondevice_bridge::candidate_paths(
            std::env::var_os(ondevice_bridge::DYLIB_ENV).as_deref(),
            std::env::current_exe().ok().as_deref(),
        );
        assert!(!tried.is_empty());
        let listed = tried.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ");
        assert_eq!(reason, &format!("{name} is not available: libUntypeOnDevice.dylib not found (tried: {listed})"));
        assert_eq!(error.description(), format!("transcription provider unavailable: {reason}"));
    }
}

#[test]
fn whisperkit_through_the_dylib() {
    if !dylib_configured() {
        eprintln!("skipped: {} is not set", ondevice_bridge::DYLIB_ENV);
        return;
    }
    let defaults = ondevice_bridge::defaults().unwrap();
    assert_eq!(defaults.whisper_kit_default_model_name, WhisperKitTranscriptionProvider::DEFAULT_MODEL_NAME);

    // (input changes, the model the Swift factory must resolve, the
    // recorded Swift factory case with the same input)
    let mut tuned = input("whisperkit");
    tuned.model_id = Some("shared-model".to_string());
    tuned.whisper_kit_model = Some("openai_whisper-tiny".to_string());
    let mut shared = input("whisperkit");
    shared.model_id = Some("openai_whisper-large-v3-v20240930_turbo".to_string());
    let cases = [
        (input("whisperkit"), WhisperKitTranscriptionProvider::DEFAULT_MODEL_NAME, "in-whisperkit"),
        (tuned, "openai_whisper-tiny", "in-whisperkit-model"),
        (shared, "openai_whisper-large-v3-v20240930_turbo", "in-whisperkit-shared-model"),
    ];
    for (input, model, fixture) in cases {
        let provider = TranscriptionProviderFactory::build(&input).unwrap();
        let swift = swift_fixture(fixture);
        assert_eq!(provider.id(), "whisperkit");
        assert_eq!(provider.id(), swift["id"]);
        assert_eq!(provider.display_name(), WhisperKitTranscriptionProvider::display_name_for(model));
        assert_eq!(provider.display_name(), swift["displayName"], "{fixture}");
        assert_eq!(provider.supported_modes(), HashSet::from([TranscriptionMode::Batch]));
        assert_eq!(swift["modes"], serde_json::json!(["batch"]));
        assert_eq!(provider.chunk_policy(), ChunkPolicy::ON_DEVICE);
        assert_eq!(provider.chunk_policy(), ChunkPolicy::SilenceCut { target_seconds: 10.0, max_seconds: 14.0 });
        assert_eq!(swift["chunkPolicy"], "silenceCut:10.0:14.0");

        let direct = WhisperKitTranscriptionProvider::from_factory_input(&input, None).unwrap();
        assert_eq!(direct.model_name(), model);

        // Below the provider's minimum: "" without loading the model.
        let quiet = vec![0.0f32; WhisperKitTranscriptionProvider::MINIMUM_SAMPLES - 1];
        assert_eq!(provider.transcribe(&quiet, SourceTag::Microphone, &options("whisperkit")).unwrap(), "");
        assert_eq!(provider.transcribe(&[], SourceTag::System, &options("whisperkit")).unwrap(), "");

        let error = provider.open_streaming_session(SourceTag::Microphone, &options("whisperkit")).err().unwrap();
        let error = error.downcast_ref::<NtakkerError>().expect("a NtakkerError");
        assert!(matches!(error, NtakkerError::TranscriptionConfigConflict { .. }), "{error:?}");
        assert!(error.description().starts_with("transcription configuration conflict: WhisperKit"), "{}", error.description());
    }
}

#[test]
fn parakeet_through_the_dylib() {
    if !dylib_configured() {
        eprintln!("skipped: {} is not set", ondevice_bridge::DYLIB_ENV);
        return;
    }
    let defaults = ondevice_bridge::defaults().unwrap();
    assert_eq!(defaults.parakeet_default_model_name, ParakeetTranscriptionProvider::DEFAULT_MODEL_NAME);

    let mut tuned = input("parakeet");
    tuned.model_id = Some("shared-model".to_string());
    tuned.parakeet_model = Some("own-model".to_string());
    tuned.parakeet_language = Some("el".to_string());
    let mut shared = input("parakeet");
    shared.model_id = Some("shared-model".to_string());
    let cases = [
        (input("parakeet"), ParakeetTranscriptionProvider::DEFAULT_MODEL_NAME, "in-parakeet"),
        (tuned, "own-model", "in-parakeet-model"),
        (shared, "shared-model", "in-parakeet-shared-model"),
    ];
    for (input, model, fixture) in cases {
        let provider = TranscriptionProviderFactory::build(&input).unwrap();
        let swift = swift_fixture(fixture);
        assert_eq!(provider.id(), "parakeet");
        assert_eq!(provider.id(), swift["id"]);
        assert_eq!(provider.display_name(), ParakeetTranscriptionProvider::display_name_for(model));
        assert_eq!(provider.display_name(), swift["displayName"], "{fixture}");
        assert_eq!(provider.supported_modes(), HashSet::from([TranscriptionMode::Batch]));
        assert_eq!(swift["modes"], serde_json::json!(["batch"]));
        assert_eq!(provider.chunk_policy(), ChunkPolicy::ON_DEVICE);
        assert_eq!(swift["chunkPolicy"], "silenceCut:10.0:14.0");

        let direct = ParakeetTranscriptionProvider::from_factory_input(&input, None).unwrap();
        assert_eq!(direct.model_name(), model);

        let quiet = vec![0.0f32; ParakeetTranscriptionProvider::MINIMUM_SAMPLES - 1];
        assert_eq!(provider.transcribe(&quiet, SourceTag::Microphone, &options("parakeet")).unwrap(), "");

        let error = provider.open_streaming_session(SourceTag::System, &options("parakeet")).err().unwrap();
        let error = error.downcast_ref::<NtakkerError>().expect("a NtakkerError");
        assert!(matches!(error, NtakkerError::TranscriptionConfigConflict { .. }), "{error:?}");
        assert!(error.description().starts_with("transcription configuration conflict: Parakeet"), "{}", error.description());
    }
}

/// A cancel flag given to the factory reaches the on-device provider: a
/// call made after it is set runs in a cancelled Swift task. Below the
/// minimum the Swift provider returns "" before it looks at cancellation,
/// so this only shows the path works and does not hang.
#[test]
fn cancel_flag_reaches_the_on_device_provider() {
    if !dylib_configured() {
        eprintln!("skipped: {} is not set", ondevice_bridge::DYLIB_ENV);
        return;
    }
    let flag = ntakker_core::CancelFlag::new();
    let provider = TranscriptionProviderFactory::build_cancellable(&input("parakeet"), flag.clone()).unwrap();
    flag.cancel();
    let outcome = provider.transcribe(&[0.0; 100], SourceTag::Microphone, &options("parakeet"));
    match outcome {
        Ok(text) => assert_eq!(text, ""),
        Err(error) => assert!(error.to_string().contains("ancel"), "{error}"),
    }
}
