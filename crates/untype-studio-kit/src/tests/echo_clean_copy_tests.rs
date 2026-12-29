//! Port of `Tests/UntypeStudioTests/EchoCleanCopyTests.swift`.
//!
//! Remove Echo into a Copy (2026-11-21).

use std::path::Path;

use apple_av::{AudioFile, PcmBuffer, files};
use ntakker_core::CancelFlag;
use ntakker_core::foundation::date as nfdate;

use super::{plus, t0};
use crate::audio::echo_cleaner::EchoCleanerError;
use crate::audio::echo_processor::EchoFilterSettings;
use crate::cutting::recording_cut_exporter::RecordingCutExporter;
use crate::foundation_ext as fx;
use crate::library::recording::AudioTrackRole;
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::test_support::StudioFixtures;
use crate::transcript::transcript_document::TranscriptDocument;

// Swift's `sinf`.
unsafe extern "C" {
    safe fn sinf(x: f32) -> f32;
}

fn samples(url: &Path) -> Vec<f32> {
    let mut f = AudioFile::for_reading(url).unwrap();
    let format = f.processing_format();
    let mut buf = PcmBuffer::new(&format, f.length() as u32).unwrap();
    f.read(&mut buf).unwrap();
    buf.float_channel(0).unwrap().to_vec()
}

fn power(x: &[f32]) -> f32 {
    x.iter().fold(0f32, |acc, v| acc + v * v) / x.len().max(1) as f32
}

/// Noise whose level rises and falls once a second (never silent),
/// so its envelope has a shape the delay estimate can follow.
fn swelling_noise(n: usize, rate: usize) -> Vec<f32> {
    let mut s: u64 = 11;
    (0..n)
        .map(|i| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let level = 0.25 + 0.15 * sinf(2.0 * crate::audio::residual_echo_suppressor::SWIFT_FLOAT_PI * i as f32 / rate as f32);
            ((s >> 40) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * level
        })
        .collect()
}

/// the copy's microphone track loses the echo; the original and the system track are untouched
#[test]
fn clean_copy() {
    let (rate, seconds, delay) = (16_000usize, 20usize, 1_280usize); // 80 ms
    let root = StudioFixtures::temp_dir("clean");
    let folder = root.join("session");
    files::create_directory(&folder, true).unwrap();
    let sys = swelling_noise(rate * seconds, rate);
    let (mic, system) = (folder.join("rec.mic.wav"), folder.join("rec.system.wav"));
    StudioFixtures::write_wav(&system, seconds as f64, 16_000.0, 1, |i| sys[i]);
    StudioFixtures::write_wav(&mic, seconds as f64, 16_000.0, 1, |i| if i >= delay { 0.5 * sys[i - delay] } else { 0.0 });
    TranscriptDocument::write(
        &[StudioFixtures::segment_at("hello", plus(t0(), 3.0))],
        &folder.join("rec.transcript.jsonl"),
        false,
    )
    .unwrap();
    let (mic_before, system_before) = (std::fs::read(&mic).unwrap(), std::fs::read(&system).unwrap());

    let rec = RecordingLibraryScanner::scan(&root).remove(0);
    assert!(rec.has_echo_reference());
    let result = RecordingCutExporter::clean_copy(
        &rec,
        EchoFilterSettings::STANDARD,
        nfdate::from_time_interval_since_1970(1_800_000_500.0),
        &CancelFlag::new(),
        &mut |_| {},
    )
    .unwrap();

    assert!(fx::has_prefix(&fx::last_path_component(&result.folder), "session-clean-"));
    assert_eq!(result.removed_seconds, 0.0);
    assert!((result.echo_delay.unwrap_or(0.0) - 0.08).abs() < 0.005);
    assert_eq!(std::fs::read(&mic).unwrap(), mic_before);
    assert_eq!(std::fs::read(&system).unwrap(), system_before);

    let copy = RecordingLibraryScanner::recordings_in_folder(&result.folder).remove(0);
    assert!(copy.has_echo_reference());
    assert_eq!(copy.transcripts.len(), 1);
    let cleaned = samples(&copy.tracks.iter().find(|t| t.role == AudioTrackRole::Microphone).unwrap().url);
    let original = samples(&mic);
    assert_eq!(cleaned.len(), original.len());
    assert_eq!(samples(&copy.tracks.iter().find(|t| t.role == AudioTrackRole::System).unwrap().url), samples(&system));
    let tail = rate * 5;
    let reduction = 10.0 * (power(&original[tail..]) / power(&cleaned[tail..]).max(1e-12)).log10();
    assert!(reduction > 15.0, "echo reduced by {reduction} dB");
    let _ = std::fs::remove_dir_all(&root);
}

/// a recording without separate microphone and system tracks is refused
#[test]
fn not_split() {
    let root = StudioFixtures::temp_dir("clean-mixed");
    let folder = root.join("session");
    files::create_directory(&folder, true).unwrap();
    StudioFixtures::write_wav_default(&folder.join("rec.wav"), 2.0);
    let rec = RecordingLibraryScanner::scan(&root).remove(0);
    assert!(!rec.has_echo_reference());
    let error =
        RecordingCutExporter::clean_copy(&rec, EchoFilterSettings::STANDARD, nfdate::now(), &CancelFlag::new(), &mut |_| {})
            .expect_err("refused");
    assert!(error.downcast_ref::<EchoCleanerError>().is_some());
    assert_eq!(RecordingLibraryScanner::scan(&root).len(), 1, "nothing was written");
    let _ = std::fs::remove_dir_all(&root);
}
