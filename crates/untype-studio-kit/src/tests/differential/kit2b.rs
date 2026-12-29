//! `swiftref kit2b-prompts`, `kit2b-notes`, `kit2b-chunking` and
//! `kit2b-make-provider`: the texts `StudioAsk` sends, the files
//! `StudioNotes` leaves, where `Retranscriber` cuts audio and what whole
//! runs write, and `Retranscriber.makeProvider`.
//!
//! Sample buffers are described in the cases (`Kit2b.samples` of swiftref);
//! both sides build the same Float32 values, and every result carries the
//! buffer's checksum (and every written WAV its SHA-256), so the inputs are
//! checked to be the same before the outputs are compared.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use apple_av::format::{
    AUDIO_FORMAT_LINEAR_PCM, AV_FORMAT_ID_KEY, AV_LINEAR_PCM_BIT_DEPTH_KEY, AV_LINEAR_PCM_IS_BIG_ENDIAN_KEY,
    AV_LINEAR_PCM_IS_FLOAT_KEY, AV_NUMBER_OF_CHANNELS_KEY, AV_SAMPLE_RATE_KEY, AudioSettings, CommonFormat, SettingValue,
};
use apple_av::{AudioFile, PcmBuffer};
use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, AnyError, FoundationError};
use ntakker_core::{
    CancelFlag, ChunkPolicy, ConfigResolver, DotEnvParser, JSONLTranscriptReader, NtakkerError, RawRepresentable,
    SourceTag, StreamingTranscriptionSession, TranscriptSanitizer, TranscriptSegment, TranscriptionMode,
    TranscriptionOptions, TranscriptionProvider,
};
use serde_json::{Value, json};

use super::kit2a_dsp::sha256_hex;
use super::{Diff, arr, bits, bits32, date_bits, date_from_bits, fixtures, from_bits, opt_str, s, strings};
use crate::ask::minutes_scope::MinutesScope;
use crate::ask::studio_ask::{AskExchange, StudioAsk, StudioNotes};
use crate::audio::echo_cleaner::CancellationError;
use crate::foundation_ext as fx;
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::retranscribe::retranscriber::{RetranscribeError, RetranscribeProgress, Retranscriber};
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::{StudioMetadata, StudioMetadataError};
use crate::transcript::transcript_document::TranscriptEntry;

// The C library's function, which Swift's `sinf` is.
unsafe extern "C" {
    safe fn sinf(x: f32) -> f32;
}

// MARK: - The Swift results

/// The Swift results: the committed `<golden>.json`, or, with
/// `SWIFTREF_BIN`, what the command `prepare` completes writes now.
/// `prepare` gets the command (on the executable), a new scratch folder,
/// the cases file and the file to write.
fn swift(cases: &str, golden: &str, prepare: impl FnOnce(&mut Command, &Path, &Path, &Path)) -> Value {
    let path = match std::env::var_os("SWIFTREF_BIN") {
        None => fixtures().join(format!("{golden}.json")),
        Some(bin) => {
            // By its real path (`/var` is a link), so that both sides name the files alike.
            let dir = std::fs::canonicalize(StudioFixtures::temp_dir(&format!("swiftref-{golden}"))).expect("temporary folder");
            let out = dir.join("out.json");
            let mut run = Command::new(bin);
            prepare(&mut run, &dir, &fixtures().join(format!("{cases}.cases.json")), &out);
            let done = run.output().expect("swiftref runs");
            assert!(done.status.success(), "swiftref for {golden}: {}", String::from_utf8_lossy(&done.stderr));
            out
        }
    };
    let text = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_slice(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn prompts_reference(cases: &str, golden: &str, locale: &str, zone: &str) -> Value {
    swift(cases, golden, |run, _, cases, out| {
        run.arg("kit2b-prompts").arg("--locale").arg(locale).arg(cases).arg(out).arg("-AppleLocale").arg(locale).env("TZ", zone);
    })
}

fn chunking_reference(cases: &str, golden: &str, zone: &str) -> Value {
    swift(cases, golden, |run, dir, cases, out| {
        run.arg("kit2b-chunking").arg("--dir").arg(dir.join("work")).arg(cases).arg(out).env("TZ", zone);
    })
}

/// `kit2b-prompts.json` (`en_US`, `Europe/Athens`), read or produced once.
fn prompts() -> &'static Value {
    static ONCE: OnceLock<Value> = OnceLock::new();
    ONCE.get_or_init(|| prompts_reference("kit2b-prompts", "kit2b-prompts", "en_US", "Europe/Athens"))
}

/// `kit2b-chunking.json` (`Europe/Athens`), read or produced once.
fn chunking() -> &'static Value {
    static ONCE: OnceLock<Value> = OnceLock::new();
    ONCE.get_or_init(|| chunking_reference("kit2b-chunking", "kit2b-chunking", "Europe/Athens"))
}

// MARK: - Helpers

fn int(v: &Value) -> usize {
    v.as_u64().unwrap_or_else(|| panic!("expected a whole number: {v}")) as usize
}

