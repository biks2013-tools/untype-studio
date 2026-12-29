//! Port of `Tests/UntypeStudioTests/CutInPlaceTests.swift`.
//!
//! Removing the cuts from the recording itself, without a copy (2026-11-26).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use apple_av::{AudioFile, files};
use jiff::Timestamp;
use ntakker_core::SourceTag;
use ntakker_core::foundation::{AnyError, date as nfdate};

use super::{names, plus, t0};
use crate::cutting::channel_silence::ChannelSilence;
use crate::cutting::cut_plan::{CutPlan, CutRange};
use crate::cutting::recording_cut_exporter::{InPlaceCutResult, RecordingCutExporter};
use crate::library::recording::{Recording, TranscriptFile};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::{LinkedMeeting, StudioMetadata};
use crate::transcript::transcript_document::{TranscriptDocument, TranscriptEntry};

/// Well after the files were written, so they don't look in use.
fn later() -> Timestamp {
    plus(nfdate::now(), 3_600.0)
}

fn frames(url: &Path) -> i64 {
    AudioFile::for_reading(url).unwrap().length()
}

struct Fixture {
    root: PathBuf,
    folder: PathBuf,
    recording: Recording,
    entries: HashMap<TranscriptFile, Vec<TranscriptEntry>>,
}

fn fixture(name: &str) -> Fixture {
    let root = StudioFixtures::temp_dir(name);
    let folder = root.join("session");
    files::create_directory(&folder, true).unwrap();
    StudioFixtures::write_wav(&folder.join("rec.mic.wav"), 10.0, 16_000.0, 1, |_| 0.25);
    StudioFixtures::write_wav(&folder.join("rec.system.wav"), 10.0, 16_000.0, 1, |_| -0.5);
    let seg = |text: &str, at: f64, source: SourceTag| {
        StudioFixtures::segment(text, plus(t0(), at), Some(2.0), Some("soniox"), source, None)
    };
    let mine = [seg("mine early", 1.0, SourceTag::Microphone), seg("mine late", 6.0, SourceTag::Microphone)];
    let theirs = [seg("theirs", 3.0, SourceTag::System)];
    TranscriptDocument::write(&mine, &folder.join("rec.microphone.transcript.jsonl"), false).unwrap();
    TranscriptDocument::write(&theirs, &folder.join("rec.system.transcript.jsonl"), false).unwrap();
    StudioFixtures::touch(&folder.join("rec.minutes.md"), "# Title\n");
    let recording = RecordingLibraryScanner::scan(&root).remove(0);
    let mut entries = HashMap::new();
    for t in &recording.transcripts {
        entries.insert(t.clone(), TranscriptDocument::load(t.clone()).entries(t0(), true, 0.0));
    }
    Fixture { root, folder, recording, entries }
}

