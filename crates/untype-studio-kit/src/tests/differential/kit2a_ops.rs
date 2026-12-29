//! `swiftref kit2a-ops`: the studio's audio file operations, run by the
//! Swift code and by this crate on two identical copies of the same files.
//!
//! The test writes the inputs (audio files in several formats, split and
//! mixed recordings with transcripts and `studio.json`, parts to join) in
//! a temporary folder, copies them twice, runs the same list of operations
//! on each copy — `swiftref` on one, this crate on the other — and
//! compares what the operations returned (numbers by their bits, progress
//! values, error texts) and the two trees afterwards: every name, text
//! files byte for byte, each JSONL line as its parsed object and its
//! length, PCM audio by its bytes, the audio files' creation dates, and
//! what went to the Trash (which the test removes from the Trash).
//! AAC is not encoded to the same bytes twice, so an `.m4a` written by an
//! operation is compared by its format, its length and its level over
//! time (within a tolerance).
//!
//! Without `SWIFTREF_BIN` the Swift side is the committed
//! `tests/fixtures/kit2a-ops.json`: what Swift returned and left, as
//! recorded by this test run with `SWIFTREF_BIN` and
//! `KIT2A_UPDATE_FIXTURES=1`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

use apple_av::format::{
    AUDIO_FORMAT_LINEAR_PCM, AV_FORMAT_ID_KEY, AV_LINEAR_PCM_BIT_DEPTH_KEY, AV_LINEAR_PCM_IS_BIG_ENDIAN_KEY,
    AV_LINEAR_PCM_IS_FLOAT_KEY, AV_NUMBER_OF_CHANNELS_KEY, AV_SAMPLE_RATE_KEY,
};
use apple_av::{AudioFile, AudioSettings, CommonFormat, PcmBuffer, SettingValue, files};
use jiff::Timestamp;
use ntakker_core::foundation::{AnyError, Uuid, date as nfdate};
use ntakker_core::{CancelFlag, SourceTag, TranscriptSegment};
use serde_json::{Map, Value, json};

use super::kit2a_dsp::{echo_settings, sha256_hex, signal, summary};
use super::{Diff, arr, bits, bits32, date_bits, fixtures, opt_bits, opt_str, s};
use crate::audio::echo_cleaner::{CancellationError, EchoCleaner, EchoCleanerError};
use crate::audio::echo_delay_estimator::EchoDelayEstimator;
use crate::audio::echo_processor::EchoFilterSettings;
use crate::audio::waveform_peaks::WaveformPeaks;
use crate::cutting::channel_silence::ChannelSilence;
use crate::cutting::cut_plan::{CutPlan, CutRange};
use crate::cutting::recording_cut_exporter::{
    AudioCutError, AudioCutter, CutExportOptions, CutExportResult, RecordingCutExporter, file_date,
};
use crate::foundation_ext as fx;
use crate::joining::recording_joiner::{AudioJoiner, JoinPart, RecordingJoinError, RecordingJoiner};
use crate::library::recording::{AudioTrackRole, Recording, TranscriptFile};
use crate::library::recording_file_ops::{RecordingFileOps, RecordingFileOpsError};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::{StudioMetadata, StudioMetadataError};
use crate::transcript::transcript_document::{TranscriptDocument, TranscriptEntry};

// MARK: - The inputs

fn t0() -> Timestamp {
    nfdate::from_time_interval_since_1970(1_800_000_000.0)
}

/// The creation date every input file is given (a file's own, when named in `created_at`).
fn created() -> Timestamp {
    nfdate::from_time_interval_since_1970(1_790_000_000.0)
}

/// The `now` of the operations that name a folder after it.
fn now(i: usize) -> f64 {
    1_800_000_500.0 + 3_661.0 * i as f64
}

enum Pcm {
    Wav16,
    WavFloat32,
    Caf24,
}

/// A PCM file of `channels` channels at `rate`; channel `c` gets `samples[c % samples.len()]`.
fn write_pcm(url: &Path, kind: Pcm, rate: f64, channels: u32, samples: &[Vec<f32>]) {
    let (depth, float) = match kind {
        Pcm::Wav16 => (16, false),
        Pcm::WavFloat32 => (32, true),
        Pcm::Caf24 => (24, false),
    };
    let settings = AudioSettings::from_pairs(&[
        (AV_FORMAT_ID_KEY, SettingValue::Int(AUDIO_FORMAT_LINEAR_PCM)),
        (AV_SAMPLE_RATE_KEY, SettingValue::Float(rate)),
        (AV_NUMBER_OF_CHANNELS_KEY, SettingValue::Int(i64::from(channels))),
        (AV_LINEAR_PCM_BIT_DEPTH_KEY, SettingValue::Int(depth)),
        (AV_LINEAR_PCM_IS_FLOAT_KEY, SettingValue::Bool(float)),
        (AV_LINEAR_PCM_IS_BIG_ENDIAN_KEY, SettingValue::Bool(false)),
    ]);
    let total = samples[0].len();
    let mut file = AudioFile::for_writing(url, &settings, CommonFormat::Float32, false).expect("file for writing");
    let mut buf = PcmBuffer::new(&file.processing_format(), total as u32).expect("buffer");
    buf.set_frame_length(total as u32);
    for c in 0..channels as usize {
        buf.float_channel_mut(c).expect("float channel")[..total].copy_from_slice(&samples[c % samples.len()]);
    }
    file.write(&buf).expect("samples written");
}

fn noise(n: usize, seed: u64, amp: f64) -> Vec<f32> {
    signal(&json!({"kind": "noise", "n": n, "seed": seed, "amp": amp}))
}

/// A system track (bursts of noise) and a microphone track with its echo
/// `delay` frames later at half level and a tone of "speech" now and then.
fn echo_scene(n: usize, seed: u64, delay: usize) -> (Vec<f32>, Vec<f32>) {
    let system = json!({"kind": "gated", "of": {"kind": "noise", "n": n, "seed": seed, "amp": 0.3}, "period": 9000, "on": 6000});
    let mic = json!({"kind": "sum",
        "a": {"kind": "delayed", "of": system, "delay": delay, "gain": 0.5},
        "b": {"kind": "gated", "of": {"kind": "tone", "n": n, "step": 0.31, "amp": 0.2}, "period": 50000, "on": 9000}});
    (signal(&mic), signal(&system))
}

/// A line with an id that is the same in every run.
fn line(n: u32, text: &str, at: Timestamp, duration: f64, source: SourceTag, speaker: Option<&str>) -> TranscriptSegment {
    let mut segment = StudioFixtures::segment(text, at, Some(duration), Some("soniox"), source, speaker);
    segment.id = Uuid::from_uuid_string(&format!("00000000-0000-4000-8000-{n:012X}")).expect("a UUID");
    segment
}