fn opt_string(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn zone(v: &Value) -> fx::TimeZone {
    fx::TimeZone::new(s(&v["time_zone"])).expect("the time zone of the Swift run")
}

fn source(v: &Value) -> SourceTag {
    SourceTag::from_raw_value(s(v)).expect("a source")
}

/// `Kit2b.samples` of swiftref.
fn samples(v: &Value) -> Vec<f32> {
    let frames = int(&v["frames"]);
    let mut out = vec![0.0_f32; frames];
    for p in arr(&v["parts"]) {
        let (from, to) = (int(&p["from"]), int(&p["to"]));
        let amp = p["amp"].as_f64().expect("amp") as f32;
        match s(&p["kind"]) {
            "zero" => out[from..to].fill(0.0),
            "const" => out[from..to].fill(amp),
            "noise" => {
                let mut state = p["seed"].as_f64().expect("seed") as u64;
                for value in &mut out[from..to] {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    *value = ((state >> 40) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * amp;
                }
            }
            "tone" => {
                for (i, value) in out.iter_mut().enumerate().take(to).skip(from) {
                    *value = sinf(i as f32 * 0.05) * amp;
                }
            }
            other => panic!("unknown kind of part: {other}"),
        }
    }
    out
}

/// `Kit2b.checksum` of swiftref: FNV-1a (64 bit) over the samples' bits.
fn checksum(samples: &[f32]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for sample in samples {
        for byte in sample.to_bits().to_le_bytes() {
            h ^= u64::from(byte);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{h:x}")
}

/// `Kit2b.writeTrack` of swiftref. Returns the file and its SHA-256.
fn write_track(v: &Value, folder: &Path) -> (PathBuf, String) {
    let url = folder.join(s(&v["file"]));
    let channels: Vec<Vec<f32>> = arr(&v["channels"]).iter().map(samples).collect();
    let float32 = s(&v["format"]) == "float32";
    let settings = AudioSettings::from_pairs(&[
        (AV_FORMAT_ID_KEY, SettingValue::Int(AUDIO_FORMAT_LINEAR_PCM)),
        (AV_SAMPLE_RATE_KEY, SettingValue::Float(v["rate"].as_f64().expect("rate"))),
        (AV_NUMBER_OF_CHANNELS_KEY, SettingValue::Int(channels.len() as i64)),
        (AV_LINEAR_PCM_BIT_DEPTH_KEY, SettingValue::Int(if float32 { 32 } else { 16 })),
        (AV_LINEAR_PCM_IS_FLOAT_KEY, SettingValue::Bool(float32)),
        (AV_LINEAR_PCM_IS_BIG_ENDIAN_KEY, SettingValue::Bool(false)),
    ]);
    {
        let mut file = AudioFile::for_writing(&url, &settings, CommonFormat::Float32, false).expect("file for writing");
        let total = channels[0].len();
        let mut buf = PcmBuffer::new(&file.processing_format(), total as u32).expect("buffer");
        buf.set_frame_length(total as u32);
        // A buffer without frames has no channel data to fill.
        if total > 0 {
            for (c, samples) in channels.iter().enumerate() {
                buf.float_channel_mut(c).expect("float channel")[..total].copy_from_slice(samples);
            }
        }
        file.write(&buf).expect("samples written");
    }
    let hash = sha256_hex(&std::fs::read(&url).expect("the file just written"));
    (url, hash)
}

/// `Kit2b.policy` of swiftref: `"drainAll"` or `[target, max]`.
fn policy(v: &Value) -> ChunkPolicy {
    match v {
        Value::String(text) if text == "drainAll" => ChunkPolicy::DrainAll,
        Value::Array(pair) if pair.len() == 2 => ChunkPolicy::SilenceCut {
            target_seconds: pair[0].as_f64().expect("target"),
            max_seconds: pair[1].as_f64().expect("max"),
        },
        other => panic!("not a policy: {other}"),
    }
}

/// `policyText` of swiftref.
fn policy_text(policy: ChunkPolicy) -> String {
    match policy {
        ChunkPolicy::DrainAll => "drainAll".to_string(),
        ChunkPolicy::SilenceCut { target_seconds, max_seconds } => {
            format!("silenceCut:{}:{}", nf::double_description(target_seconds), nf::double_description(max_seconds))
        }
    }
}

/// The Swift case of a `NtakkerError` (`Mirror`'s label of it).
fn ntakker_case(error: &NtakkerError) -> String {
    let debug = format!("{error:?}");
    let name: String = debug.chars().take_while(|c| c.is_alphanumeric()).collect();
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => name,
    }
}

/// What can be told of a Rust error in the terms of `Kit2b.errorObject`:
/// the Swift type it stands for, the text the app shows, and its case.
fn error_object(error: &AnyError, replace: &[(&str, &str)]) -> Value {
    let mut shown = error.to_string();
    for (from, to) in replace {
        shown = shown.replace(from, to);
    }
    let (kind, case) = if let Some(e) = error.downcast_ref::<NtakkerError>() {
        ("NtakkerCore.NtakkerError", Value::String(ntakker_case(e)))
    } else if let Some(e) = error.downcast_ref::<RetranscribeError>() {
        let code = match e {
            RetranscribeError::NotBatchCapable(_) => 0,
            RetranscribeError::Decode(..) => 1,
        };
        ("UntypeStudioKit.RetranscribeError", json!(code))
    } else if error.downcast_ref::<CancellationError>().is_some() {
        ("Swift.CancellationError", Value::Null)
    } else if matches!(error.downcast_ref::<StudioMetadataError>(), Some(StudioMetadataError::Decoding(_))) {
        ("Swift.DecodingError", Value::Null)
    } else if error.downcast_ref::<ScriptedFailure>().is_some() {
        ("ScriptedProvider.Failure", Value::Null)
    } else if let Some(e) = error.downcast_ref::<FoundationError>() {
        (if e.domain == "NSCocoaErrorDomain" { "NSCocoaErrorDomain" } else { "other" }, json!(e.code))
    } else {
        ("other", Value::Null)
    };
    json!({"type": kind, "case": case, "shown": shown})
}

/// The same of a Swift error object.
fn swift_error_object(v: &Value) -> Value {
    if v.is_null() {
        return Value::Null;
    }
    let kind = s(&v["type"]);
    let (kind, case) = match kind {
        "NtakkerCore.NtakkerError" => (kind, v["case"].clone()),
        "UntypeStudioKit.RetranscribeError" => (kind, v["code"].clone()),
        "Swift.CancellationError" | "Swift.DecodingError" => (kind, Value::Null),
        other if other.ends_with("ScriptedProvider.Failure") => ("ScriptedProvider.Failure", Value::Null),
        _ if s(&v["domain"]) == "NSCocoaErrorDomain" => ("NSCocoaErrorDomain", v["code"].clone()),
        _ => ("other", Value::Null),
    };
    json!({"type": kind, "case": case, "shown": v["shown"]})
}

fn rust_error(result: Result<(), AnyError>, replace: &[(&str, &str)]) -> Value {
    result.err().map(|e| error_object(&e, replace)).unwrap_or(Value::Null)
}

// MARK: - kit2b-prompts

fn entries(v: &Value) -> Vec<TranscriptEntry> {
    let t0 = super::super::t0();
    arr(v)
        .iter()
        .map(|e| {
            let mut segment = TranscriptSegment::new(t0, s(&e["text"]), source(&e["source"]));
            segment.speaker = opt_string(&e["speaker"]);
            TranscriptEntry::new(segment, from_bits(&e["start"]), from_bits(&e["end"]), "/tmp/t.transcript.jsonl")
        })
        .collect()
}

fn transcript_texts(reference: &Value) -> HashMap<String, String> {
    arr(&reference["transcripts"])
        .iter()
        .map(|c| {
            let names: BTreeMap<String, String> = c["speaker_names"]
                .as_object()
                .expect("speaker names")
                .iter()
                .map(|(k, v)| (k.clone(), s(v).to_string()))
                .collect();
            let metadata = StudioMetadata { speaker_names: names, ..StudioMetadata::default() };
            let text = StudioAsk::transcript_text(&entries(&c["entries"]), &metadata, from_bits(&c["duration"]));
            (s(&c["name"]).to_string(), text)
        })
        .collect()
}

fn history(reference: &Value) -> Vec<AskExchange> {
    let t0 = super::super::t0();
    arr(&reference["history"]).iter().map(|c| AskExchange::new(s(&c["question"]), s(&c["answer"]), t0)).collect()
}

/// The Swift header with the date its formatter gives when the locale and
/// the zone are set by their identifiers (`explicit_date`): the same text
/// as `out` unless the user's own date settings changed the Swift run.
fn explicit_header(c: &Value) -> String {
    let out = s(&c["out"]);
    let from = out.find("\nRecorded: ").expect("the header's date line") + "\nRecorded: ".len();
    let to = out.rfind("\nLength: ").expect("the header's length line");
    format!("{}{}{}", &out[..from], s(&c["explicit_date"]), &out[to..])
}

fn compare_headers(reference: &Value, diff: &mut Diff) {
    let locale = s(&reference["locale"]);
    let zone = zone(reference);
    for c in arr(&reference["headers"]) {
        let header =
            StudioAsk::header_in(s(&c["name"]), date_from_bits(&c["at"]), from_bits(&c["duration"]), locale, &zone);
        diff.eq(|| format!("header {locale} {} {}", zone.identifier(), c["name"]), header, explicit_header(c));
    }
}

#[test]
fn kit2b_prompts() {
    let reference = prompts();
    let mut diff = Diff::default();

    let k = &reference["constants"];
    diff.eq(|| "merge gap".into(), bits(StudioAsk::MERGE_GAP_SECONDS), s(&k["merge_gap_seconds"]).to_string());
    diff.eq(|| "history limit".into(), StudioAsk::HISTORY_LIMIT, int(&k["history_limit"]));
    diff.eq(|| "qa system prompt".into(), StudioAsk::QA_SYSTEM_PROMPT, s(&k["qa_system_prompt"]));
    diff.eq(|| "minutes system prompt".into(), StudioAsk::MINUTES_SYSTEM_PROMPT, s(&k["minutes_system_prompt"]));

    for c in arr(&reference["timecodes"]) {
        let seconds = from_bits(&c["in"]);
        diff.eq(|| format!("timecode {seconds} long"), StudioAsk::timecode(seconds, true), s(&c["long"]).to_string());
        diff.eq(|| format!("timecode {seconds} short"), StudioAsk::timecode(seconds, false), s(&c["short"]).to_string());
    }
    for c in arr(&reference["instructions"]) {
        diff.eq(
            || format!("instruction {}", c["language"]),
            StudioAsk::minutes_instruction(c["language"].as_str()),
            s(&c["out"]).to_string(),
        );
    }

    let texts = transcript_texts(reference);
    for c in arr(&reference["transcripts"]) {
        let name = s(&c["name"]);
        diff.eq(|| format!("transcript {name}"), texts[name].clone(), s(&c["out"]).to_string());
    }
    compare_headers(reference, &mut diff);

    let locale = s(&reference["locale"]);
    let zone = zone(reference);
    let history = history(reference);
    for c in arr(&reference["asks"]) {
        let (name, at, duration) = (s(&c["recording_name"]), date_from_bits(&c["at"]), from_bits(&c["duration"]));
        let header = StudioAsk::header_in(name, at, duration, locale, &zone);
        let user = StudioAsk::ask_user_text(&header, s(&c["question"]), &texts[s(&c["transcript"])], &history[..int(&c["history"])]);
        diff.eq(|| format!("ask {name} history {}: user", c["history"]), user, s(&c["user"]).to_string());
        diff.eq(|| format!("ask {name}: system"), StudioAsk::QA_SYSTEM_PROMPT, s(&c["system"]));
    }
    for c in arr(&reference["minutes"]) {
        let (name, at, duration) = (s(&c["recording_name"]), date_from_bits(&c["at"]), from_bits(&c["duration"]));
        let scope = MinutesScope::from_raw_value(s(&c["scope"])).expect("a scope");
        let header = StudioAsk::header_in(name, at, duration, locale, &zone);
        let user = StudioAsk::minutes_user_text_with(&header, &texts[s(&c["transcript"])], c["language"].as_str(), scope);
        let what = format!("minutes {name} {} {}", c["language"], c["scope"]);
        diff.eq(|| format!("{what}: minutesUserText"), user.clone(), s(&c["user_text"]).to_string());
        diff.eq(|| format!("{what}: user"), user, s(&c["user"]).to_string());
        diff.eq(|| format!("{what}: system"), StudioAsk::MINUTES_SYSTEM_PROMPT, s(&c["system"]));
    }

    // Without a configured provider (StudioAskTests.missingConfig).
    let missing = StudioAsk::ask("q", "", "r", super::super::t0(), 1.0, &[], &HashMap::new(), &CancelFlag::new())
        .err()
        .expect("asking without a provider fails");
    let m = &reference["missing_config"];
    diff.eq(|| "missing config: case".into(), ntakker_case(&missing), s(&m["case"]).to_string());
    diff.eq(|| "missing config: description".into(), missing.to_string(), s(&m["description"]).to_string());
    diff.finish(240);
}

/// Answers every request with an empty 200 and hands out what was sent:
/// the request line and the body (`Kit2bCaptureProtocol` of swiftref).
fn capture_server() -> (u16, Receiver<(String, Vec<u8>)>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let port = listener.local_addr().expect("the port").port();
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut data: Vec<u8> = Vec::new();
            let mut buffer = [0u8; 65_536];
            let head_end = loop {
                if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    break at + 4;
                }
                match stream.read(&mut buffer) {
                    Ok(n) if n > 0 => data.extend_from_slice(&buffer[..n]),
                    _ => break data.len(),
                }
            };
            let head = String::from_utf8_lossy(&data[..head_end]).to_string();
            let length = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<usize>().ok())?
                })
                .expect("a request with a Content-Length");
            while data.len() < head_end + length {
                match stream.read(&mut buffer) {
                    Ok(n) if n > 0 => data.extend_from_slice(&buffer[..n]),
                    _ => break,
                }
            }
            let line = head.lines().next().unwrap_or_default().to_string();
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            if sender.send((line, data[head_end..].to_vec())).is_err() {
                break;
            }
        }
    });
    (port, receiver)
}

