//! Checks the port against what the Swift code does.
//!
//! Every file in `tests/fixtures/` was written by the Swift reference
//! program: the unchanged Swift sources of `Sources/NtakkerCore` compiled
//! with a small driver (`Golden*.swift`, kept in the session scratchpad
//! under `core-ref/src`) and run as `coreref golden <dir>` on macOS 27.3,
//! Swift 6.4.2, on 2026-12-26. Each file's header says which Swift call
//! produced each kind of row. The tests here make the same calls on the
//! Rust port and require the same results.

use std::collections::{BTreeSet, HashMap};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use ntakker_core::config::config_resolver::{ConfigResolver, apple_speech_supported_locales};
use ntakker_core::foundation::{self, Url, Uuid, date};
use ntakker_core::transcription::persistence::rewritable_segment_file::RewritableSegmentFile;
use ntakker_core::*;

// MARK: - Fixture format

fn unescape(field: &str) -> String {
    let mut out = String::with_capacity(field.len());
    let mut chars = field.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next().expect("escape") {
            '\\' => out.push('\\'),
            't' => out.push('\t'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            'u' => {
                assert_eq!(chars.next(), Some('{'));
                let hex: String = chars.by_ref().take_while(|c| *c != '}').collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
            }
            other => panic!("unknown escape \\{other}"),
        }
    }
    out
}

/// The rows of a fixture whose first field is `kind`, without that field.
/// Swift's texts that differ on purpose: the studio does not name the
/// recorder Swift's core came from, nor its commands. (Swift's, ours)
const REWORDED: &[(&str, &str)] = &[
    ("~/.tool-agents/ntakker-cli/.env", "~/.tool-agents/untype-studio/.env"),
    ("See 'ntakker-cli start --help' for the accepted values.", "Correct it in Settings or in ~/.tool-agents/untype-studio/.env."),
    ("before running ntakker-cli start.", "and try again."),
    ("re-run ntakker-cli start.", "try again."),
    ("enable ntakker-cli, then", "enable untype studio, then"),
    ("Run 'ntakker-cli list-devices' to see the available UIDs and names.", "Choose another microphone in Settings ▸ Recording."),
    ("(see 'ntakker-cli list-devices')", "(Settings ▸ Recording)"),
    ("Start a recording with 'ntakker-cli start --detach' first.", "Start a recording first."),
    ("You can start a new recording with 'ntakker-cli start --detach'.", "You can start a new recording."),
    ("Run 'ntakker-cli stop' first or", "Stop it first or"),
    ("No active ntakker-cli recording", "No active recording"),
    ("Another ntakker-cli recording", "Another recording"),
    ("ntakker-cli process 123", "recorder process 123"),
    ("# ntakker-cli environment overrides", "# untype studio settings"),
];

fn reworded(swift: &str) -> String {
    REWORDED.iter().fold(swift.to_string(), |text, (theirs, ours)| text.replace(theirs, ours))
}

fn rows(file: &str, kind: &str) -> Vec<Vec<String>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let found: Vec<Vec<String>> = text
        .split('\n')
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.split('\t').map(|field| reworded(&unescape(field))).collect::<Vec<String>>())
        .filter(|fields| fields[0] == kind)
        .map(|fields| fields[1..].to_vec())
        .collect();
    assert!(!found.is_empty(), "no `{kind}` rows in {file}");
    found
}

const NIL: &str = "\0";

fn opt(field: &str) -> Option<String> {
    (field != NIL).then(|| field.to_string())
}

fn f64_bits(value: f64) -> String {
    format!("{:x}", value.to_bits())
}

fn f32_bits(value: f32) -> String {
    format!("{:x}", value.to_bits())
}

fn f64_from(field: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(field, 16).unwrap())
}

