//! The three cloud providers against `swiftref provider-transcribe`: the
//! provider is built by the factory (Swift: the real one; Rust: this
//! crate's) and `transcribe` is called once against a scripted local
//! server. Compared: every request (method, target, header fields the
//! code sets, body — JSON as parsed values, multipart byte for byte with
//! the random boundary replaced) and the result (text, or error case and
//! messages).

use std::collections::BTreeMap;
use std::path::Path;

use ntakker_core::SourceTag;
use ntakker_providers::{TranscriptionProviderFactory, URLSession};
use serde_json::{Map, Value, json};

use crate::support::{
    Recorded, Reply, ScriptedServer, closed_port_origin, describe_any_error, describe_ntakker_error, expected_results,
    find, resolve_case, run_swiftref, samples, write_f32,
};

struct Case {
    name: &'static str,
    case: Value,
    samples: usize,
    /// `None`: a port nothing listens on.
    script: Option<Vec<Reply>>,
}

fn case(name: &'static str, case: Value, script: Vec<Reply>) -> Case {
    Case { name, case, samples: 3_200, script: Some(script) }
}

const NOW: &str = "0";

fn gemini(extra_env: Value, options: Value) -> Value {
    let mut env = json!({"UNTYPE_STUDIO_TRANSCRIBE": "gemini", "GOOGLE_API_KEY": "test-key-gemini"});
    merge(&mut env, extra_env);
    with_options(json!({"env": env}), options)
}

fn azure(extra_env: Value, options: Value) -> Value {
    let mut env = json!({
        "UNTYPE_STUDIO_TRANSCRIBE": "azure",
        "AZURE_OPENAI_API_KEY": "test-key-azure",
        "AZURE_OPENAI_ENDPOINT": "https://my-resource.openai.azure.com",
        "AZURE_OPENAI_DEPLOYMENT": "gpt-4o-mini-transcribe",
    });
    merge(&mut env, extra_env);
    with_options(json!({"env": env}), options)
}

fn eleven(extra_env: Value, options: Value) -> Value {
    let mut env = json!({"UNTYPE_STUDIO_TRANSCRIBE": "elevenlabs", "ELEVENLABS_API_KEY": "test-key-eleven"});
    merge(&mut env, extra_env);
    with_options(json!({"env": env}), options)
}

fn merge(into: &mut Value, extra: Value) {
    if let Value::Object(extra) = extra {
        for (key, value) in extra {
            into[key] = value;
        }
    }
}

fn with_options(mut case: Value, options: Value) -> Value {
    if !options.is_null() {
        case["options"] = options;
    }
    case
}

fn retry_now(status: u16, body: &str) -> Reply {
    Reply::json(status, body).with_header("Retry-After", NOW)
}

