//! Cohere Transcribe 2 with the real models, when `UNTYPE_COHERE_RUN=1` (the
//! models are downloaded, 2.4 GB, if they are not on this machine).

use std::process::Command;

use ntakker_core::{SourceTag, TranscriptionOptions, TranscriptionProvider};
use ntakker_providers::{OnDeviceModelKind, OnDeviceTranscribeProvider};

const ENDS_WHILE_BUSY: &str = "UNTYPE_COHERE_TEST_ENDS_WHILE_BUSY";

fn runs() -> bool {
    let run = std::env::var("UNTYPE_COHERE_RUN").as_deref() == Ok("1");
    if !run {
        eprintln!("skipped: UNTYPE_COHERE_RUN is not 1");
    }
    run
}

fn speech(language: &str) -> Vec<f32> {
    let path = format!("{}/tests/fixtures/on_device/speech-{language}.s16", env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(path).unwrap();
    bytes.chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect()
}

fn provider() -> OnDeviceTranscribeProvider {
    OnDeviceTranscribeProvider::new(OnDeviceModelKind::Cohere, &["el-GR".to_string(), "en".to_string()], None).unwrap()
}

fn transcribe(provider: &OnDeviceTranscribeProvider, samples: &[f32]) -> String {
    let options = TranscriptionOptions::new("cohere", None, None, Vec::new(), None, None);
    provider.transcribe(samples, SourceTag::Microphone, &options).unwrap()
}

#[test]
fn greek_then_english_in_one_piece() {
    if !runs() {
        return;
    }
    let provider = provider();
    let text = transcribe(&provider, &[speech("el"), vec![0.0; 8_000], speech("en")].concat());
    assert!(text.starts_with("Καλημέρα σας. Σήμερα θα μιλήσουμε για το πρόγραμμα της εβδομάδας"), "{text}");
    assert!(text.contains("quick brown fox jumps over the lazy dog"), "{text}");
    assert_eq!(transcribe(&provider, &vec![0.0; 160_000]), "");
    assert_eq!(transcribe(&provider, &[]), "");
}

/// The process ends well with the model loaded and a transcription running
/// (transcribe.cpp would abort it).
#[test]
fn the_process_ends_well_while_the_model_is_loaded() {
    if !runs() {
        return;
    }
    if std::env::var_os(ENDS_WHILE_BUSY).is_some() {
        provider().prepare().unwrap();
        std::thread::spawn(|| {
            let options = TranscriptionOptions::new("cohere", None, None, Vec::new(), None, None);
            while provider().transcribe(&speech("en"), SourceTag::Microphone, &options).is_ok() {}
        });
        std::thread::sleep(std::time::Duration::from_millis(500));
        std::process::exit(0);
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["the_process_ends_well", "--nocapture"])
        .env(ENDS_WHILE_BUSY, "1")
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
}