/// `StudioAsk::ask` and `::minutes` as the app calls them, with the
/// request caught on a local port: the `system` and `user` messages that
/// are sent are the Swift ones. The header's date is written in this
/// process's locale and zone, so the user text is compared after its
/// header (which `kit2b_prompts` and `kit2b_headers` compare).
#[test]
fn kit2b_prompts_sent() {
    let reference = prompts();
    let mut diff = Diff::default();
    let (port, requests) = capture_server();
    let mut env: HashMap<String, String> =
        reference["env"].as_object().expect("env").iter().map(|(k, v)| (k.clone(), s(v).to_string())).collect();
    env.insert("OLLAMA_HOST".to_string(), format!("http://127.0.0.1:{port}"));
    let texts = transcript_texts(reference);
    let history = history(reference);

    let sent = |tokens: ntakker_asking::AskTokenStream| -> (String, String, String) {
        let received: Vec<String> = tokens.map(|t| t.expect("an empty answer, no error")).collect();
        assert!(received.is_empty(), "{received:?}");
        let (line, body) = requests.recv_timeout(Duration::from_secs(10)).expect("a request was sent");
        let body: Value = serde_json::from_slice(&body).expect("a JSON body");
        let messages = arr(&body["messages"]);
        assert_eq!(messages.len(), 2);
        assert_eq!((s(&messages[0]["role"]), s(&messages[1]["role"])), ("system", "user"));
        (line, s(&messages[0]["content"]).to_string(), s(&messages[1]["content"]).to_string())
    };
    // The Swift user text with the header of this process in place of the Swift run's.
    let expected = |swift_user: &str, name: &str, at: Timestamp, duration: f64| -> String {
        let (_, rest) = swift_user.split_once("\n\n<transcript>\n").expect("a transcript in the user text");
        format!("{}\n\n<transcript>\n{rest}", StudioAsk::header(name, at, duration))
    };

    for c in arr(&reference["asks"]) {
        let (name, at, duration) = (s(&c["recording_name"]), date_from_bits(&c["at"]), from_bits(&c["duration"]));
        let stream = StudioAsk::ask(
            s(&c["question"]),
            &texts[s(&c["transcript"])],
            name,
            at,
            duration,
            &history[..int(&c["history"])],
            &env,
            &CancelFlag::new(),
        )
        .expect("the request starts");
        let what = format!("ask {name} history {}", c["history"]);
        diff.eq(|| format!("{what}: provider"), stream.provider.raw_value(), s(&c["provider"]));
        diff.eq(|| format!("{what}: provider name"), stream.provider.display_name(), s(&c["provider_display_name"]));
        diff.eq(|| format!("{what}: model"), stream.model.clone(), s(&c["model"]).to_string());
        let (line, system, user) = sent(stream.tokens);
        let path = s(&c["url"]).strip_prefix("http://127.0.0.1:9").expect("the address of the Swift run");
        diff.eq(|| format!("{what}: request"), line, format!("POST {path} HTTP/1.1"));
        diff.eq(|| format!("{what}: system"), system, s(&c["system"]).to_string());
        diff.eq(|| format!("{what}: user"), user, expected(s(&c["user"]), name, at, duration));
    }
    for c in arr(&reference["minutes"]) {
        let (name, at, duration) = (s(&c["recording_name"]), date_from_bits(&c["at"]), from_bits(&c["duration"]));
        let scope = MinutesScope::from_raw_value(s(&c["scope"])).expect("a scope");
        let stream = StudioAsk::minutes(
            &texts[s(&c["transcript"])],
            name,
            at,
            duration,
            c["language"].as_str(),
            scope,
            &env,
            &CancelFlag::new(),
        )
        .expect("the request starts");
        let what = format!("minutes {name} {} {}", c["language"], c["scope"]);
        diff.eq(|| format!("{what}: provider"), stream.provider.raw_value(), s(&c["provider"]));
        diff.eq(|| format!("{what}: model"), stream.model.clone(), s(&c["model"]).to_string());
        let (_, system, user) = sent(stream.tokens);
        diff.eq(|| format!("{what}: system"), system, s(&c["system"]).to_string());
        diff.eq(|| format!("{what}: user"), user, expected(s(&c["user"]), name, at, duration));
    }
    diff.finish(200);
}