/// A 12 s split recording `rec` at 16 kHz in `folder`, with the three
/// transcripts, a `studio.json`, minutes and a transcript backup.
fn split_recording(folder: &Path, seed: u64) {
    files::create_directory(folder, true).unwrap();
    let (mic, system) = echo_scene(12 * 16_000, seed, 1_120);
    write_pcm(&folder.join("rec.mic.wav"), Pcm::Wav16, 16_000.0, 1, &[mic]);
    write_pcm(&folder.join("rec.system.wav"), Pcm::Wav16, 16_000.0, 1, &[system]);
    let at = |seconds: f64| nfdate::adding_time_interval(t0(), seconds);
    let mine = vec![
        line(1, "mine early", at(1.0), 1.5, SourceTag::Microphone, Some("1")),
        line(2, "mine across the cut", at(3.5), 2.0, SourceTag::Microphone, Some("1")),
        line(3, "mine late — τέλος", at(8.25), 1.25, SourceTag::Microphone, Some("2")),
    ];
    let theirs = vec![
        line(4, "theirs", at(2.5), 1.0, SourceTag::System, Some("spk:1")),
        line(5, "theirs later", at(6.0), 2.5, SourceTag::System, None),
        line(6, "theirs at the end", at(10.75), 1.0, SourceTag::System, None),
    ];
    let mut all: Vec<TranscriptSegment> = mine.iter().chain(&theirs).cloned().collect();
    all.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
    TranscriptDocument::write(&all, &folder.join("rec.transcript.jsonl"), false).unwrap();
    TranscriptDocument::write(&mine, &folder.join("rec.microphone.transcript.jsonl"), false).unwrap();
    TranscriptDocument::write(&theirs, &folder.join("rec.system.transcript.jsonl"), false).unwrap();
    StudioMetadata {
        audio_start: Some(t0()),
        speaker_names: BTreeMap::from([("1".to_string(), "Anna".to_string()), ("spk:1".to_string(), "Bob".to_string())]),
        sync_offset_sec: 0.25,
        exact_timing_transcripts: vec!["rec.system.transcript.jsonl".to_string()],
        ..StudioMetadata::default()
    }
    .save(&folder.join("rec.studio.json"))
    .unwrap();
    StudioFixtures::touch(&folder.join("rec.minutes.md"), "# Title\n\nAt [00:03] something.\n");
    StudioFixtures::touch(&folder.join("rec.microphone.transcript.jsonl.orig"), "{}\n");
}

/// A split part `recording-x.partNN` (as `RecordingJoinTests.part`).
#[allow(clippy::too_many_arguments)]
fn part(folder: &Path, n: u32, start: f64, mic: f64, system: f64, rate: f64, channels: u32, lines: &[(&str, f64)], names: &[(&str, &str)]) {
    let stem = format!("recording-x.part{n:02}");
    let seed = u64::from(n) * 10;
    write_pcm(&folder.join(format!("{stem}.mic.wav")), Pcm::Wav16, rate, channels, &[noise((mic * rate) as usize, seed, 0.3)]);
    write_pcm(
        &folder.join(format!("{stem}.system.wav")),
        Pcm::Wav16,
        rate,
        1,
        &[noise((system * rate) as usize, seed + 1, 0.2)],
    );
    let start = nfdate::adding_time_interval(t0(), start);
    let segs: Vec<TranscriptSegment> = lines
        .iter()
        .enumerate()
        .map(|(i, (text, at))| {
            line(n * 100 + i as u32, text, nfdate::adding_time_interval(start, *at), 0.5, SourceTag::Microphone, Some("1"))
        })
        .collect();
    TranscriptDocument::write(&segs, &folder.join(format!("{stem}.microphone.transcript.jsonl")), false).unwrap();
    StudioMetadata {
        audio_start: Some(start),
        speaker_names: names.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        ..StudioMetadata::default()
    }
    .save(&folder.join(format!("{stem}.studio.json")))
    .unwrap();
}

/// Creation dates of the files that have no `studio.json` to say when they start.
fn created_at(name: &str) -> Timestamp {
    let seconds = match name {
        // Not at the same moment as `mixed/rec.wav`: Swift joins recordings that start together in an
        // order that changes from run to run (the scanner lists a folder's recordings in the order of
        // a `Dictionary`, and `RecordingJoiner.plan` sorts by the start only).
        "other.wav" => 50.0,
        "m.part02.wav" => 100.0,
        "m.part03.wav" => 250.0,
        _ => 0.0,
    };
    nfdate::adding_time_interval(created(), seconds)
}

fn build_inputs(root: &Path) {
    // Audio files in several formats.
    let audio = root.join("files");
    files::create_directory(&audio.join("out"), true).unwrap();
    write_pcm(&audio.join("f32.wav"), Pcm::WavFloat32, 16_000.0, 1, &[noise(52_800, 1, 0.5)]);
    write_pcm(&audio.join("i16s.wav"), Pcm::Wav16, 44_100.0, 2, &[noise(88_200, 2, 0.4), noise(88_200, 3, 0.2)]);
    write_pcm(&audio.join("pcm.caf"), Pcm::Caf24, 48_000.0, 2, &[noise(100_000, 4, 0.6), noise(100_000, 5, 0.1)]);
    std::fs::copy(fixtures().join("kit2a-input.m4a"), audio.join("aac.m4a")).unwrap();

    // Split recordings, each alone in its session folder.
    split_recording(&root.join("split/session"), 21);
    split_recording(&root.join("inplace/session"), 22);
    split_recording(&root.join("silence/session"), 23);

    // A mixed recording in a folder it shares with another one; no studio.json.
    let mixed = root.join("mixed");
    files::create_directory(&mixed, true).unwrap();
    write_pcm(&mixed.join("rec.wav"), Pcm::Wav16, 22_050.0, 2, &[noise(88_200, 31, 0.3), noise(88_200, 32, 0.3)]);
    write_pcm(&mixed.join("other.wav"), Pcm::Wav16, 16_000.0, 1, &[noise(16_000, 33, 0.3)]);
    let at = |seconds: f64| nfdate::adding_time_interval(created(), seconds);
    TranscriptDocument::write(
        &[
            line(40, "one", at(0.5), 0.5, SourceTag::Microphone, None),
            line(41, "two", at(1.25), 0.5, SourceTag::System, None),
            line(42, "three", at(3.0), 0.75, SourceTag::Microphone, None),
        ],
        &mixed.join("rec.transcript.jsonl"),
        false,
    )
    .unwrap();

    // Parts of a paused session: part 2 in another sample rate, part 3 with a stereo microphone track and a shorter system track.
    let daily = root.join("parts/Daily");
    files::create_directory(&daily, true).unwrap();
    part(&daily, 2, 60.0, 3.0, 3.0, 8_000.0, 1, &[("second", 0.5)], &[("1", "Bob"), ("2", "Carol")]);
    part(&daily, 1, 0.0, 2.0, 2.0, 16_000.0, 1, &[("first", 0.2), ("again", 1.0)], &[("1", "Anna")]);
    part(&daily, 3, 200.0, 1.5, 1.0, 16_000.0, 2, &[("third", 0.25), ("fourth", 1.0)], &[("3", "Dan")]);

    // Parts in a folder shared with another recording.
    let shared = root.join("shared");
    files::create_directory(&shared, true).unwrap();
    part(&shared, 1, 0.0, 1.0, 1.0, 16_000.0, 1, &[("a", 0.1)], &[]);
    part(&shared, 2, 2.0, 1.0, 1.25, 16_000.0, 1, &[("b", 0.1)], &[]);
    write_pcm(&shared.join("other.wav"), Pcm::Wav16, 16_000.0, 1, &[noise(16_000, 50, 0.3)]);

    // Parts that do not have the same tracks.
    let bad = root.join("bad");
    files::create_directory(&bad, true).unwrap();
    part(&bad, 1, 0.0, 1.0, 1.0, 16_000.0, 1, &[], &[]);
    write_pcm(&bad.join("recording-x.part02.system.wav"), Pcm::Wav16, 16_000.0, 1, &[noise(16_000, 60, 0.3)]);

    // Mixed parts without studio.json (they start when their files were created), in three formats.
    let mparts = root.join("mparts");
    files::create_directory(&mparts, true).unwrap();
    write_pcm(&mparts.join("m.part01.wav"), Pcm::Wav16, 16_000.0, 1, &[noise(24_000, 70, 0.3)]);
    write_pcm(&mparts.join("m.part02.wav"), Pcm::WavFloat32, 44_100.0, 2, &[noise(44_100, 71, 0.3), noise(44_100, 72, 0.3)]);
    write_pcm(&mparts.join("m.part03.wav"), Pcm::Wav16, 16_000.0, 1, &[noise(8_000, 73, 0.3)]);
    TranscriptDocument::write(
        &[line(80, "in part two", nfdate::adding_time_interval(created(), 100.4), 0.5, SourceTag::Microphone, None)],
        &mparts.join("m.part02.transcript.jsonl"),
        false,
    )
    .unwrap();
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).expect("a folder").map(|e| e.expect("an entry").path()).collect();
    entries.sort();
    for entry in entries {
        out.push(entry.clone());
        if entry.is_dir() {
            walk(&entry, out);
        }
    }
}

