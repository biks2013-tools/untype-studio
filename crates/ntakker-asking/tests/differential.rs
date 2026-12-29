//! Differential tests: the Rust port against the Swift implementation.
//!
//! The Swift side is `swiftref` (`test_scripts/swift-reference`,
//! `Sources/swiftref/Commands/AskCommands.swift`), which runs the ORIGINAL
//! `NtakkerCore/Asking` sources:
//!
//! * `ask-provider` — `AskProvider(envValue:)`, `allCases`, display names;
//! * `ask-config`   — `AskConfigResolver.resolve(env:)`;
//! * `ask-request`  — the `URLRequest` a `streamChat` makes (URL, headers,
//!   body), captured by a `URLProtocol`, nothing sent;
//! * `ask-stream`   — a real `streamChat` against the scripted server of
//!   `tests/common/server.rs`.
//!
//! What Swift produced is committed under `tests/fixtures/*.swift.json*`.
//! The `*_match_swift` tests always run and compare the Rust port with
//! those files. The `swiftref_*` tests run when `SWIFTREF_BIN` names the
//! `swiftref` executable: they run Swift again and check that the fixtures
//! are still what it produces (skipped with a notice otherwise).
//!
//! To write the fixtures again:
//!
//! ```sh
//! SWIFTREF_BIN=… NTAKKER_ASKING_UPDATE_FIXTURES=1 \
//!   cargo test -p ntakker-asking --test differential swiftref_
//! ```
//!
//! No test here talks to a real provider or needs a key: every URL is the
//! local server, a closed local port, an unresolvable `.invalid` name, or
//! is never contacted.

mod common;

use std::collections::HashMap;
use std::path::Path;

use common::cases::{self, RequestCase};
use common::{Scenario, Setup};
use ntakker_asking::anthropic_ask_client::AnthropicAskClient;
use ntakker_asking::google_gemini_ask_client::GoogleGeminiAskClient;
use ntakker_asking::open_ai_compatible_ask_client::OpenAICompatibleAskClient;
use ntakker_asking::{AskConfig, AskConfigResolver, AskProvider, UrlRequest, UrlSession};
use ntakker_core::AnyError;
use serde_json::{Value, json};

// ---------------------------------------------------------------------
// Fixture files
// ---------------------------------------------------------------------

