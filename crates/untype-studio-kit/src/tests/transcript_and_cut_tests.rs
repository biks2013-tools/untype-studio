//! Port of `Tests/UntypeStudioTests/TranscriptAndCutTests.swift`: the
//! suites "Segment timing and transcript documents", "Cut plan and
//! retiming", "Waveform peaks", "Real file cut", "Real echo filter",
//! "Echo delay" and "Echo-cleaned copy".
//!
//! The suites gated by an environment variable in Swift
//! (`STUDIO_WAVEFORM_FILE`, `STUDIO_CUT_FILE` + `STUDIO_CUT_OUT`,
//! `STUDIO_AEC_DIR` + `STUDIO_AEC_START`) do nothing here either unless
//! it is set.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use apple_av::files;
use apple_av::format::AV_FORMAT_ID_KEY;
use apple_av::{AudioFile, PcmBuffer};
use ntakker_core::foundation::date as nfdate;
use ntakker_core::{CancelFlag, JSONLTranscriptReader, SourceTag};

use super::{plus, t0};
use crate::audio::echo_cleaner::EchoCleaner;
use crate::audio::echo_delay_estimator::EchoDelayEstimator;
use crate::audio::echo_processor::{Adaptation, EchoFilterSettings, EchoProcessor, Suppression};
use crate::audio::waveform_peaks::WaveformPeaks;
use crate::cutting::cut_plan::{CutPlan, CutRange, TranscriptRetimer};
use crate::cutting::recording_cut_exporter::{AudioCutError, AudioCutter, CutExportOptions, RecordingCutExporter};
use crate::foundation_ext as fx;
use crate::library::recording::{AudioTrackRole, TranscriptFile};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::StudioMetadata;
use crate::transcript::transcript_document::{SegmentTiming, TranscriptDocument, TranscriptEntry};

fn segment(text: &str, at: f64, duration: f64, model: &str) -> ntakker_core::TranscriptSegment {
    StudioFixtures::segment(text, plus(t0(), at), Some(duration), Some(model), SourceTag::Microphone, None)
}

/// streaming timestamps are the start; batch ones subtract the duration; nudge applies to live only
#[test]
fn placement() {
    let live = segment("a", 10.0, 2.0, "soniox");
    assert_eq!(SegmentTiming::placement(&live, t0(), false, 0.0), (10.0, 12.0));
    let batch = segment("b", 10.0, 4.0, "parakeet");
    assert_eq!(SegmentTiming::placement(&batch, t0(), false, -1.0), (5.0, 9.0));
    assert_eq!(SegmentTiming::placement(&batch, t0(), true, -1.0), (10.0, 14.0));
    let early = segment("c", 1.0, 4.0, "gemini");
    assert_eq!(SegmentTiming::placement(&early, t0(), false, 0.0).0, 0.0);
}

/// edit + save keeps a one-time backup and round-trips through the reader
#[test]
fn edit_and_save() {
    let dir = StudioFixtures::temp_dir("doc");
    let url = dir.join("r.transcript.jsonl");
    let a = StudioFixtures::segment("helo", t0(), Some(2.0), Some("soniox"), SourceTag::Microphone, Some("1"));
    let b = StudioFixtures::segment_at("world", plus(t0(), 3.0));
    TranscriptDocument::write(&[a.clone(), b.clone()], &url, true).unwrap();

    let mut doc = TranscriptDocument::load(TranscriptFile::new(&url, ""));
    assert_eq!(doc.segments().len(), 2);
    assert!(doc.update_text(a.id, "hello"));
    doc.save().unwrap();
    let orig = PathBuf::from(format!("{}.orig", url.display()));
    assert!(orig.exists());
    let again = JSONLTranscriptReader::read(&url);
    assert_eq!(again.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["hello", "world"]);
    assert_eq!(again[0].speaker.as_deref(), Some("1"));

    doc.update_text(b.id, "word");
    doc.save().unwrap();
    let orig = JSONLTranscriptReader::read(&orig);
    assert_eq!(
        orig.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
        ["helo", "world"],
        "the backup is the untouched original"
    );
}