/// A copy of the inputs, every file with its fixed creation date.
fn copy_inputs(from: &Path, to: &Path) {
    let mut all = Vec::new();
    walk(from, &mut all);
    files::create_directory(to, true).unwrap();
    for path in all {
        let target = to.join(path.strip_prefix(from).unwrap());
        if path.is_dir() {
            files::create_directory(&target, true).unwrap();
        } else {
            std::fs::write(&target, std::fs::read(&path).unwrap()).unwrap();
            files::set_creation_date(&target, file_date(created_at(&fx::last_path_component(&target)))).unwrap();
        }
    }
}

// MARK: - The operations

fn requests(root: &Path, later: f64) -> Vec<Value> {
    let p = |relative: &str| root.join(relative).to_str().unwrap().to_string();
    let standard = Value::Null;
    let export = |name: &str, folder: &str, ranges: Value, now_index: usize| {
        json!({"name": name, "op": "export", "folder": p(folder), "stem": "rec", "ranges": ranges, "entries": "loaded",
               "remove_echo": false, "is_extract": false, "now": now(now_index)})
    };
    let with = |mut request: Value, more: Value| {
        for (k, v) in more.as_object().unwrap() {
            request[k] = v.clone();
        }
        request
    };
    let session = "split/session";
    vec![
        // WaveformPeaks.
        json!({"name": "peaks of a float WAV", "op": "peaks", "tracks": [p("files/f32.wav")], "buckets": 50}),
        json!({"name": "peaks of three files over a given duration", "op": "peaks",
               "tracks": [p("files/f32.wav"), p("files/i16s.wav"), p("files/pcm.caf")], "buckets": 37, "duration": 5.0}),
        // AAC is not decoded to the same bits twice (also by the same code): compared within a tolerance.
        json!({"name": "peaks of an m4a", "op": "peaks", "tracks": [p("files/aac.m4a")], "buckets": 40, "aac": true}),
        json!({"name": "peaks of a missing file", "op": "peaks", "tracks": [p("files/missing.wav")], "buckets": 10}),
        json!({"name": "peaks of no file", "op": "peaks", "tracks": [], "buckets": 10}),
        json!({"name": "peaks of one bucket", "op": "peaks", "tracks": [p("files/i16s.wav")], "buckets": 1}),
        json!({"name": "peaks per track", "op": "per-track", "folder": p(session), "stem": "rec", "buckets": 64}),
        json!({"name": "peaks per track, mixed", "op": "per-track", "folder": p("mixed"), "stem": "rec", "buckets": 33}),
        // EchoDelayEstimator through files.
        json!({"name": "envelope", "op": "envelope", "file": p("split/session/rec.mic.wav"), "start": 1.0, "seconds": 5.0}),
        json!({"name": "envelope past the end", "op": "envelope", "file": p("split/session/rec.system.wav"), "start": 10.5, "seconds": 30.0}),
        json!({"name": "envelope of a stereo CAF", "op": "envelope", "file": p("files/pcm.caf"), "start": 0.0, "seconds": 1.5}),
        json!({"name": "envelope of a missing file", "op": "envelope", "file": p("files/missing.wav"), "start": 0.0, "seconds": 1.5}),
        json!({"name": "delay", "op": "estimate", "mic": p("split/session/rec.mic.wav"), "system": p("split/session/rec.system.wav"), "duration": 12.0}),
        json!({"name": "delay of a long recording", "op": "estimate", "mic": p("split/session/rec.mic.wav"), "system": p("split/session/rec.system.wav"), "duration": 500.0}),
        json!({"name": "delay of unrelated files", "op": "estimate", "mic": p("files/f32.wav"), "system": p("mixed/other.wav"), "duration": 3.3}),
        // AudioCutter.
        json!({"name": "cut a float WAV", "op": "cut", "source": p("files/f32.wav"), "destination": p("files/out/f32-cut.wav"),
               "ranges": [[0.5, 1.0], [2.0, 2.25]], "silence": [[0.1, 0.3], [1.5, 1.7], [0.9, 1.1]], "duration": 3.3}),
        json!({"name": "cut a stereo 16-bit WAV", "op": "cut", "source": p("files/i16s.wav"), "destination": p("files/out/i16s-cut.wav"),
               "ranges": [[0.0, 0.25], [1.75, 2.0]], "silence": [[1.0, 1.0001], [0.3, 0.7]], "duration": 2.0}),
        json!({"name": "cut a 24-bit CAF", "op": "cut", "source": p("files/pcm.caf"), "destination": p("files/out/pcm-cut.caf"),
               "ranges": [[1.0, 1.3333]], "silence": [[0.0, 0.5]], "duration": 2.0833333333333335}),
        json!({"name": "cut an m4a", "op": "cut", "source": p("files/aac.m4a"), "destination": p("files/out/aac-cut.m4a"),
               "ranges": [[1.0, 3.0]], "silence": [[5.0, 6.0]], "duration": 10.0}),
        json!({"name": "silence only", "op": "cut", "source": p("files/f32.wav"), "destination": p("files/out/f32-silenced.wav"),
               "ranges": [], "silence": [[0.0, 3.3]], "duration": 3.3}),
        json!({"name": "a plan longer than the file", "op": "cut", "source": p("files/f32.wav"), "destination": p("files/out/f32-long.wav"),
               "ranges": [[2.0, 9.0]], "silence": [], "duration": 10.0}),
        json!({"name": "cut everything", "op": "cut", "source": p("files/f32.wav"), "destination": p("files/out/nothing.wav"),
               "ranges": [[0.0, 3.3]], "silence": [], "duration": 3.3}),
        json!({"name": "cut a missing file", "op": "cut", "source": p("files/missing.wav"), "destination": p("files/out/missing.wav"),
               "ranges": [[0.0, 1.0]], "silence": [], "duration": 3.3}),
        // AudioJoiner.
        json!({"name": "concatenate with conversion and padding", "op": "concatenate", "destination": p("files/out/joined.wav"),
               "sources": [{"file": p("files/f32.wav"), "length": 3.3}, {"file": p("files/i16s.wav"), "length": 2.0},
                           {"file": p("files/f32.wav"), "length": 4.0}, {"file": p("files/pcm.caf"), "length": 1.0}]}),
        json!({"name": "concatenate into a CAF", "op": "concatenate", "destination": p("files/out/joined.caf"),
               "sources": [{"file": p("files/pcm.caf"), "length": 2.5}, {"file": p("files/f32.wav"), "length": 3.3}]}),
        json!({"name": "concatenate into an m4a", "op": "concatenate", "destination": p("files/out/joined.m4a"),
               "sources": [{"file": p("files/aac.m4a"), "length": 10.0}, {"file": p("files/f32.wav"), "length": 3.3}]}),
        json!({"name": "concatenate a missing file", "op": "concatenate", "destination": p("files/out/joined-missing.wav"),
               "sources": [{"file": p("files/f32.wav"), "length": 3.3}, {"file": p("files/missing.wav"), "length": 2.0}]}),
        // EchoCleaner.
        json!({"name": "clean", "op": "clean", "mic": p("split/session/rec.mic.wav"), "system": p("split/session/rec.system.wav"),
               "destination": p("files/out/clean.wav"), "settings": standard, "delay": null}),
        json!({"name": "clean with a delay given", "op": "clean", "mic": p("split/session/rec.mic.wav"), "system": p("split/session/rec.system.wav"),
               "destination": p("files/out/clean-given.wav"), "settings": {"strength": 0.5, "suppression": "high", "adaptation": "stable"}, "delay": 0.05}),
        json!({"name": "clean without suppression", "op": "clean", "mic": p("split/session/rec.mic.wav"), "system": p("split/session/rec.system.wav"),
               "destination": p("files/out/clean-off.wav"), "settings": {"strength": 1.0, "suppression": "off", "adaptation": "fast"}, "delay": 0.0}),
        json!({"name": "clean files of different formats", "op": "clean", "mic": p("files/f32.wav"), "system": p("files/i16s.wav"),
               "destination": p("files/out/clean-mismatch.wav"), "settings": standard, "delay": null}),
        // RecordingCutExporter.export.
        with(export("export with cuts and silences", session, json!([[2.0, 4.0], [9.0, 10.5]]), 1),
             json!({"silence": {"microphone": [[5.0, 6.0]], "system": [[0.5, 1.5], [8.5, 9.5]]}})),
        with(export("export with cuts and the echo removed", session, json!([[3.0, 5.0]]), 2), json!({"remove_echo": true})),
        with(export("export with the echo removed only", session, json!([]), 3),
             json!({"remove_echo": true, "settings": {"strength": 1.0, "suppression": "high", "adaptation": "fast"}})),
        with(export("export one channel", session, json!([[1.0, 2.0]]), 4), json!({"only_role": "system"})),
        with(export("export to a given folder", session, json!([[0.0, 1.0]]), 5),
             json!({"destination": p("split/given"), "copy_audio_start": 1_800_000_100.5, "is_extract": true})),
        export("export nothing", session, json!([]), 1),
        with(export("export without the lines", session, json!([[6.0, 7.0]]), 6), json!({"entries": "none"})),
        with(export("export a silence only", session, json!([]), 7), json!({"silence": {"system": [[0.0, 12.0]]}})),
        export("export at the same moment again", session, json!([[2.0, 4.0]]), 1),
        with(export("export a channel that is not there", session, json!([[1.0, 2.0]]), 8), json!({"only_role": "mixed"})),
        with(export("export with the echo removed, one channel", session, json!([[1.0, 2.0]]), 9),
             json!({"only_role": "microphone", "remove_echo": true})),
        export("export everything cut", session, json!([[0.0, 12.0]]), 10),
        export("export a mixed recording", "mixed", json!([[1.0, 2.0]]), 1),
        with(export("export a mixed recording with the echo removed", "mixed", json!([[1.0, 2.0]]), 2), json!({"remove_echo": true})),
        // RecordingCutExporter.extract.
        json!({"name": "extract a range", "op": "extract", "folder": p(session), "stem": "rec", "range": [4.0, 9.0], "only_role": null,
               "entries": "loaded", "now": now(11)}),
        json!({"name": "extract a channel", "op": "extract", "folder": p(session), "stem": "rec", "range": null, "only_role": "microphone",
               "entries": "loaded", "now": now(12)}),
        json!({"name": "extract a range of a channel, with a silence", "op": "extract", "folder": p(session), "stem": "rec", "range": [4.5, 8.0],
               "only_role": "system", "silence": {"system": [[5.0, 6.0]], "microphone": [[4.0, 5.0]]}, "entries": "loaded", "now": now(13)}),
        json!({"name": "extract nothing", "op": "extract", "folder": p(session), "stem": "rec", "range": null, "only_role": null,
               "entries": "loaded", "now": now(14)}),
        json!({"name": "extract a range of a mixed recording", "op": "extract", "folder": p("mixed"), "stem": "rec", "range": [0.5, 2.5],
               "only_role": null, "entries": "loaded", "now": now(15)}),
        json!({"name": "extract a channel of a mixed recording", "op": "extract", "folder": p("mixed"), "stem": "rec", "range": null,
               "only_role": "microphone", "entries": "loaded", "now": now(16)}),
        json!({"name": "extract the whole length", "op": "extract", "folder": p(session), "stem": "rec", "range": [0.0, 12.0],
               "only_role": null, "entries": "loaded", "now": now(17)}),
        // RecordingCutExporter.cleanCopy.
        json!({"name": "clean copy", "op": "clean-copy", "folder": p(session), "stem": "rec",
               "settings": {"strength": 0.75, "suppression": "low", "adaptation": "stable"}, "now": now(18)}),
        json!({"name": "clean copy of a mixed recording", "op": "clean-copy", "folder": p("mixed"), "stem": "rec", "settings": standard, "now": now(19)}),
        // RecordingCutExporter.applyInPlace.
        json!({"name": "in place: no cut", "op": "apply-in-place", "folder": p("inplace/session"), "stem": "rec", "ranges": [],
               "entries": "loaded", "library_root": p("inplace"), "now": later}),
        json!({"name": "in place: lines missing", "op": "apply-in-place", "folder": p("inplace/session"), "stem": "rec", "ranges": [[2.0, 5.0]],
               "entries": "none", "library_root": p("inplace"), "now": later}),
        json!({"name": "in place: outside the library", "op": "apply-in-place", "folder": p("inplace/session"), "stem": "rec", "ranges": [[2.0, 5.0]],
               "entries": "loaded", "library_root": p("mixed"), "now": later}),
        json!({"name": "in place: everything cut", "op": "apply-in-place", "folder": p("inplace/session"), "stem": "rec", "ranges": [[0.0, 12.0]],
               "entries": "loaded", "library_root": p("inplace"), "now": later}),
        json!({"name": "in place", "op": "apply-in-place", "folder": p("inplace/session"), "stem": "rec", "ranges": [[2.0, 5.0], [11.0, 11.5]],
               "entries": "loaded", "silence": {"microphone": [[6.0, 7.0]]}, "library_root": p("inplace"), "now": later}),
        json!({"name": "in place, a second time", "op": "apply-in-place", "folder": p("inplace/session"), "stem": "rec", "ranges": [[0.0, 1.0]],
               "entries": "loaded", "library_root": p("inplace"), "now": later}),
        json!({"name": "in place, a mixed recording in a shared folder", "op": "apply-in-place", "folder": p("mixed"), "stem": "rec",
               "ranges": [[3.5, 4.0]], "entries": "loaded", "library_root": p("mixed"), "now": later}),
        // RecordingFileOps.writeSilence.
        json!({"name": "write no silence", "op": "write-silence", "folder": p("silence/session"), "stem": "rec", "silence": {},
               "duration": 12.0, "library_root": p("silence"), "now": later}),
        json!({"name": "write silence on a channel that is not there", "op": "write-silence", "folder": p("silence/session"), "stem": "rec",
               "silence": {"mixed": [[1.0, 2.0]]}, "duration": 12.0, "library_root": p("silence"), "now": later}),
        json!({"name": "write silence outside the library", "op": "write-silence", "folder": p("silence/session"), "stem": "rec",
               "silence": {"microphone": [[1.0, 2.0]]}, "duration": 12.0, "library_root": p("mixed"), "now": later}),
        json!({"name": "write silence", "op": "write-silence", "folder": p("silence/session"), "stem": "rec",
               "silence": {"microphone": [[2.0, 4.0]], "system": [[0.0, 1.0], [11.0, 12.0], [0.5, 1.25]]}, "duration": 12.0,
               "library_root": p("silence"), "now": later}),
        // RecordingJoiner.
        json!({"name": "join", "op": "join", "folder": p("parts/Daily"), "stems": null, "run": true, "now": now(20)}),
        json!({"name": "join in a shared folder", "op": "join", "folder": p("shared"),
               "stems": ["recording-x.part01", "recording-x.part02"], "run": true, "now": now(21)}),
        json!({"name": "join parts with other tracks", "op": "join", "folder": p("bad"), "stems": null, "run": false, "now": now(22)}),
        json!({"name": "join one part", "op": "join", "folder": p("bad"), "stems": ["recording-x.part01"], "run": false, "now": now(22)}),
        json!({"name": "join nothing", "op": "join", "folder": p("bad"), "stems": [], "run": false, "now": now(22)}),
        json!({"name": "join mixed parts in three formats", "op": "join", "folder": p("mparts"), "stems": null, "run": true, "now": now(23)}),
        json!({"name": "join the two recordings of a shared folder", "op": "join", "folder": p("mixed"), "stems": null, "run": true, "now": now(24)}),
    ]
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("expected a number: {v}"))
}

