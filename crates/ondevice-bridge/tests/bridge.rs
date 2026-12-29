//! Checks of the binding against the real `libUntypeOnDevice.dylib`.
//!
//! * Without `UNTYPE_ONDEVICE_DYLIB`: only the "library not found" path.
//! * With `UNTYPE_ONDEVICE_DYLIB=<path to the dylib>`: the providers are
//!   created with the Swift defaults and their properties compared with the
//!   values in the Swift sources. No model is loaded.
//! * With `UNTYPE_ONDEVICE_RUN_MODELS=1` in addition, and
//!   `UNTYPE_ONDEVICE_REFERENCE_BIN=<path to ondevice-reference>`: a spoken
//!   sentence is transcribed through this crate and through the original
//!   Swift provider, and the texts must be identical. A provider whose model
//!   is not already on this machine is skipped — nothing is downloaded.

use std::path::{Path, PathBuf};
use std::process::Command;

use ondevice_bridge::{
    ChunkPolicy, DYLIB_ENV, Error, LoadError, OnDeviceProvider, ProviderConfig, ProviderKind,
    SourceTag, SwiftError, TranscriptionMode, TranscriptionOptions,
};

/// The label `Retranscriber.makeProvider` gives the provider's logger.
const LOGGER_LABEL: &str = "untype-studio.retranscribe.provider";

fn dylib_configured() -> bool {
    if std::env::var_os(DYLIB_ENV).is_some() {
        return true;
    }
    eprintln!("skipped: {DYLIB_ENV} is not set");
    false
}

fn options(provider_id: &str) -> TranscriptionOptions {
    TranscriptionOptions {
        provider_id: provider_id.to_string(),
        api_key: None,
        model_id: None,
        language_hints: Vec::new(),
        custom_system_instruction: None,
        key_expires_at: None,
    }
}

fn swift_defaults(kind: ProviderKind) -> OnDeviceProvider {
    OnDeviceProvider::create_with_config(kind, &ProviderConfig::new(LOGGER_LABEL)).unwrap()
}

#[test]
fn without_the_dylib_the_error_names_the_paths_tried() {
    if std::env::var_os(DYLIB_ENV).is_some() {
        eprintln!("skipped: {DYLIB_ENV} is set");
        return;
    }
    let executable = std::env::current_exe().unwrap();
    let dir = executable.parent().unwrap();
    let expected = vec![
        dir.join("..")
            .join("Frameworks")
            .join("libUntypeOnDevice.dylib"),
        dir.join("libUntypeOnDevice.dylib"),
    ];
    assert_eq!(
        ondevice_bridge::version(),
        Err(Error::Unavailable(LoadError::NotFound {
            tried: expected.clone()
        }))
    );
    let error = OnDeviceProvider::create(ProviderKind::Parakeet, "{}").unwrap_err();
    assert_eq!(
        error,
        Error::Unavailable(LoadError::NotFound {
            tried: expected.clone()
        })
    );
    assert_eq!(
        error.to_string(),
        format!(
            "libUntypeOnDevice.dylib not found (tried: {}, {})",
            expected[0].display(),
            expected[1].display()
        )
    );
}

#[test]
fn version_and_defaults() {
    if !dylib_configured() {
        return;
    }
    assert_eq!(ondevice_bridge::version().unwrap(), "1.0.0");
    let defaults = ondevice_bridge::defaults().unwrap();
    assert_eq!(defaults.bridge_version, "1.0.0");
    // WhisperKitTranscriptionProvider.defaultModelName
    assert_eq!(
        defaults.whisper_kit_default_model_name,
        "openai_whisper-large-v3-v20240930_626MB"
    );
    // ParakeetTranscriptionProvider.defaultModelName
    assert_eq!(defaults.parakeet_default_model_name, "parakeet-tdt-0.6b-v3");
    // ChunkPolicy.onDevice
    assert_eq!(
        defaults.on_device_chunk_policy,
        ChunkPolicy::SilenceCut {
            target_seconds: 10.0,
            max_seconds: 14.0
        }
    );
    // OnDeviceModelCache.defaultIdleEviction
    assert_eq!(defaults.model_cache_idle_eviction_seconds, 600.0);
}