/// The header's date in other locales and zones (other calendars, digits
/// and orders of the parts).
#[test]
fn kit2b_headers() {
    let mut diff = Diff::default();
    for (locale, zone) in [
        ("en_US", "Europe/Athens"),
        ("el_GR", "Europe/Athens"),
        ("en_GB", "UTC"),
        ("de_DE", "America/New_York"),
        ("ja_JP", "Asia/Tokyo"),
        ("ar_SA", "Asia/Riyadh"),
        ("en_US", "Pacific/Apia"),
    ] {
        let golden = format!("kit2b-headers.{locale}.{}", zone.replace('/', "_"));
        let reference = prompts_reference("kit2b-headers", &golden, locale, zone);
        assert_eq!(s(&reference["locale"]), locale);
        compare_headers(&reference, &mut diff);
    }
    diff.finish(7 * 14);
}

// MARK: - kit2b-notes

fn mode_of(url: &Path) -> Value {
    match std::fs::symlink_metadata(url) {
        Ok(meta) => Value::String(format!("{:o}", meta.permissions().mode() & 0o7777)),
        Err(_) => Value::Null,
    }
}

#[test]
fn kit2b_notes() {
    let reference = swift("kit2b-notes", "kit2b-notes", |run, dir, cases, out| {
        run.arg("kit2b-notes").arg("--dir").arg(dir.join("work")).arg(cases).arg(out);
    });
    let dir = std::fs::canonicalize(StudioFixtures::temp_dir("kit2b-notes")).expect("temporary folder");
    let mut diff = Diff::default();
    for c in arr(&reference) {
        let name = s(&c["name"]);
        let folder = dir.join(name);
        std::fs::create_dir_all(&folder).expect("the case's folder");
        let url = folder.join(s(&c["file"]));
        if let Some(setup) = c.get("setup") {
            if setup["directory"].as_bool() == Some(true) {
                std::fs::create_dir_all(&url).expect("a folder in the file's place");
            } else if let Some(target) = setup["link_to"].as_str() {
                // Without "text" the link's target does not exist.
                if let Some(text) = setup["text"].as_str() {
                    std::fs::write(folder.join(target), text).expect("the link's target");
                }
                std::os::unix::fs::symlink(target, &url).expect("a link");
            } else {
                std::fs::write(&url, s(&setup["text"])).expect("the file that is there");
                if let Some(mode) = setup["mode"].as_str() {
                    let bits = u32::from_str_radix(mode, 8).expect("octal mode");
                    std::fs::set_permissions(&url, std::fs::Permissions::from_mode(bits)).expect("mode set");
                }
            }
        }
        let folder_path = nf::path_string(&folder);
        for (n, step) in arr(&c["steps"]).iter().enumerate() {
            let result: Result<(), FoundationError> = match s(&step["op"]) {
                "exchange" => StudioNotes::append_exchange(
                    &AskExchange::new(s(&step["question"]), s(&step["answer"]), date_from_bits(&step["at"])),
                    s(&step["provider"]),
                    s(&step["model"]),
                    &url,
                ),
                "minutes" => StudioNotes::write_minutes(
                    s(&step["markdown"]),
                    s(&step["provider"]),
                    s(&step["model"]),
                    date_from_bits(&step["at"]),
                    &url,
                ),
                "append" => StudioNotes::append(s(&step["text"]), &url),
                other => panic!("unknown step: {other}"),
            };
            let error = match result {
                Ok(()) => Value::Null,
                Err(e) => json!({
                    "domain": e.domain, "code": e.code,
                    "localizedDescription": e.localized_description.replace(&folder_path, "<folder>"),
                }),
            };
            let swift_error = match &step["error"] {
                Value::Null => Value::Null,
                e => json!({"domain": e["domain"], "code": e["code"], "localizedDescription": e["localizedDescription"]}),
            };
            let content = match std::fs::metadata(&url) {
                Ok(meta) if !meta.is_dir() => {
                    std::fs::read(&url).map(|d| Value::String(String::from_utf8_lossy(&d).to_string())).unwrap_or(Value::Null)
                }
                _ => Value::Null,
            };
            let rust = json!({
                "error": error, "content": content, "mode": mode_of(&url),
                "is_link": std::fs::read_link(&url).is_ok(), "names": super::super::names(&folder),
            });
            let expected = json!({
                "error": swift_error, "content": step["content"], "mode": step["mode"],
                "is_link": step["is_link"], "names": step["names"],
            });
            diff.eq_json(|| format!("notes {name} step {n} ({})", step["op"]), rust, expected);
        }
    }
    diff.finish(33);
}