/// studio metadata round-trips and names speakers
#[test]
fn metadata() {
    let url = StudioFixtures::temp_dir("meta").join("r.studio.json");
    assert_eq!(StudioMetadata::load(&url).unwrap(), StudioMetadata::default());
    let mut m = StudioMetadata {
        audio_start: Some(t0()),
        speaker_names: BTreeMap::from([("1".to_string(), "Maria".to_string())]),
        sync_offset_sec: 1.5,
        ..StudioMetadata::default()
    };
    m.exact_timing_transcripts = vec!["x.transcript.jsonl".to_string()];
    m.save(&url).unwrap();
    let back = StudioMetadata::load(&url).unwrap();
    assert_eq!(back, m);
    assert_eq!(back.speaker_name(Some("1")).as_deref(), Some("Maria"));
    assert_eq!(back.speaker_name(Some("spk:2")).as_deref(), Some("Speaker 2"));
    assert_eq!(back.speaker_name(None), None);
    std::fs::write(&url, "{not json").unwrap();
    assert!(StudioMetadata::load(&url).is_err());
}

/// ranges are clamped, merged and mapped
#[test]
fn plan() {
    let p = CutPlan::new(
        &[CutRange::new(50.0, 40.0), CutRange::new(45.0, 60.0), CutRange::new(-5.0, 2.0), CutRange::new(90.0, 200.0)],
        100.0,
    );
    assert_eq!(p.ranges(), [CutRange::new(0.0, 2.0), CutRange::new(40.0, 60.0), CutRange::new(90.0, 100.0)]);
    assert_eq!(p.removed_duration(), 32.0);
    assert_eq!(p.kept_ranges(), [CutRange::new(2.0, 40.0), CutRange::new(60.0, 90.0)]);
    assert_eq!(p.map(1.0), 0.0);
    assert_eq!(p.map(10.0), 8.0);
    assert_eq!(p.map(50.0), 38.0);
    assert_eq!(p.map(70.0), 48.0);
}

/// lines inside a cut are dropped, partly cut ones kept if most survives, later ones shift
#[test]
fn retime() {
    let plan = CutPlan::new(&[CutRange::new(10.0, 20.0)], 60.0);
    let entry = |s: f64, e: f64, text: &str| TranscriptEntry::new(segment(text, s, e - s, "soniox"), s, e, "/tmp/x");
    let out = TranscriptRetimer::retime(
        &[
            entry(2.0, 5.0, "before"),
            entry(12.0, 15.0, "inside"),
            entry(8.0, 12.0, "mostly-kept"),
            entry(9.0, 19.0, "mostly-cut"),
            entry(30.0, 32.0, "after"),
        ],
        &plan,
        t0(),
    );
    assert_eq!(out.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["before", "mostly-kept", "after"]);
    assert_eq!(out[0].timestamp, plus(t0(), 2.0));
    assert_eq!(out[1].timestamp, plus(t0(), 8.0));
    assert_eq!(out[1].duration_sec, Some(2.0));
    assert_eq!(out[2].timestamp, plus(t0(), 20.0));
}