#[test]
fn whisperkit_with_swift_defaults() {
    if !dylib_configured() {
        return;
    }
    let provider = swift_defaults(ProviderKind::WhisperKit);
    assert_eq!(provider.properties().kind, "whisperkit");
    assert_eq!(provider.id(), "whisperkit");
    // displayName strips the "-v2024…" suffix of the default model.
    assert_eq!(
        provider.display_name(),
        "WhisperKit (openai_whisper-large-v3)"
    );
    assert_eq!(provider.supported_modes(), [TranscriptionMode::Batch]);
    assert_eq!(
        provider.chunk_policy(),
        ChunkPolicy::SilenceCut {
            target_seconds: 10.0,
            max_seconds: 14.0
        }
    );
    assert_eq!(
        provider.model_name(),
        Some("openai_whisper-large-v3-v20240930_626MB")
    );
    assert_eq!(provider.minimum_samples(), 6_400);
}

#[test]
fn parakeet_with_swift_defaults() {
    if !dylib_configured() {
        return;
    }
    let provider = swift_defaults(ProviderKind::Parakeet);
    assert_eq!(provider.properties().kind, "parakeet");
    assert_eq!(provider.id(), "parakeet");
    assert_eq!(provider.display_name(), "Parakeet (parakeet-tdt-0.6b-v3)");
    assert_eq!(provider.supported_modes(), [TranscriptionMode::Batch]);
    assert_eq!(
        provider.chunk_policy(),
        ChunkPolicy::SilenceCut {
            target_seconds: 10.0,
            max_seconds: 14.0
        }
    );
    assert_eq!(provider.model_name(), Some("parakeet-tdt-0.6b-v3"));
    assert_eq!(provider.minimum_samples(), 16_000);
}

/// `whisperKitModel ?? modelId ?? defaultModelName` (and the same for
/// Parakeet), resolved by the Swift factory.
#[test]
fn model_resolution_is_the_swift_factorys() {
    if !dylib_configured() {
        return;
    }
    let mut config = ProviderConfig::new(LOGGER_LABEL);
    config.model_id = Some("shared-model".into());
    let whisper = OnDeviceProvider::create_with_config(ProviderKind::WhisperKit, &config).unwrap();
    assert_eq!(whisper.model_name(), Some("shared-model"));
    assert_eq!(whisper.display_name(), "WhisperKit (shared-model)");
    let parakeet = OnDeviceProvider::create_with_config(ProviderKind::Parakeet, &config).unwrap();
    assert_eq!(parakeet.model_name(), Some("shared-model"));
    assert_eq!(parakeet.display_name(), "Parakeet (shared-model)");

    config.whisper_kit_model = Some("openai_whisper-small-v20240101".into());
    config.parakeet_model = Some("parakeet-other".into());
    let whisper = OnDeviceProvider::create_with_config(ProviderKind::WhisperKit, &config).unwrap();
    assert_eq!(whisper.model_name(), Some("openai_whisper-small-v20240101"));
    assert_eq!(whisper.display_name(), "WhisperKit (openai_whisper-small)");
    let parakeet = OnDeviceProvider::create_with_config(ProviderKind::Parakeet, &config).unwrap();
    assert_eq!(parakeet.model_name(), Some("parakeet-other"));
    assert_eq!(parakeet.display_name(), "Parakeet (parakeet-other)");
}

/// Below the provider's minimum the Swift `transcribe` returns "" before
/// touching the model, so this runs without one.
#[test]
fn input_below_the_minimum_is_silence() {
    if !dylib_configured() {
        return;
    }
    for (kind, id) in [
        (ProviderKind::WhisperKit, "whisperkit"),
        (ProviderKind::Parakeet, "parakeet"),
    ] {
        let provider = swift_defaults(kind);
        let samples = vec![0.25_f32; provider.minimum_samples() - 1];
        for source in [SourceTag::Microphone, SourceTag::System] {
            let done = provider.transcribe(&samples, source, &options(id)).unwrap();
            assert_eq!(done.value, "");
            assert!(!done.cancelled);
        }
        let done = provider
            .transcribe(&[], SourceTag::System, &options(id))
            .unwrap();
        assert_eq!(done.value, "");
        // Nothing is running: cancel is a no-op.
        provider.cancel();
    }
}

