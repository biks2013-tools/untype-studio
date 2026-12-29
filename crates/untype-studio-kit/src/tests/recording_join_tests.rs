//! Port of `Tests/UntypeStudioTests/RecordingJoinTests.swift`.
//!
//! Joining recordings (the parts of a paused session) into one
//! (2026-10-19).

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use apple_av::{AudioFile, PcmBuffer, files};
use jiff::Timestamp;
use ntakker_core::SourceTag;
use ntakker_core::foundation::{self as nf, date as nfdate};

use super::plus;
use crate::foundation_ext as fx;
use crate::joining::recording_joiner::{JoinPart, RecordingJoinError, RecordingJoiner};
use crate::library::recording::AudioTrackRole;
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::StudioMetadata;
use crate::transcript::transcript_document::TranscriptDocument;

fn t0() -> Timestamp {
    nfdate::from_time_interval_since_1970(1_790_000_000.0)
}

fn speaker_names(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// A split-layout part `<stem>.partNN` in `folder`: mic and system
/// tracks of the given lengths filled with `level`, a mic transcript
/// with lines at the given offsets, and its audio start.
#[allow(clippy::too_many_arguments)]
fn part(
    folder: &Path,
    n: i64,
    start: Timestamp,
    mic: f64,
    system: f64,
    level: f32,
    lines: &[(&str, f64)],
    names: &[(&str, &str)],
    rate: f64,
) {
    let stem = format!("recording-x.part{n:02}");
    StudioFixtures::write_wav(&folder.join(format!("{stem}.mic.wav")), mic, rate, 1, |_| level);
    StudioFixtures::write_wav(&folder.join(format!("{stem}.system.wav")), system, rate, 1, |_| level);
    let segs: Vec<_> = lines
        .iter()
        .map(|(text, at)| {
            StudioFixtures::segment(text, plus(start, *at), Some(0.5), Some("soniox"), SourceTag::Microphone, Some("1"))
        })
        .collect();
    TranscriptDocument::write(&segs, &folder.join(format!("{stem}.microphone.transcript.jsonl")), false).unwrap();
    StudioMetadata { audio_start: Some(start), speaker_names: speaker_names(names), ..StudioMetadata::default() }
        .save(&folder.join(format!("{stem}.studio.json")))
        .unwrap();
}

fn parts(folder: &Path) -> Vec<JoinPart> {
    RecordingLibraryScanner::recordings_in_folder(folder).iter().map(|r| JoinPart::load(r).unwrap()).collect()
}

fn samples(url: &Path) -> (f64, Vec<f32>) {
    let mut f = AudioFile::for_reading(url).unwrap();
    let format = f.processing_format();
    let mut buf = PcmBuffer::new(&format, f.length() as u32).unwrap();
    f.read(&mut buf).unwrap();
    (format.sample_rate(), buf.float_channel(0).unwrap().to_vec())
}

/// parts are joined end to end in the order recorded, pauses left out, transcripts re-timed
#[test]
fn joins_parts() {
    let root = StudioFixtures::temp_dir("join");
    let session = root.join("Daily");
    files::create_directory(&session, true).unwrap();
    // Part 2 is listed first on purpose; its system track is shorter.
    part(&session, 2, plus(t0(), 60.0), 3.0, 2.5, -0.5, &[("second", 0.5)], &[("1", "Bob"), ("2", "Carol")], 16_000.0);
    part(&session, 1, t0(), 2.0, 2.0, 0.25, &[("first", 0.2), ("again", 1.0)], &[("1", "Anna")], 16_000.0);

    let listed = fx::swift_sorted_by(parts(&session), |a, b| a.audio_start > b.audio_start);
    let plan = RecordingJoiner::plan(&listed).unwrap();
    assert_eq!(plan.items.iter().map(|i| i.part.recording.part_number()).collect::<Vec<_>>(), [Some(1), Some(2)]);
    assert_eq!(plan.items.iter().map(|i| i.offset).collect::<Vec<_>>(), [0.0, 2.0]);
    assert_eq!(plan.items[1].pause_before, Some(58.0));
    assert_eq!(plan.duration(), 5.0);
    assert_eq!(plan.stem, "recording-x");
    assert_eq!(plan.transcript_labels(), ["microphone"]);

    let r = RecordingJoiner::join(&plan, t0(), &mut |_| {}).unwrap();
    // The session folder holds only the parts → a sibling folder.
    assert_eq!(
        files::standardized_file_url(nf::deleting_last_path_component(&r.folder)),
        files::standardized_file_url(&root)
    );
    assert!(fx::has_prefix(&fx::last_path_component(&r.folder), "Daily-joined-"));
    let joined = RecordingLibraryScanner::recordings_in_folder(&r.folder);
    assert_eq!(joined.len(), 1);
    let rec = joined.first().expect("the joined recording");
    assert_eq!(rec.stem, "recording-x");
    assert_eq!(
        rec.tracks.iter().map(|t| fx::last_path_component(&t.url)).collect::<HashSet<_>>(),
        HashSet::from(["recording-x.mic.wav".to_string(), "recording-x.system.wav".to_string()])
    );

    for track in &rec.tracks {
        let (rate, v) = samples(&track.url);
        assert_eq!(v.len(), (5.0 * rate) as usize);
        assert!((v[(1.5 * rate) as usize] - 0.25).abs() < 0.01); // part 1
        assert!((v[(2.2 * rate) as usize] + 0.5).abs() < 0.01); // part 2
        if track.role == AudioTrackRole::System {
            assert!(v[(4.8 * rate) as usize].abs() < 0.001); // padded: part 2's system is 2.5 s
        }
    }

    let meta = StudioMetadata::load(&rec.metadata_url()).unwrap();
    assert_eq!(meta.audio_start, Some(t0()));
    assert_eq!(meta.speaker_names, speaker_names(&[("1", "Anna"), ("2", "Carol")]));
    assert_eq!(meta.exact_timing_transcripts, ["recording-x.microphone.transcript.jsonl"]);
    let entries = TranscriptDocument::load(rec.transcripts[0].clone()).entries(t0(), true, 0.0);
    assert_eq!(entries.iter().map(|e| e.segment.text.as_str()).collect::<Vec<_>>(), ["first", "again", "second"]);
    assert_eq!(entries.iter().map(|e| (e.start * 10.0).round() / 10.0).collect::<Vec<_>>(), [0.2, 1.0, 2.5]);
    assert!(r.lines == 3 && r.parts == 2);
    let _ = std::fs::remove_dir_all(&root);
}

/// a part in another sample rate is converted
#[test]
fn converts_rate() {
    let folder = StudioFixtures::temp_dir("join-rate");
    part(&folder, 1, t0(), 1.0, 1.0, 0.25, &[], &[], 16_000.0);
    part(&folder, 2, plus(t0(), 5.0), 2.0, 2.0, 0.25, &[], &[], 8_000.0);
    let r = RecordingJoiner::join(&RecordingJoiner::plan(&parts(&folder)).unwrap(), t0(), &mut |_| {}).unwrap();
    let recordings = RecordingLibraryScanner::recordings_in_folder(&r.folder);
    let rec = recordings.first().expect("the joined recording");
    let (rate, v) = samples(&rec.tracks[0].url);
    assert_eq!(rate, 16_000.0);
    assert!((v.len() as i64 - 3 * 16_000).abs() <= 16);
    assert!((v[(2.0 * rate) as usize] - 0.25).abs() < 0.02);
    let _ = std::fs::remove_dir_all(&folder);
}

/// recordings with different tracks, or fewer than two, are refused
#[test]
fn refuses() {
    let folder = StudioFixtures::temp_dir("join-layout");
    part(&folder, 1, t0(), 1.0, 1.0, 0.1, &[], &[], 16_000.0);
    StudioFixtures::write_wav_default(&folder.join("recording-x.part02.system.wav"), 1.0);
    let all = parts(&folder);
    assert!(RecordingJoiner::plan(&all).is_err());
    assert_eq!(RecordingJoiner::plan(&all[..1]), Err(RecordingJoinError::TooFew));
    let _ = std::fs::remove_dir_all(&folder);
}

/// a folder shared with other recordings gets a subfolder
#[test]
fn shared_folder() {
    let folder = StudioFixtures::temp_dir("join-shared");
    part(&folder, 1, t0(), 1.0, 1.0, 0.1, &[], &[], 16_000.0);
    part(&folder, 2, plus(t0(), 2.0), 1.0, 1.0, 0.1, &[], &[], 16_000.0);
    StudioFixtures::write_wav_default(&folder.join("other.wav"), 1.0);
    let joinable: Vec<JoinPart> = parts(&folder).into_iter().filter(|p| p.recording.part_number().is_some()).collect();
    let r = RecordingJoiner::join(&RecordingJoiner::plan(&joinable).unwrap(), t0(), &mut |_| {}).unwrap();
    assert_eq!(
        files::standardized_file_url(nf::deleting_last_path_component(&r.folder)),
        files::standardized_file_url(&folder)
    );
    assert!(fx::has_prefix(&fx::last_path_component(&r.folder), "recording-x-joined-"));
    assert_eq!(RecordingJoiner::base_stem("a.b.part07"), "a.b");
    assert_eq!(RecordingJoiner::base_stem("a.b"), "a.b");
    let _ = std::fs::remove_dir_all(&folder);
}
