//! What the differential tests share: a scripted local HTTP server, the
//! Swift reference harness (`swiftref`), fixtures, and the JSON forms in
//! which Swift and Rust results are compared.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ntakker_core::NtakkerError;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------
// Scripted server
// ---------------------------------------------------------------------------

/// What the server does with one request.
#[derive(Debug, Clone)]
pub enum Reply {
    Response { status: u16, headers: Vec<(String, String)>, body: Vec<u8> },
    /// Read the request, then close the connection without answering.
    Close,
    /// Read the request and keep the connection open, silent, this long.
    Hang(Duration),
}

impl Reply {
    pub fn json(status: u16, body: &str) -> Reply {
        Reply::Response {
            status,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: body.as_bytes().to_vec(),
        }
    }

    pub fn with_header(self, name: &str, value: &str) -> Reply {
        match self {
            Reply::Response { status, mut headers, body } => {
                headers.push((name.to_string(), value.to_string()));
                Reply::Response { status, headers, body }
            }
            other => other,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Recorded {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A local HTTP/1.1 server that records every request in full and answers
/// with the next reply of its script (one request per connection). A
/// request beyond the script is recorded and answered with status 599.
pub struct ScriptedServer {
    port: u16,
    requests: Arc<Mutex<Vec<Recorded>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ScriptedServer {
    pub fn start(script: Vec<Reply>) -> ScriptedServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let requests = Arc::clone(&requests);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut script = script.into_iter();
                while !stop.load(Ordering::SeqCst) {
                    let stream = match listener.accept() {
                        Ok((stream, _)) => stream,
                        Err(_) => {
                            std::thread::sleep(Duration::from_millis(2));
                            continue;
                        }
                    };
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                    let Some(recorded) = read_request(&stream) else { continue };
                    requests.lock().unwrap().push(recorded);
                    match script.next() {
                        Some(Reply::Response { status, headers, body }) => respond(stream, status, &headers, &body),
                        Some(Reply::Close) => drop(stream),
                        Some(Reply::Hang(duration)) => {
                            let stop = Arc::clone(&stop);
                            std::thread::spawn(move || {
                                let until = std::time::Instant::now() + duration;
                                while std::time::Instant::now() < until && !stop.load(Ordering::SeqCst) {
                                    std::thread::sleep(Duration::from_millis(10));
                                }
                                drop(stream);
                            });
                        }
                        None => respond(stream, 599, &[], b"request beyond the script"),
                    }
                }
            })
        };
        ScriptedServer { port, requests, stop, thread: Some(thread) }
    }

    pub fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for ScriptedServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn read_request(mut stream: &TcpStream) -> Option<Recorded> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 65_536];
    let head_end = loop {
        if let Some(index) = find(&data, b"\r\n\r\n") {
            break index;
        }
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(n) => data.extend_from_slice(&buffer[..n]),
        }
    };
    let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next()?.split(' ');
    let method = request_line.next()?.to_string();
    let target = request_line.next()?.to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':').map(|(name, value)| (name.to_string(), value.trim().to_string())))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut body = data[head_end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&buffer[..n]),
        }
    }
    Some(Recorded { method, target, headers, body })
}

fn respond(mut stream: TcpStream, status: u16, headers: &[(String, String)], body: &[u8]) {
    let mut head = format!("HTTP/1.1 {status} Scripted\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()));
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

pub fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|window| window == needle)
}

/// A local port nothing listens on.
pub fn closed_port_origin() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.1:{port}")
}

// ---------------------------------------------------------------------------
// Audio
// ---------------------------------------------------------------------------

/// `count` samples in [-0.5, 0.5), the same on every run.
pub fn samples(count: usize) -> Vec<f32> {
    let mut state: u32 = 0x2545_F491;
    (0..count)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((state >> 8) as f32 / 16_777_216.0) - 0.5
        })
        .collect()
}

/// Raw little-endian Float32, as `swiftref` reads it.
pub fn write_f32(path: &Path, samples: &[f32]) {
    let mut bytes = Vec::with_capacity(samples.len() * 4);
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap();
}

// ---------------------------------------------------------------------------
// swiftref and fixtures
// ---------------------------------------------------------------------------

/// The Swift reference harness, when `SWIFTREF_BIN` names it.
pub fn swiftref() -> Option<PathBuf> {
    std::env::var_os("SWIFTREF_BIN").map(PathBuf::from)
}

/// Whether to rewrite the fixtures from the live Swift results.
pub fn update_fixtures() -> bool {
    std::env::var("UPDATE_FIXTURES").as_deref() == Ok("1")
}

/// Runs `swiftref` and returns its standard output. Exit code 1 with
/// output is a result (an error the Swift code threw is printed as JSON by
/// the subcommands used here, with exit code 0); anything else fails.
pub fn run_swiftref(bin: &Path, args: &[&str]) -> String {
    let output = Command::new(bin).args(args).output().expect("run swiftref");
    assert!(
        output.status.success(),
        "swiftref {args:?} failed: {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("swiftref output is UTF-8")
}

pub fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(name)
}