fn f32s_from(field: &str) -> Vec<f32> {
    field.split(' ').filter(|s| !s.is_empty()).map(|s| f32::from_bits(u32::from_str_radix(s, 16).unwrap())).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn date_bits(timestamp: jiff::Timestamp) -> String {
    f64_bits(date::time_interval_since_reference_date(timestamp))
}

/// Keys in unicode-scalar order, as the Swift driver sorts them.
fn sorted_pairs(map: &HashMap<String, String>) -> Vec<String> {
    let mut pairs: Vec<(&String, &String)> = map.iter().collect();
    pairs.sort();
    pairs.into_iter().flat_map(|(k, v)| [k.clone(), v.clone()]).collect()
}

fn place(text: &str, tmp: Option<&Path>) -> String {
    let mut text = text.to_string();
    if let Some(tmp) = tmp {
        text = text.replace(&foundation::path_string(tmp), "$TMP");
    }
    let cwd = foundation::current_directory_path();
    let parent = Path::new(&cwd).parent().unwrap();
    text = text.replace(&cwd, "$CWD");
    text = text.replace(parent.to_str().unwrap(), "$CWDP");
    text = text.replace(parent.parent().unwrap().to_str().unwrap(), "$CWDPP");
    text = text.replace(&foundation::path_string(&foundation::home_directory_for_current_user()), "$HOME");
    if let Some(tmp) = tmp {
        text = text.replace(tmp.file_name().unwrap().to_str().unwrap(), "$TMPNAME");
    }
    text
}

// MARK: - DotEnvParser, EnvFileStore

#[test]
fn dot_env_parser_matches_swift() {
    for row in rows("dotenv_parse.tsv", "parse") {
        let got = match DotEnvParser::parse_with_path(&row[0], "/p") {
            Ok(map) => [vec!["OK".to_string()], sorted_pairs(&map)].concat(),
            Err(error) => vec!["ERR".to_string(), error.description()],
        };
        assert_eq!(got, row[1..], "contents {:?}", row[0]);
    }
}

#[test]
fn env_file_store_quoted_and_rewrite_match_swift() {
    for row in rows("env_file_store.tsv", "quoted") {
        let got = match EnvFileStore::quoted(&row[0]) {
            Ok(text) => vec!["OK".to_string(), text],
            Err(error) => vec!["ERR".to_string(), error.description()],
        };
        assert_eq!(got, row[1..], "value {:?}", row[0]);
    }
    for row in rows("env_file_store.tsv", "rewrite") {
        assert_eq!(EnvFileStore::rewrite(&row[0], &row[1], &row[2]), row[3], "rewrite {:?}", &row[..3]);
    }
}

// MARK: - NtakkerError

fn ntakker_error_cases() -> Vec<NtakkerError> {
    use NtakkerError::*;
    let underlying = || "under \u{2018}lying\u{2019}".to_string();
    let s = |text: &str| text.to_string();
    let path = |p: &str| foundation::file_url_with_path(p);
    vec![
        MissingRequiredConfig {
            key: s("OUTPUT_PATH"),
            sources_checked: vec![s("--output"), s("./.env"), s("~/.tool-agents/untype-studio/.env"), s("shell")],
        },
        MissingRequiredConfig { key: s("K"), sources_checked: vec![] },
        InvalidConfigValue { key: s("UNTYPE_STUDIO_FORMAT"), value: s("mp3"), expected: s("one of: m4a, wav, caf") },
        DotEnvParseError { path: s("/p/.env"), line: 3, reason: s("missing '=' separator") },
        DotEnvParseError { path: s(""), line: 0, reason: s("r") },
        OutputParentMissing(path("/a/b/c.m4a")),
        OutputParentMissing(path("/a")),
        OutputParentMissing(path("/")),
        OutputParentMissing(path("/a/b/")),
        OutputParentMissing(path("/a/../b")),
        OutputAlreadyExists(path("/a/b/c.m4a")),
        ScreenRecordingPermissionDenied,
        ScreenRecordingPermissionNotDetermined,
        MicrophonePermissionDenied,
        MicrophonePermissionNotDetermined,
        MicrophonePermissionRestricted,
        NoInputDevicesAvailable,
        MicDeviceNotFound(s("USB Mic")),
        ScStreamFailedToStart { underlying: underlying() },
        ScStreamSilentStopExceeded { restart_count: 4 },
        AvCaptureFailedToStart { underlying: underlying() },
        MicAECUnavailable { underlying: underlying() },
        WriterFailedToStart { underlying: underlying() },
        WriterFinalizationTimeout(path("/a/b/c.m4a")),
        FinishWritingFailed { underlying: underlying() },
        NoActiveRecording { pid_file_path: s("/p/x.pid") },
        StaleRecording { pid: 123, pid_file_path: s("/p/x.pid") },
        StopTimeout { pid: 123, seconds: 35 },
        AlreadyRecording { pid: 77, pid_file_path: s("/p/x.pid") },
        PidFileWriteFailed { path: s("/p/x.pid"), reason: s("denied") },
        TranscriptionApiKeyMissing { provider: s("gemini") },
        TranscriptionApiKeyMissing { provider: s("soniox") },
        TranscriptionApiKeyMissing { provider: s("azure") },
        TranscriptionApiKeyMissing { provider: s("azure-openai-realtime") },
        TranscriptionApiKeyMissing { provider: s("elevenlabs") },
        TranscriptionApiKeyMissing { provider: s("other") },
        TranscriptionPermissionDenied { provider: s("apple") },
        TranscriptionPermissionDenied { provider: s("gemini") },
        TranscriptionProviderUnavailable { reason: s("no model") },
        TranscriptionConfigConflict { reason: s("conflict") },
        TranscriptionKeyExpired { provider: s("p"), expired_at: date::from_time_interval_since_1970(1_800_000_000.9) },
        TranscriptionKeyExpired { provider: s("soniox"), expired_at: date::from_time_interval_since_1970(0.0) },
        IoError(s("disk")),
        Unknown(s("what")),
    ]
}

#[test]
fn ntakker_error_texts_and_exit_codes_match_swift() {
    let cases = ntakker_error_cases();
    let golden = rows("ntakker_error.tsv", "error");
    assert_eq!(cases.len(), golden.len());
    for (index, (error, row)) in cases.iter().zip(&golden).enumerate() {
        assert_eq!(row[0], index.to_string());
        let got = [
            error.exit_code().to_string(),
            error.description(),
            error.remediation(),
            error.error_description(),
            error.failure_reason(),
            error.recovery_suggestion(),
            error.localized_description(),
        ];
        assert_eq!(got.as_slice(), &row[1..], "case {index}: {error:?}");
        assert_eq!(error.to_string(), row[2]);
    }
    let split = SplitPreviousSegmentError::new("under \u{2018}lying\u{2019}");
    let row = &rows("ntakker_error.tsv", "split")[0];
    assert_eq!([split.description(), split.error_description(), split.to_string()].as_slice(), &row[..]);
}

// MARK: - Foundation behaviour the port leans on

#[test]
fn number_parsing_and_description_match_swift() {
    for row in rows("numbers.tsv", "double") {
        let got = foundation::parse_double(&row[0]).map(f64_bits).unwrap_or("nil".into());
        assert_eq!(got, row[1], "Double({:?})", row[0]);
    }
    for row in rows("numbers.tsv", "float") {
        let got = foundation::parse_float(&row[0]).map(f32_bits).unwrap_or("nil".into());
        assert_eq!(got, row[1], "Float({:?})", row[0]);
    }
    for row in rows("numbers.tsv", "int") {
        let got = foundation::parse_int(&row[0]).map(|v| v.to_string()).unwrap_or("nil".into());
        assert_eq!(got, row[1], "Int({:?})", row[0]);
    }
    for row in rows("numbers.tsv", "description") {
        assert_eq!(foundation::double_description(f64_from(&row[0])), row[1], "bits {}", row[0]);
    }
}

#[test]
fn urls_and_uuids_match_swift() {
    let mut mismatches = Vec::new();
    for row in rows("foundation.tsv", "url") {
        let got = match Url::from_string(&row[0]) {
            Some(url) => vec![url.absolute_string().to_string(), url.scheme().unwrap_or("nil").to_string()],
            None => vec!["nil".to_string()],
        };
        if got != row[1..] {
            mismatches.push(format!("URL(string: {:?}): got {got:?}, Swift {:?}", row[0], &row[1..]));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    for row in rows("foundation.tsv", "uuid") {
        let got = Uuid::from_uuid_string(&row[0]).map(|u| u.uuid_string()).unwrap_or("nil".into());
        assert_eq!(got, row[1], "UUID(uuidString: {:?})", row[0]);
    }
}

#[test]
fn iso8601_dates_match_swift() {
    // A `jiff::Timestamp` ends at 9999-12-30T22:00:00Z; a later Swift date
    // is kept as that instant (see `foundation::date`).
    let beyond_jiff = |bits: &str| bits != "nil" && f64_from(bits) > 252_423_900_000.0;
    for row in rows("foundation.tsv", "isofrac_parse") {
        let parsed = date::iso8601_fractional_date(&row[0]);
        if beyond_jiff(&row[1]) {
            assert_eq!(parsed, Some(jiff::Timestamp::MAX), "{:?}", row[0]);
            continue;
        }
        assert_eq!(parsed.map(date_bits).unwrap_or("nil".into()), row[1], "fractional parse {:?}", row[0]);
    }
    for row in rows("foundation.tsv", "iso_parse") {
        let parsed = date::iso8601_date(&row[0]);
        if beyond_jiff(&row[1]) {
            assert_eq!(parsed, Some(jiff::Timestamp::MAX), "{:?}", row[0]);
            continue;
        }
        assert_eq!(parsed.map(date_bits).unwrap_or("nil".into()), row[1], "parse {:?}", row[0]);
    }
    for row in rows("foundation.tsv", "isofrac_string") {
        let value = f64_from(&row[0]);
        let timestamp = date::from_time_interval_since_reference_date(value);
        assert_eq!(date::iso8601_fractional_string(timestamp), row[1], "fractional string of {value}");
    }
    for row in rows("foundation.tsv", "iso_string") {
        let value = f64_from(&row[0]);
        let timestamp = date::from_time_interval_since_reference_date(value);
        assert_eq!(date::iso8601_string(timestamp), row[1], "string of {value}");
    }
}

#[test]
fn file_urls_trimming_and_character_sets_match_swift() {
    for row in rows("foundation.tsv", "fileurl") {
        let url = foundation::file_url_with_path(&row[0]);
        let parent = foundation::deleting_last_path_component(&url);
        let got = [place(&foundation::path_string(&url), None), place(&foundation::path_string(&parent), None)];
        assert_eq!(got.as_slice(), &row[1..], "URL(fileURLWithPath: {:?})", row[0]);
    }
    for row in rows("foundation.tsv", "trim") {
        assert_eq!(foundation::trimming_whitespaces(&row[0]), row[1], "{:?}", row[0]);
        assert_eq!(foundation::trimming_whitespaces_and_newlines(&row[0]), row[2], "{:?}", row[0]);
    }
    for row in rows("foundation.tsv", "charset") {
        let member: fn(char) -> bool = match row[0].as_str() {
            "whitespaces" => foundation::is_whitespace,
            "whitespacesAndNewlines" => foundation::is_whitespace_or_newline,
            "punctuationCharacters" => foundation::is_punctuation,
            "letters" => foundation::is_letter,
            "decimalDigits" => foundation::is_decimal_digit,
            other => panic!("{other}"),
        };
        let members: Vec<u32> = (0..=0x10FFFFu32).filter(|v| char::from_u32(*v).is_some_and(member)).collect();
        assert_eq!(members.len().to_string(), row[1], "{}", row[0]);
        let first: Vec<String> = members.iter().take(40).map(|v| format!("{v:x}")).collect();
        assert_eq!(first.join(" "), row[2], "{}", row[0]);
    }
}

// MARK: - TranscriptSanitizer, PCMConvert, AudioWAVEncoder

#[test]
fn transcript_sanitizer_matches_swift() {
    for row in rows("transcription.tsv", "clean") {
        let peak = (row[1] != "nil").then(|| f32s_from(&row[1])[0]);
        assert_eq!(TranscriptSanitizer::clean(&row[0], peak), row[2], "clean({:?}, {peak:?})", row[0]);
    }
    for row in rows("transcription.tsv", "peak") {
        assert_eq!(f32_bits(TranscriptSanitizer::peak(&f32s_from(&row[0]))), row[1]);
    }
}

#[test]
fn pcm_and_wav_bytes_match_swift() {
    for row in rows("transcription.tsv", "pcm") {
        let samples = f32s_from(&row[0]);
        assert_eq!(hex(&PCMConvert::float_to_int16_le(&samples)), row[1]);
        let ints: Vec<String> = PCMConvert::float_to_int16(&samples).iter().map(i16::to_string).collect();
        assert_eq!(ints.join(" "), row[2]);
    }
    for row in rows("transcription.tsv", "pcmback") {
        let floats: Vec<String> = PCMConvert::int16_le_to_float(&unhex(&row[0])).into_iter().map(f32_bits).collect();
        assert_eq!(floats.join(" "), row[1]);
    }
    for row in rows("transcription.tsv", "wav") {
        let samples = f32s_from(&row[1]);
        let rate: i64 = row[0].parse().unwrap();
        assert_eq!(hex(&AudioWAVEncoder::encode_with_sample_rate(&samples, rate)), row[2]);
        if rate == 16_000 {
            assert_eq!(hex(&AudioWAVEncoder::encode(&samples)), row[2]);
        }
    }
}

// MARK: - JSONL transcript

fn segment_fields(segment: &TranscriptSegment) -> Vec<String> {
    vec![
        segment.id.uuid_string(),
        date_bits(segment.timestamp),
        segment.source.raw_value().to_string(),
        segment.text.clone(),
        segment.model.clone().unwrap_or(NIL.into()),
        segment.duration_sec.map(f64_bits).unwrap_or(NIL.into()),
        segment.language.clone().unwrap_or(NIL.into()),
        segment.speaker.clone().unwrap_or(NIL.into()),
    ]
}

fn segment_from(fields: &[&str]) -> TranscriptSegment {
    let timestamp = date::from_time_interval_since_reference_date(f64_from(fields[1]));
    TranscriptSegment {
        id: Uuid::from_uuid_string(fields[0]).unwrap(),
        timestamp,
        last_updated: timestamp,
        text: fields[3].to_string(),
        source: SourceTag::from_raw_value(fields[2]).unwrap(),
        confidence: None,
        model: opt(fields[4]),
        duration_sec: opt(fields[5]).map(|bits| f64_from(&bits)),
        language: opt(fields[6]),
        speaker: opt(fields[7]),
    }
}

#[test]
fn jsonl_reader_matches_swift() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.jsonl");
    for (index, row) in rows("jsonl_reader.tsv", "read").iter().enumerate() {
        std::fs::write(&path, &row[0]).unwrap();
        let segments = JSONLTranscriptReader::read(&path);
        let mut got = vec![segments.len().to_string()];
        got.extend(segments.iter().flat_map(segment_fields));
        let shown: String = row[0].chars().take(300).collect();
        assert_eq!(got, row[1..], "row {index}: {shown:?}");
        for segment in &segments {
            assert_eq!(segment.last_updated, segment.timestamp);
            assert_eq!(segment.confidence, None);
        }
    }
    for row in rows("jsonl_reader.tsv", "readbytes") {
        std::fs::write(&path, unhex(&row[0])).unwrap();
        assert_eq!(JSONLTranscriptReader::read(&path).len().to_string(), row[1]);
    }
    let row = &rows("jsonl_reader.tsv", "readmissing")[0];
    assert_eq!(JSONLTranscriptReader::read(&dir.path().join("nope.jsonl")).len().to_string(), row[0]);
    assert_eq!(JSONLTranscriptReader::read(dir.path()).len().to_string(), row[1]);
}

/// The members of a one-level JSON object, as written, in a set: Swift's
/// `JSONEncoder` gives them no fixed order.
fn members(line: &str) -> BTreeSet<String> {
    let body = line.strip_prefix('{').and_then(|l| l.strip_suffix('}')).unwrap_or_else(|| panic!("not an object: {line:?}"));
    let mut set = BTreeSet::new();
    let (mut current, mut in_string, mut escaped) = (String::new(), false, false);
    for c in body.chars() {
        if in_string {
            current.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == ',' {
            assert!(set.insert(std::mem::take(&mut current)), "member twice in {line:?}");
        } else {
            in_string = c == '"';
            current.push(c);
        }
    }
    if !current.is_empty() {
        assert!(set.insert(current), "member twice in {line:?}");
    }
    set
}

#[test]
fn jsonl_writer_matches_swift() {
    let dir = tempfile::tempdir().unwrap();
    for row in rows("jsonl_writer.tsv", "scenario") {
        let (name, expected) = (&row[0], &row[1]);
        let path = dir.path().join(format!("{name}.jsonl"));
        let mut writer = JSONLTranscriptWriter::new(&path).unwrap();
        let mut last_by_id: Vec<TranscriptSegment> = Vec::new();
        for operation in &row[2..] {
            let fields: Vec<&str> = operation.split('\u{1d}').collect();
            let segment = segment_from(&fields[1..]);
            match fields[0] {
                "a" => writer.append_segment(&segment).unwrap(),
                "u" => writer.update_segment(&segment).unwrap(),
                other => panic!("{other}"),
            }
            last_by_id.retain(|s| s.id != segment.id);
            last_by_id.push(segment);
        }
        writer.close().unwrap();
        let got = std::fs::read_to_string(&path).unwrap();

        // Same bytes up to the order of a line's members.
        assert_eq!(got.len(), expected.len(), "{name}: file length");
        let got_lines: Vec<&str> = got.split('\n').collect();
        let expected_lines: Vec<&str> = expected.split('\n').collect();
        assert_eq!(got_lines.len(), expected_lines.len(), "{name}: line count");
        for (index, (g, e)) in got_lines.iter().zip(&expected_lines).enumerate() {
            assert_eq!(g.len(), e.len(), "{name}: length of line {index}\n got {g:?}\nwant {e:?}");
            if e.is_empty() {
                continue;
            }
            let (g_json, e_json) = (g.trim_end_matches(' '), e.trim_end_matches(' '));
            assert_eq!(g_json.len(), e_json.len(), "{name}: padding of line {index}");
            assert_eq!(members(g_json), members(e_json), "{name}: line {index}");
        }

        // What Rust wrote and what Swift wrote read back the same.
        let swift_path = dir.path().join(format!("{name}.swift.jsonl"));
        std::fs::write(&swift_path, expected).unwrap();
        let read = JSONLTranscriptReader::read(&path);
        assert_eq!(read, JSONLTranscriptReader::read(&swift_path), "{name}");
        // ... and (the millisecond the timestamp is written with aside) as
        // the last state of each segment.
        let mut read_sorted: Vec<Vec<String>> = read.iter().map(|s| segment_fields(s)[2..].to_vec()).collect();
        let mut last_sorted: Vec<Vec<String>> = last_by_id.iter().map(|s| segment_fields(s)[2..].to_vec()).collect();
        read_sorted.sort();
        last_sorted.sort();
        // (A raw U+2028, U+2029 or U+0085 in a string ends the line for
        // Swift's reader, which then drops both halves — in Swift too.)
        let splits = |s: &TranscriptSegment| segment_fields(s).iter().any(|f| f.contains(['\u{2028}', '\u{2029}', '\u{85}']));
        if !last_by_id.iter().any(splits) {
            assert_eq!(read_sorted, last_sorted, "{name}: round trip");
        } else {
            assert!(read.is_empty(), "{name}");
        }
    }
}

#[test]
fn jsonl_writer_edges_match_swift() {
    let dir = tempfile::tempdir().unwrap();
    for row in rows("jsonl_writer.tsv", "nonfinite") {
        let path = dir.path().join("nan.jsonl");
        let mut writer = JSONLTranscriptWriter::new(&path).unwrap();
        let mut segment = TranscriptSegment::new(date::now(), "t", SourceTag::System);
        segment.duration_sec = Some(f64_from(&row[0]));
        let error = writer.append_segment(&segment).unwrap_err();
        assert_eq!(row[1], "ERR");
        assert_eq!(error.to_string(), row[2]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), row[3]);
        assert!(writer.update_segment(&segment).is_err());
    }
    let row = &rows("jsonl_writer.tsv", "truncate")[0];
    let path = dir.path().join("trunc.jsonl");
    std::fs::write(&path, &row[0]).unwrap();
    JSONLTranscriptWriter::new(&path).unwrap().close().unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), row[1]);

    let row = &rows("jsonl_writer.tsv", "pad")[0];
    assert_eq!(hex(&RewritableSegmentFile::pad(b"ab", 6, b"\n")), row[0]);
    assert_eq!(hex(&RewritableSegmentFile::pad(b"ab", 3, b"\n")), row[1]);
    assert_eq!(hex(&RewritableSegmentFile::pad(b"abcdef", 3, b"\n")), row[2]);
    assert_eq!(hex(&RewritableSegmentFile::pad(b"", 4, b"\r\n")), row[3]);
}

