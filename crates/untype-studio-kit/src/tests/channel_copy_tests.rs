//! Port of `Tests/UntypeStudioTests/ChannelCopyTests.swift`.
//!
//! One channel or one range into a new recording, and the two actions
//! that change a recording itself (2026-11-22).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use apple_av::{AudioFile, PcmBuffer, files};
use ntakker_core::SourceTag;
use ntakker_core::foundation::date as nfdate;

use super::{names, plus, t0};
use crate::cutting::channel_silence::ChannelSilence;
use crate::cutting::cut_plan::CutRange;
use crate::cutting::recording_cut_exporter::{AudioCutError, RecordingCutExporter};
use crate::foundation_ext as fx;
use crate::library::recording::{AudioTrackRole, Recording, TranscriptFile};
use crate::library::recording_file_ops::{RecordingFileOps, RecordingFileOpsError};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::StudioMetadata;
use crate::transcript::transcript_document::{TranscriptDocument, TranscriptEntry};

fn samples(url: &Path) -> (f64, Vec<f32>) {
    let mut f = AudioFile::for_reading(url).unwrap();
    let format = f.processing_format();
    let mut buf = PcmBuffer::new(&format, f.length() as u32).unwrap();
    f.read(&mut buf).unwrap();
    (format.sample_rate(), buf.float_channel(0).unwrap().to_vec())
}

struct Fixture {
    root: PathBuf,
    folder: PathBuf,
    recording: Recording,
    entries: HashMap<TranscriptFile, Vec<TranscriptEntry>>,
}

/// A 10 s split recording in `root/session`: mic at 0.25, system at
/// -0.5, a main transcript with a line of each side and a transcript
/// per channel.
fn fixture(name: &str) -> Fixture {
    let root = StudioFixtures::temp_dir(name);
    let folder = root.join("session");
    files::create_directory(&folder, true).unwrap();
    StudioFixtures::write_wav(&folder.join("rec.mic.wav"), 10.0, 16_000.0, 1, |_| 0.25);
    StudioFixtures::write_wav(&folder.join("rec.system.wav"), 10.0, 16_000.0, 1, |_| -0.5);
    let seg = |text: &str, at: f64, source: SourceTag| {
        StudioFixtures::segment(text, plus(t0(), at), Some(2.0), Some("soniox"), source, None)
    };
    let mine = vec![seg("mine early", 1.0, SourceTag::Microphone), seg("mine late", 6.0, SourceTag::Microphone)];
    let theirs = vec![seg("theirs", 5.0, SourceTag::System)];
    let all: Vec<_> = mine.iter().chain(&theirs).cloned().collect();
    TranscriptDocument::write(&all, &folder.join("rec.transcript.jsonl"), false).unwrap();
    TranscriptDocument::write(&mine, &folder.join("rec.microphone.transcript.jsonl"), false).unwrap();
    TranscriptDocument::write(&theirs, &folder.join("rec.system.transcript.jsonl"), false).unwrap();
    let recording = RecordingLibraryScanner::scan(&root).remove(0);
    let mut entries = HashMap::new();
    for t in &recording.transcripts {
        entries.insert(t.clone(), TranscriptDocument::load(t.clone()).entries(t0(), true, 0.0));
    }
    Fixture { root, folder, recording, entries }
}

fn texts(url: &Path) -> Vec<String> {
    TranscriptDocument::load(TranscriptFile::new(url, "")).segments().iter().map(|s| s.text.clone()).collect()
}