// MARK: - kit2b-chunking

#[test]
fn kit2b_chunking_constants() {
    let k = &chunking()["constants"];
    let mut diff = Diff::default();
    diff.eq(|| "sample rate".into(), bits(Retranscriber::SAMPLE_RATE), s(&k["sample_rate"]).to_string());
    diff.eq(|| "frame samples".into(), Retranscriber::FRAME_SAMPLES, int(&k["frame_samples"]));
    diff.eq(
        || "batch provider ids".into(),
        Retranscriber::BATCH_PROVIDER_IDS.map(str::to_string).to_vec(),
        strings(&k["batch_provider_ids"]),
    );
    diff.eq(|| "cloud chunking".into(), policy_text(Retranscriber::CLOUD_CHUNKING), s(&k["cloud_chunking"]).to_string());
    diff.eq(
        || "silence threshold".into(),
        bits32(TranscriptSanitizer::SILENCE_THRESHOLD),
        s(&k["silence_threshold"]).to_string(),
    );
    diff.finish(5);
}

#[test]
fn kit2b_cut_points() {
    let mut diff = Diff::default();
    for c in arr(&chunking()["cuts"]) {
        let name = s(&c["name"]);
        let x = samples(&c["samples"]);
        let (target_n, max_n) = (int(&c["target_n"]), int(&c["max_n"]));
        let opt = |v: Option<usize>| v.map(|n| json!(n)).unwrap_or(Value::Null);
        let mut levels: Vec<String> = Vec::new();
        let mut i = target_n;
        while i + Retranscriber::FRAME_SAMPLES <= x.len() && levels.len() < 64 {
            levels.push(bits32(Retranscriber::rms(&x, i, Retranscriber::FRAME_SAMPLES)));
            i += Retranscriber::FRAME_SAMPLES;
        }
        let rust = json!({
            "count": x.len(), "sum": checksum(&x),
            "cut": Retranscriber::cut_point(&x, target_n, max_n),
            "quiet_to_count": opt(Retranscriber::quiet_cut(&x, target_n, x.len())),
            "quiet_to_upper": opt(Retranscriber::quiet_cut(&x, target_n, x.len().min(max_n))),
            "rms": levels,
        });
        let expected = json!({
            "count": c["count"], "sum": c["sum"], "cut": c["cut"], "quiet_to_count": c["quiet_to_count"],
            "quiet_to_upper": c["quiet_to_upper"], "rms": c["rms"],
        });
        diff.eq_json(|| format!("cut {name}"), rust, expected);
    }
    diff.finish(28);
}

