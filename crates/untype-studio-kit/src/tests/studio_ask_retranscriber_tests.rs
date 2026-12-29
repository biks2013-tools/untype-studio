//! Port of `Tests/UntypeStudioTests/AskSearchRetranscribeTests.swift`: the
//! suites "Studio Ask prompts" (`StudioAskTests`) and "Retranscriber"
//! (`RetranscriberTests`). The other suites of that file are in
//! `ask_search_retranscribe_tests.rs` and `echo_processor_tests.rs`.

use std::collections::{BTreeMap, HashMap};

use ntakker_core::foundation::{self as nf, date as nfdate};
use ntakker_core::{
    AnyError, CancelFlag, ChunkPolicy, FakeTranscriptionProvider, JSONLTranscriptReader, NtakkerError, SourceTag,
    TranscriptionOptions,
};

use super::t0;
use crate::ask::studio_ask::{AskExchange, StudioAsk, StudioNotes};
use crate::foundation_ext as fx;
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::retranscribe::retranscriber::{RetranscribeError, Retranscriber};
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::StudioMetadata;
use crate::transcript::transcript_document::TranscriptEntry;

// The C library's function, which Swift's `sinf` is.
unsafe extern "C" {
    safe fn sinf(x: f32) -> f32;
}

// MARK: - Studio Ask prompts

/// transcript text merges close lines of one speaker and uses names
#[test]
fn transcript_text() {
    let e = |s: f64, text: &str, spk: Option<&str>, src: SourceTag| {
        TranscriptEntry::new(StudioFixtures::segment(text, t0(), Some(2.0), Some("soniox"), src, spk), s, s + 2.0, "/tmp/t")
    };
    let mic = SourceTag::Microphone;
    let metadata =
        StudioMetadata { speaker_names: BTreeMap::from([("1".to_string(), "Maria".to_string())]), ..StudioMetadata::default() };
    let text = StudioAsk::transcript_text(
        &[
            e(5.0, "Hello", Some("1"), mic),
            e(8.0, "everyone.", Some("1"), mic),
            e(20.0, "Hi.", Some("2"), mic),
            e(65.0, "Music", None, SourceTag::System),
        ],
        &metadata,
        120.0,
    );
    assert_eq!(text, "[00:05] Maria: Hello everyone.\n[00:20] Speaker 2: Hi.\n[01:05] System audio: Music");
    assert_eq!(StudioAsk::timecode(3723.0, true), "01:02:03");
}

/// asking without a configured provider fails with the missing key
#[test]
fn missing_config() {
    let result = StudioAsk::ask("q", "", "r", t0(), 1.0, &[], &HashMap::new(), &CancelFlag::new());
    // `#expect(throws: NtakkerError.self)`: the function's error type.
    let error: NtakkerError = result.err().expect("asking without a provider fails");
    assert!(matches!(error, NtakkerError::MissingRequiredConfig { .. }), "{error:?}");
}

/// Q&A notes append; minutes replace
#[test]
fn notes() {
    let dir = StudioFixtures::temp_dir("notes");
    let qa = dir.join("r.studio-qa.md");
    StudioNotes::append_exchange(&AskExchange::new("Q1", "A1", t0()), "p", "m", &qa).unwrap();
    StudioNotes::append_exchange(&AskExchange::new("Q2", "A2", t0()), "p", "m", &qa).unwrap();
    let text = nf::string_with_contents_of_file(&qa).unwrap();
    assert!(text.starts_with("# Questions"));
    assert!(text.contains("## Q1") && text.contains("## Q2"));
    let minutes = dir.join("r.minutes.md");
    StudioNotes::write_minutes("# One", "p", "m", t0(), &minutes).unwrap();
    StudioNotes::write_minutes("# Two", "p", "m", t0(), &minutes).unwrap();
    assert!(nf::string_with_contents_of_file(&minutes).unwrap().starts_with("# Two"));
}

// MARK: - Retranscriber

/// cuts at quiet frames and writes an exact-timed transcript
#[test]
fn run() {
    let root = StudioFixtures::temp_dir("retx");
    let audio = root.join("rec.wav");
    // 3 bursts of tone (0–8 s, 12–20 s, 24–30 s) separated by silence.
    StudioFixtures::write_wav(&audio, 30.0, 16_000.0, 1, |i| {
        let t = i as f64 / 16_000.0;
        let loud = t < 8.0 || (12.0..20.0).contains(&t) || t >= 24.0;
        if loud { sinf(i as f32 * 0.05) * 0.5 } else { 0.0 }
    });
    let rec = RecordingLibraryScanner::scan(&root).into_iter().next().unwrap();
    let provider =
        FakeTranscriptionProvider::new(vec!["first part".to_string(), "second part".to_string(), "third part".to_string()]);
    let options = TranscriptionOptions::new("fake", None, None, vec!["en".to_string()], None, None);

    // Chunking: aim at 9 s, cut by 14 s.
    let mut starts: Vec<f64> = Vec::new();
    Retranscriber::for_each_chunk(
        &audio,
        ChunkPolicy::SilenceCut { target_seconds: 9.0, max_seconds: 14.0 },
        &mut |samples, start, _| -> Result<(), AnyError> {
            starts.push(start);
            assert!(samples.len() <= 14 * 16_000);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(starts.len(), 3);
    assert_eq!(starts[0], 0.0);
    assert!((starts[1] - 9.025).abs() < 0.01, "first quiet frame after 9 s");

    let result = Retranscriber::run(
        &rec,
        &provider,
        &options,
        t0(),
        nfdate::from_time_interval_since_1970(1_800_000_900.0),
        &CancelFlag::new(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(result.files.len(), 1);
    assert!(fx::last_path_component(&result.files[0]).starts_with("rec.fake-"));
    let meta = StudioMetadata::load(&rec.metadata_url()).unwrap();
    assert_eq!(meta.exact_timing_transcripts, [fx::last_path_component(&result.files[0])]);
    let segs = JSONLTranscriptReader::read(&result.files[0]);
    assert_eq!(segs.first().map(|s| s.timestamp), Some(t0()));
    assert_eq!(segs.first().and_then(|s| s.language.as_deref()), Some("en"));
    assert!(segs.len() >= 2);
}

/// streaming-only providers are refused
#[test]
fn refuses_streaming() {
    let error = Retranscriber::make_provider("soniox", &[], &CancelFlag::new()).err().expect("soniox is refused");
    // `#expect(throws: RetranscribeError.self)`
    assert!(error.downcast_ref::<RetranscribeError>().is_some(), "{error}");
}