fn ranges(v: &Value) -> Vec<CutRange> {
    match v {
        Value::Null => Vec::new(),
        _ => arr(v).iter().map(|pair| CutRange::new(num(&pair[0]), num(&pair[1]))).collect(),
    }
}

fn path(v: &Value) -> PathBuf {
    PathBuf::from(s(v))
}

fn date(v: &Value) -> Timestamp {
    nfdate::from_time_interval_since_1970(num(v))
}

fn role(v: &Value) -> Option<AudioTrackRole> {
    match v {
        Value::Null => None,
        _ => Some(AudioTrackRole::from_raw_value(s(v)).expect("a role")),
    }
}

/// `Kit2a.silence` of swiftref.
fn silence(v: &Value, duration: f64) -> ChannelSilence {
    let mut out = ChannelSilence::new();
    if v.is_null() {
        return out;
    }
    for role in [AudioTrackRole::Microphone, AudioTrackRole::System, AudioTrackRole::Mixed] {
        for range in ranges(&v[role.raw_value()]) {
            out.add(range, role, duration);
        }
    }
    out
}

fn settings(v: &Value) -> EchoFilterSettings {
    if v.is_null() { EchoFilterSettings::STANDARD } else { echo_settings(v) }
}

fn recording(o: &Value) -> Recording {
    let stem = s(&o["stem"]);
    RecordingLibraryScanner::recordings_in_folder(&path(&o["folder"]))
        .into_iter()
        .find(|r| r.stem == stem)
        .unwrap_or_else(|| panic!("no recording '{stem}'"))
}