/// a new recording with only the mic: its track, its lines, the original untouched
#[test]
fn only_one_channel() {
    let f = fixture("only-mic");
    let before = names(&f.folder);
    let result = RecordingCutExporter::extract(
        &f.recording,
        None,
        Some(AudioTrackRole::Microphone),
        10.0,
        &f.entries,
        t0(),
        &StudioMetadata::default(),
        &ChannelSilence::new(),
        t0(),
        &mut |_| {},
    )
    .unwrap();
    assert!(fx::has_prefix(&fx::last_path_component(&result.folder), "session-mic-"));
    assert!(result.only_role == Some(AudioTrackRole::Microphone) && !result.is_extract);
    assert_eq!(names(&f.folder), before);

    let copy = RecordingLibraryScanner::recordings_in_folder(&result.folder).remove(0);
    assert_eq!(copy.tracks.iter().map(|t| t.role).collect::<Vec<_>>(), [AudioTrackRole::Microphone]);
    assert_eq!(samples(&copy.tracks[0].url).1.len(), 160_000);
    let mut labels: Vec<String> = copy.transcripts.iter().map(|t| t.label.clone()).collect();
    labels.sort_by(|a, b| fx::string_compare(a, b));
    assert_eq!(labels, ["", "microphone"], "the system transcript is left out");
    assert_eq!(texts(&result.folder.join("rec.transcript.jsonl")), ["mine early", "mine late"]);
    let _ = std::fs::remove_dir_all(&f.root);
}

/// a new recording from a range of the system track only, starting where the range begins
#[test]
fn range_of_one_channel() {
    let f = fixture("part-system");
    let result = RecordingCutExporter::extract(
        &f.recording,
        Some(CutRange::new(4.0, 7.0)),
        Some(AudioTrackRole::System),
        10.0,
        &f.entries,
        t0(),
        &StudioMetadata::default(),
        &ChannelSilence::new(),
        t0(),
        &mut |_| {},
    )
    .unwrap();
    assert!(fx::has_prefix(&fx::last_path_component(&result.folder), "session-part-system-"));
    assert!(result.is_extract);
    let copy = RecordingLibraryScanner::recordings_in_folder(&result.folder).remove(0);
    assert_eq!(copy.tracks.iter().map(|t| t.role).collect::<Vec<_>>(), [AudioTrackRole::System]);
    let (rate, s) = samples(&copy.tracks[0].url);
    assert_eq!(s.len(), (3.0 * rate) as usize);
    assert!(s.iter().all(|v| (v + 0.5).abs() < 0.01));
    let meta = StudioMetadata::load(&copy.metadata_url()).unwrap();
    assert_eq!(meta.audio_start, Some(plus(t0(), 4.0)));
    let main = copy.transcripts.iter().find(|t| t.label.is_empty()).unwrap().clone();
    let doc = TranscriptDocument::load(main);
    let lines = doc.segments();
    assert_eq!(lines.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["theirs"]);
    assert_eq!(lines[0].timestamp, plus(t0(), 5.0), "the line keeps its wall-clock time");
    let _ = std::fs::remove_dir_all(&f.root);
}

/// a new recording from a range of both tracks
#[test]
fn range_of_both() {
    let f = fixture("part-both");
    let result = RecordingCutExporter::extract(
        &f.recording,
        Some(CutRange::new(4.5, 8.0)),
        None,
        10.0,
        &f.entries,
        t0(),
        &StudioMetadata::default(),
        &ChannelSilence::new(),
        t0(),
        &mut |_| {},
    )
    .unwrap();
    assert!(fx::has_prefix(&fx::last_path_component(&result.folder), "session-part-"));
    let copy = RecordingLibraryScanner::recordings_in_folder(&result.folder).remove(0);
    assert_eq!(
        copy.tracks.iter().map(|t| t.role).collect::<Vec<_>>(),
        [AudioTrackRole::Microphone, AudioTrackRole::System]
    );
    for t in &copy.tracks {
        assert_eq!(samples(&t.url).1.len(), 56_000);
    }
    let mut lines = texts(&result.folder.join("rec.transcript.jsonl"));
    lines.sort_by(|a, b| fx::string_compare(a, b));
    assert_eq!(lines, ["mine late", "theirs"]);
    let error = RecordingCutExporter::extract(
        &f.recording,
        None,
        None,
        10.0,
        &f.entries,
        t0(),
        &StudioMetadata::default(),
        &ChannelSilence::new(),
        t0(),
        &mut |_| {},
    )
    .expect_err("refused");
    assert!(error.downcast_ref::<AudioCutError>().is_some());
    let _ = std::fs::remove_dir_all(&f.root);
}