// MARK: - ConfigResolver

fn source(field: &str) -> HashMap<String, String> {
    if field.is_empty() {
        return HashMap::new();
    }
    field
        .split('\u{1e}')
        .map(|pair| {
            let (key, value) = pair.split_once('\u{1f}').expect("key and value");
            (key.to_string(), value.to_string())
        })
        .collect()
}

fn dump(o: &RecordingOptions) -> Vec<String> {
    let s = |v: &Option<String>| v.clone().unwrap_or(NIL.into());
    let b = |v: Option<bool>| v.map(|v| v.to_string()).unwrap_or(NIL.into());
    let i = |v: Option<i64>| v.map(|v| v.to_string()).unwrap_or(NIL.into());
    let d = |v: Option<jiff::Timestamp>| v.map(date_bits).unwrap_or(NIL.into());
    let f = |v: Option<f32>| v.map(f32_bits).unwrap_or(NIL.into());
    let u = |v: &Option<Url>| v.as_ref().map(|u| u.absolute_string().to_string()).unwrap_or(NIL.into());
    let p = |v: &Path| place(&foundation::path_string(v), None);
    vec![
        format!("output={}", p(&o.output)),
        format!("format={}", o.format.raw_value()),
        format!("layout={}", o.layout.raw_value()),
        format!("micChannel={}", o.mic_channel.raw_value()),
        format!("sampleRate={}", o.sample_rate),
        format!("bitDepth={}", o.bit_depth),
        format!("bitrate={}", o.bitrate),
        format!("micDevice={}", s(&o.mic_device)),
        format!("logLevel={}", o.log_level.raw_value()),
        format!("maxDuration={}", o.max_duration.map(f64_bits).unwrap_or(NIL.into())),
        format!("overwrite={}", o.overwrite),
        format!("runMode={}", o.run_mode.raw_value()),
        format!("pidFile={}", p(&o.pid_file)),
        format!("logFile={}", p(&o.log_file)),
        format!("stopTimeout={}", f64_bits(o.stop_timeout)),
        format!("micAEC={}", o.mic_aec),
        format!("transcriptionProviderId={}", s(&o.transcription_provider_id)),
        format!("transcriptionSource={}", o.transcription_source.raw_value()),
        format!("transcriptionFormat={}", o.transcription_format.raw_value()),
        format!("transcriptionApiKey={}", s(&o.transcription_api_key)),
        format!("transcriptionKeyExpiresAt={}", d(o.transcription_key_expires_at)),
        format!("transcriptionModelId={}", s(&o.transcription_model_id)),
        format!("transcriptionLanguageHints={}", o.transcription_language_hints.join("\u{1f}")),
        format!("sonioxEndpoint={}", u(&o.soniox_endpoint)),
        format!("sonioxKeyExpiresAt={}", d(o.soniox_key_expires_at)),
        format!("sonioxDiarize={}", b(o.soniox_diarize)),
        format!("parakeetModel={}", s(&o.parakeet_model)),
        format!("parakeetLanguage={}", s(&o.parakeet_language)),
        format!("azureOpenAIEndpoint={}", u(&o.azure_open_ai_endpoint)),
        format!("azureOpenAIDeployment={}", s(&o.azure_open_ai_deployment)),
        format!("azureOpenAIApiVersion={}", s(&o.azure_open_ai_api_version)),
        format!("azureOpenAIApiKeyExpiresAt={}", d(o.azure_open_ai_api_key_expires_at)),
        format!("azureOpenAIRealtimeVADThreshold={}", f(o.azure_open_ai_realtime_vad_threshold)),
        format!("azureOpenAIRealtimeVADPrefixPaddingMS={}", i(o.azure_open_ai_realtime_vad_prefix_padding_ms)),
        format!("azureOpenAIRealtimeVADSilenceMS={}", i(o.azure_open_ai_realtime_vad_silence_ms)),
        format!("azureOpenAIRealtimeNoiseReduction={}", s(&o.azure_open_ai_realtime_noise_reduction)),
        format!("azureOpenAIRealtimeIncludeLogprobs={}", b(o.azure_open_ai_realtime_include_logprobs)),
        format!("azureOpenAIRealtimeDeploymentInUrl={}", b(o.azure_open_ai_realtime_deployment_in_url)),
        format!("elevenLabsModelId={}", s(&o.eleven_labs_model_id)),
        format!("elevenLabsLanguageCode={}", s(&o.eleven_labs_language_code)),
        format!("elevenLabsDiarize={}", b(o.eleven_labs_diarize)),
        format!("elevenLabsTagAudioEvents={}", b(o.eleven_labs_tag_audio_events)),
        format!("elevenLabsNumSpeakers={}", i(o.eleven_labs_num_speakers)),
        format!("elevenLabsFileFormat={}", s(&o.eleven_labs_file_format)),
        format!("elevenLabsEntityDetection={}", s(&o.eleven_labs_entity_detection)),
        format!("elevenLabsKeyterms={}", o.eleven_labs_keyterms.as_ref().map(|k| k.join("\u{1f}")).unwrap_or(NIL.into())),
        format!("elevenLabsApiKeyExpiresAt={}", d(o.eleven_labs_api_key_expires_at)),
        format!("whisperKitModel={}", s(&o.whisper_kit_model)),
        format!("whisperKitLanguage={}", s(&o.whisper_kit_language)),
        format!("whisperKitTask={}", s(&o.whisper_kit_task)),
        format!("whisperKitTemperature={}", f(o.whisper_kit_temperature)),
        format!("whisperKitWordTimestamps={}", b(o.whisper_kit_word_timestamps)),
    ]
}