fn read_lines(name: &str) -> Vec<Value> {
    let path = common::fixture_path(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines().map(|line| serde_json::from_str(line).expect("fixture line is JSON")).collect()
}

fn write_lines(name: &str, lines: &[Value]) {
    let text: String = lines.iter().map(|line| format!("{}\n", serde_json::to_string(line).unwrap())).collect();
    std::fs::write(common::fixture_path(name), text).unwrap();
}

/// Compare line by line, naming every line that differs.
fn assert_lines_equal(what: &str, got: &[Value], want: &[Value]) {
    let mut failures: Vec<String> = Vec::new();
    for (index, (g, w)) in got.iter().zip(want).enumerate() {
        if g != w {
            failures.push(format!(
                "line {index}:\n   got: {}\n  want: {}",
                serde_json::to_string(g).unwrap(),
                serde_json::to_string(w).unwrap()
            ));
        }
    }
    assert!(failures.is_empty(), "{what}: {} of {} lines differ:\n{}", failures.len(), want.len(), failures.join("\n"));
    assert_eq!(got.len(), want.len(), "{what}: number of lines");
}

/// Check a live Swift result against its fixture, or write the fixture.
fn check_or_update(name: &str, swift: &[Value]) {
    if common::update_fixtures() {
        write_lines(name, swift);
        eprintln!("wrote {}", common::fixture_path(name).display());
    } else {
        assert_lines_equal(&format!("swiftref now vs {name}"), swift, &read_lines(name));
    }
}

fn skip_notice(test: &str) {
    eprintln!("{test}: skipped (set SWIFTREF_BIN to the swiftref executable to run it)");
}

fn write_json(dir: &Path, name: &str, value: &Value) -> String {
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
    path.to_str().unwrap().to_string()
}

// ---------------------------------------------------------------------
// AskProvider
// ---------------------------------------------------------------------

const PROVIDER_FIXTURE: &str = "provider.swift.jsonl";

fn rust_provider_lines() -> Vec<Value> {
    let mut lines = vec![
        json!({ "allCases": AskProvider::all_cases().iter().map(|p| json!({
            "rawValue": p.raw_value(), "id": p.id(), "displayName": p.display_name(), "isCloud": p.is_cloud(),
        })).collect::<Vec<_>>() }),
        json!({ "canonicalSources": AskConfigResolver::canonical_sources() }),
    ];
    for value in cases::provider_values() {
        lines.push(json!({ "value": value, "provider": AskProvider::from_env_value(value).map(|p| p.raw_value()) }));
    }
    lines
}

#[test]
fn providers_match_swift() {
    assert_lines_equal("AskProvider", &rust_provider_lines(), &read_lines(PROVIDER_FIXTURE));
}

#[test]
fn swiftref_providers() {
    let Some(bin) = common::swiftref_bin() else { return skip_notice("swiftref_providers") };
    let dir = tempfile::tempdir().unwrap();
    let input = write_json(dir.path(), "values.json", &json!(cases::provider_values()));
    check_or_update(PROVIDER_FIXTURE, &common::swiftref_lines(&bin, &["ask-provider", &input]));
}

// ---------------------------------------------------------------------
// AskConfigResolver.resolve(env:)
// ---------------------------------------------------------------------

const CONFIG_FIXTURE: &str = "config.swift.jsonl";

fn rust_config_lines() -> Vec<Value> {
    cases::config_cases()
        .into_iter()
        .map(|(name, env)| {
            let env: HashMap<String, String> = env.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            match AskConfigResolver::resolve(&env) {
                Ok(config) => json!({ "name": name, "config": common::config_object(&config) }),
                Err(error) => json!({ "name": name, "error": common::ntakker_error_object(&error) }),
            }
        })
        .collect()
}

#[test]
fn configs_match_swift() {
    assert_lines_equal("AskConfigResolver.resolve", &rust_config_lines(), &read_lines(CONFIG_FIXTURE));
}

#[test]
fn swiftref_configs() {
    let Some(bin) = common::swiftref_bin() else { return skip_notice("swiftref_configs") };
    let input: Vec<Value> = cases::config_cases()
        .into_iter()
        .map(|(name, env)| {
            let env: serde_json::Map<String, Value> = env.into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
            json!({ "name": name, "env": env })
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let input = write_json(dir.path(), "cases.json", &Value::Array(input));
    check_or_update(CONFIG_FIXTURE, &common::swiftref_lines(&bin, &["ask-config", &input]));
}

// ---------------------------------------------------------------------
// The request a streamChat makes
// ---------------------------------------------------------------------

const REQUEST_FIXTURE: &str = "request.swift.jsonl";

/// `build_request` of the client the factory picks for `config`.
fn build_request(config: &AskConfig, system: &str, user: &str) -> Result<UrlRequest, AnyError> {
    let session = UrlSession::shared();
    match config.provider {
        AskProvider::Anthropic => AnthropicAskClient::new(config.clone(), session).build_request(system, user),
        AskProvider::Google => GoogleGeminiAskClient::new(config.clone(), session).build_request(system, user),
        _ => OpenAICompatibleAskClient::new(config.clone(), session).build_request(system, user),
    }
}

/// The body as parsed JSON: Swift's member order changes from run to run.
fn parsed_body(body: &[u8]) -> Value {
    serde_json::from_slice(body).expect("a request body is JSON")
}

fn rust_request_line(case: &RequestCase) -> Value {
    let _guard = common::ENVIRONMENT.lock().unwrap_or_else(|e| e.into_inner());
    common::apply_anthropic_version(case.anthropic_version);
    let mut line = json!({ "name": case.name });
    match common::config_of(&case.setup, "") {
        Err(error) => line["configError"] = common::ntakker_error_object(&error),
        Ok(config) => match build_request(&config, case.system, case.user) {
            Err(error) => line["error"] = common::error_object(&error),
            Ok(request) => {
                let mut headers: serde_json::Map<String, Value> =
                    request.headers.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
                let body = request.http_body.clone().expect("a body");
                headers.insert("Content-Length".into(), json!(body.len().to_string()));
                line["request"] = json!({
                    "url": request.url,
                    "method": request.http_method,
                    "headers": headers,
                    "timeoutInterval": UrlSession::shared().timeout_interval_for_request as i64,
                    "bodyLength": body.len(),
                    "bodyJSON": parsed_body(&body),
                });
            }
        },
    }
    common::apply_anthropic_version(None);
    line
}

/// A `swiftref ask-request` line with the body parsed (see `parsed_body`).
fn normalized_swift_request_line(mut line: Value) -> Value {
    if let Some(request) = line.get_mut("request").and_then(Value::as_object_mut)
        && let Some(Value::String(body)) = request.remove("body")
    {
        request.insert("bodyJSON".into(), parsed_body(body.as_bytes()));
    }
    line
}

#[test]
fn requests_match_swift() {
    let rust: Vec<Value> = cases::request_cases().iter().map(rust_request_line).collect();
    assert_lines_equal("request", &rust, &read_lines(REQUEST_FIXTURE));
}

#[test]
fn swiftref_requests() {
    let Some(bin) = common::swiftref_bin() else { return skip_notice("swiftref_requests") };
    let input: Vec<Value> = cases::request_cases()
        .iter()
        .map(|case| {
            let (key, setup) = common::setup_json(&case.setup, "");
            let mut object = serde_json::Map::new();
            object.insert("name".into(), json!(case.name));
            object.insert(key, setup);
            object.insert("system".into(), json!(case.system));
            object.insert("user".into(), json!(case.user));
            if let Some(version) = case.anthropic_version {
                object.insert("anthropicVersion".into(), json!(version));
            }
            Value::Object(object)
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let input = write_json(dir.path(), "cases.json", &Value::Array(input));
    let swift: Vec<Value> = common::swiftref_lines(&bin, &["ask-request", &input])
        .into_iter()
        .map(normalized_swift_request_line)
        .collect();
    check_or_update(REQUEST_FIXTURE, &swift);
}

// ---------------------------------------------------------------------
// streamChat against the scripted server
// ---------------------------------------------------------------------

const STREAM_FIXTURE: &str = "stream.swift.jsonl";

/// An outcome without what is not compared: the headers each HTTP stack
/// adds by itself (`otherHeaders`: User-Agent, Accept-Language,
/// Accept-Encoding, Connection).
fn comparable(mut line: Value) -> Value {
    if let Some(requests) = line.pointer_mut("/outcome/requests").and_then(Value::as_array_mut) {
        for request in requests {
            request.as_object_mut().unwrap().remove("otherHeaders");
        }
    }
    line
}

fn scenario_line(scenario: &Scenario, outcome: Value) -> Value {
    json!({ "name": scenario.name, "outcome": outcome })
}

#[test]
fn streams_match_swift() {
    let fixture: HashMap<String, Value> = read_lines(STREAM_FIXTURE)
        .into_iter()
        .map(|line| (line["name"].as_str().unwrap().to_string(), comparable(line)))
        .collect();
    let scenarios = common::scenarios::all();
    assert_eq!(fixture.len(), scenarios.len(), "one fixture line per scenario");
    let mut failures: Vec<String> = Vec::new();
    for scenario in &scenarios {
        let rust = comparable(scenario_line(scenario, common::run_rust(scenario)));
        let swift = fixture.get(scenario.name).unwrap_or_else(|| panic!("no fixture line for {}", scenario.name));
        if &rust != swift {
            failures.push(format!(
                "{}:\n   rust: {}\n  swift: {}",
                scenario.name,
                serde_json::to_string(&rust).unwrap(),
                serde_json::to_string(swift).unwrap()
            ));
        }
    }
    assert!(failures.is_empty(), "{} of {} scenarios differ:\n{}", failures.len(), scenarios.len(), failures.join("\n"));
}

#[test]
fn swiftref_streams() {
    let Some(bin) = common::swiftref_bin() else { return skip_notice("swiftref_streams") };
    let scenarios = common::scenarios::all();
    let swift: Vec<Value> =
        scenarios.iter().map(|scenario| scenario_line(scenario, common::run_swift(&bin, scenario))).collect();
    if common::update_fixtures() {
        write_lines(STREAM_FIXTURE, &swift);
        eprintln!("wrote {}", common::fixture_path(STREAM_FIXTURE).display());
    } else {
        let now: Vec<Value> = swift.into_iter().map(comparable).collect();
        let then: Vec<Value> = read_lines(STREAM_FIXTURE).into_iter().map(comparable).collect();
        assert_lines_equal(&format!("swiftref now vs {STREAM_FIXTURE}"), &now, &then);
    }
}

/// The scenario table itself: unique names, and every provider present.
#[test]
fn scenarios_cover_every_provider() {
    let scenarios = common::scenarios::all();
    let mut names: Vec<&str> = scenarios.iter().map(|s| s.name).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), scenarios.len(), "scenario names are unique");
    for provider in AskProvider::all_cases() {
        let covered = scenarios.iter().any(|s| match &s.setup {
            Setup::Env(pairs) => pairs
                .iter()
                .any(|(k, v)| *k == "NTAKKER_ASK_PROVIDER" && AskProvider::from_env_value(v) == Some(*provider)),
            Setup::Config { provider: raw, .. } => *raw == provider.raw_value(),
        });
        assert!(covered, "no streaming scenario for {}", provider.raw_value());
    }
}