#[test]
fn kit2b_chunks_of_files() {
    let dir = std::fs::canonicalize(StudioFixtures::temp_dir("kit2b-files")).expect("temporary folder");
    let mut diff = Diff::default();
    for c in arr(&chunking()["files"]) {
        let name = s(&c["name"]);
        let folder = dir.join(format!("files-{name}"));
        std::fs::create_dir_all(&folder).expect("the case's folder");
        // Compressed audio does not decode to the same bits twice (not
        // even in two Swift runs): its chunks are compared by where they
        // start and how long they are, and their peaks with a tolerance.
        let mut compressed = false;
        let url = if let Some(fixture) = c["fixture"].as_str() {
            compressed = true;
            fixtures().join(fixture)
        } else if let Some(missing) = c["missing"].as_str() {
            folder.join(missing)
        } else if let Some(text) = c["not_audio"].as_str() {
            let url = folder.join("broken.wav");
            std::fs::write(&url, text).expect("a file that is not audio");
            url
        } else {
            let (url, hash) = write_track(&c["track"], &folder);
            diff.eq(|| format!("file {name}: the WAV written"), hash, s(&c["sha256"]).to_string());
            url
        };
        let mut chunks: Vec<Value> = Vec::new();
        let mut peaks: Vec<f32> = Vec::new();
        let result = Retranscriber::for_each_chunk(&url, policy(&c["policy"]), &mut |x, start, fraction| {
            peaks.push(TranscriptSanitizer::peak(x));
            chunks.push(if compressed {
                json!({"start": bits(start), "count": x.len(), "fraction": bits(fraction)})
            } else {
                json!({
                    "start": bits(start), "count": x.len(), "sum": checksum(x), "fraction": bits(fraction),
                    "peak": bits32(TranscriptSanitizer::peak(x)),
                })
            });
            Ok(())
        });
        let expected_chunks: Vec<Value> = arr(&c["chunks"])
            .iter()
            .map(|k| {
                if compressed {
                    json!({"start": k["start"], "count": k["count"], "fraction": k["fraction"]})
                } else {
                    k.clone()
                }
            })
            .collect();
        diff.eq_json(|| format!("file {name}: chunks"), Value::Array(chunks), Value::Array(expected_chunks));
        if compressed {
            for (n, (peak, k)) in peaks.iter().zip(arr(&c["chunks"])).enumerate() {
                let swift_peak = f32::from_bits(u32::from_str_radix(s(&k["peak"]), 16).expect("bits"));
                diff.eq(|| format!("file {name}: peak of chunk {n} ({peak} / {swift_peak})"), (peak - swift_peak).abs() < 0.01, true);
            }
        }
        diff.eq_json(|| format!("file {name}: error"), rust_error(result, &[]), swift_error_object(&c["error"]));
    }
    diff.finish(22 * 2);
}

#[derive(Debug)]
struct ScriptedFailure;

impl std::fmt::Display for ScriptedFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "scripted failure")
    }
}

impl std::error::Error for ScriptedFailure {}

/// `ScriptedProvider` of swiftref: answers call `n` with
/// `script[n % count]`, notes what it was given, and at a chosen call
/// fails or cancels the task it runs in.
struct ScriptedProvider {
    id: String,
    script: Vec<String>,
    policy: ChunkPolicy,
    cancel_at: Option<usize>,
    fail_at: Option<usize>,
    prepare_fails: bool,
    cancel: CancelFlag,
    calls: Mutex<Vec<Value>>,
    prepared: AtomicUsize,
}