#[test]
fn streaming_is_refused_with_the_swift_error() {
    if !dylib_configured() {
        return;
    }
    let cases = [
        (
            ProviderKind::WhisperKit,
            "whisperkit",
            "WhisperKit provider is batch-only; streaming mode is not supported. Use 'apple' for streaming on macOS 26+.",
        ),
        (
            ProviderKind::Parakeet,
            "parakeet",
            "Parakeet provider is batch-only; streaming mode is not supported. Use 'apple' or 'soniox' for streaming.",
        ),
    ];
    for (kind, id, reason) in cases {
        let provider = swift_defaults(kind);
        let error = provider
            .open_streaming_session(SourceTag::Microphone, &options(id))
            .unwrap_err();
        let Error::Swift { error, cancelled } = error else {
            panic!("expected a Swift error, got {error:?}");
        };
        let SwiftError::NtakkerError(info) = *error else {
            panic!("expected a NtakkerError, got {error:?}");
        };
        assert!(!cancelled);
        assert_eq!(info.case_name, "transcriptionConfigConflict");
        assert_eq!(info.string_value("reason"), Some(reason));
        assert_eq!(info.values.len(), 1);
        assert_eq!(
            info.description,
            format!("transcription configuration conflict: {reason}")
        );
        assert_eq!(info.localized_description, info.description);
        assert_eq!(
            info.remediation,
            "Adjust the conflicting flags (e.g. set --transcribe-source mixed when --mic none, or pass --transcribe none to disable transcription)."
        );
        assert_eq!(info.exit_code, 64);
    }
}

#[test]
fn bad_configuration_is_a_bridge_error() {
    if !dylib_configured() {
        return;
    }
    let unknown_key = OnDeviceProvider::create(
        ProviderKind::WhisperKit,
        r#"{"loggerLabel":"l","languageHints":[],"whisperKitModle":"x"}"#,
    )
    .unwrap_err();
    assert_eq!(
        unknown_key,
        Error::Swift {
            error: Box::new(SwiftError::BridgeError {
                code: "invalidJSON".into(),
                description: "config_json has unknown keys: whisperKitModle".into(),
                localized_description: "config_json has unknown keys: whisperKitModle".into(),
            }),
            cancelled: false,
        }
    );
    let missing_label =
        OnDeviceProvider::create(ProviderKind::Parakeet, r#"{"languageHints":[]}"#).unwrap_err();
    assert!(is_invalid_json(&missing_label), "{missing_label:?}");
    let not_json = OnDeviceProvider::create(ProviderKind::Parakeet, "nope").unwrap_err();
    assert!(is_invalid_json(&not_json), "{not_json:?}");
}

fn is_invalid_json(error: &Error) -> bool {
    match error {
        Error::Swift { error, .. } => {
            matches!(&**error, SwiftError::BridgeError { code, .. } if code == "invalidJSON")
        }
        _ => false,
    }
}

/// Many providers created, used from several threads, and dropped.
#[test]
fn handles_are_usable_from_several_threads() {
    if !dylib_configured() {
        return;
    }
    let provider = swift_defaults(ProviderKind::Parakeet);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..50 {
                    let done = provider
                        .transcribe(&[0.0; 100], SourceTag::System, &options("parakeet"))
                        .unwrap();
                    assert_eq!(done.value, "");
                    provider.cancel();
                }
            });
        }
    });
}

// ---------------------------------------------------------------------
// Real transcription (UNTYPE_ONDEVICE_RUN_MODELS=1)
// ---------------------------------------------------------------------

const SENTENCE: &str =
    "The quick brown fox jumps over the lazy dog. Then it walks slowly back home.";

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME is not set"))
}

/// Where WhisperKit (swift-transformers' `HubApi`, `Documents/huggingface`)
/// keeps the default model.
fn whisperkit_model_folder() -> PathBuf {
    home().join("Documents/huggingface/models/argmaxinc/whisperkit-coreml/openai_whisper-large-v3-v20240930_626MB")
}

/// `AsrModels.defaultCacheDirectory(for: .v3)` of FluidAudio.
fn parakeet_model_folder() -> PathBuf {
    home().join("Library/Application Support/FluidAudio/Models/parakeet-tdt-0.6b-v3-coreml")
}

/// `SENTENCE` spoken by `/usr/bin/say`, as 16 kHz mono Float32 samples.
fn speech_samples(dir: &Path) -> Vec<f32> {
    let wav = dir.join("speech.wav");
    let status = Command::new("/usr/bin/say")
        .arg("-o")
        .arg(&wav)
        .arg("--data-format=LEF32@16000")
        .arg(SENTENCE)
        .status()
        .expect("could not run /usr/bin/say");
    assert!(status.success(), "say failed");
    let bytes = std::fs::read(&wav).unwrap();
    wav_float_data(&bytes)
}

/// The `data` chunk of a RIFF/WAVE file holding little-endian Float32.
fn wav_float_data(bytes: &[u8]) -> Vec<f32> {
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = at + 8;
        if &bytes[at..at + 4] == b"data" {
            let end = (body + size).min(bytes.len());
            return bytes[body..end]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
        }
        at = body + size + (size & 1);
    }
    panic!("no data chunk in the WAV file");
}