fn entries(o: &Value, part: &JoinPart) -> HashMap<TranscriptFile, Vec<TranscriptEntry>> {
    match s(&o["entries"]) {
        "loaded" => part.entries_by_transcript.clone(),
        "none" => HashMap::new(),
        other => panic!("entries: {other}"),
    }
}

fn peaks(w: &WaveformPeaks) -> Value {
    json!({"peaks": w.peaks.iter().map(|p| bits32(*p)).collect::<Vec<_>>(), "duration": bits(w.duration)})
}

fn export_result(r: &CutExportResult, progress: Vec<String>) -> Value {
    let silenced: Map<String, Value> =
        r.silenced_seconds.iter().map(|(role, seconds)| (role.raw_value().to_string(), json!(bits(*seconds)))).collect();
    json!({
        "folder": r.folder.to_str().unwrap(), "recordingStem": r.recording_stem,
        "removedSeconds": bits(r.removed_seconds), "droppedLines": r.dropped_lines,
        "echoDelay": opt_bits(r.echo_delay), "silencedSeconds": silenced,
        "onlyRole": opt_str(r.only_role.map(|role| role.raw_value())), "isExtract": r.is_extract,
        "progress": progress,
    })
}

fn strings_of(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|p| p.to_str().unwrap().to_string()).collect()
}

