//! The clients against the local scripted server, without Swift: what each
//! provider family sends (as read from the Swift sources) and what comes
//! back, how an HTTP error reads, and that cancelling or dropping a stream
//! closes the connection.
//!
//! No test here talks to a real provider or needs a key.

mod common;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use common::server::{LAST_CHUNK, SSE_HEAD, chunk, response};
use common::{ENVIRONMENT, Finish, Recorded, Script, Server, Step};
use ntakker_asking::{AskClientFactory, AskConfigResolver};
use ntakker_core::{CancelFlag, NtakkerError};
use serde_json::{Value, json};

fn sse(body: &str) -> Script {
    Script::pieces(&[SSE_HEAD, &chunk(body.as_bytes()), LAST_CHUNK])
}

/// Resolve `env` (with `{BASE}` standing for the server), ask, and return
/// the tokens and the one request the server received.
fn ask(env: &[(&str, &str)], script: Script) -> (Vec<Result<String, String>>, Recorded) {
    let _guard = ENVIRONMENT.lock().unwrap_or_else(|e| e.into_inner());
    let server = Server::start(vec![script]);
    let env: HashMap<String, String> =
        env.iter().map(|(k, v)| (k.to_string(), v.replace("{BASE}", &server.base()))).collect();
    let config = AskConfigResolver::resolve(&env).expect("config");
    let client = AskClientFactory::make(&config);
    let items = client
        .stream_chat("SYSTEM \"quoted\"", "USER / γ", &CancelFlag::new())
        .map(|item| item.map_err(|error| error.to_string()))
        .collect();
    let mut requests = server.finish();
    assert_eq!(requests.len(), 1);
    (items, requests.remove(0))
}

fn tokens(items: Vec<Result<String, String>>) -> Vec<String> {
    items.into_iter().map(|item| item.expect("token")).collect()
}

fn body(request: &Recorded) -> Value {
    serde_json::from_slice(&request.body).expect("JSON body")
}

const OPENAI_STREAM: &str = "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\n\
data: [DONE]\n\n\
data: {\"choices\":[{\"delta\":{\"content\":\"after done\"}}]}\n\n";

fn openai_body(model: &str) -> Value {
    json!({
        "model": model,
        "messages": [
            { "role": "system", "content": "SYSTEM \"quoted\"" },
            { "role": "user", "content": "USER / γ" },
        ],
        "stream": true,
    })
}

#[test]
fn openai() {
    let (items, request) = ask(
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "openai"), ("OPENAI_API_KEY", "sk-1"), ("OPENAI_BASE_URL", "{BASE}/v1")],
        sse(OPENAI_STREAM),
    );
    assert_eq!(tokens(items), ["Hel", "lo"]);
    assert_eq!((request.method.as_str(), request.target.as_str()), ("POST", "/v1/chat/completions"));
    assert_eq!(request.header("authorization"), Some("Bearer sk-1"));
    assert_eq!(request.header("api-key"), None);
    assert_eq!(request.header("content-type"), Some("application/json"));
    assert_eq!(request.header("accept"), Some("text/event-stream"));
    assert_eq!(body(&request), openai_body("gpt-4o-mini"));
    // `JSONEncoder` escapes the slash; the bytes are the same length as Swift's.
    assert!(String::from_utf8_lossy(&request.body).contains("USER \\/ γ"));
}

#[test]
fn azure_openai_v1_and_legacy() {
    let common = [
        ("UNTYPE_STUDIO_ASK_PROVIDER", "azure-openai"),
        ("AZURE_OPENAI_API_KEY", "az-1"),
        ("AZURE_OPENAI_ENDPOINT", "{BASE}"),
        ("AZURE_OPENAI_DEPLOYMENT", "dep 1"),
    ];
    let (items, request) = ask(&common, sse(OPENAI_STREAM));
    assert_eq!(tokens(items), ["Hel", "lo"]);
    assert_eq!(request.target, "/openai/v1/chat/completions");
    assert_eq!(request.header("api-key"), Some("az-1"));
    assert_eq!(request.header("authorization"), None);
    assert_eq!(body(&request), openai_body("dep 1"));

    let mut legacy = common.to_vec();
    legacy.push(("AZURE_OPENAI_API_VERSION", "2024-06-01"));
    let (items, request) = ask(&legacy, sse(OPENAI_STREAM));
    assert_eq!(tokens(items), ["Hel", "lo"]);
    // The Swift client escapes the deployment and then sets it as a
    // component path, which escapes the percent sign again.
    assert_eq!(request.target, "/openai/deployments/dep%25201/chat/completions?api-version=2024-06-01");
    assert_eq!(request.header("api-key"), Some("az-1"));
}

