//! Shared by the integration tests: a scripted HTTP server on 127.0.0.1,
//! and the runners that drive the Rust clients and (through `swiftref`)
//! the Swift clients against it and describe what happened in one JSON
//! shape, so the two can be compared.
#![allow(dead_code)]

pub mod cases;
pub mod scenarios;
pub mod server;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use ntakker_asking::{AskClientFactory, AskConfig, AskConfigResolver, AskProvider, UrlError, UrlSession};
use ntakker_core::{AnyError, CancelFlag, NtakkerError, Url};
use serde_json::{Value, json};

pub use scenarios::{Scenario, Setup};
#[allow(unused_imports)]
pub use server::{Finish, Recorded, Script, Server, Step};

/// Where the committed Swift results live.
pub fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// The `swiftref` executable, when `SWIFTREF_BIN` names one.
pub fn swiftref_bin() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("SWIFTREF_BIN")?);
    assert!(path.is_file(), "SWIFTREF_BIN does not name a file: {}", path.display());
    Some(path)
}

/// Whether the live run should write the fixtures instead of checking them.
pub fn update_fixtures() -> bool {
    std::env::var_os("NTAKKER_ASKING_UPDATE_FIXTURES").is_some()
}

/// Run `swiftref <args>` and return its standard output's JSON lines.
pub fn swiftref_lines(bin: &Path, args: &[&str]) -> Vec<Value> {
    let output = Command::new(bin).args(args).output().expect("swiftref runs");
    assert!(
        output.status.success(),
        "swiftref {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("swiftref prints UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("not JSON ({e}): {line}")))
        .collect()
}

/// The error object `swiftref` prints (`errorObject` in AskCommands.swift),
/// for a Rust error.
pub fn error_object(error: &AnyError) -> Value {
    if let Some(e) = error.downcast_ref::<NtakkerError>() {
        return ntakker_error_object(e);
    }
    if let Some(e) = error.downcast_ref::<UrlError>() {
        return json!({
            "type": "NSURLError",
            "domain": UrlError::DOMAIN,
            "code": e.code,
            "localizedDescription": e.localized_description,
        });
    }
    json!({ "type": "other", "localizedDescription": error.to_string() })
}

pub fn ntakker_error_object(e: &NtakkerError) -> Value {
    let case = match e {
        NtakkerError::MissingRequiredConfig { .. } => "missingRequiredConfig",
        NtakkerError::InvalidConfigValue { .. } => "invalidConfigValue",
        NtakkerError::TranscriptionProviderUnavailable { .. } => "transcriptionProviderUnavailable",
        other => panic!("an error the Asking code never raises: {other:?}"),
    };
    json!({
        "type": "NtakkerError",
        "case": case,
        "description": e.description(),
        "exitCode": e.exit_code(),
        "localizedDescription": e.localized_description(),
    })
}

/// The config object `swiftref` prints (`configObject`).
pub fn config_object(c: &AskConfig) -> Value {
    json!({
        "provider": c.provider.raw_value(),
        "displayName": c.provider.display_name(),
        "isCloud": c.provider.is_cloud(),
        "model": c.model,
        "endpoint": c.endpoint.absolute_string(),
        "apiKey": c.api_key,
        "azureAPIVersion": c.azure_api_version,
        "contextMinutes": c.context_minutes,
    })
}

/// The `AskConfig` of a setup: resolved from its environment, or built
/// member by member (as `config(of:)` in AskCommands.swift does).
pub fn config_of(setup: &Setup, base: &str) -> Result<AskConfig, NtakkerError> {
    match setup {
        Setup::Env(pairs) => {
            let env: HashMap<String, String> =
                pairs.iter().map(|(k, v)| (k.to_string(), v.replace("{BASE}", base))).collect();
            AskConfigResolver::resolve(&env)
        }
        Setup::Config { provider, model, endpoint, api_key, azure_api_version } => Ok(AskConfig::new(
            AskProvider::from_raw_value(provider).expect("a provider id"),
            model.to_string(),
            Url::from_string(&endpoint.replace("{BASE}", base)).expect("URL(string:) accepts the endpoint"),
            api_key.map(str::to_string),
            azure_api_version.map(str::to_string),
            5,
        )),
    }
}

/// The JSON `swiftref` reads for a setup (the "env" or "config" member).
pub fn setup_json(setup: &Setup, base: &str) -> (String, Value) {
    match setup {
        Setup::Env(pairs) => {
            let env: serde_json::Map<String, Value> =
                pairs.iter().map(|(k, v)| (k.to_string(), Value::String(v.replace("{BASE}", base)))).collect();
            ("env".to_string(), Value::Object(env))
        }
        Setup::Config { provider, model, endpoint, api_key, azure_api_version } => {
            let mut config = serde_json::Map::new();
            config.insert("provider".into(), json!(provider));
            config.insert("model".into(), json!(model));
            config.insert("endpoint".into(), json!(endpoint.replace("{BASE}", base)));
            config.insert("contextMinutes".into(), json!(5));
            if let Some(key) = api_key {
                config.insert("apiKey".into(), json!(key));
            }
            if let Some(version) = azure_api_version {
                config.insert("azureAPIVersion".into(), json!(version));
            }
            ("config".to_string(), Value::Object(config))
        }
    }
}