/// `run` of swiftref's `kit2a-ops`.
fn run(o: &Value) -> Result<Value, AnyError> {
    let mut noted: Vec<String> = Vec::new();
    let mut progress = |p: f64| noted.push(bits(p));
    let cancel = CancelFlag::new();
    match s(&o["op"]) {
        "peaks" => {
            let tracks: Vec<PathBuf> = arr(&o["tracks"]).iter().map(path).collect();
            let fixed = o.get("duration").filter(|d| !d.is_null()).map(num);
            Ok(peaks(&WaveformPeaks::load(&tracks, num(&o["buckets"]) as usize, fixed, &cancel)?))
        }
        "per-track" => {
            let rec = recording(o);
            let all = WaveformPeaks::load_per_track(&rec.tracks, num(&o["buckets"]) as usize, &cancel)?;
            let out: Map<String, Value> = all.iter().map(|(role, w)| (role.raw_value().to_string(), peaks(w))).collect();
            Ok(json!({"tracks": out}))
        }
        "envelope" => {
            let e = EchoDelayEstimator::envelope(&path(&o["file"]), num(&o["start"]), num(&o["seconds"]))?;
            Ok(json!({"envelope": summary(&e)}))
        }
        "estimate" => {
            let lag = EchoDelayEstimator::estimate_urls(&path(&o["mic"]), &path(&o["system"]), num(&o["duration"]))?;
            Ok(json!({"lag": opt_bits(lag)}))
        }
        "cut" => {
            let source = path(&o["source"]);
            let plan = CutPlan::new(&ranges(&o["ranges"]), num(&o["duration"]));
            AudioCutter::cut(&source, &path(&o["destination"]), &plan, &ranges(&o["silence"]), &mut progress)?;
            Ok(json!({"sourceDuration": bits(AudioCutter::duration(&source)?), "progress": noted}))
        }
        "concatenate" => {
            let sources: Vec<(PathBuf, f64)> = arr(&o["sources"]).iter().map(|x| (path(&x["file"]), num(&x["length"]))).collect();
            AudioJoiner::concatenate(&sources, &path(&o["destination"]), &mut progress)?;
            Ok(json!({"progress": noted}))
        }
        "clean" => {
            let delay = o.get("delay").filter(|d| !d.is_null()).map(num);
            let lag = EchoCleaner::clean(
                &path(&o["mic"]),
                &path(&o["system"]),
                &path(&o["destination"]),
                settings(&o["settings"]),
                delay,
                &cancel,
                &mut progress,
            )?;
            Ok(json!({"lag": bits(lag), "progress": noted}))
        }
        "export" => {
            let rec = recording(o);
            let part = JoinPart::load(&rec)?;
            let duration = o.get("duration").filter(|d| !d.is_null()).map(num).unwrap_or(part.duration);
            let options = CutExportOptions {
                remove_echo: o["remove_echo"].as_bool().expect("remove_echo"),
                echo_settings: settings(&o["settings"]),
                silence: silence(&o["silence"], duration),
                only_role: role(&o["only_role"]),
                is_extract: o["is_extract"].as_bool().expect("is_extract"),
                copy_audio_start: o.get("copy_audio_start").filter(|d| !d.is_null()).map(date),
                destination: o.get("destination").filter(|d| !d.is_null()).map(path),
            };
            let r = RecordingCutExporter::export(
                &rec,
                &CutPlan::new(&ranges(&o["ranges"]), duration),
                &entries(o, &part),
                part.audio_start,
                &part.metadata,
                &options,
                date(&o["now"]),
                &cancel,
                &mut progress,
            )?;
            Ok(export_result(&r, noted))
        }
        "extract" => {
            let rec = recording(o);
            let part = JoinPart::load(&rec)?;
            let duration = o.get("duration").filter(|d| !d.is_null()).map(num).unwrap_or(part.duration);
            let range = o.get("range").filter(|d| !d.is_null()).map(|pair| CutRange::new(num(&pair[0]), num(&pair[1])));
            let r = RecordingCutExporter::extract(
                &rec,
                range,
                role(&o["only_role"]),
                duration,
                &entries(o, &part),
                part.audio_start,
                &part.metadata,
                &silence(&o["silence"], duration),
                date(&o["now"]),
                &mut progress,
            )?;
            Ok(export_result(&r, noted))
        }
        "clean-copy" => {
            let r = RecordingCutExporter::clean_copy(&recording(o), settings(&o["settings"]), date(&o["now"]), &cancel, &mut progress)?;
            Ok(export_result(&r, noted))
        }
        "apply-in-place" => {
            let rec = recording(o);
            let part = JoinPart::load(&rec)?;
            let duration = o.get("duration").filter(|d| !d.is_null()).map(num).unwrap_or(part.duration);
            let r = RecordingCutExporter::apply_in_place(
                &rec,
                &CutPlan::new(&ranges(&o["ranges"]), duration),
                &entries(o, &part),
                part.audio_start,
                &part.metadata,
                &silence(&o["silence"], duration),
                &path(&o["library_root"]),
                date(&o["now"]),
                &mut progress,
            )?;
            Ok(json!({"removedSeconds": bits(r.removed_seconds), "droppedLines": r.dropped_lines,
                      "trashed": strings_of(&r.trashed), "progress": noted}))
        }
        "write-silence" => {
            let rec = recording(o);
            let silence = silence(&o["silence"], num(&o["duration"]));
            let trashed = RecordingFileOps::write_silence(&silence, &rec, &path(&o["library_root"]), date(&o["now"]), &mut progress)?;
            Ok(json!({"trashed": strings_of(&trashed), "progress": noted}))
        }
        "join" => {
            let stems: Option<Vec<&str>> = o.get("stems").filter(|d| !d.is_null()).map(|l| arr(l).iter().map(s).collect());
            let mut parts = Vec::new();
            for rec in RecordingLibraryScanner::recordings_in_folder(&path(&o["folder"])) {
                if stems.as_ref().is_none_or(|stems| stems.contains(&rec.stem.as_str())) {
                    parts.push(JoinPart::load(&rec)?);
                }
            }
            let plan = RecordingJoiner::plan(&parts)?;
            let items: Vec<Value> = plan
                .items
                .iter()
                .map(|item| {
                    json!({"stem": item.part.recording.stem, "offset": bits(item.offset),
                           "duration": bits(item.part.duration), "pause": opt_bits(item.pause_before)})
                })
                .collect();
            let mut out = json!({"plan": {
                "stem": plan.stem, "roles": plan.roles.iter().map(|r| r.raw_value()).collect::<Vec<_>>(),
                "duration": bits(plan.duration()), "audioStart": date_bits(plan.audio_start()),
                "labels": plan.transcript_labels(), "items": items,
            }});
            if o["run"].as_bool().expect("run") {
                let r = RecordingJoiner::join(&plan, date(&o["now"]), &mut progress)?;
                out["result"] = json!({"folder": r.folder.to_str().unwrap(), "stem": r.stem, "parts": r.parts,
                                       "duration": bits(r.duration), "lines": r.lines});
                out["progress"] = json!(noted);
            }
            Ok(out)
        }
        other => panic!("unknown operation: {other}"),
    }
}