impl TranscriptionProvider for ScriptedProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Scripted"
    }

    fn supported_modes(&self) -> std::collections::HashSet<TranscriptionMode> {
        std::collections::HashSet::from([TranscriptionMode::Batch])
    }

    fn prepare(&self) -> Result<(), AnyError> {
        self.prepared.fetch_add(1, Ordering::SeqCst);
        if self.prepare_fails { Err(Box::new(ScriptedFailure)) } else { Ok(()) }
    }

    fn chunk_policy(&self) -> ChunkPolicy {
        self.policy
    }

    fn transcribe(&self, samples: &[f32], source: SourceTag, options: &TranscriptionOptions) -> Result<String, AnyError> {
        let n = {
            let mut calls = self.calls.lock().expect("the calls");
            calls.push(json!({
                "count": samples.len(), "sum": checksum(samples), "source": source.raw_value(),
                "provider_id": options.provider_id,
            }));
            calls.len() - 1
        };
        if Some(n) == self.fail_at {
            return Err(Box::new(ScriptedFailure));
        }
        // The task is cancelled while the provider works: the answer still
        // comes back, and the run stops before the next chunk.
        if Some(n) == self.cancel_at {
            self.cancel.cancel();
        }
        Ok(if self.script.is_empty() { String::new() } else { self.script[n % self.script.len()].clone() })
    }

    fn open_streaming_session(
        &self,
        _source: SourceTag,
        _options: &TranscriptionOptions,
    ) -> Result<Box<dyn StreamingTranscriptionSession>, AnyError> {
        Err(Box::new(NtakkerError::TranscriptionConfigConflict { reason: "scripted provider does not stream".to_string() }))
    }
}

fn opt_bits32(v: Option<f32>) -> Value {
    v.map(|v| Value::String(bits32(v))).unwrap_or(Value::Null)
}

/// The runs of one result file, in a new folder; `what` names the file in failures.
fn compare_runs(reference: &Value, what: &str, diff: &mut Diff) {
    let dir = std::fs::canonicalize(StudioFixtures::temp_dir("kit2b-runs")).expect("temporary folder");
    let zone = zone(reference);
    for c in arr(&reference["runs"]) {
        let name = s(&c["name"]);
        let folder = dir.join(format!("run-{name}"));
        std::fs::create_dir_all(&folder).expect("the case's folder");
        let mut hashes = serde_json::Map::new();
        for track in arr(&c["tracks"]) {
            let (url, hash) = write_track(track, &folder);
            hashes.insert(fx::last_path_component(&url), Value::String(hash));
        }
        for (file, text) in c["texts"].as_object().expect("texts") {
            std::fs::write(folder.join(file), s(text)).expect("a file of the recording");
        }
        let stem = s(&c["stem"]);
        let recording = RecordingLibraryScanner::scan(&folder)
            .into_iter()
            .find(|r| r.stem == stem)
            .unwrap_or_else(|| panic!("{name}: the scan finds no recording '{stem}'"));

        let p = &c["provider"];
        let cancel = CancelFlag::new();
        let provider = ScriptedProvider {
            id: s(&p["id"]).to_string(),
            script: strings(&p["script"]),
            policy: policy(&p["policy"]),
            cancel_at: p["cancel_at"].as_u64().map(|n| n as usize),
            fail_at: p["fail_at"].as_u64().map(|n| n as usize),
            prepare_fails: p["prepare_fails"].as_bool().unwrap_or(false),
            cancel: cancel.clone(),
            calls: Mutex::new(Vec::new()),
            prepared: AtomicUsize::new(0),
        };
        let options = TranscriptionOptions::new(
            s(&c["options"]["provider_id"]),
            None,
            None,
            strings(&c["options"]["language_hints"]),
            None,
            None,
        );
        let mut progress: Vec<Value> = Vec::new();
        let outcome = Retranscriber::run_in(
            &recording,
            &provider,
            &options,
            date_from_bits(&c["audio_start"]),
            date_from_bits(&c["now"]),
            Some(&zone),
            &cancel,
            &mut |p: RetranscribeProgress| {
                progress.push(json!({"fraction": bits(p.fraction), "segments": p.segments_so_far, "last": opt_str(p.last_text)}));
            },
        );
        let folder_path = nf::path_string(&folder);
        let (result, error) = match outcome {
            Ok(done) => (
                json!({
                    "files": done.files.iter().map(|f| fx::last_path_component(f)).collect::<Vec<_>>(),
                    "segment_count": done.segment_count,
                }),
                Value::Null,
            ),
            Err(e) => (Value::Null, error_object(&e, &[(&folder_path, "<folder>")])),
        };
        let names = super::super::names(&folder);
        let mut transcripts = serde_json::Map::new();
        for file in names.iter().filter(|n| n.ends_with(".transcript.jsonl")) {
            let lines: Vec<Value> = JSONLTranscriptReader::read(&folder.join(file))
                .iter()
                .map(|seg| {
                    json!({
                        "ts": date_bits(seg.timestamp), "last_updated": date_bits(seg.last_updated), "text": seg.text,
                        "source": seg.source.raw_value(), "model": seg.model,
                        "duration": seg.duration_sec.map(bits), "language": seg.language, "speaker": seg.speaker,
                        "confidence": opt_bits32(seg.confidence),
                    })
                })
                .collect();
            transcripts.insert(file.clone(), Value::Array(lines));
        }
        let studio_json = std::fs::read(recording.metadata_url())
            .map(|d| Value::String(String::from_utf8_lossy(&d).to_string()))
            .unwrap_or(Value::Null);
        let rust = json!({
            "track_hashes": hashes,
            "recording_tracks": recording.tracks.iter()
                .map(|t| json!({"file": fx::last_path_component(&t.url), "role": t.role.raw_value()})).collect::<Vec<_>>(),
            "result": result, "error": error,
            "calls": *provider.calls.lock().expect("the calls"),
            "prepared": provider.prepared.load(Ordering::SeqCst),
            "progress": progress, "names": names, "transcripts": transcripts, "studio_json": studio_json,
        });
        let expected = json!({
            "track_hashes": c["track_hashes"], "recording_tracks": c["recording_tracks"],
            "result": c["result"], "error": swift_error_object(&c["error"]),
            "calls": c["calls"], "prepared": c["prepared"], "progress": c["progress"], "names": c["names"],
            "transcripts": c["transcripts"], "studio_json": c["studio_json"],
        });
        diff.eq_json(|| format!("{what} run {name}"), rust, expected);
    }
}