/// `ANTHROPIC_VERSION` is process-wide: tests that make clients hold this.
pub static ENVIRONMENT: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn apply_anthropic_version(version: Option<&str>) {
    match version {
        Some(v) => ntakker_core::foundation::set_environment_variable("ANTHROPIC_VERSION", v),
        None => ntakker_core::foundation::unset_environment_variable("ANTHROPIC_VERSION"),
    }
}

// ---------------------------------------------------------------------
// Running a scenario
// ---------------------------------------------------------------------

/// What the server received and what the client gave, in one shape for
/// both implementations.
///
/// ```json
/// { "requests": [ { "method", "target", "headers": {…}, "body": <parsed JSON> } ],
///   "client":   [ {"token": "…"}, {"cancelled": true}, {"end": true} | {"error": {…}} ] }
/// ```
pub fn outcome(requests: &[Recorded], client: Vec<Value>, port: u16) -> Value {
    json!({
        "requests": requests.iter().map(|r| r.normalized(port)).collect::<Vec<_>>(),
        "client": client,
    })
}

fn base_url(scenario: &Scenario, port: u16) -> String {
    let scheme = if scenario.https { "https" } else { "http" };
    format!("{scheme}://127.0.0.1:{port}")
}

/// Drive the Rust client through `scenario`.
pub fn run_rust(scenario: &Scenario) -> Value {
    let _guard = ENVIRONMENT.lock().unwrap_or_else(|e| e.into_inner());
    let server = Server::start(scenario.scripts.clone());
    let port = server.port();
    let mut client_lines: Vec<Value> = Vec::new();
    apply_anthropic_version(scenario.anthropic_version);
    match config_of(&scenario.setup, &base_url(scenario, port)) {
        Err(error) => client_lines.push(json!({ "configError": ntakker_error_object(&error) })),
        Ok(config) => {
            let session = match scenario.timeout {
                Some(seconds) => UrlSession { timeout_interval_for_request: seconds },
                None => UrlSession::shared(),
            };
            let client = AskClientFactory::make_with_url_session(&config, session);
            let cancel = CancelFlag::new();
            let stream = client.stream_chat(scenario.system, scenario.user, &cancel);
            let mut count = 0;
            let mut failed = false;
            for item in stream {
                match item {
                    Ok(token) => {
                        client_lines.push(json!({ "token": token }));
                        count += 1;
                        if scenario.cancel_after == Some(count) {
                            std::thread::sleep(Duration::from_millis(scenario.cancel_settle_ms));
                            cancel.cancel();
                            client_lines.push(json!({ "cancelled": true }));
                        }
                    }
                    Err(error) => {
                        client_lines.push(json!({ "error": error_object(&error) }));
                        failed = true;
                    }
                }
            }
            if !failed {
                client_lines.push(json!({ "end": true }));
            }
        }
    }
    apply_anthropic_version(None);
    let requests = server.finish();
    outcome(&requests, client_lines, port)
}

/// Drive the Swift client (`swiftref ask-stream`) through `scenario`.
pub fn run_swift(bin: &Path, scenario: &Scenario) -> Value {
    let server = Server::start(scenario.scripts.clone());
    let port = server.port();
    let (key, setup) = setup_json(&scenario.setup, &base_url(scenario, port));
    let mut case = serde_json::Map::new();
    case.insert(key, setup);
    case.insert("system".into(), json!(scenario.system));
    case.insert("user".into(), json!(scenario.user));
    if let Some(version) = scenario.anthropic_version {
        case.insert("anthropicVersion".into(), json!(version));
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let case_path = dir.path().join("case.json");
    std::fs::write(&case_path, serde_json::to_vec(&Value::Object(case)).unwrap()).unwrap();
    let timeout = scenario.timeout.map(|s| s.to_string()).unwrap_or_else(|| "shared".to_string());
    let cancel_after = scenario.cancel_after.map(|n| n.to_string()).unwrap_or_else(|| "never".to_string());
    let settle = scenario.cancel_settle_ms.to_string();
    let client_lines = swiftref_lines(
        bin,
        &[
            "ask-stream",
            "--timeout",
            &timeout,
            "--cancel-after",
            &cancel_after,
            "--cancel-settle-ms",
            &settle,
            case_path.to_str().unwrap(),
        ],
    );
    let requests = server.finish();
    outcome(&requests, client_lines, port)
}
