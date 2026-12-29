//! Port of `Tests/UntypeStudioTests/MinutesScopeTests.swift`.
//!
//! Minutes of one side of a recording (2026-11-26).
//!
//! `promptNote` (needs `StudioAsk.minutesUserText`) and `jobsPerScope`
//! (needs `MinutesJobs`) are in `minutes_jobs_tests.rs`.

use std::collections::HashSet;

use ntakker_core::SourceTag;

use super::{file_names, plus, t0};
use crate::ask::minutes_scope::MinutesScope;
use crate::library::recording_file_ops::RecordingFileOps;
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::test_support::StudioFixtures;
use crate::transcript::transcript_document::TranscriptEntry;

fn entry(text: &str, source: SourceTag, s: f64) -> TranscriptEntry {
    TranscriptEntry::new(
        StudioFixtures::segment(text, plus(t0(), s), Some(2.0), Some("soniox"), source, None),
        s,
        s + 2.0,
        "/tmp/x.transcript.jsonl",
    )
}

/// a scope keeps only its channel's lines
#[test]
fn filters_lines() {
    let all = [
        entry("hello from the call", SourceTag::System, 0.0),
        entry("coffee?", SourceTag::Microphone, 5.0),
        entry("next slide", SourceTag::System, 10.0),
    ];
    let texts = |entries: Vec<TranscriptEntry>| entries.into_iter().map(|e| e.segment.text).collect::<Vec<_>>();
    assert_eq!(MinutesScope::Whole.entries(&all).len(), 3);
    assert_eq!(texts(MinutesScope::Microphone.entries(&all)), ["coffee?"]);
    assert_eq!(texts(MinutesScope::System.entries(&all)), ["hello from the call", "next slide"]);
}

/// each scope has its own file and its own job, and the library sees the files
#[test]
fn files_and_jobs() {
    let root = StudioFixtures::temp_dir("minutes-scope");
    for n in ["m.mic.m4a", "m.system.m4a", "m.minutes.md", "m.mic.minutes.md", "m.system.minutes.md"] {
        StudioFixtures::touch(&root.join(n), "");
    }
    let rec = RecordingLibraryScanner::scan(&root).into_iter().find(|r| r.stem == "m").unwrap();
    assert_eq!(
        file_names(&MinutesScope::ALL_CASES.map(|s| s.url(&rec))),
        ["m.minutes.md", "m.mic.minutes.md", "m.system.minutes.md"]
    );
    assert_eq!(MinutesScope::Whole.url(&rec), rec.minutes_url());
    assert_eq!(MinutesScope::ALL_CASES.iter().map(|s| s.job_id(&rec.id())).collect::<HashSet<_>>().len(), 3);
    assert_eq!(MinutesScope::Whole.job_id(&rec.id()), rec.id());
    let names: HashSet<String> = file_names(&rec.attachments).into_iter().collect();
    assert!(["m.minutes.md", "m.mic.minutes.md", "m.system.minutes.md"].iter().all(|n| names.contains(*n)));
    // The channel minutes are the recording's files (rename, Trash), not another recording.
    assert_eq!(RecordingLibraryScanner::scan(&root).len(), 1);
    assert!(file_names(&RecordingFileOps::files(&rec)).contains(&"m.mic.minutes.md".to_string()));
}