#[test]
fn config_resolver_matches_swift() {
    const LOCALES: &str = "First few supported: ";
    let cases = rows("config_resolver.tsv", "resolve");
    assert!(cases.len() > 350);
    for row in cases {
        let name = &row[0];
        let resolver = ConfigResolver::with_env("untype-studio", source(&row[4]), source(&row[3]), source(&row[2]));
        let got = match resolver.resolve(&source(&row[1])) {
            Ok(options) => [vec!["OK".to_string()], dump(&options)].concat(),
            Err(error) => vec!["ERR".to_string(), error.exit_code().to_string(), error.description()],
        };
        let mut want = row[5..].to_vec();
        let mut got = got;
        // The list of Speech locales belongs to the Mac the test runs on.
        if want.len() == 3 && want[2].contains(LOCALES) {
            for list in [&mut want, &mut got] {
                let text = list[2].clone();
                let (head, preview) = text.split_once(LOCALES).unwrap_or_else(|| panic!("{name}: {text}"));
                assert!(preview.ends_with('…'), "{name}");
                let ids: Vec<&str> = preview.trim_end_matches('…').split(", ").collect();
                assert!(!ids.is_empty() && ids.len() <= 20 && ids.is_sorted(), "{name}: {ids:?}");
                list[2] = head.to_string();
            }
        }
        assert_eq!(got, want, "case {name}");
    }
    assert_eq!(ConfigResolver::SOURCE_LABELS.as_slice(), &rows("config_resolver.tsv", "labels")[0][..]);
}