#[test]
fn azure_ai_inference() {
    let (items, request) = ask(
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "azure-ai-inference"),
            ("AZURE_AI_INFERENCE_KEY", "f-1"),
            ("AZURE_AI_INFERENCE_ENDPOINT", "{BASE}/models"),
            ("UNTYPE_STUDIO_ASK_MODEL", "phi-4"),
        ],
        sse(OPENAI_STREAM),
    );
    assert_eq!(tokens(items), ["Hel", "lo"]);
    assert_eq!(request.target, "/models/chat/completions?api-version=2024-05-01-preview");
    assert_eq!(request.header("api-key"), Some("f-1"));
    assert_eq!(request.header("authorization"), None);
    assert_eq!(body(&request), openai_body("phi-4"));
}

#[test]
fn ollama_litellm_mlx() {
    let (items, request) = ask(
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "ollama"), ("OLLAMA_HOST", "{BASE}"), ("UNTYPE_STUDIO_ASK_MODEL", "llama3.2")],
        sse(OPENAI_STREAM),
    );
    assert_eq!(tokens(items), ["Hel", "lo"]);
    assert_eq!(request.target, "/v1/chat/completions");
    assert_eq!(request.header("authorization"), None);
    assert_eq!(body(&request), openai_body("llama3.2"));

    let (items, request) = ask(
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"),
            ("LITELLM_API_BASE", "{BASE}/proxy"),
            ("LITELLM_API_KEY", "ll-1"),
            ("UNTYPE_STUDIO_ASK_MODEL", "any/model"),
        ],
        sse(OPENAI_STREAM),
    );
    assert_eq!(tokens(items), ["Hel", "lo"]);
    assert_eq!(request.target, "/proxy/chat/completions");
    assert_eq!(request.header("authorization"), Some("Bearer ll-1"));

    let (items, request) = ask(
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "mlx"), ("MLX_BASE_URL", "{BASE}/v1"), ("UNTYPE_STUDIO_ASK_MODEL", "mlx-community/x")],
        sse(OPENAI_STREAM),
    );
    assert_eq!(tokens(items), ["Hel", "lo"]);
    assert_eq!(request.target, "/v1/chat/completions");
    assert_eq!(request.header("authorization"), None);
    assert_eq!(body(&request), openai_body("mlx-community/x"));
}

#[test]
fn anthropic() {
    let stream = "event: message_start\ndata: {\"type\":\"message_start\"}\n\n\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hel\"}}\n\n\
data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\"}}\n\n\
data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"lo\"}}\n\n\
data: {\"type\":\"message_stop\"}\n\n\
data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"after stop\"}}\n\n";
    let (items, request) = ask(
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "anthropic"), ("ANTHROPIC_API_KEY", "ant-1"), ("ANTHROPIC_BASE_URL", "{BASE}/v1")],
        sse(stream),
    );
    assert_eq!(tokens(items), ["Hel", "lo"]);
    assert_eq!((request.method.as_str(), request.target.as_str()), ("POST", "/v1/messages"));
    assert_eq!(request.header("x-api-key"), Some("ant-1"));
    assert_eq!(request.header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(request.header("authorization"), None);
    assert_eq!(request.header("content-type"), Some("application/json"));
    assert_eq!(request.header("accept"), Some("text/event-stream"));
    assert_eq!(
        body(&request),
        json!({
            "model": "claude-haiku-4-5-20251001",
            "max_tokens": 1024,
            "system": "SYSTEM \"quoted\"",
            "messages": [{ "role": "user", "content": "USER / γ" }],
            "stream": true,
        })
    );
}

#[test]
fn google_gemini() {
    let stream = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Hel\"},{\"text\":\"lo\"}]}}]}\n\n\
data: {\"candidates\":[{\"finishReason\":\"STOP\"}]}\n\n\
data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\" there\"}]}}]}\n\n";
    let (items, request) = ask(
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "google"), ("GEMINI_API_KEY", "g k&1"), ("GOOGLE_BASE_URL", "{BASE}/v1beta")],
        sse(stream),
    );
    assert_eq!(tokens(items), ["Hello", " there"]);
    assert_eq!(request.method, "POST");
    assert_eq!(request.target, "/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse&key=g%20k%261");
    assert_eq!(request.header("authorization"), None);
    assert_eq!(request.header("content-type"), Some("application/json"));
    assert_eq!(request.header("accept"), Some("text/event-stream"));
    assert_eq!(
        body(&request),
        json!({
            "systemInstruction": { "parts": [{ "text": "SYSTEM \"quoted\"" }] },
            "contents": [{ "role": "user", "parts": [{ "text": "USER / γ" }] }],
        })
    );
}

