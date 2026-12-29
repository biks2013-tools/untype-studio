//! Port of `Tests/UntypeStudioTests/AskSearchRetranscribeTests.swift`: the
//! suites "Timecode links", "Transcript search index" and "Echo settings
//! in the shared file".
//!
//! `StudioAskTests` and `RetranscriberTests` are in
//! `studio_ask_retranscriber_tests.rs`, `EchoDelayEstimatorTests` and
//! `EchoProcessorTests` in `echo_processor_tests.rs`.

use std::collections::HashMap;

use ntakker_core::config::shared_settings::keys;
use ntakker_core::foundation::Url;

use super::{plus, t0};
use crate::ask::timecode_links::TimecodeLinks;
use crate::audio::echo_processor::{Adaptation, EchoFilterSettings, Suppression};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::search::transcript_search_index::TranscriptSearchIndex;
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::StudioMetadata;
use crate::transcript::transcript_document::TranscriptDocument;

/// bracketed timecodes become seek links; links and bad codes are left alone
#[test]
fn linkify() {
    let s = TimecodeLinks::linkify("See [12:34] and [01:02:03], not [12:75] or [00:05](x).");
    assert_eq!(
        s,
        "See [12:34](untype-studio://seek?t=754) and [01:02:03](untype-studio://seek?t=3723), not [12:75] or [00:05](x)."
    );
    assert_eq!(TimecodeLinks::seconds_from_url(&Url::from_string("untype-studio://seek?t=754").unwrap()), Some(754.0));
    assert_eq!(TimecodeLinks::seconds_from_url(&Url::from_string("https://seek?t=1").unwrap()), None);
}

/// finds lines by every word, ignoring case and accents, and refreshes changed files
#[test]
fn search() {
    let root = StudioFixtures::temp_dir("search");
    StudioFixtures::touch(&root.join("a.m4a"), "");
    let t_url = root.join("a.transcript.jsonl");
    TranscriptDocument::write(
        &[
            StudioFixtures::segment_at("Η συμφωνία υπογράφηκε", plus(t0(), 1.0)),
            StudioFixtures::segment_at("Budget review next week", plus(t0(), 9.0)),
        ],
        &t_url,
        true,
    )
    .unwrap();
    let mut meta = StudioMetadata { audio_start: Some(t0()), ..StudioMetadata::default() };
    meta.sync_offset_sec = 0.0;
    meta.save(&root.join("a.studio.json")).unwrap();

    let index = TranscriptSearchIndex::new();
    let limit = TranscriptSearchIndex::DEFAULT_LIMIT;
    index.update(&RecordingLibraryScanner::scan(&root));
    assert_eq!(index.search("ΣΥΜΦΩΝΙΑ", limit).iter().map(|h| h.start).collect::<Vec<_>>(), [1.0]);
    assert_eq!(index.search("review budget", limit).len(), 1);
    assert!(index.search("budget friday", limit).is_empty());

    std::thread::sleep(std::time::Duration::from_millis(1100));
    TranscriptDocument::write(&[StudioFixtures::segment_at("friday budget", t0())], &t_url, true).unwrap();
    index.update(&RecordingLibraryScanner::scan(&root));
    assert_eq!(index.search("budget friday", limit).len(), 1);

    index.update(&[]);
    assert_eq!(index.line_count(), 0);
}

/// round-trip through the shared-file values; unset or bad values mean the defaults
#[test]
fn round_trip() {
    let s = EchoFilterSettings::new(0.75, Suppression::High, Adaptation::Stable);
    assert_eq!(EchoFilterSettings::from(&s.file_values()), s);
    assert_eq!(EchoFilterSettings::from(&HashMap::new()), EchoFilterSettings::STANDARD);
    assert_eq!(EchoFilterSettings::STANDARD.suppression, Suppression::High);
    assert_eq!(
        EchoFilterSettings::from(&HashMap::from([(keys::STUDIO_ECHO_SUPPRESSION.to_string(), "loud".to_string())])),
        EchoFilterSettings::STANDARD
    );
    assert_eq!(s.file_values().get(keys::STUDIO_ECHO_STRENGTH).map(String::as_str), Some("0.75"));
}
