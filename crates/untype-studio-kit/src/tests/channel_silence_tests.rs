//! Port of `Tests/UntypeStudioTests/ChannelSilenceTests.swift`.
//!
//! Silencing one channel of a split recording (2026-10-21).

use std::collections::HashMap;
use std::path::Path;

use apple_av::{AudioFile, PcmBuffer};
use ntakker_core::CancelFlag;

use super::t0;
use crate::cutting::channel_silence::{ChannelSilence, SilenceGain};
use crate::cutting::cut_plan::{CutPlan, CutRange};
use crate::cutting::recording_cut_exporter::{CutExportOptions, RecordingCutExporter};
use crate::foundation_ext as fx;
use crate::library::recording::AudioTrackRole;
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::StudioMetadata;

fn samples(url: &Path) -> (f64, Vec<f32>) {
    let mut f = AudioFile::for_reading(url).unwrap();
    let format = f.processing_format();
    let mut buf = PcmBuffer::new(&format, f.length() as u32).unwrap();
    f.read(&mut buf).unwrap();
    (format.sample_rate(), buf.float_channel(0).unwrap().to_vec())
}

/// ranges merge per channel; the gain is 0 inside, 1 outside, with short fades at the edges
#[test]
fn ranges_and_gain() {
    let mut s = ChannelSilence::new();
    assert!(s.is_empty());
    s.add(CutRange::new(1.0, 2.0), AudioTrackRole::Microphone, 10.0);
    s.add(CutRange::new(1.5, 3.0), AudioTrackRole::Microphone, 10.0);
    s.add(CutRange::new(9.0, 20.0), AudioTrackRole::System, 10.0);
    assert_eq!(s.ranges(AudioTrackRole::Microphone), [CutRange::new(1.0, 3.0)]);
    assert_eq!(s.ranges(AudioTrackRole::System), [CutRange::new(9.0, 10.0)], "clamped to the recording");
    assert_eq!(s.silenced_duration(AudioTrackRole::Microphone), 2.0);

    let rate = 1_000.0;
    let r = [CutRange::new(1.0, 3.0)];
    assert_eq!(SilenceGain::gain(500, &r, rate), 1.0);
    assert_eq!(SilenceGain::gain(1_000, &r, rate), 1.0, "fade starts at the edge");
    assert_eq!(SilenceGain::gain(1_005, &r, rate), 0.5);
    assert_eq!(SilenceGain::gain(2_000, &r, rate), 0.0);
    assert_eq!(SilenceGain::gain(2_995, &r, rate), 0.5);
    assert_eq!(SilenceGain::gain(3_000, &r, rate), 1.0);

    let mut chans: Vec<Vec<f32>> = vec![vec![1.0; 100]];
    SilenceGain::apply_channels(&r, &mut chans, 1_950, rate);
    assert!(chans[0].iter().all(|v| *v == 0.0), "a block inside the range is silenced");
    s.remove(CutRange::new(1.0, 3.0), AudioTrackRole::Microphone);
    s.clear();
    assert!(s.is_empty());
}

/// Export Copy silences the range on one channel only, together with a cut
#[test]
fn export_silences_one_channel() {
    let root = StudioFixtures::temp_dir("silence");
    let folder = root.join("session");
    apple_av::files::create_directory(&folder, true).unwrap();
    StudioFixtures::write_wav(&folder.join("rec.mic.wav"), 6.0, 16_000.0, 1, |_| 0.25);
    StudioFixtures::write_wav(&folder.join("rec.system.wav"), 6.0, 16_000.0, 1, |_| -0.5);
    let mic = folder.join("rec.mic.wav");
    let before = std::fs::read(&mic).unwrap();
    let rec = RecordingLibraryScanner::scan(&root).remove(0);

    let mut silence = ChannelSilence::new();
    silence.add(CutRange::new(1.0, 2.0), AudioTrackRole::Microphone, 6.0);
    let result = RecordingCutExporter::export(
        &rec,
        &CutPlan::new(&[CutRange::new(4.0, 5.0)], 6.0),
        &HashMap::new(),
        t0(),
        &StudioMetadata::default(),
        &CutExportOptions { silence, ..CutExportOptions::default() },
        t0(),
        &CancelFlag::new(),
        &mut |_| {},
    )
    .unwrap();
    assert!(fx::has_prefix(&fx::last_path_component(&result.folder), "session-cut-silenced-"));
    assert_eq!(result.silenced_seconds, HashMap::from([(AudioTrackRole::Microphone, 1.0)]));
    assert_eq!(std::fs::read(&mic).unwrap(), before, "the original is not changed");

    let (rate, m) = samples(&result.folder.join("rec.mic.wav"));
    let (_, sys) = samples(&result.folder.join("rec.system.wav"));
    assert!(m.len() == (5.0 * rate) as usize && sys.len() == m.len(), "the cut removed 1 s from both");
    assert!((m[(0.5 * rate) as usize] - 0.25).abs() < 0.01, "before the silence: the mic");
    assert!(m[(1.1 * rate) as usize..(1.9 * rate) as usize].iter().all(|v| v.abs() < 0.0001), "inside: silence");
    assert!((m[(2.5 * rate) as usize] - 0.25).abs() < 0.01, "after: the mic again");
    assert!(sys.iter().all(|v| (v + 0.5).abs() < 0.01), "the system track is untouched");
}

/// silences alone are something to export
#[test]
fn silence_only_exports() {
    let root = StudioFixtures::temp_dir("silence-only");
    StudioFixtures::write_wav(&root.join("rec.mic.wav"), 2.0, 16_000.0, 1, |_| 0.25);
    StudioFixtures::write_wav(&root.join("rec.system.wav"), 2.0, 16_000.0, 1, |_| 0.25);
    let rec = RecordingLibraryScanner::scan(&root).remove(0);
    let mut silence = ChannelSilence::new();
    silence.add(CutRange::new(0.0, 2.0), AudioTrackRole::System, 2.0);
    let result = RecordingCutExporter::export(
        &rec,
        &CutPlan::new(&[], 2.0),
        &HashMap::new(),
        t0(),
        &StudioMetadata::default(),
        &CutExportOptions { silence, ..CutExportOptions::default() },
        t0(),
        &CancelFlag::new(),
        &mut |_| {},
    )
    .unwrap();
    let (_, sys) = samples(&result.folder.join("rec.system.wav"));
    let (_, m) = samples(&result.folder.join("rec.mic.wav"));
    assert!(sys[200..sys.len() - 200].iter().all(|v| v.abs() < 0.0001), "whole system track silenced");
    assert!(m.iter().all(|v| (v - 0.25).abs() < 0.01));
}