/// audio cut keeps the format and the right number of frames
#[test]
fn audio_cut() {
    let dir = StudioFixtures::temp_dir("cut");
    let src = dir.join("a.wav");
    StudioFixtures::write_wav(&src, 10.0, 16_000.0, 2, StudioFixtures::default_sample);
    let dst = dir.join("b.wav");
    AudioCutter::cut(&src, &dst, &CutPlan::new(&[CutRange::new(2.0, 5.0)], 10.0), &[], &mut |_| {}).unwrap();
    let out = AudioFile::for_reading(&dst).unwrap();
    assert_eq!(out.length(), 7 * 16_000);
    assert_eq!(out.file_format().channel_count(), 2);
    assert_eq!(out.file_format().sample_rate(), 16_000.0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// exporting a cut writes a sibling folder and never touches the original
#[test]
fn export() {
    let root = StudioFixtures::temp_dir("export");
    let folder = root.join("session");
    files::create_directory(&folder, true).unwrap();
    let audio = folder.join("rec.wav");
    StudioFixtures::write_wav_default(&audio, 30.0);
    let t_url = folder.join("rec.transcript.jsonl");
    let segs = [
        StudioFixtures::segment_at("one", plus(t0(), 1.0)),
        StudioFixtures::segment_at("two", plus(t0(), 12.0)),
        StudioFixtures::segment_at("three", plus(t0(), 25.0)),
    ];
    TranscriptDocument::write(&segs, &t_url, false).unwrap();
    let before = std::fs::read(&audio).unwrap();

    let rec = RecordingLibraryScanner::scan(&root).remove(0);
    let doc = TranscriptDocument::load(rec.transcripts[0].clone());
    let entries = doc.entries(t0(), false, 0.0);
    let meta = StudioMetadata { speaker_names: BTreeMap::from([("1".to_string(), "Ann".to_string())]), ..StudioMetadata::default() };
    let result = RecordingCutExporter::export(
        &rec,
        &CutPlan::new(&[CutRange::new(10.0, 20.0)], 30.0),
        &HashMap::from([(rec.transcripts[0].clone(), entries)]),
        t0(),
        &meta,
        &CutExportOptions::default(),
        nfdate::from_time_interval_since_1970(1_800_000_500.0),
        &CancelFlag::new(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        files::standardized_file_url(ntakker_core::foundation::deleting_last_path_component(&result.folder)),
        files::standardized_file_url(&root)
    );
    assert!(fx::has_prefix(&fx::last_path_component(&result.folder), "session-cut-"));
    assert_eq!(result.dropped_lines, 1);
    assert_eq!(std::fs::read(&audio).unwrap(), before);

    let copy = RecordingLibraryScanner::recordings_in_folder(&result.folder).remove(0);
    assert_eq!(AudioCutter::duration(&copy.tracks[0].url).unwrap(), 20.0);
    let new_meta = StudioMetadata::load(&copy.metadata_url()).unwrap();
    assert_eq!(new_meta.speaker_names, BTreeMap::from([("1".to_string(), "Ann".to_string())]));
    assert_eq!(new_meta.exact_timing_transcripts, ["rec.transcript.jsonl"]);
    let new_entries = TranscriptDocument::load(copy.transcripts[0].clone()).entries(new_meta.audio_start.unwrap(), true, 0.0);
    assert_eq!(new_entries.iter().map(|e| e.segment.text.as_str()).collect::<Vec<_>>(), ["one", "three"]);
    assert_eq!(new_entries.iter().map(|e| e.start).collect::<Vec<_>>(), [1.0, 15.0]);
    let _ = std::fs::remove_dir_all(&root);
}

// MARK: - Waveform peaks

/// peaks follow the loud and quiet halves
#[test]
fn halves() {
    let dir = StudioFixtures::temp_dir("wave");
    let url = dir.join("a.wav");
    StudioFixtures::write_wav(&url, 4.0, 16_000.0, 1, |i| if i < 32_000 { (i as f32 * 0.05).sin() * 0.8 } else { 0.0 });
    let w = WaveformPeaks::load(&[url], 8, None, &CancelFlag::new()).unwrap();
    assert_eq!(w.duration, 4.0);
    assert!(w.peaks[0..=3].iter().all(|p| *p > 0.7));
    assert!(w.peaks[4..=7].iter().all(|p| *p == 0.0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// real file timing — `STUDIO_WAVEFORM_FILE=/path cargo test real_file`
#[test]
fn real_file() {
    let Ok(path) = std::env::var("STUDIO_WAVEFORM_FILE") else { return };
    let t = nfdate::now();
    let w = WaveformPeaks::load(&[PathBuf::from(path)], 2400, None, &CancelFlag::new()).unwrap();
    println!("waveform: {} s of audio in {} s", w.duration, nfdate::time_interval_since(nfdate::now(), t));
}

// MARK: - Real file cut

/// an m4a cuts to the expected length in the same format —
/// a real AAC file: `STUDIO_CUT_FILE=/path.m4a STUDIO_CUT_OUT=/dir cargo test m4a`
#[test]
fn m4a() {
    let Ok(file) = std::env::var("STUDIO_CUT_FILE") else { return };
    let src = PathBuf::from(file);
    let dst = fx::appending_path_component(
        Path::new(&std::env::var("STUDIO_CUT_OUT").expect("STUDIO_CUT_OUT")),
        &format!("cut-{}", fx::last_path_component(&src)),
    );
    let _ = files::remove_item(&dst);
    let duration = AudioCutter::duration(&src).unwrap();
    AudioCutter::cut(&src, &dst, &CutPlan::new(&[CutRange::new(1.0, 3.0)], duration), &[], &mut |_| {}).unwrap();
    let out = AudioFile::for_reading(&dst).unwrap();
    let in_file = AudioFile::for_reading(&src).unwrap();
    let id = |f: &AudioFile| {
        f.file_format().settings().get_i64(AV_FORMAT_ID_KEY).map(|v| v.to_string()).unwrap_or_else(|| "?".to_string())
    };
    println!("cut: {duration} s → {} s, format {} vs {}", AudioCutter::duration(&dst).unwrap(), id(&out), id(&in_file));
    assert!((AudioCutter::duration(&dst).unwrap() - (duration - 2.0)).abs() < 0.1);
    assert_eq!(out.file_format().sample_rate(), in_file.file_format().sample_rate());
}

// MARK: - Real echo filter

/// mic energy while the system side is active, per suppression level — echo filter on a real split recording:
/// `STUDIO_AEC_DIR=<folder with <stem>.mic.m4a + <stem>.system.m4a> cargo test measure`
#[test]
fn measure() {
    let Ok(dir) = std::env::var("STUDIO_AEC_DIR") else { return };
    let rec = RecordingLibraryScanner::recordings_in_folder(Path::new(&dir))
        .into_iter()
        .find(|r| r.tracks.len() == 2)
        .expect("a split recording");
    let mic_url = rec.tracks.iter().find(|t| t.role == AudioTrackRole::Microphone).unwrap().url.clone();
    let sys_url = rec.tracks.iter().find(|t| t.role == AudioTrackRole::System).unwrap().url.clone();
    let probe = AudioFile::for_reading(&mic_url).unwrap();
    let rate = probe.processing_format().sample_rate();
    let lag = EchoDelayEstimator::estimate_urls(&mic_url, &sys_url, probe.length() as f64 / rate).unwrap().unwrap_or(0.0);
    let delay = (f64::max(0.0, lag - EchoDelayEstimator::REFERENCE_MARGIN) * rate) as i64;
    let start_seconds: f64 = std::env::var("STUDIO_AEC_START").unwrap_or_else(|_| "600".to_string()).parse().expect("STUDIO_AEC_START");
    let start = (start_seconds * rate) as i64;
    let (total, block) = ((120.0 * rate) as usize, 8192usize);
    let mut line = format!("echo filter: {}: delay {} ms", rec.display_name(), (lag * 1000.0) as i64);
    for mode in Suppression::ALL_CASES {
        let mut mic_f = AudioFile::for_reading(&mic_url).unwrap();
        let mut sys_f = AudioFile::for_reading(&sys_url).unwrap();
        let mut ref_f = AudioFile::for_reading(&sys_url).unwrap();
        let mut p = EchoProcessor::new(rate, EchoFilterSettings::new(1.0, mode, Adaptation::Fast));
        let (mut before, mut after, mut done) = (0f32, 0f32, 0usize);
        while done < total {
            let at = start + done as i64;
            let m = EchoCleaner::mono(EchoCleaner::read(&mut mic_f, at, block));
            let s = EchoCleaner::mono(EchoCleaner::read(&mut sys_f, at, block));
            let r = EchoCleaner::mono(EchoCleaner::read(&mut ref_f, at - delay, block));
            let out = p.process(&m, &r, true);
            let sys_pow = s.iter().fold(0f32, |acc, v| acc + v * v) / block as f32;
            if done > (10.0 * rate) as usize && sys_pow > 1e-4 {
                before += m.iter().fold(0f32, |acc, v| acc + v * v);
                after += out.iter().fold(0f32, |acc, v| acc + v * v);
            }
            done += block;
        }
        line += &format!(", {} {:.1} dB", mode.raw_value(), 10.0 * (before / after.max(1e-12)).log10());
    }
    println!("{line}");
}

// MARK: - Echo delay

/// lag of the mic behind the system track (envelope cross-correlation) —
/// echo delay estimate: `STUDIO_AEC_DIR=… cargo test lag`
#[test]
fn lag() {
    let Ok(dir) = std::env::var("STUDIO_AEC_DIR") else { return };
    let rec = RecordingLibraryScanner::recordings_in_folder(Path::new(&dir))
        .into_iter()
        .find(|r| r.tracks.len() == 2)
        .expect("a split recording");
    let env = |url: &Path| -> Vec<f32> {
        let mut f = AudioFile::for_reading(url).unwrap();
        let format = f.processing_format();
        let rate = format.sample_rate();
        let hop = (rate / 1000.0) as usize; // 1 ms envelope
        f.set_frame_position((600.0 * rate) as i64);
        let n = (120.0 * rate) as u32;
        let mut b = PcmBuffer::new(&format, n).unwrap();
        f.read_frames(&mut b, n).unwrap();
        let d = b.float_channel(0).unwrap();
        let frames = b.frame_length() as usize;
        (0..frames.saturating_sub(hop))
            .step_by(hop)
            .map(|s| {
                let mut e = 0f32;
                for v in &d[s..s + hop] {
                    e += v * v;
                }
                (e / hop as f32).sqrt()
            })
            .collect()
    };
    let mut m = env(&rec.tracks.iter().find(|t| t.role == AudioTrackRole::Microphone).unwrap().url);
    let mut s = env(&rec.tracks.iter().find(|t| t.role == AudioTrackRole::System).unwrap().url);
    let mm = m.iter().fold(0f32, |a, v| a + v) / m.len() as f32;
    let sm = s.iter().fold(0f32, |a, v| a + v) / s.len() as f32;
    m.iter_mut().for_each(|v| *v -= mm);
    s.iter_mut().for_each(|v| *v -= sm);
    let mut best: (i64, f32) = (0, f32::NEG_INFINITY);
    for lag in -1000i64..=1000 {
        // ±1 s, mic later = positive
        let mut c = 0f32;
        for i in 0.max(-lag)..(s.len() as i64).min(m.len() as i64 - lag) {
            c += s[i as usize] * m[(i + lag) as usize];
        }
        if c > best.1 {
            best = (lag, c);
        }
    }
    println!("echo delay: {}: mic lags system by {} ms", rec.display_name(), best.0);
}

// MARK: - Echo-cleaned copy

/// System: noise bursts (so the envelope has structure). Mic: the
/// system's echo 150 ms later at half level, plus a 1 kHz tone of
/// local "speech" from 15 s to 17 s while the system is silent.
fn make_split(dir: &Path, seconds: f64, rate: f64) -> (PathBuf, PathBuf) {
    let (n, delay) = ((seconds * rate) as usize, (0.150 * rate) as usize);
    let mut state: u64 = 9;
    let mut sys = vec![0f32; n];
    for (i, value) in sys.iter_mut().enumerate() {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let t = i as f64 / rate;
        let on = (t * 2.0) as i64 % 3 != 2 && !(t >= 14.5 && t < 17.5);
        *value = if on { ((state >> 40) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * 0.3 } else { 0.0 };
    }
    let mic: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f64 / rate;
            let echo: f32 = if i >= delay { 0.5 * sys[i - delay] } else { 0.0 };
            let speech: f32 =
                if t >= 15.0 && t < 17.0 { (t as f32 * 2.0 * crate::audio::residual_echo_suppressor::SWIFT_FLOAT_PI * 1000.0).sin() * 0.3 } else { 0.0 };
            echo + speech
        })
        .collect();
    let (mic_url, sys_url) = (dir.join("rec.mic.wav"), dir.join("rec.system.wav"));
    StudioFixtures::write_wav(&mic_url, seconds, rate, 1, |i| mic[i]);
    StudioFixtures::write_wav(&sys_url, seconds, rate, 1, |i| sys[i]);
    (mic_url, sys_url)
}

fn power(url: &Path, from: f64, to: f64) -> f32 {
    let mut f = AudioFile::for_reading(url).unwrap();
    let format = f.processing_format();
    let rate = format.sample_rate();
    f.set_frame_position((from * rate) as i64);
    let n = ((to - from) * rate) as u32;
    let mut b = PcmBuffer::new(&format, n).unwrap();
    f.read_frames(&mut b, n).unwrap();
    let d = b.float_channel(0).unwrap();
    d.iter().fold(0f32, |acc, v| acc + v * v) / b.frame_length() as f32
}

/// a 150 ms echo is removed (> 10 dB) from the start, local speech is kept
#[test]
fn cleans() {
    let dir = StudioFixtures::temp_dir("clean");
    let (mic, sys) = make_split(&dir, 20.0, 48_000.0);
    let out = dir.join("clean.wav");
    let lag =
        EchoCleaner::clean(&mic, &sys, &out, EchoFilterSettings::STANDARD, None, &CancelFlag::new(), &mut |_| {}).unwrap();
    assert!((lag - 0.150).abs() < 0.003, "estimated delay {lag}");
    let (echo_before, echo_after) = (power(&mic, 1.0, 5.0), power(&out, 1.0, 5.0));
    assert!(
        10.0 * (echo_before / echo_after).log10() > 10.0,
        "early echo reduced by {} dB",
        10.0 * (echo_before / echo_after).log10()
    );
    let (speech_before, speech_after) = (power(&mic, 15.2, 16.8), power(&out, 15.2, 16.8));
    assert!(
        (10.0 * (speech_before / speech_after).log10()).abs() < 1.0,
        "speech level changed by {} dB",
        10.0 * (speech_before / speech_after).log10()
    );
    assert_eq!(AudioCutter::duration(&out).unwrap(), 20.0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// export with echo removal and no cuts writes a -clean- copy with all lines
#[test]
fn export_clean() {
    let root = StudioFixtures::temp_dir("export-clean");
    let folder = root.join("session");
    files::create_directory(&folder, true).unwrap();
    let _ = make_split(&folder, 8.0, 48_000.0);
    TranscriptDocument::write(
        &[StudioFixtures::segment_at("hello", plus(t0(), 2.0))],
        &folder.join("rec.microphone.transcript.jsonl"),
        false,
    )
    .unwrap();
    let rec = RecordingLibraryScanner::scan(&root).remove(0);
    let entries = TranscriptDocument::load(rec.transcripts[0].clone()).entries(t0(), false, 0.0);
    let result = RecordingCutExporter::export(
        &rec,
        &CutPlan::new(&[], 8.0),
        &HashMap::from([(rec.transcripts[0].clone(), entries)]),
        t0(),
        &StudioMetadata::default(),
        &CutExportOptions { remove_echo: true, ..CutExportOptions::default() },
        nfdate::from_time_interval_since_1970(1_800_000_500.0),
        &CancelFlag::new(),
        &mut |_| {},
    )
    .unwrap();
    assert!(fx::has_prefix(&fx::last_path_component(&result.folder), "session-clean-"));
    assert!(result.echo_delay.is_some());
    let copy = RecordingLibraryScanner::recordings_in_folder(&result.folder).remove(0);
    assert_eq!(copy.tracks.iter().map(|t| t.role).collect::<Vec<_>>(), [AudioTrackRole::Microphone, AudioTrackRole::System]);
    assert_eq!(
        TranscriptDocument::load(copy.transcripts[0].clone()).segments().iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
        ["hello"]
    );
    let hidden: Vec<String> = files::contents_of_directory_names(&result.folder)
        .unwrap()
        .into_iter()
        .filter(|n| fx::has_prefix(n, ".cleaning"))
        .collect();
    assert!(hidden.is_empty(), "temporary file removed");
    let _ = std::fs::remove_dir_all(&root);
}

/// nothing to export without cuts or echo removal
#[test]
fn nothing_to_do() {
    let root = StudioFixtures::temp_dir("export-none");
    let _ = make_split(&root, 2.0, 48_000.0);
    let rec = RecordingLibraryScanner::scan(&root).remove(0);
    let error = RecordingCutExporter::export(
        &rec,
        &CutPlan::new(&[], 2.0),
        &HashMap::new(),
        nfdate::now(),
        &StudioMetadata::default(),
        &CutExportOptions::default(),
        nfdate::now(),
        &CancelFlag::new(),
        &mut |_| {},
    )
    .expect_err("refused");
    assert!(error.downcast_ref::<AudioCutError>().is_some());
    let _ = std::fs::remove_dir_all(&root);
}