pub fn read_fixture_json(name: &str) -> Value {
    let path = fixture_path(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

pub fn write_fixture_json(name: &str, value: &Value) {
    let mut text = serde_json::to_string_pretty(value).unwrap();
    text.push('\n');
    std::fs::write(fixture_path(name), text).unwrap();
}

/// The expected (Swift) results for a group of cases: live from `swiftref`
/// when `SWIFTREF_BIN` is set — and then the committed fixture must hold
/// exactly these, or is rewritten with `UPDATE_FIXTURES=1` — otherwise the
/// committed fixture.
pub fn expected_results(fixture: &str, live: impl FnOnce(&Path) -> BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    match swiftref() {
        Some(bin) => {
            let results = live(&bin);
            let as_value = Value::Object(results.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
            if update_fixtures() {
                write_fixture_json(fixture, &as_value);
            } else {
                let committed = read_fixture_json(fixture);
                for (name, result) in &results {
                    assert_eq!(
                        committed.get(name),
                        Some(result),
                        "fixture {fixture}, case {name}: the committed Swift result differs from the live one \
                         (rerun with UPDATE_FIXTURES=1 if the Swift sources changed)"
                    );
                }
                assert_eq!(committed.as_object().unwrap().len(), results.len(), "fixture {fixture} has other cases");
            }
            results
        }
        None => read_fixture_json(fixture)
            .as_object()
            .unwrap_or_else(|| panic!("fixture {fixture} is not an object"))
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// Results as JSON, in the shape swiftref prints
// ---------------------------------------------------------------------------

/// The Swift case name of a `NtakkerError`: the variant's name with a
/// lowercase first letter.
pub fn swift_case_name(error: &NtakkerError) -> String {
    let debug = format!("{error:?}");
    let name: String = debug.chars().take_while(|c| c.is_alphanumeric()).collect();
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => name,
    }
}

/// `ProviderRef.describe(_ error:)` for a `NtakkerError`.
pub fn describe_ntakker_error(error: &NtakkerError) -> Value {
    json!({
        "result": "error",
        "errorType": "NtakkerCore.NtakkerError",
        "case": swift_case_name(error),
        "description": error.description(),
        "localizedDescription": error.localized_description(),
    })
}

/// `ProviderRef.describe(_ error:)` for what a provider call returned.
pub fn describe_any_error(error: &ntakker_core::AnyError) -> Value {
    match error.downcast_ref::<NtakkerError>() {
        Some(error) => describe_ntakker_error(error),
        None => json!({"result": "error", "errorType": "other", "localizedDescription": error.to_string()}),
    }
}

// ---------------------------------------------------------------------------
// Cases: the same JSON is given to swiftref and resolved here
// ---------------------------------------------------------------------------

use std::collections::HashMap;

use jiff::Timestamp;
use ntakker_core::config::config_resolver::keys;
use ntakker_core::{
    ChunkPolicy, ConfigResolver, Logger, TranscriptionMode, TranscriptionOptions, TranscriptionProvider, Url, foundation,
};
use ntakker_providers::TranscriptionProviderFactoryInput;

/// The label `Retranscriber.makeProvider` gives its logger.
pub const LOGGER_LABEL: &str = "untype-studio.retranscribe.provider";

pub struct Resolved {
    pub input: TranscriptionProviderFactoryInput,
    api_key: Option<String>,
    model_id: Option<String>,
    language_hints: Vec<String>,
    key_expires_at: Option<Timestamp>,
}

impl Resolved {
    /// What `Retranscriber.makeProvider` passes to `transcribe`, with the
    /// case's `"options"` applied over it (as `swiftref provider-transcribe`
    /// does).
    pub fn transcription_options(&self, provider_id: &str, case: &Value) -> TranscriptionOptions {
        let mut options = TranscriptionOptions::new(
            provider_id,
            self.api_key.clone(),
            self.model_id.clone(),
            self.language_hints.clone(),
            None,
            self.key_expires_at,
        );
        if let Some(o) = case.get("options") {
            if let Some(hints) = o.get("languageHints").and_then(Value::as_array) {
                options.language_hints = hints.iter().map(|h| h.as_str().unwrap().to_string()).collect();
            }
            options.custom_system_instruction = o.get("customSystemInstruction").and_then(Value::as_str).map(str::to_string);
        }
        options
    }
}

fn string_map(value: Option<&Value>) -> HashMap<String, String> {
    value
        .and_then(Value::as_object)
        .map(|map| map.iter().map(|(k, v)| (k.clone(), v.as_str().expect("string value").to_string())).collect())
        .unwrap_or_default()
}

/// `ProviderRef.resolve(_:)` of the Swift harness: a case is
/// `{"env": …, "overrides": …}` (through `ConfigResolver`, the path
/// `Retranscriber.makeProvider` takes) or `{"input": …}` (the factory
/// input's fields by their Swift names).
pub fn resolve_case(case: &Value) -> Result<Resolved, NtakkerError> {
    let logger = Logger::new(LOGGER_LABEL);
    if case.get("env").is_some() {
        let env = string_map(case.get("env"));
        let mut overrides = string_map(case.get("overrides"));
        overrides.entry(keys::OUTPUT.to_string()).or_insert_with(|| {
            std::env::temp_dir().join("untype-studio-retranscribe.m4a").to_string_lossy().into_owned()
        });
        let options = ConfigResolver::with_env("untype-studio", env, HashMap::new(), HashMap::new()).resolve(&overrides)?;
        return Ok(Resolved {
            input: TranscriptionProviderFactoryInput::from_options(&options, logger),
            api_key: options.transcription_api_key.clone(),
            model_id: options.transcription_model_id.clone(),
            language_hints: options.transcription_language_hints.clone(),
            key_expires_at: options.transcription_key_expires_at,
        });
    }
    let i = case.get("input").and_then(Value::as_object).expect("a case needs \"env\" or \"input\"");
    let string = |key: &str| i.get(key).and_then(Value::as_str).map(str::to_string);
    let boolean = |key: &str| i.get(key).and_then(Value::as_bool);
    let int = |key: &str| i.get(key).and_then(Value::as_i64);
    let float = |key: &str| i.get(key).and_then(Value::as_f64).map(|v| v as f32);
    let date = |key: &str| string(key).map(|raw| foundation::date::iso8601_date(&raw).expect("an ISO-8601 date"));
    let strings = |key: &str| -> Option<Vec<String>> {
        i.get(key).and_then(Value::as_array).map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect())
    };
    let mut input = TranscriptionProviderFactoryInput::new(
        string("providerId").expect("input.providerId"),
        string("apiKey"),
        string("modelId"),
        logger,
        date("keyExpiresAt"),
    );
    input.language_hints = strings("languageHints").unwrap_or_default();
    input.azure_open_ai_endpoint =
        string("azureOpenAIEndpoint").map(|raw| Url::from_string(&raw).expect("URL(string:) accepts the endpoint"));
    input.azure_open_ai_deployment = string("azureOpenAIDeployment");
    input.azure_open_ai_api_version = string("azureOpenAIApiVersion");
    input.azure_open_ai_api_key_expires_at = date("azureOpenAIApiKeyExpiresAt");
    input.azure_open_ai_realtime_vad_threshold = float("azureOpenAIRealtimeVADThreshold");
    input.azure_open_ai_realtime_vad_prefix_padding_ms = int("azureOpenAIRealtimeVADPrefixPaddingMS");
    input.azure_open_ai_realtime_vad_silence_ms = int("azureOpenAIRealtimeVADSilenceMS");
    input.azure_open_ai_realtime_noise_reduction = string("azureOpenAIRealtimeNoiseReduction");
    input.azure_open_ai_realtime_include_logprobs = boolean("azureOpenAIRealtimeIncludeLogprobs");
    input.azure_open_ai_realtime_deployment_in_url = boolean("azureOpenAIRealtimeDeploymentInUrl");
    input.eleven_labs_model_id = string("elevenLabsModelId");
    input.eleven_labs_language_code = string("elevenLabsLanguageCode");
    input.eleven_labs_diarize = boolean("elevenLabsDiarize");
    input.eleven_labs_tag_audio_events = boolean("elevenLabsTagAudioEvents");
    input.eleven_labs_num_speakers = int("elevenLabsNumSpeakers");
    input.eleven_labs_file_format = string("elevenLabsFileFormat");
    input.eleven_labs_entity_detection = string("elevenLabsEntityDetection");
    input.eleven_labs_keyterms = strings("elevenLabsKeyterms");
    input.eleven_labs_api_key_expires_at = date("elevenLabsApiKeyExpiresAt");
    input.soniox_diarize = boolean("sonioxDiarize");
    input.whisper_kit_model = string("whisperKitModel");
    input.whisper_kit_language = string("whisperKitLanguage");
    input.whisper_kit_task = string("whisperKitTask");
    input.whisper_kit_temperature = float("whisperKitTemperature");
    input.whisper_kit_word_timestamps = boolean("whisperKitWordTimestamps");
    input.parakeet_model = string("parakeetModel");
    input.parakeet_language = string("parakeetLanguage");
    Ok(Resolved {
        api_key: input.api_key.clone(),
        model_id: input.model_id.clone(),
        language_hints: input.language_hints.clone(),
        key_expires_at: input.key_expires_at,
        input,
    })
}

/// `ProviderRef.describe(_ provider:)`, without `swiftType`.
pub fn describe_provider(provider: &dyn TranscriptionProvider) -> Value {
    let policy = match provider.chunk_policy() {
        ChunkPolicy::DrainAll => "drainAll".to_string(),
        ChunkPolicy::SilenceCut { target_seconds, max_seconds } => format!(
            "silenceCut:{}:{}",
            foundation::double_description(target_seconds),
            foundation::double_description(max_seconds)
        ),
    };
    let supported = provider.supported_modes();
    let mut modes = Vec::new();
    if supported.contains(&TranscriptionMode::Batch) {
        modes.push("batch");
    }
    if supported.contains(&TranscriptionMode::Streaming) {
        modes.push("streaming");
    }
    json!({
        "result": "ok",
        "id": provider.id(),
        "displayName": provider.display_name(),
        "modes": modes,
        "chunkPolicy": policy,
    })
}