fn cases() -> Vec<Case> {
    let gemini_ok = r#"{"candidates":[{"content":{"parts":[{"text":"  Καλημέρα, hello world. \n"}],"role":"model"},"finishReason":"STOP"}],"usageMetadata":{"totalTokenCount":12}}"#;
    let azure_ok = r#"{"text":"  Hello from Azure. \n","usage":{"type":"tokens","total_tokens":10}}"#;
    let eleven_plain = r#"{"language_code":"el","language_probability":0.98,"text":" Γειά σου, hello. ","words":[{"text":"Γειά","start":0.0,"end":0.3,"type":"word"},{"text":" ","start":0.3,"end":0.3,"type":"spacing"},{"text":"σου,","start":0.3,"end":0.6,"type":"word"}]}"#;
    let eleven_diarized = r#"{"language_code":"en","language_probability":1,"text":"Hello there. Hi! (laughs) Bye.","words":[
        {"text":"Hello","start":0.0,"end":0.4,"type":"word","speaker_id":"speaker_1","logprob":-0.1},
        {"text":" ","start":0.4,"end":0.4,"type":"spacing","speaker_id":"speaker_1"},
        {"text":"there.","start":0.4,"end":0.8,"type":"word","speaker_id":"speaker_1"},
        {"text":" ","start":0.8,"end":0.8,"type":"spacing","speaker_id":"speaker_0"},
        {"text":"Hi!","start":0.9,"end":1.0,"type":"word","speaker_id":"speaker_0"},
        {"text":" ","start":1.0,"end":1.0,"type":"spacing"},
        {"text":"(laughs)","start":1.0,"end":1.5,"type":"audio_event"},
        {"text":" ","start":1.5,"end":1.5,"type":"spacing","speaker_id":"SPEAKER_1"},
        {"text":"Bye.","start":1.5,"end":1.9,"type":"word","speaker_id":"SPEAKER_1"}]}"#;
    let long_body = format!(r#"{{"error":{{"code":400,"message":"{}","status":"INVALID_ARGUMENT"}}}}"#, "λάθος ".repeat(60));

    vec![
        // ---------------- Gemini ----------------
        case("gemini-ok", gemini(json!({}), Value::Null), vec![Reply::json(200, gemini_ok)]),
        case(
            "gemini-hints-and-model",
            gemini(json!({"UNTYPE_STUDIO_TRANSCRIBE_MODEL": "gemini-2.5-flash", "UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE": "el-GR,en-US"}), Value::Null),
            vec![Reply::json(200, gemini_ok)],
        ),
        case(
            "gemini-one-hint",
            gemini(json!({"UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE": "el-GR"}), Value::Null),
            vec![Reply::json(200, gemini_ok)],
        ),
        case(
            "gemini-custom-instruction",
            gemini(json!({}), json!({"customSystemInstruction": "Write \"numbers\" as digits.\n\tKeep </names> & paths like a/b\\c. \u{1}\u{7f}\u{2028} ✓", "languageHints": ["en"]})),
            vec![Reply::json(200, gemini_ok)],
        ),
        case(
            "gemini-empty-instruction",
            gemini(json!({}), json!({"customSystemInstruction": ""})),
            vec![Reply::json(200, gemini_ok)],
        ),
        case(
            "gemini-unknown-model",
            gemini(json!({"UNTYPE_STUDIO_TRANSCRIBE_MODEL": "my model/α?x=1#f"}), Value::Null),
            vec![Reply::json(200, gemini_ok)],
        ),
        case("gemini-live-alias", json!({"input": {"providerId": "gemini-live", "apiKey": "k2", "languageHints": ["fr"]}}), vec![Reply::json(200, gemini_ok)]),
        Case { samples: 0, ..case("gemini-no-samples", gemini(json!({}), Value::Null), vec![Reply::json(200, gemini_ok)]) },
        Case { samples: 1, ..case("gemini-one-sample", gemini(json!({}), Value::Null), vec![Reply::json(200, gemini_ok)]) },
        case("gemini-no-candidates", gemini(json!({}), Value::Null), vec![Reply::json(200, "{}")]),
        case("gemini-empty-candidates", gemini(json!({}), Value::Null), vec![Reply::json(200, r#"{"candidates":[]}"#)]),
        case(
            "gemini-two-parts",
            gemini(json!({}), Value::Null),
            vec![Reply::json(200, r#"{"candidates":[{"content":{"parts":[{"text":"first"},{"text":"second"}]}},{"content":{"parts":[{"text":"other"}]}}]}"#)],
        ),
        case(
            "gemini-part-without-text",
            gemini(json!({}), Value::Null),
            vec![Reply::json(200, r#"{"candidates":[{"content":{"parts":[{"thought":true},{"text":"second"}]}}]}"#)],
        ),
        case("gemini-null-fields", gemini(json!({}), Value::Null), vec![Reply::json(200, r#"{"candidates":[{"content":null}],"error":null}"#)]),
        case("gemini-not-json", gemini(json!({}), Value::Null), vec![Reply::json(200, "<html>oops</html>")]),
        case("gemini-empty-body", gemini(json!({}), Value::Null), vec![Reply::json(200, "")]),
        case("gemini-wrong-type", gemini(json!({}), Value::Null), vec![Reply::json(200, r#"{"candidates":{"content":1}}"#)]),
        case("gemini-text-wrong-type", gemini(json!({}), Value::Null), vec![Reply::json(200, r#"{"candidates":[{"content":{"parts":[{"text":5}]}}]}"#)]),
        case("gemini-array-body", gemini(json!({}), Value::Null), vec![Reply::json(200, "[1,2]")]),
        case("gemini-401", gemini(json!({}), Value::Null), vec![Reply::json(401, r#"{"error":{"code":401,"message":"bad key","status":"UNAUTHENTICATED"}}"#)]),
        case("gemini-403", gemini(json!({}), Value::Null), vec![Reply::json(403, "{}")]),
        case(
            "gemini-400",
            gemini(json!({}), Value::Null),
            vec![Reply::json(400, r#"{"error":{"code":400,"message":"Invalid audio.","status":"INVALID_ARGUMENT"}}"#)],
        ),
        case("gemini-400-long-body", gemini(json!({}), Value::Null), vec![Reply::json(400, &long_body)]),
        case("gemini-404-partial-error", gemini(json!({}), Value::Null), vec![Reply::json(404, r#"{"error":{"message":"model not found"}}"#)]),
        case("gemini-404-empty-error", gemini(json!({}), Value::Null), vec![Reply::json(404, r#"{"error":{}}"#)]),
        case("gemini-418-text", gemini(json!({}), Value::Null), vec![Reply::json(418, "I am a teapot")]),
        case(
            "gemini-404-non-utf8",
            gemini(json!({}), Value::Null),
            vec![Reply::Response { status: 404, headers: Vec::new(), body: vec![0xff, 0xfe, 0x41] }],
        ),
        case(
            "gemini-429-exhausted",
            gemini(json!({}), Value::Null),
            vec![
                retry_now(429, "{}"),
                retry_now(429, "{}"),
                retry_now(429, r#"{"error":{"code":429,"message":"Quota exceeded","status":"RESOURCE_EXHAUSTED"}}"#),
            ],
        ),
        case(
            "gemini-retry-then-ok",
            gemini(json!({}), Value::Null),
            vec![retry_now(503, "{}"), retry_now(502, "{}"), Reply::json(200, gemini_ok)],
        ),
        case("gemini-504-backoff-then-ok", gemini(json!({}), Value::Null), vec![Reply::json(504, "{}"), Reply::json(200, gemini_ok)]),
        case("gemini-501-not-retried", gemini(json!({}), Value::Null), vec![Reply::json(501, "{}"), Reply::json(200, gemini_ok)]),
        case("gemini-connection-dropped", gemini(json!({}), Value::Null), vec![Reply::Close, Reply::Close, Reply::Close]),
        case("gemini-dropped-then-ok", gemini(json!({}), Value::Null), vec![Reply::Close, Reply::json(200, gemini_ok)]),
        Case { script: None, ..case("gemini-connection-refused", gemini(json!({}), Value::Null), Vec::new()) },
        // ---------------- Azure OpenAI ----------------
        case("azure-ok", azure(json!({}), Value::Null), vec![Reply::json(200, azure_ok)]),
        case(
            "azure-one-hint",
            azure(json!({"UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE": "el-GR", "AZURE_OPENAI_API_VERSION": "2024-06-01"}), Value::Null),
            vec![Reply::json(200, azure_ok)],
        ),
        case(
            "azure-two-hints",
            azure(json!({"UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE": "el-GR,en-US"}), Value::Null),
            vec![Reply::json(200, azure_ok)],
        ),
        case(
            "azure-instruction",
            azure(json!({}), json!({"customSystemInstruction": "Ονόματα: Νίκος; \"quoted\"\r\nline", "languageHints": ["el-GR", "en-US"]})),
            vec![Reply::json(200, azure_ok)],
        ),
        case(
            "azure-instruction-one-hint",
            azure(json!({}), json!({"customSystemInstruction": "Glossary: KYC, AML", "languageHints": ["en-GB"]})),
            vec![Reply::json(200, azure_ok)],
        ),
        case(
            "azure-endpoint-with-path",
            json!({"input": {"providerId": "azure", "apiKey": "k", "azureOpenAIEndpoint": "https://my-resource.openai.azure.com:8443/base/path?x=1#frag", "azureOpenAIDeployment": "my dep/ö", "azureOpenAIApiVersion": "2025 04&01=preview+x"}}),
            vec![Reply::json(200, azure_ok)],
        ),
        case(
            "azure-endpoint-trailing-slash",
            json!({"input": {"providerId": "azure", "apiKey": " padded-key ", "azureOpenAIEndpoint": "https://MY-Resource.openai.azure.com/", "azureOpenAIDeployment": " dep "}}),
            vec![Reply::json(200, azure_ok)],
        ),
        Case { samples: 0, ..case("azure-no-samples", azure(json!({}), Value::Null), vec![Reply::json(200, azure_ok)]) },
        Case { samples: 13_107_190, ..case("azure-too-large", azure(json!({}), Value::Null), vec![Reply::json(200, azure_ok)]) },
        case("azure-empty-text", azure(json!({}), Value::Null), vec![Reply::json(200, r#"{"text":""}"#)]),
        case("azure-missing-text", azure(json!({}), Value::Null), vec![Reply::json(200, r#"{"result":"x"}"#)]),
        case("azure-null-text", azure(json!({}), Value::Null), vec![Reply::json(200, r#"{"text":null}"#)]),
        case("azure-not-json", azure(json!({}), Value::Null), vec![Reply::json(200, "plain text")]),
        case("azure-201", azure(json!({}), Value::Null), vec![Reply::json(201, azure_ok)]),
        case(
            "azure-400-envelope-a",
            azure(json!({}), Value::Null),
            vec![Reply::json(400, r#"{"error":{"code":"invalid_request_error","message":"Unsupported language: xx","param":null,"type":"invalid_request_error"}}"#)],
        ),
        case(
            "azure-400-envelope-b",
            azure(json!({}), Value::Null),
            vec![Reply::json(400, r#"{"code":"BadRequest","message":"Top-level message"}"#)],
        ),
        case("azure-400-file-too-large", azure(json!({}), Value::Null), vec![Reply::json(400, r#"{"error":{"code":"File_Too_Large","message":"big"}}"#)]),
        case("azure-400-audio-format", azure(json!({}), Value::Null), vec![Reply::json(400, r#"{"error":{"code":"invalid_audio_format","message":"fmt"}}"#)]),
        case("azure-400-unsupported-format", azure(json!({}), Value::Null), vec![Reply::json(400, r#"{"code":"unsupported_format"}"#)]),
        case("azure-400-no-body", azure(json!({}), Value::Null), vec![Reply::json(400, "")]),
        case("azure-401", azure(json!({}), Value::Null), vec![Reply::json(401, r#"{"error":{"code":"401","message":"Access denied due to invalid subscription key"}}"#)]),
        case("azure-403", azure(json!({}), Value::Null), vec![Reply::json(403, "{}")]),
        case("azure-404", azure(json!({}), Value::Null), vec![Reply::json(404, r#"{"error":{"code":"DeploymentNotFound","message":"nope"}}"#)]),
        case("azure-408-exhausted", azure(json!({}), Value::Null), vec![retry_now(408, "{}"), retry_now(408, "{}"), retry_now(408, "{}")]),
        case("azure-413", azure(json!({}), Value::Null), vec![Reply::json(413, "{}")]),
        case("azure-415", azure(json!({}), Value::Null), vec![Reply::json(415, "{}")]),
        case(
            "azure-429-exhausted",
            azure(json!({}), Value::Null),
            vec![retry_now(429, "{}"), retry_now(429, "{}"), Reply::json(429, "{}").with_header("Retry-After", "12")],
        ),
        case(
            "azure-429-no-retry-after",
            azure(json!({}), Value::Null),
            vec![retry_now(429, "{}"), retry_now(429, "{}"), Reply::json(429, "{}")],
        ),
        case(
            "azure-429-date-retry-after",
            azure(json!({}), Value::Null),
            vec![retry_now(429, "{}"), retry_now(429, "{}"), Reply::json(429, "{}").with_header("Retry-After", "1.5e1")],
        ),
        case("azure-500-exhausted", azure(json!({}), Value::Null), vec![retry_now(500, "{}"), retry_now(503, "{}"), retry_now(500, "{}")]),
        case("azure-503-then-ok", azure(json!({}), Value::Null), vec![retry_now(503, "{}"), Reply::json(200, azure_ok)]),
        case("azure-502-unexpected", azure(json!({}), Value::Null), vec![Reply::json(502, "Bad Gateway from proxy")]),
        case(
            "azure-409-non-utf8",
            azure(json!({}), Value::Null),
            vec![Reply::Response { status: 409, headers: Vec::new(), body: vec![0xff, 0x00, 0x41] }],
        ),
        case("azure-connection-dropped", azure(json!({}), Value::Null), vec![Reply::Close, Reply::Close, Reply::Close]),
        Case { script: None, ..case("azure-connection-refused", azure(json!({}), Value::Null), Vec::new()) },
        // ---------------- ElevenLabs ----------------
        case("eleven-diarized", eleven(json!({}), Value::Null), vec![Reply::json(200, eleven_diarized)]),
        case("eleven-diarize-off", eleven(json!({"ELEVENLABS_DIARIZE": "false"}), Value::Null), vec![Reply::json(200, eleven_diarized)]),
        case("eleven-no-speaker-ids", eleven(json!({}), Value::Null), vec![Reply::json(200, eleven_plain)]),
        case("eleven-no-words", eleven(json!({}), Value::Null), vec![Reply::json(200, r#"{"text":"\n only text \t"}"#)]),
        case("eleven-null-words", eleven(json!({}), Value::Null), vec![Reply::json(200, r#"{"text":"t","words":null}"#)]),
        case("eleven-empty-words", eleven(json!({}), Value::Null), vec![Reply::json(200, r#"{"text":" t ","words":[]}"#)]),
        case(
            "eleven-first-word-unlabelled",
            eleven(json!({}), Value::Null),
            vec![Reply::json(200, r#"{"text":"x","words":[{"text":"(music)","start":0,"end":1,"type":"audio_event"},{"text":" ","start":1,"end":1,"type":"spacing"},{"text":"Hi","start":1,"end":2,"type":"word","speaker_id":"z"},{"text":"  ","start":2,"end":2,"type":"spacing","speaker_id":"y"}]}"#)],
        ),
        case(
            "eleven-word-missing-field",
            eleven(json!({}), Value::Null),
            vec![Reply::json(200, r#"{"text":"x","words":[{"text":"Hi","start":1,"type":"word","speaker_id":"z"}]}"#)],
        ),
        case("eleven-missing-text", eleven(json!({}), Value::Null), vec![Reply::json(200, r#"{"words":[]}"#)]),
        case("eleven-not-json", eleven(json!({}), Value::Null), vec![Reply::json(200, "nope")]),
        case(
            "eleven-all-options",
            eleven(
                json!({
                    "ELEVENLABS_MODEL_ID": "scribe_v1",
                    "ELEVENLABS_LANGUAGE_CODE": "ell",
                    "ELEVENLABS_NUM_SPEAKERS": "4",
                    "ELEVENLABS_TAG_AUDIO_EVENTS": "false",
                    "ELEVENLABS_FILE_FORMAT": "other",
                    "ELEVENLABS_ENTITY_DETECTION": "pii",
                    "ELEVENLABS_KEYTERMS": "Πειραιώς, KYC ,\"q\"; x",
                    "UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE": "en-US",
                }),
                Value::Null,
            ),
            vec![Reply::json(200, eleven_plain)],
        ),
        case("eleven-one-hint", eleven(json!({"UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE": "el-GR"}), Value::Null), vec![Reply::json(200, eleven_plain)]),
        case(
            "eleven-two-hints",
            eleven(json!({"UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE": "el-GR,en-US"}), Value::Null),
            vec![Reply::json(200, eleven_plain)],
        ),
        case("eleven-blank-hint", eleven(json!({}), json!({"languageHints": [""]})), vec![Reply::json(200, eleven_plain)]),
        case("eleven-underscore-hint", eleven(json!({}), json!({"languageHints": ["PT_br"]})), vec![Reply::json(200, eleven_plain)]),
        case(
            "eleven-empty-language-code",
            json!({"input": {"providerId": "elevenlabs", "apiKey": "k", "elevenLabsLanguageCode": "", "languageHints": ["de-DE"], "elevenLabsDiarize": false, "elevenLabsNumSpeakers": 1}}),
            vec![Reply::json(200, eleven_plain)],
        ),
        Case { samples: 1_599, ..case("eleven-too-short", eleven(json!({}), Value::Null), vec![Reply::json(200, eleven_plain)]) },
        Case { samples: 1_600, ..case("eleven-just-long-enough", eleven(json!({}), Value::Null), vec![Reply::json(200, eleven_plain)]) },
        case("eleven-400-too-short", eleven(json!({}), Value::Null), vec![Reply::json(400, r#"{"detail":{"status":"audio_too_short","message":"short"}}"#)]),
        case("eleven-400-format", eleven(json!({}), Value::Null), vec![Reply::json(400, r#"{"detail":{"status":"Invalid_File_Type","message":"fmt"}}"#)]),
        case("eleven-400-other", eleven(json!({}), Value::Null), vec![Reply::json(400, r#"{"detail":{"status":"invalid_model_id","message":"Unknown model"}}"#)]),
        case("eleven-400-string-detail", eleven(json!({}), Value::Null), vec![Reply::json(400, r#"{"detail":"just text"}"#)]),
        case("eleven-400-no-message", eleven(json!({}), Value::Null), vec![Reply::json(400, r#"{"detail":{"status":"weird"}}"#)]),
        case("eleven-401", eleven(json!({}), Value::Null), vec![Reply::json(401, r#"{"detail":{"status":"invalid_api_key","message":"Invalid API key"}}"#)]),
        case("eleven-402", eleven(json!({}), Value::Null), vec![Reply::json(402, "{}")]),
        case("eleven-403", eleven(json!({}), Value::Null), vec![Reply::json(403, r#"{"detail":{"status":"Feature_Not_Available","message":"upgrade"}}"#)]),
        case("eleven-403-no-body", eleven(json!({}), Value::Null), vec![Reply::json(403, "")]),
        case("eleven-413", eleven(json!({}), Value::Null), vec![Reply::json(413, "{}")]),
        case("eleven-422-too-long", eleven(json!({}), Value::Null), vec![Reply::json(422, r#"{"detail":{"status":"audio_too_long","message":"long"}}"#)]),
        case("eleven-422-format", eleven(json!({}), Value::Null), vec![Reply::json(422, r#"{"detail":{"status":"invalid_audio_format","message":"fmt"}}"#)]),
        case("eleven-422-other", eleven(json!({}), Value::Null), vec![Reply::json(422, r#"{"detail":{"status":"invalid_parameter","message":"num_speakers out of range"}}"#)]),
        case(
            "eleven-429-concurrent",
            eleven(json!({}), Value::Null),
            vec![Reply::json(429, r#"{"detail":{"status":"Concurrent_Limit_Exceeded","message":"busy"}}"#), Reply::json(200, eleven_plain)],
        ),
        case(
            "eleven-429-exhausted",
            eleven(json!({}), Value::Null),
            vec![
                Reply::json(429, r#"{"detail":{"status":"rate_limit_exceeded","message":"slow"}}"#).with_header("Retry-After", "0"),
                Reply::json(429, r#"{"detail":{"status":"system_busy","message":"busy"}}"#),
                Reply::json(429, "not json"),
            ],
        ),
        case("eleven-500-then-ok", eleven(json!({}), Value::Null), vec![Reply::json(500, "{}"), Reply::json(200, eleven_plain)]),
        case("eleven-503-exhausted", eleven(json!({}), Value::Null), vec![Reply::json(503, "{}"), Reply::json(500, "{}"), Reply::json(503, "{}")]),
        case("eleven-502-not-retried", eleven(json!({}), Value::Null), vec![Reply::json(502, r#"{"detail":{"status":"bad_gateway","message":"upstream"}}"#)]),
        case("eleven-418-no-body", eleven(json!({}), Value::Null), vec![Reply::json(418, "")]),
        case("eleven-connection-dropped", eleven(json!({}), Value::Null), vec![Reply::Close, Reply::Close, Reply::Close]),
        Case { script: None, ..case("eleven-connection-refused", eleven(json!({}), Value::Null), Vec::new()) },
        // ---------------- none ----------------
        case("none", json!({"input": {"providerId": "none"}}), vec![Reply::json(200, "{}")]),
        case("none-through-settings", json!({"env": {"UNTYPE_STUDIO_TRANSCRIBE": "none"}}), vec![Reply::json(200, "{}")]),
    ]
}

// ---------------------------------------------------------------------------
// Requests in a comparable form
// ---------------------------------------------------------------------------

/// Header fields the transport adds on its own (CFNetwork on the Swift
/// side, ureq on the Rust side); everything else is compared.
const TRANSPORT_HEADERS: [&str; 6] = ["host", "user-agent", "accept", "accept-language", "accept-encoding", "connection"];

fn fnv1a64(data: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in data {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Long strings (the base64 audio) as their length and hash.
fn shorten(value: &mut Value) {
    match value {
        Value::String(text) if text.len() > 512 => {
            *text = format!("<{} bytes, fnv1a64 {}>", text.len(), fnv1a64(text.as_bytes()));
        }
        Value::Array(items) => items.iter_mut().for_each(shorten),
        Value::Object(map) => map.values_mut().for_each(shorten),
        _ => {}
    }
}

fn bytes_value(data: &[u8]) -> Value {
    match std::str::from_utf8(data) {
        Ok(text) if data.len() <= 512 => json!(text),
        _ => json!(format!("<{} bytes, fnv1a64 {}>", data.len(), fnv1a64(data))),
    }
}

fn normalise(request: &Recorded) -> Value {
    let mut headers = Map::new();
    let mut boundary: Option<String> = None;
    for (name, value) in &request.headers {
        let name = name.to_lowercase();
        if TRANSPORT_HEADERS.contains(&name.as_str()) {
            continue;
        }
        let mut value = value.clone();
        if name == "content-type"
            && let Some(found) = value.strip_prefix("multipart/form-data; boundary=")
        {
            // `NtakkerBoundary-` and an uppercase UUID.
            let uuid = found.strip_prefix("NtakkerBoundary-").unwrap_or_else(|| panic!("boundary {found}"));
            assert_eq!(uuid.len(), 36, "boundary {found}");
            assert!(
                uuid.chars().enumerate().all(|(i, c)| match i {
                    8 | 13 | 18 | 23 => c == '-',
                    _ => c.is_ascii_digit() || ('A'..='F').contains(&c),
                }),
                "boundary {found}"
            );
            boundary = Some(found.to_string());
            value = "multipart/form-data; boundary=BOUNDARY".to_string();
        }
        assert!(headers.insert(name.clone(), json!(value)).is_none(), "header {name} sent twice");
    }
    let body = match &boundary {
        Some(boundary) => {
            // Lossless: the pieces between the boundary strings, each
            // split into its part headers and its content.
            let mut pieces = Vec::new();
            let mut rest: &[u8] = &request.body;
            while let Some(index) = find(rest, boundary.as_bytes()) {
                pieces.push(&rest[..index]);
                rest = &rest[index + boundary.len()..];
            }
            pieces.push(rest);
            let parts: Vec<Value> = pieces
                .into_iter()
                .map(|piece| match find(piece, b"\r\n\r\n") {
                    Some(index) => json!({"head": bytes_value(&piece[..index]), "content": bytes_value(&piece[index + 4..])}),
                    None => json!({"raw": bytes_value(piece)}),
                })
                .collect();
            json!({"multipart": parts})
        }
        None => match serde_json::from_slice::<Value>(&request.body) {
            Ok(mut parsed) => {
                shorten(&mut parsed);
                // Also what the parse hides: how `/` is written.
                let text = String::from_utf8_lossy(&request.body);
                json!({"json": parsed, "escapedSlashes": text.matches("\\/").count(), "plainSlashes": text.matches('/').count()})
            }
            Err(_) => json!({"raw": bytes_value(&request.body)}),
        },
    };
    json!({"method": request.method, "target": request.target, "headers": headers, "body": body})
}

fn requests_value(server: Option<ScriptedServer>) -> Value {
    match server {
        Some(server) => Value::Array(server.requests().iter().map(normalise).collect()),
        None => json!([]),
    }
}

// ---------------------------------------------------------------------------
// Running a case
// ---------------------------------------------------------------------------

fn run_swift(bin: &Path, case: &Case) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let case_path = dir.path().join("case.json");
    std::fs::write(&case_path, serde_json::to_vec(&case.case).unwrap()).unwrap();
    let samples_path = dir.path().join("samples.f32");
    write_f32(&samples_path, &samples(case.samples));
    let server = case.script.clone().map(ScriptedServer::start);
    let origin = server.as_ref().map(ScriptedServer::origin).unwrap_or_else(closed_port_origin);
    let output = run_swiftref(
        bin,
        &[
            "provider-transcribe",
            "--case",
            case_path.to_str().unwrap(),
            "--samples",
            samples_path.to_str().unwrap(),
            "--redirect",
            &origin,
        ],
    );
    let result: Value = serde_json::from_str(output.trim()).unwrap();
    json!({"result": result, "requests": requests_value(server)})
}

fn run_rust(case: &Case) -> Value {
    let server = case.script.clone().map(ScriptedServer::start);
    let origin = server.as_ref().map(ScriptedServer::origin).unwrap_or_else(closed_port_origin);
    let audio = samples(case.samples);
    let result = match resolve_case(&case.case) {
        Err(error) => describe_ntakker_error(&error),
        Ok(resolved) => {
            match TranscriptionProviderFactory::build_with_session(&resolved.input, URLSession::shared().redirecting_to(origin)) {
                Err(error) => describe_ntakker_error(&error),
                Ok(provider) => {
                    let options = resolved.transcription_options(provider.id(), &case.case);
                    match provider.transcribe(&audio, SourceTag::Microphone, &options) {
                        Ok(text) => json!({"result": "ok", "text": text}),
                        Err(error) => describe_any_error(&error),
                    }
                }
            }
        }
    };
    json!({"result": result, "requests": requests_value(server)})
}

fn run_all(cases: &[Case], run: impl Fn(&Case) -> Value + Sync) -> BTreeMap<String, Value> {
    // In groups, so that a few dozen servers and clients do not all start
    // at once.
    let mut results = BTreeMap::new();
    for group in cases.chunks(12) {
        std::thread::scope(|scope| {
            let handles: Vec<_> = group.iter().map(|case| (case.name, scope.spawn(|| run(case)))).collect();
            for (name, handle) in handles {
                results.insert(name.to_string(), handle.join().unwrap());
            }
        });
    }
    results
}

#[test]
fn transcribe_matches_swift() {
    let cases = cases();
    let expected = expected_results("provider_transcribe.json", |bin| run_all(&cases, |case| run_swift(bin, case)));
    assert_eq!(expected.len(), cases.len(), "one Swift result per case");
    let rust = run_all(&cases, run_rust);
    let mut failures = Vec::new();
    for case in &cases {
        if rust[case.name] != expected[case.name] {
            failures.push(format!(
                "case {}:\n  rust:  {}\n  swift: {}",
                case.name,
                serde_json::to_string(&rust[case.name]).unwrap(),
                serde_json::to_string(&expected[case.name]).unwrap()
            ));
        }
    }
    assert!(failures.is_empty(), "{} of {} cases differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
}