fn transcribe_both_ways(kind: ProviderKind, id: &str, model_folder: &Path) {
    if !dylib_configured() {
        return;
    }
    if std::env::var("UNTYPE_ONDEVICE_RUN_MODELS").as_deref() != Ok("1") {
        eprintln!("skipped: UNTYPE_ONDEVICE_RUN_MODELS is not 1");
        return;
    }
    if !model_folder.is_dir() {
        eprintln!(
            "skipped: the {id} model is not on this machine ({})",
            model_folder.display()
        );
        return;
    }
    let reference = std::env::var_os("UNTYPE_ONDEVICE_REFERENCE_BIN")
        .expect("UNTYPE_ONDEVICE_REFERENCE_BIN must name the ondevice-reference executable");

    let dir = tempfile::tempdir().unwrap();
    let samples = speech_samples(dir.path());
    assert!(
        samples.len() >= 3 * 16_000,
        "the spoken sentence is shorter than 3 s"
    );
    let raw = dir.path().join("speech.f32");
    std::fs::write(
        &raw,
        samples
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect::<Vec<u8>>(),
    )
    .unwrap();

    for (source, source_name) in [
        (SourceTag::Microphone, "microphone"),
        (SourceTag::System, "system"),
    ] {
        // The original Swift provider, in its own process.
        let output = Command::new(&reference)
            .arg(id)
            .arg(&raw)
            .arg(source_name)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "ondevice-reference failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let expected = String::from_utf8(output.stdout).unwrap();
        assert!(!expected.is_empty(), "the Swift provider returned no text");

        // The same call through the bridge.
        let provider = swift_defaults(kind);
        let prepared = provider.prepare().unwrap();
        assert!(!prepared.cancelled);
        let done = provider.transcribe(&samples, source, &options(id)).unwrap();
        assert!(!done.cancelled);
        assert_eq!(done.value, expected, "{id} / {source_name}");
        eprintln!("{id} / {source_name}: {:?}", done.value);
    }
}

/// A model name that does not exist: WhisperKit asks the model repository,
/// finds nothing and fails without downloading anything. This runs a real
/// suspended Swift call through the bridge, with `cancel()` arriving while
/// it runs, and checks the Swift error that comes back. Needs the network,
/// so it is part of the UNTYPE_ONDEVICE_RUN_MODELS=1 checks.
#[test]
fn a_failed_model_load_is_the_swift_providers_error() {
    if !dylib_configured() {
        return;
    }
    if std::env::var("UNTYPE_ONDEVICE_RUN_MODELS").as_deref() != Ok("1") {
        eprintln!("skipped: UNTYPE_ONDEVICE_RUN_MODELS is not 1");
        return;
    }
    let model = "untype-bridge-test-no-such-model";
    let mut config = ProviderConfig::new(LOGGER_LABEL);
    config.whisper_kit_model = Some(model.into());
    let provider = OnDeviceProvider::create_with_config(ProviderKind::WhisperKit, &config).unwrap();
    let samples = vec![0.0_f32; 16_000];
    let error = std::thread::scope(|scope| {
        let call = scope
            .spawn(|| provider.transcribe(&samples, SourceTag::Microphone, &options("whisperkit")));
        std::thread::sleep(std::time::Duration::from_millis(20));
        provider.cancel();
        call.join().unwrap().unwrap_err()
    });
    let Error::Swift { error, cancelled } = error else {
        panic!("expected a Swift error, got {error:?}");
    };
    eprintln!("cancelled={cancelled} error={error}");
    let SwiftError::NtakkerError(info) = *error else {
        panic!("expected a NtakkerError, got {error:?}");
    };
    assert_eq!(info.case_name, "transcriptionProviderUnavailable");
    let reason = info.string_value("reason").unwrap();
    let prefix = format!("WhisperKit failed to load model '{model}': ");
    assert!(reason.starts_with(&prefix), "{reason}");
    assert_eq!(
        info.description,
        format!("transcription provider unavailable: {reason}")
    );
    assert_eq!(info.exit_code, 70);
}

#[test]
fn whisperkit_transcribes_like_the_swift_provider() {
    transcribe_both_ways(
        ProviderKind::WhisperKit,
        "whisperkit",
        &whisperkit_model_folder(),
    );
}

#[test]
fn parakeet_transcribes_like_the_swift_provider() {
    transcribe_both_ways(ProviderKind::Parakeet, "parakeet", &parakeet_model_folder());
}