/// the tracks get shorter, the lines move, the meeting stays, no folder is added
#[test]
fn cuts_in_place() {
    let f = fixture("cut-in-place");
    let mut meta = StudioMetadata {
        speaker_names: BTreeMap::from([("1".to_string(), "Anna".to_string())]),
        echo_delay_ms: Some(40.0),
        ..StudioMetadata::default()
    };
    meta.meeting = Some(LinkedMeeting::new("m1", "Weekly", t0(), plus(t0(), 600.0)));
    meta.save(&f.recording.metadata_url()).unwrap();
    let before = names(&f.folder);
    // A backup kept by an earlier text edit: it has the old times.
    StudioFixtures::touch(&f.folder.join("rec.microphone.transcript.jsonl.orig"), "{}\n");

    // Remove 2 s – 5 s: "theirs" (at 3 s) goes, "mine late" moves from 6 s to 3 s.
    let result = RecordingCutExporter::apply_in_place(
        &f.recording,
        &CutPlan::new(&[CutRange::new(2.0, 5.0)], 10.0),
        &f.entries,
        t0(),
        &meta,
        &ChannelSilence::new(),
        &f.root,
        later(),
        &mut |_| {},
    )
    .unwrap();
    for t in &result.trashed {
        let _ = files::remove_item(t);
    }
    assert!((result.removed_seconds - 3.0).abs() < 0.01);
    assert_eq!(result.dropped_lines, 1);
    assert_eq!(result.trashed.len(), 6, "two tracks, two transcripts, studio.json, the transcript backup");

    assert_eq!(names(&f.folder), before);
    assert_eq!(files::contents_of_directory_names(&f.root).unwrap(), ["session"]);
    assert_eq!(frames(&f.folder.join("rec.mic.wav")), 112_000);
    assert_eq!(frames(&f.folder.join("rec.system.wav")), 112_000);

    let rec = RecordingLibraryScanner::scan(&f.root).remove(0);
    assert_eq!(rec.id(), f.recording.id());
    let saved = StudioMetadata::load(&rec.metadata_url()).unwrap();
    assert_eq!(saved.meeting.as_ref().map(|m| m.subject.as_str()), Some("Weekly"));
    assert_eq!(saved.speaker_names, BTreeMap::from([("1".to_string(), "Anna".to_string())]));
    assert_eq!(saved.echo_delay_ms, Some(40.0));
    assert!(saved.audio_start == Some(t0()) && saved.sync_offset_sec == 0.0);
    assert_eq!(
        saved.exact_timing_transcripts.iter().map(String::as_str).collect::<HashSet<_>>(),
        HashSet::from(["rec.microphone.transcript.jsonl", "rec.system.transcript.jsonl"])
    );

    let mic = rec.transcripts.iter().find(|t| t.label == "microphone").unwrap().clone();
    let lines = TranscriptDocument::load(mic).entries(t0(), true, 0.0);
    assert_eq!(lines.iter().map(|e| e.segment.text.as_str()).collect::<Vec<_>>(), ["mine early", "mine late"]);
    assert!((lines[0].start - 1.0).abs() < 0.01 && (lines[1].start - 3.0).abs() < 0.01);
    let sys = rec.transcripts.iter().find(|t| t.label == "system").unwrap().clone();
    assert!(TranscriptDocument::load(sys).segments().is_empty());
    assert_eq!(std::fs::read_to_string(rec.minutes_url()).unwrap(), "# Title\n", "the minutes are left alone");
    let _ = std::fs::remove_dir_all(&f.root);
}

/// nothing changes when there is no cut, the cut removes everything, or lines are missing
#[test]
fn refusals() {
    let f = fixture("cut-in-place-refused");
    let before = names(&f.folder);
    let apply = |ranges: &[CutRange],
                 entries: &HashMap<TranscriptFile, Vec<TranscriptEntry>>,
                 now: Timestamp|
     -> Result<InPlaceCutResult, AnyError> {
        let result = RecordingCutExporter::apply_in_place(
            &f.recording,
            &CutPlan::new(ranges, 10.0),
            entries,
            t0(),
            &StudioMetadata::default(),
            &ChannelSilence::new(),
            &f.root,
            now,
            &mut |_| {},
        );
        // Not expected; but nothing of a test stays in the Trash.
        if let Ok(done) = &result {
            for t in &done.trashed {
                let _ = files::remove_item(t);
            }
        }
        result
    };
    assert!(apply(&[], &f.entries, later()).is_err());
    assert!(apply(&[CutRange::new(0.0, 10.0)], &f.entries, later()).is_err());
    assert!(apply(&[CutRange::new(2.0, 5.0)], &HashMap::new(), later()).is_err());
    // Still being recorded (files written just now).
    assert!(apply(&[CutRange::new(2.0, 5.0)], &f.entries, nfdate::now()).is_err());
    assert_eq!(names(&f.folder), before);
    assert_eq!(frames(&f.folder.join("rec.mic.wav")), 160_000);
    let _ = std::fs::remove_dir_all(&f.root);
}