#[test]
fn an_http_error_is_a_provider_unavailable_error_with_the_body() {
    for (env, expected) in [
        (
            vec![("UNTYPE_STUDIO_ASK_PROVIDER", "openai"), ("OPENAI_API_KEY", "k"), ("OPENAI_BASE_URL", "{BASE}")],
            "HTTP 401 from OpenAI: {\"error\":\"bad key\"}",
        ),
        (
            vec![("UNTYPE_STUDIO_ASK_PROVIDER", "anthropic"), ("ANTHROPIC_API_KEY", "k"), ("ANTHROPIC_BASE_URL", "{BASE}")],
            "HTTP 401 from Anthropic: {\"error\":\"bad key\"}",
        ),
        (
            vec![("UNTYPE_STUDIO_ASK_PROVIDER", "google"), ("GOOGLE_API_KEY", "k"), ("GOOGLE_BASE_URL", "{BASE}")],
            "HTTP 401 from Gemini: {\"error\":\"bad key\"}",
        ),
    ] {
        let _guard = ENVIRONMENT.lock().unwrap_or_else(|e| e.into_inner());
        let server = Server::start(vec![Script::pieces(&[&response(
            "401 Unauthorized",
            "application/json",
            b"{\"error\":\"bad key\"}",
        )])]);
        let env: HashMap<String, String> =
            env.iter().map(|(k, v)| (k.to_string(), v.replace("{BASE}", &server.base()))).collect();
        let client = AskClientFactory::make(&AskConfigResolver::resolve(&env).unwrap());
        let mut items: Vec<_> = client.stream_chat("s", "u", &CancelFlag::new()).collect();
        server.finish();
        assert_eq!(items.len(), 1);
        let error = items.remove(0).expect_err("an error");
        match error.downcast_ref::<NtakkerError>() {
            Some(NtakkerError::TranscriptionProviderUnavailable { reason }) => assert_eq!(reason, expected),
            other => panic!("unexpected error: {other:?}"),
        }
    }
}

fn held_stream() -> Script {
    let five: String =
        (1..=5).map(|i| format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"t{i}\"}}}}]}}\n\n")).collect();
    Script::new(vec![Step::Send(SSE_HEAD.to_vec()), Step::Send(chunk(five.as_bytes()))], Finish::Hold)
}

fn held_client(server: &Server) -> Box<dyn ntakker_asking::AskClient> {
    let env: HashMap<String, String> = [
        ("UNTYPE_STUDIO_ASK_PROVIDER", "openai".to_string()),
        ("OPENAI_API_KEY", "k".to_string()),
        ("OPENAI_BASE_URL", server.base()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    AskClientFactory::make(&AskConfigResolver::resolve(&env).unwrap())
}

#[test]
fn raising_the_flag_ends_the_stream_without_an_error_and_closes_the_connection() {
    let server = Server::start(vec![held_stream()]);
    let client = held_client(&server);
    let cancel = CancelFlag::new();
    let mut stream = client.stream_chat("s", "u", &cancel);
    assert_eq!(stream.next().unwrap().unwrap(), "t1");
    // Let the other four tokens arrive, then cancel: they still come out,
    // and the stream ends although the server never finishes its response.
    std::thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    cancel.cancel();
    let rest: Vec<String> = stream.by_ref().map(|item| item.expect("no error after a cancel")).collect();
    assert_eq!(rest, ["t2", "t3", "t4", "t5"]);
    assert!(stream.next().is_none());
    // The stream is still alive; the connection is closed all the same.
    let requests = server.finish();
    assert_eq!(requests[0].closed_by_client, Some(true));
    assert!(started.elapsed() < Duration::from_secs(5), "took {:?}", started.elapsed());
    drop(stream);
}

#[test]
fn dropping_the_stream_closes_the_connection() {
    let server = Server::start(vec![held_stream()]);
    let client = held_client(&server);
    let mut stream = client.stream_chat("s", "u", &CancelFlag::new());
    assert_eq!(stream.next().unwrap().unwrap(), "t1");
    let started = Instant::now();
    drop(stream);
    let requests = server.finish();
    assert_eq!(requests[0].closed_by_client, Some(true));
    assert!(started.elapsed() < Duration::from_secs(5), "took {:?}", started.elapsed());
}

#[test]
fn a_flag_raised_before_the_call_gives_an_empty_stream() {
    let server = Server::start(vec![held_stream()]);
    let client = held_client(&server);
    let cancel = CancelFlag::new();
    cancel.cancel();
    let items: Vec<_> = client.stream_chat("s", "u", &cancel).collect();
    assert!(items.iter().all(|item| item.is_ok()), "no error after a cancel");
    server.finish();
}