fn ops_error<T: std::fmt::Debug>(result: Result<T, ntakker_core::foundation::AnyError>) -> RecordingFileOpsError {
    *result.expect_err("refused").downcast::<RecordingFileOpsError>().expect("a RecordingFileOpsError")
}

/// removing a track moves its audio and its transcript to the Trash; the last track is refused
#[test]
fn remove_track() {
    let f = fixture("remove-track");
    let later = plus(nfdate::now(), 60.0);
    let trashed = RecordingFileOps::remove_track(AudioTrackRole::Microphone, &f.recording, &f.root, later).unwrap();
    let count = trashed.len();
    for t in &trashed {
        let _ = files::remove_item(t);
    }
    assert_eq!(count, 2);
    assert_eq!(names(&f.folder), ["rec.system.transcript.jsonl", "rec.system.wav", "rec.transcript.jsonl"]);
    let rec = RecordingLibraryScanner::scan(&f.root).remove(0);
    assert_eq!(rec.id(), f.recording.id());
    assert_eq!(rec.tracks.iter().map(|t| t.role).collect::<Vec<_>>(), [AudioTrackRole::System]);
    assert_eq!(
        ops_error(RecordingFileOps::remove_track(AudioTrackRole::System, &rec, &f.root, later)),
        RecordingFileOpsError::OnlyTrack("system".to_string())
    );
    assert_eq!(
        ops_error(RecordingFileOps::remove_track(AudioTrackRole::Microphone, &rec, &f.root, later)),
        RecordingFileOpsError::NoTrack("microphone".to_string())
    );
    let _ = std::fs::remove_dir_all(&f.root);
}

/// writing silence rewrites the track in place; the file as it was goes to the Trash
#[test]
fn write_silence() {
    let f = fixture("write-silence");
    let (mic, system) = (f.folder.join("rec.mic.wav"), f.folder.join("rec.system.wav"));
    let system_before = std::fs::read(&system).unwrap();
    let created = RecordingLibraryScanner::creation_date(&mic);
    let later = plus(nfdate::now(), 60.0);

    assert_eq!(
        ops_error(RecordingFileOps::write_silence(&ChannelSilence::new(), &f.recording, &f.root, later, &mut |_| {})),
        RecordingFileOpsError::NothingSilenced
    );
    let mut silence = ChannelSilence::new();
    silence.add(CutRange::new(2.0, 4.0), AudioTrackRole::Microphone, 10.0);
    let trashed = RecordingFileOps::write_silence(&silence, &f.recording, &f.root, later, &mut |_| {}).unwrap();
    let trashed_samples: Vec<Vec<f32>> = trashed.iter().map(|t| samples(t).1).collect();
    for t in &trashed {
        let _ = files::remove_item(t);
    }
    assert_eq!(trashed.len(), 1);
    assert!(trashed_samples[0].iter().all(|v| (v - 0.25).abs() < 0.01), "the Trash holds the track as it was");

    let (rate, m) = samples(&mic);
    assert_eq!(m.len(), (10.0 * rate) as usize, "same length");
    assert!((m[(1.0 * rate) as usize] - 0.25).abs() < 0.01);
    assert!(m[(2.1 * rate) as usize..(3.9 * rate) as usize].iter().all(|v| v.abs() < 0.0001));
    assert!((m[(5.0 * rate) as usize] - 0.25).abs() < 0.01);
    assert_eq!(std::fs::read(&system).unwrap(), system_before, "the other track is untouched");
    assert_eq!(RecordingLibraryScanner::creation_date(&mic), created);
    assert!(!names(&f.folder).iter().any(|n| fx::has_prefix(n, ".silencing-")));
    assert_eq!(RecordingLibraryScanner::scan(&f.root).len(), 1);
    let _ = std::fs::remove_dir_all(&f.root);
}