#[test]
fn kit2b_runs() {
    let mut diff = Diff::default();
    compare_runs(chunking(), "Europe/Athens", &mut diff);
    diff.finish(17);
}

/// The `yyyyMMdd-HHmm` of the file names in other time zones (around
/// midnight, a year's end and a clock change).
#[test]
fn kit2b_run_zones() {
    let mut diff = Diff::default();
    for zone in ["UTC", "America/New_York", "Pacific/Apia", "Asia/Kathmandu", "Europe/Athens"] {
        let golden = format!("kit2b-run-zones.{}", zone.replace('/', "_"));
        let reference = chunking_reference("kit2b-run-zones", &golden, zone);
        compare_runs(&reference, zone, &mut diff);
    }
    diff.finish(5 * 6);
}

// MARK: - kit2b-make-provider

/// As the tests of `ntakker-providers`: the bridge library is named by the
/// environment (`ondevice_bridge::DYLIB_ENV`).
fn dylib_configured() -> bool {
    std::env::var_os("UNTYPE_ONDEVICE_DYLIB").is_some_and(|path| Path::new(&path).is_file())
}

/// `Retranscriber.makeProvider` with the three sources of settings a case
/// gives. Swift read them from the process environment and from the two
/// files (under a scratch home folder and the working folder); here the
/// same three are given to the resolver, the files' texts parsed as
/// `ConfigResolver` parses the files.
#[test]
fn kit2b_make_provider() {
    let reference = swift("kit2b-make-provider", "kit2b-make-provider", |run, dir, cases, out| {
        let (home, cwd) = (dir.join("home"), dir.join("cwd"));
        std::fs::create_dir_all(&home).expect("a scratch home folder");
        std::fs::create_dir_all(&cwd).expect("a scratch working folder");
        run.arg("kit2b-make-provider").arg(cases).arg(out).current_dir(&cwd).env_clear();
        run.env("PATH", "/usr/bin:/bin").env("HOME", &home).env("CFFIXED_USER_HOME", &home);
    });
    let mut diff = Diff::default();
    for c in arr(&reference) {
        let name = s(&c["name"]);
        let shell: HashMap<String, String> =
            c["env"].as_object().expect("env").iter().map(|(k, v)| (k.clone(), s(v).to_string())).collect();
        let file = |text: &Value, path: &str| -> Result<HashMap<String, String>, AnyError> {
            match text.as_str() {
                Some(text) => Ok(DotEnvParser::parse_with_path(text, path)?),
                None => Ok(HashMap::new()),
            }
        };
        let made = (|| -> Result<Value, AnyError> {
            let user = file(&c["user_file"], "<home>/.tool-agents/ntakker/.env")?;
            let local = file(&c["local_file"], "<cwd>/.env")?;
            let resolver = ConfigResolver::with_env("ntakker", shell.clone(), user, local);
            let (provider, options) = Retranscriber::make_provider_with(
                &resolver,
                s(&c["provider_id"]),
                &strings(&c["languages"]),
                &CancelFlag::new(),
            )?;
            let mut modes: Vec<&str> = Vec::new();
            if provider.supported_modes().contains(&TranscriptionMode::Batch) {
                modes.push("batch");
            }
            if provider.supported_modes().contains(&TranscriptionMode::Streaming) {
                modes.push("streaming");
            }
            Ok(json!({
                "provider": {
                    "id": provider.id(), "display_name": provider.display_name(), "modes": modes,
                    "chunk_policy": policy_text(provider.chunk_policy()),
                },
                "options": {
                    "provider_id": options.provider_id, "api_key": options.api_key, "model_id": options.model_id,
                    "language_hints": options.language_hints,
                    "custom_system_instruction": options.custom_system_instruction,
                    "key_expires_at": options.key_expires_at.map(date_bits),
                },
                "error": null,
            }))
        })();
        // The on-device providers are the original Swift classes in
        // `libUntypeOnDevice.dylib`: without it (`UNTYPE_ONDEVICE_DYLIB`
        // names it) they cannot be built, and the case is not compared.
        let on_device = matches!(s(&c["provider_id"]), "whisperkit" | "parakeet");
        if on_device && !dylib_configured() {
            let error = made.err().unwrap_or_else(|| panic!("{name}: built without the dylib"));
            let unavailable =
                matches!(error.downcast_ref::<NtakkerError>(), Some(NtakkerError::TranscriptionProviderUnavailable { .. }));
            diff.eq(|| format!("make-provider {name}: unavailable without the dylib ({error})"), unavailable, true);
            continue;
        }
        let rust = made.unwrap_or_else(|e| json!({"provider": null, "options": null, "error": error_object(&e, &[])}));
        let swift_provider = match &c["provider"] {
            Value::Null => Value::Null,
            p => json!({"id": p["id"], "display_name": p["display_name"], "modes": p["modes"], "chunk_policy": p["chunk_policy"]}),
        };
        let expected =
            json!({"provider": swift_provider, "options": c["options"], "error": swift_error_object(&c["error"])});
        diff.eq_json(|| format!("make-provider {name}"), rust, expected);
    }
    diff.finish(35);
}