/// On the Mac the fixtures were made on, the Speech locales are the ones
/// Swift listed. Elsewhere the list is the other Mac's own; then only its
/// shape is checked.
#[test]
fn apple_speech_locales_look_like_swifts() {
    let row = &rows("config_resolver.tsv", "locales")[0];
    let locales = apple_speech_supported_locales();
    let mut sorted: Vec<&String> = locales.iter().collect();
    sorted.sort();
    let preview = sorted.iter().take(20).map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
    if locales.len().to_string() == row[0] {
        assert_eq!(preview, row[1]);
    }
    assert!(locales.contains("en-US"), "{preview}");
    assert!(!locales.contains("en_US"));
}

// MARK: - Files

struct Scenario {
    golden: HashMap<String, Vec<String>>,
    tmp: tempfile::TempDir,
}

impl Scenario {
    fn check(&self, name: &str, got: Vec<String>) {
        let got: Vec<String> = got.iter().map(|g| place(g, Some(self.tmp.path()))).collect();
        assert_eq!(&got, &self.golden[name], "scenario {name}");
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.tmp.path().join(relative)
    }
}

fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn mode(path: &Path) -> String {
    format!("{:o}", std::fs::metadata(path).unwrap().permissions().mode() & 0o7777)
}

fn content(path: &Path) -> String {
    foundation::string_with_contents_of_file(path).unwrap_or("<unreadable>".into())
}