/// `Kit2a.failure` of swiftref: the text the app shows, and the Swift type's name.
fn failure(error: &AnyError) -> Value {
    let kind = if error.is::<AudioCutError>() {
        "UntypeStudioKit.AudioCutError"
    } else if error.is::<EchoCleanerError>() {
        "UntypeStudioKit.EchoCleanerError"
    } else if error.is::<RecordingJoinError>() {
        "UntypeStudioKit.RecordingJoinError"
    } else if error.is::<RecordingFileOpsError>() {
        "UntypeStudioKit.RecordingFileOpsError"
    } else if error.is::<StudioMetadataError>() {
        "UntypeStudioKit.StudioMetadataError"
    } else if error.is::<CancellationError>() {
        "Swift.CancellationError"
    } else {
        // An error of the system's (an `NSError`): only its text is compared.
        "NSError"
    };
    json!({"error": error.to_string(), "type": kind})
}

// MARK: - What an operation left

/// The numbers of a parsed JSON value as the bits of their `Double`.
fn canonical(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!({"number": bits(n.as_f64().expect("a number"))}),
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), canonical(v))).collect()),
        other => other.clone(),
    }
}

/// The level of an AAC file over time: the RMS of each 2048 frames of its first channel.
fn levels(file: &mut AudioFile) -> Vec<f64> {
    let format = file.processing_format();
    let total = file.length() as usize;
    let mut samples: Vec<f32> = Vec::with_capacity(total);
    let mut buf = PcmBuffer::new(&format, 32_768).expect("buffer");
    while samples.len() < total {
        if file.read(&mut buf).is_err() || buf.frame_length() == 0 {
            break;
        }
        samples.extend_from_slice(&buf.float_channel(0).expect("float channel")[..buf.frame_length() as usize]);
    }
    samples.chunks(2_048).map(|c| (c.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / c.len() as f64).sqrt()).collect()
}

fn describe_file(path: &Path) -> Value {
    let name = fx::last_path_component(path);
    let extension = fx::path_extension(path);
    match extension.as_str() {
        "jsonl" => {
            let bytes = std::fs::read(path).unwrap();
            let text = String::from_utf8(bytes.clone()).expect("UTF-8");
            let lines: Vec<Value> = text
                .split('\n')
                .filter(|l| !l.is_empty())
                .map(|l| json!({"length": l.len(), "object": canonical(&serde_json::from_str::<Value>(l).expect("a JSON line"))}))
                .collect();
            json!({"jsonl": lines, "size": bytes.len(), "endsWithNewline": text.ends_with('\n')})
        }
        "wav" | "caf" | "m4a" => {
            let bytes = std::fs::read(path).unwrap();
            let creation = files::creation_date(path).map(|d| json!(bits(d.since_reference_date))).unwrap_or(Value::Null);
            let mut out = json!({"created": creation});
            match AudioFile::for_reading(path) {
                Err(e) => out["unreadable"] = json!(e.to_string()),
                Ok(mut file) => {
                    let format = file.file_format();
                    out["frames"] = json!(file.length());
                    out["rate"] = json!(format.sample_rate());
                    out["channels"] = json!(format.channel_count());
                    out["settings"] = json!(format!("{:?}", format.common_format()));
                    if extension == "m4a" {
                        out["aacLevels"] = json!(levels(&mut file));
                    }
                }
            }
            if extension != "m4a" {
                out["size"] = json!(bytes.len());
                out["sha256"] = json!(sha256_hex(&bytes));
            }
            out
        }
        _ => match String::from_utf8(std::fs::read(path).unwrap()) {
            Ok(text) => json!({"text": text}),
            Err(e) => json!({"bytes": sha256_hex(e.as_bytes()), "name": name}),
        },
    }
}

struct Normalizer {
    root: String,
    stamps: Vec<(String, String)>,
}

impl Normalizer {
    fn new(root: &Path) -> Self {
        // The folder names carry `now` in the local time zone: the same text on both sides, another one on another machine.
        let stamps = (0..40)
            .map(|i| {
                let stamp = fx::posix_date_string(
                    nfdate::from_time_interval_since_1970(now(i)),
                    "yyyy-MM-dd-HH-mm-ss",
                    &fx::TimeZone::current(),
                );
                (stamp, format!("<now {i}>"))
            })
            .collect();
        Normalizer { root: root.to_str().unwrap().to_string(), stamps }
    }

    fn text(&self, text: &str) -> String {
        let mut out = text.replace(&self.root, "<root>");
        for (stamp, token) in &self.stamps {
            out = out.replace(stamp, token);
        }
        out
    }

    fn value(&self, v: &Value) -> Value {
        match v {
            Value::String(text) => Value::String(self.text(text)),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.value(x)).collect()),
            Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), self.value(x))).collect()),
            other => other.clone(),
        }
    }
}

/// Everything under `root`: each folder, and each file with what `describe_file` says of it.
fn describe_tree(root: &Path, normalizer: &Normalizer) -> Value {
    let mut all = Vec::new();
    walk(root, &mut all);
    let mut out = Map::new();
    for path in all {
        let relative = normalizer.text(path.strip_prefix(root).unwrap().to_str().unwrap());
        let mut entry = if path.is_dir() { json!("folder") } else { describe_file(&path) };
        // What `AudioCutter`, `AudioJoiner` and `EchoCleaner` write is created when they run; the
        // recordings' operations set the dates of the files they write.
        if relative.starts_with("files/out/") {
            if let Some(o) = entry.as_object_mut() {
                o.remove("created");
            }
        }
        out.insert(relative, entry);
    }
    Value::Object(out)
}

/// Replaces each result's `trashed` paths by what the items are, and takes them out of the Trash.
fn collect_trash(results: &mut [Value]) {
    for result in results {
        let Some(paths) = result.get("trashed").cloned() else { continue };
        let mut items: Vec<Value> = Vec::new();
        for item in arr(&paths) {
            let path = path(item);
            // Only what the operations themselves moved there is ever removed.
            assert!(path.components().any(|c| c.as_os_str() == ".Trash" || c.as_os_str() == ".Trashes"), "{path:?} is not in the Trash");
            items.push(match std::fs::read(&path) {
                // A transcript: its lines (Swift writes a line's members in an order of its own).
                Ok(_) if fx::path_extension(&path) == "jsonl" => describe_file(&path),
                Ok(bytes) => json!({"extension": fx::path_extension(&path), "size": bytes.len(), "sha256": sha256_hex(&bytes)}),
                Err(e) => json!({"unreadable": e.kind().to_string()}),
            });
            let _ = files::remove_item(&path);
        }
        items.sort_by_key(|i| i.to_string());
        result["trashed"] = Value::Array(items);
    }
}

/// Takes the AAC levels out of a tree's description (they are compared within a tolerance).
fn take_levels(tree: &mut Value) -> BTreeMap<String, Vec<f64>> {
    let mut out = BTreeMap::new();
    for (name, entry) in tree.as_object_mut().expect("a tree") {
        if let Some(levels) = entry.as_object_mut().and_then(|o| o.remove("aacLevels")) {
            out.insert(name.clone(), arr(&levels).iter().map(num).collect());
        }
    }
    out
}

