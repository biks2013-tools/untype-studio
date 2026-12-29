//! Port of `Tests/UntypeStudioTests/RecordingLibraryScannerTests.swift`.

use super::file_names;
use crate::foundation_ext as fx;
use crate::library::recording::{AudioTrackRole, RecordingKind};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::test_support::StudioFixtures;

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort_by(|a, b| fx::string_compare(a, b));
    v
}

/// split session folder: two tracks, three transcripts, session notes
#[test]
fn split_session() {
    let root = StudioFixtures::temp_dir("lib");
    let s = root.join("meeting-2026-10-16-18-40");
    for name in [
        "recording-2026-10-16-17-03.mic.m4a",
        "recording-2026-10-16-17-03.system.m4a",
        "recording-2026-10-16-17-03.microphone.transcript.jsonl",
        "recording-2026-10-16-17-03.system.transcript.jsonl",
        "recording-2026-10-16-17-03.parakeet-20261017-0900.transcript.jsonl",
        "recording-2026-10-16-17-03.transcript.jsonl.orig",
        "transcript.md",
        "qa.md",
    ] {
        StudioFixtures::touch(&s.join(name), "");
    }

    let recs = RecordingLibraryScanner::scan(&root);
    assert_eq!(recs.len(), 1);
    let r = &recs[0];
    assert_eq!(r.stem, "recording-2026-10-16-17-03");
    assert_eq!(r.tracks.iter().map(|t| t.role).collect::<Vec<_>>(), [AudioTrackRole::Microphone, AudioTrackRole::System]);
    assert_eq!(
        r.transcripts.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(),
        ["microphone", "system", "parakeet-20261017-0900"]
    );
    assert_eq!(sorted(file_names(&r.attachments)), ["qa.md", "transcript.md"]);
    assert_eq!(r.display_name(), "meeting-2026-10-16-18-40");
}

/// a linked folder (untype's video digests in iCloud) is scanned through the link, with the digest files
#[test]
fn linked_folder() {
    let root = StudioFixtures::temp_dir("linked");
    let elsewhere = StudioFixtures::temp_dir("icloud-videos");
    let video = elsewhere.join("A-talk-recording-2026-11-27-10-55");
    for name in [
        "recording-2026-11-27-10-55.m4a",
        "recording-2026-11-27-10-55.system.transcript.jsonl",
        "recording-2026-11-27-10-55.digest.html",
        "recording-2026-11-27-10-55.digest.docx",
        "recording-2026-11-27-10-55.digest.json",
        "recording-2026-11-27-10-55.video.json",
    ] {
        StudioFixtures::touch(&video.join(name), "");
    }
    StudioFixtures::touch(&root.join("meeting.m4a"), "");
    std::os::unix::fs::symlink(&elsewhere, root.join("Videos")).unwrap();

    let recs = RecordingLibraryScanner::scan(&root);
    assert_eq!(recs.len(), 2);
    assert_eq!(recs.iter().find(|r| r.stem == "meeting").map(|r| r.kind), Some(RecordingKind::Meeting));
    let r = recs.iter().find(|r| r.kind == RecordingKind::Video).expect("a video");
    let folder = r.folder.to_string_lossy().into_owned();
    assert!(folder.ends_with("/Videos/A-talk-recording-2026-11-27-10-55"), "{folder}");
    assert_eq!(r.transcripts.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["system"]);
    assert_eq!(
        sorted(file_names(&r.attachments)),
        ["recording-2026-11-27-10-55.digest.docx", "recording-2026-11-27-10-55.digest.html"]
    );
}

/// parts are separate recordings and keep their own transcripts
#[test]
fn parts() {
    let root = StudioFixtures::temp_dir("parts");
    for name in [
        "rec.part01.m4a",
        "rec.part01.transcript.jsonl",
        "rec.part02.m4a",
        "rec.part02.transcript.jsonl",
        "rec.part03.transcript.jsonl", // no audio
    ] {
        StudioFixtures::touch(&root.join(name), "");
    }
    let mut recs = RecordingLibraryScanner::scan(&root);
    recs.sort_by(|a, b| fx::string_compare(&a.stem, &b.stem));
    assert_eq!(recs.iter().map(|r| r.stem.as_str()).collect::<Vec<_>>(), ["rec.part01", "rec.part02"]);
    assert_eq!(
        recs[0].transcripts.iter().map(|t| fx::last_path_component(&t.url)).collect::<Vec<_>>(),
        ["rec.part01.transcript.jsonl"]
    );
    assert_eq!(recs[0].part_number(), Some(1));
}

/// loose files in one folder group by stem; transcripts without audio are ignored
#[test]
fn loose_files() {
    let root = StudioFixtures::temp_dir("loose");
    for name in [
        "eee.mic.m4a",
        "eee.system.m4a",
        "eee.transcript.jsonl",
        "eee2.wav",
        "eee2.transcript.jsonl",
        "orphan.transcript.jsonl",
        "notes.txt",
    ] {
        StudioFixtures::touch(&root.join(name), "");
    }
    let mut recs = RecordingLibraryScanner::scan(&root);
    recs.sort_by(|a, b| fx::string_compare(&a.stem, &b.stem));
    assert_eq!(recs.iter().map(|r| r.stem.as_str()).collect::<Vec<_>>(), ["eee", "eee2"]);
    assert_eq!(recs[0].transcripts.len(), 1);
    assert_eq!(recs[1].tracks.iter().map(|t| t.role).collect::<Vec<_>>(), [AudioTrackRole::Mixed]);
    assert_eq!(recs[1].display_name(), "eee2");
}