fn pairs_or_error(path: &Path) -> Vec<String> {
    match DotEnvParser::parse_file(path) {
        Ok(map) => [vec!["OK".to_string()], sorted_pairs(&map)].concat(),
        Err(error) => vec!["ERR".to_string(), error.description()],
    }
}

fn ensure(root: &Path) -> Vec<String> {
    match ToolAgentsBootstrap::ensure_in("t", root) {
        Ok(dir) => vec![
            "OK".to_string(),
            foundation::path_string(&dir),
            mode(&dir),
            mode(&dir.join(".env")),
            mode(dir.parent().unwrap()),
            content(&dir.join(".env")),
        ],
        Err(error) => vec!["ERR".to_string(), error.description()],
    }
}

/// The same steps as `goldenFiles` in the Swift driver, in the same order.
#[test]
fn file_operations_match_swift() {
    let golden: HashMap<String, Vec<String>> = {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/files.tsv");
        std::fs::read_to_string(path)
            .unwrap()
            .split('\n')
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                let fields: Vec<String> = l.split('\t').map(|field| reworded(&unescape(field))).collect();
                (fields[0].clone(), fields[1..].to_vec())
            })
            .collect()
    };
    let s = Scenario { golden, tmp: tempfile::Builder::new().prefix("coreref-").tempdir().unwrap() };

    s.check("parse-missing", pairs_or_error(&s.path("nope/.env")));
    let bad = s.path("bad.env");
    std::fs::write(&bad, [0x41, 0x3D, 0xFF, 0xFE]).unwrap();
    s.check("parse-not-utf8", pairs_or_error(&bad));
    let adir = s.path("adir.env");
    std::fs::create_dir_all(&adir).unwrap();
    s.check("parse-directory", pairs_or_error(&adir));
    let bom = s.path("bom.env");
    std::fs::write(&bom, b"\xEF\xBB\xBFA=1\nB=2").unwrap();
    s.check("parse-bom", pairs_or_error(&bom));
    let noperm = s.path("noperm.env");
    std::fs::write(&noperm, "A=1").unwrap();
    chmod(&noperm, 0);
    s.check("parse-no-permission", pairs_or_error(&noperm));
    let badline = s.path("badline.env");
    std::fs::write(&badline, "A=1\nB\n").unwrap();
    s.check("parse-bad-line", pairs_or_error(&badline));
    s.check(
        "store-parse-bad-line",
        vec![
            if EnvFileStore::parse(&badline).is_err() { "ERR" } else { "OK" }.to_string(),
            match SharedSettings::read_all_from(&badline) {
                Ok(_) => "OK".to_string(),
                Err(error) => error.description(),
            },
        ],
    );

    let rootfile = s.path("rootfile");
    std::fs::write(&rootfile, "").unwrap();
    s.check("ensure-under-a-file", ensure(&rootfile));
    let r2 = s.path("r2");
    std::fs::create_dir_all(r2.join(".tool-agents")).unwrap();
    std::fs::write(r2.join(".tool-agents/t"), "").unwrap();
    s.check("ensure-tool-folder-is-a-file", ensure(&r2));
    let r3 = s.path("r3");
    std::fs::create_dir_all(&r3).unwrap();
    chmod(&r3, 0o500);
    s.check("ensure-read-only-root", ensure(&r3));
    chmod(&r3, 0o700);
    let r4 = s.path("r4");
    let d4 = ToolAgentsBootstrap::ensure_in("t", &r4).unwrap();
    std::fs::remove_file(d4.join(".env")).unwrap();
    chmod(&d4, 0o500);
    s.check("ensure-seed-cannot-be-created", ensure(&r4));
    chmod(&d4, 0o700);
    let r5 = s.path("r5");
    s.check("ensure-fresh", ensure(&r5));
    std::fs::write(r5.join(".tool-agents/t/.env"), "A=1\n").unwrap();
    chmod(&r5.join(".tool-agents/t/.env"), 0o644);
    chmod(&r5.join(".tool-agents/t"), 0o755);
    s.check("ensure-again-repairs-modes", ensure(&r5));

    let other = s.path("other.env");
    SharedSettings::write_to("K", "v # x", &other).unwrap();
    s.check("write-new-file", vec![mode(&other), content(&other)]);
    chmod(&other, 0o600);
    SharedSettings::write_to("K2", "v", &other).unwrap();
    s.check("write-keeps-mode-600", vec![mode(&other), content(&other)]);
    SharedSettings::write_to("K", "", &other).unwrap();
    s.check("write-empty-removes", vec![mode(&other), content(&other)]);
    SharedSettings::write_to("K3", " lead", &other).unwrap();
    SharedSettings::write_to("K4", "it\"s", &other).unwrap();
    SharedSettings::write_to("K5", "\"q", &other).unwrap();
    s.check(
        "write-quoting",
        [vec![content(&other)], sorted_pairs(&SharedSettings::read_all_from(&other).unwrap())].concat(),
    );
    let error = SharedSettings::write_to("K", "a\"b' #", &other).unwrap_err();
    s.check("write-unquotable", vec![error.to_string(), content(&other)]);
    let error = SharedSettings::write_to("K", "v", &s.path("nodir/x.env")).unwrap_err();
    s.check("write-missing-folder", vec![error.to_string()]);
    std::fs::write(&bad, [0x41, 0x3D, 0xFF, 0x0A]).unwrap();
    SharedSettings::write_to("K", "v", &bad).unwrap();
    s.check("write-over-not-utf8", vec![content(&bad)]);

    let adopt = s.path("adopt.env");
    std::fs::write(&adopt, "A=1\nB=\nC=\"\"\n").unwrap();
    let values: HashMap<String, String> =
        [("A", "x"), ("B", "b"), ("C", "c # c"), ("D", ""), ("E", "e"), ("0", "zero")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
    let written = SharedSettings::adopt(&values, &adopt).unwrap();
    s.check("adopt", vec![written.join(","), content(&adopt)]);
    let z: HashMap<String, String> = [("Z".to_string(), "z".to_string())].into();
    s.check("adopt-bad-file", vec![SharedSettings::adopt(&z, &badline).unwrap_err().to_string()]);

    let old_dir = s.path("legacy");
    std::fs::create_dir_all(&old_dir).unwrap();
    let (old, into) = (old_dir.join(".env"), s.path("into.env"));
    let done = old_dir.join(".env.merged-into-ntakker");
    s.check(
        "migrate-no-old-file",
        vec![SharedSettings::migrate_legacy_cli_file_from(&old, &into).unwrap().join(","), into.exists().to_string()],
    );
    std::fs::write(&old, "# nothing\n").unwrap();
    s.check(
        "migrate-empty-old-file",
        vec![
            SharedSettings::migrate_legacy_cli_file_from(&old, &into).unwrap().join(","),
            old.exists().to_string(),
            into.exists().to_string(),
        ],
    );
    std::fs::write(&old, "B=2\nA=1\n").unwrap();
    std::fs::write(&into, "A=mine\n").unwrap();
    std::fs::write(&done, "stale").unwrap();
    s.check(
        "migrate",
        vec![
            SharedSettings::migrate_legacy_cli_file_from(&old, &into).unwrap().join(","),
            content(&into),
            old.exists().to_string(),
            content(&done),
        ],
    );
    std::fs::write(&old, "B=2\nA\n").unwrap();
    let error = SharedSettings::migrate_legacy_cli_file_from(&old, &into).unwrap_err();
    s.check("migrate-bad-old-file", vec![error.to_string(), old.exists().to_string()]);

    let error = JSONLTranscriptWriter::new(&s.path("nodir/x.jsonl")).err().unwrap();
    s.check("writer-missing-folder", vec![error.to_string()]);
    let error = JSONLTranscriptWriter::new(&adir).err().unwrap();
    s.check("writer-on-a-directory", vec![error.to_string()]);
    let ro = s.path("ro.jsonl");
    std::fs::write(&ro, "keep\n").unwrap();
    chmod(&ro, 0o400);
    let error = JSONLTranscriptWriter::new(&ro).err().unwrap();
    s.check("writer-read-only-file", vec![error.to_string(), content(&ro)]);

    s.check(
        "paths",
        vec![
            foundation::path_string(&SharedSettings::file_url()),
            foundation::path_string(&RecordingOptions::default_pid_file()),
            foundation::path_string(&RecordingOptions::default_log_file()),
            foundation::path_string(&ToolAgentsBootstrap::user_env_path("x y")),
            foundation::path_string(&ToolAgentsBootstrap::local_env_path()),
            SharedSettings::TOOL_NAME.to_string(),
            SharedSettings::LEGACY_CLI_TOOL_NAME.to_string(),
            foundation::double_description(RecordingOptions::DEFAULT_STOP_TIMEOUT),
        ],
    );
    chmod(&noperm, 0o600);
}