#[test]
fn kit2a_file_operations() {
    // By its real path (`/var` is a link), so that both sides name the files alike.
    let base = std::fs::canonicalize(StudioFixtures::temp_dir("kit2a-ops")).expect("temporary folder");
    let inputs = base.join("inputs");
    build_inputs(&inputs);
    // Well after the files were written, so they don't look in use.
    let later = nfdate::time_interval_since_1970(nfdate::now()) + 3_600.0;
    let golden = fixtures().join("kit2a-ops.json");

    // The Swift side.
    let (mut swift_results, mut swift_tree) = match std::env::var_os("SWIFTREF_BIN") {
        None => {
            let recorded: Value = serde_json::from_slice(&std::fs::read(&golden).expect("the recorded Swift run")).expect("JSON");
            (arr(&recorded["results"]).to_vec(), recorded["tree"].clone())
        }
        Some(bin) => {
            let root = base.join("swift");
            copy_inputs(&inputs, &root);
            let (requests_file, out) = (base.join("requests.json"), base.join("swift-out.json"));
            std::fs::write(&requests_file, serde_json::to_vec(&requests(&root, later)).unwrap()).unwrap();
            let done = Command::new(bin).arg("kit2a-ops").arg(&requests_file).arg(&out).output().expect("swiftref runs");
            assert!(done.status.success(), "swiftref kit2a-ops: {}", String::from_utf8_lossy(&done.stderr));
            let mut results = arr(&serde_json::from_slice::<Value>(&std::fs::read(&out).unwrap()).expect("JSON")).to_vec();
            collect_trash(&mut results);
            let normalizer = Normalizer::new(&root);
            let results: Vec<Value> = results.iter().map(|r| normalizer.value(r)).collect();
            let tree = describe_tree(&root, &normalizer);
            if std::env::var_os("KIT2A_UPDATE_FIXTURES").is_some() {
                let recorded = json!({"results": results, "tree": tree});
                std::fs::write(&golden, serde_json::to_vec_pretty(&recorded).unwrap()).unwrap();
            }
            (results, tree)
        }
    };

    // This crate's side.
    let root = base.join("rust");
    copy_inputs(&inputs, &root);
    let all = requests(&root, later);
    let mut rust_results: Vec<Value> = all.iter().map(|o| run(o).unwrap_or_else(|e| failure(&e))).collect();
    collect_trash(&mut rust_results);
    let normalizer = Normalizer::new(&root);
    let rust_results: Vec<Value> = rust_results.iter().map(|r| normalizer.value(r)).collect();
    let mut rust_tree = describe_tree(&root, &normalizer);

    let mut diff = Diff::default();
    diff.eq(|| "number of results".to_string(), rust_results.len(), swift_results.len());
    for ((request, rust), swift) in all.iter().zip(rust_results).zip(swift_results.iter_mut()) {
        let mut rust = rust;
        if rust["type"] == "NSError" {
            swift["type"] = json!("NSError");
        }
        // Floating-point formats: what the system says of a format is text with an address in it.
        if let (Some(a), Some(b)) = (rust.get("error").and_then(Value::as_str), swift.get("error").and_then(Value::as_str)) {
            let (a, b) = (strip_addresses(a), strip_addresses(b));
            rust["error"] = json!(a);
            swift["error"] = json!(b);
        }
        if request["aac"] == true {
            let take = |result: &mut Value| -> Vec<f32> {
                let peaks = result.as_object_mut().and_then(|o| o.remove("peaks")).unwrap_or(json!([]));
                arr(&peaks).iter().map(|b| f32::from_bits(u32::from_str_radix(s(b), 16).expect("bits"))).collect()
            };
            let (a, b) = (take(&mut rust), take(swift));
            let worst = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
            diff.eq(
                || format!("peaks of \"{}\" (worst difference {worst})", s(&request["name"])),
                (a.len(), worst <= 1e-3),
                (b.len(), true),
            );
        }
        diff.eq_json(|| format!("result of \"{}\"", s(&request["name"])), rust, swift.clone());
    }

    let (rust_levels, swift_levels) = (take_levels(&mut rust_tree), take_levels(&mut swift_tree));
    diff.eq(
        || "the m4a files written".to_string(),
        rust_levels.keys().cloned().collect::<Vec<_>>(),
        swift_levels.keys().cloned().collect::<Vec<_>>(),
    );
    for (name, rust) in &rust_levels {
        let Some(swift) = swift_levels.get(name) else { continue };
        let worst = rust.iter().zip(swift).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        diff.eq(|| format!("{name}: the level over time (worst difference {worst})"), (rust.len(), worst <= 0.02), (swift.len(), true));
    }
    let (rust_files, swift_files) = (rust_tree.as_object().unwrap(), swift_tree.as_object().unwrap());
    diff.eq(
        || "the names left".to_string(),
        rust_files.keys().cloned().collect::<Vec<_>>(),
        swift_files.keys().cloned().collect::<Vec<_>>(),
    );
    for (name, rust) in rust_files {
        if let Some(swift) = swift_files.get(name) {
            diff.eq_json(|| name.clone(), rust.clone(), swift.clone());
        }
    }
    diff.finish(150);
    let _ = std::fs::remove_dir_all(&base);
}

/// `0x600000c0a1b0` and the like → `0x…`.
fn strip_addresses(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("0x") {
        out.push_str(&rest[..at]);
        out.push_str("0x…");
        rest = rest[at + 2..].trim_start_matches(|c: char| c.is_ascii_hexdigit());
    }
    out.push_str(rest);
    out
}

/// Not a comparison with Swift (a Swift task cannot be cancelled from `swiftref`'s command line at a
/// chosen moment): a cancelled flag stops the operations where Swift reads `Task.isCancelled`.
#[test]
fn kit2a_cancelled_operations() {
    let base = StudioFixtures::temp_dir("kit2a-cancel");
    split_recording(&base.join("session"), 5);
    let (mic, system) = (base.join("session/rec.mic.wav"), base.join("session/rec.system.wav"));
    let cancel = CancelFlag::new();
    cancel.cancel();

    let peaks = WaveformPeaks::load(&[mic.clone()], 20, None, &cancel).unwrap();
    assert_eq!(peaks, WaveformPeaks::empty());
    let rec = RecordingLibraryScanner::recordings_in_folder(&base.join("session")).remove(0);
    assert!(WaveformPeaks::load_per_track(&rec.tracks, 20, &cancel).unwrap().is_empty());

    let error = EchoCleaner::clean(&mic, &system, &base.join("clean.wav"), EchoFilterSettings::STANDARD, None, &cancel, &mut |_| {})
        .expect_err("cancelled");
    assert!(error.is::<CancellationError>());

    let error = RecordingCutExporter::clean_copy(&rec, EchoFilterSettings::STANDARD, t0(), &cancel, &mut |_| {}).expect_err("cancelled");
    assert!(error.is::<CancellationError>());
    // The cleaner stops while warming up, before it creates its file; the copy's folder is removed.
    assert_eq!(files::contents_of_directory_names(&base).unwrap(), ["session"]);
    let _ = std::fs::remove_dir_all(&base);
}
