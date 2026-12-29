//! `HTTPRetryPolicy.send` against `swiftref http-retry`: which waits it
//! asks for and what it ends with — a response, or the `URLError` and its
//! text — for scripted responses, a closed port, a dropped connection, a
//! silent server (timeout) and a cancelled task.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Duration;

use ntakker_core::{CancelFlag, Logger};
use ntakker_providers::{HTTPRetryError, HTTPRetryPolicy, URLRequest, URLSession};
use serde_json::{Value, json};

use crate::support::{Reply, ScriptedServer, closed_port_origin, expected_results, run_swiftref};

struct Case {
    name: &'static str,
    /// `None`: a port nothing listens on.
    script: Option<Vec<Reply>>,
    timeout: f64,
    max_attempts: i64,
    statuses: Vec<i64>,
    base_delay: f64,
    honours_retry_after: bool,
    cancel_after: Option<f64>,
    /// The band each wait must fall in (both for Swift and for Rust; the
    /// jitter is random). Equal bounds: the exact value.
    waits: Vec<(f64, f64)>,
    requests: usize,
}

fn case(name: &'static str, script: Vec<Reply>) -> Case {
    Case {
        name,
        script: Some(script),
        timeout: 10.0,
        max_attempts: 3,
        statuses: vec![429, 500, 503],
        base_delay: 1.0,
        honours_retry_after: true,
        cancel_after: None,
        waits: Vec::new(),
        requests: 1,
    }
}

fn text(status: u16, body: &str) -> Reply {
    Reply::Response { status, headers: Vec::new(), body: body.as_bytes().to_vec() }
}

fn cases() -> Vec<Case> {
    vec![
        Case { ..case("ok", vec![text(200, "fine")]) },
        Case { ..case("not-retryable-404", vec![text(404, "nope")]) },
        Case {
            waits: vec![(0.8, 1.2), (1.6, 2.4)],
            requests: 3,
            ..case("retry-until-ok", vec![text(503, "a"), text(500, "b"), text(200, "c")])
        },
        Case {
            waits: vec![(0.8, 1.2), (1.6, 2.4)],
            requests: 3,
            ..case("retry-exhausted", vec![text(429, "a"), text(429, "b"), text(429, "last")])
        },
        Case {
            base_delay: 0.5,
            max_attempts: 4,
            waits: vec![(0.4, 0.6), (0.8, 1.2), (1.6, 2.4)],
            requests: 4,
            ..case("base-delay-half-four-attempts", vec![text(500, "a"), text(500, "b"), text(500, "c"), text(500, "d")])
        },
        Case { max_attempts: 1, ..case("one-attempt", vec![text(503, "only")]) },
        Case {
            waits: vec![(7.0, 7.0), (0.25, 0.25)],
            requests: 3,
            ..case(
                "retry-after-honoured",
                vec![text(429, "a").with_header("Retry-After", "7"), text(429, "b").with_header("retry-after", "0.25"), text(200, "c")],
            )
        },
        Case {
            waits: vec![(30.0, 30.0), (0.0, 0.0)],
            requests: 3,
            ..case(
                "retry-after-capped",
                vec![text(429, "a").with_header("Retry-After", "600"), text(429, "b").with_header("Retry-After", "0"), text(200, "c")],
            )
        },
        Case {
            waits: vec![(0.8, 1.2), (1.6, 2.4)],
            requests: 3,
            ..case(
                "retry-after-unusable",
                vec![
                    text(429, "a").with_header("Retry-After", "Wed, 21 Oct 2026 07:28:00 GMT"),
                    text(429, "b").with_header("Retry-After", "-5"),
                    text(200, "c"),
                ],
            )
        },
        Case {
            honours_retry_after: false,
            waits: vec![(0.8, 1.2)],
            requests: 2,
            ..case("retry-after-ignored", vec![text(429, "a").with_header("Retry-After", "7"), text(200, "b")])
        },
        Case {
            base_delay: 0.5,
            waits: vec![(0.4, 0.6), (0.8, 1.2)],
            requests: 0,
            script: None,
            ..case("connection-refused", Vec::new())
        },
        Case { max_attempts: 1, requests: 0, script: None, ..case("connection-refused-one-attempt", Vec::new()) },
        Case {
            waits: vec![(0.8, 1.2), (1.6, 2.4)],
            requests: 3,
            ..case("connection-dropped", vec![Reply::Close, Reply::Close, Reply::Close])
        },
        Case { waits: vec![(0.8, 1.2)], requests: 2, ..case("connection-dropped-then-ok", vec![Reply::Close, text(200, "back")]) },
        Case {
            timeout: 1.0,
            max_attempts: 2,
            waits: vec![(0.8, 1.2)],
            requests: 2,
            ..case("timed-out", vec![Reply::Hang(Duration::from_secs(4)), Reply::Hang(Duration::from_secs(4))])
        },
        Case {
            timeout: 1.0,
            max_attempts: 2,
            waits: vec![(0.8, 1.2)],
            requests: 2,
            ..case("timed-out-then-ok", vec![Reply::Hang(Duration::from_secs(4)), text(200, "late")])
        },
        Case { cancel_after: Some(0.4), ..case("cancelled-in-flight", vec![Reply::Hang(Duration::from_secs(4))]) },
    ]
}

fn run_swift(bin: &std::path::Path, case: &Case) -> Value {
    let server = case.script.clone().map(ScriptedServer::start);
    let origin = server.as_ref().map(ScriptedServer::origin).unwrap_or_else(closed_port_origin);
    let statuses = case.statuses.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let mut args = vec![
        "http-retry".to_string(),
        "--url".to_string(),
        format!("{origin}/retry?case={}", case.name),
        "--timeout".to_string(),
        case.timeout.to_string(),
        "--max-attempts".to_string(),
        case.max_attempts.to_string(),
        "--statuses".to_string(),
        statuses,
        "--base-delay".to_string(),
        case.base_delay.to_string(),
        "--honours-retry-after".to_string(),
        case.honours_retry_after.to_string(),
        "--body".to_string(),
        "ping".to_string(),
    ];
    if let Some(seconds) = case.cancel_after {
        args.push("--cancel-after".to_string());
        args.push(seconds.to_string());
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut object: Value = serde_json::from_str(run_swiftref(bin, &args).trim()).unwrap();
    object["requests"] = json!(server.map(|s| s.requests().len()).unwrap_or(0));
    object
}

fn run_rust(case: &Case) -> Value {
    let server = case.script.clone().map(ScriptedServer::start);
    let origin = server.as_ref().map(ScriptedServer::origin).unwrap_or_else(closed_port_origin);
    let policy = HTTPRetryPolicy::new("swiftref", case.statuses.iter().copied())
        .max_attempts(case.max_attempts)
        .base_delay(case.base_delay)
        .honours_retry_after(case.honours_retry_after);
    let mut request = URLRequest::new(format!("{origin}/retry?case={}", case.name));
    request.http_method = "POST".to_string();
    request.timeout_interval = case.timeout;
    request.http_body = Some(b"ping".to_vec());
    let mut session = URLSession::shared();
    if let Some(seconds) = case.cancel_after {
        let flag = CancelFlag::new();
        session = session.with_cancel_flag(flag.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(seconds));
            flag.cancel();
        });
    }
    let delays = RefCell::new(Vec::new());
    let outcome = policy.send_with_sleep(&request, &session, &Logger::new("swiftref.http-retry"), &|seconds| {
        delays.borrow_mut().push(seconds)
    });
    let mut object = match outcome {
        Ok((data, http)) => json!({
            "result": "response",
            "status": http.status_code,
            "body": String::from_utf8_lossy(&data),
        }),
        Err(HTTPRetryError::NonHTTPResponse) => json!({"result": "nonHTTP"}),
        Err(HTTPRetryError::URLError(error)) => json!({
            "result": "error",
            // What `URLSession.data(for:)` throws reflects as `NSURLError`.
            "errorType": "NSURLError",
            "localizedDescription": error.localized_description,
            "code": error.code,
        }),
    };
    object["delays"] = json!(delays.into_inner());
    object["requests"] = json!(server.map(|s| s.requests().len()).unwrap_or(0));
    object
}

fn check_delays(who: &str, case: &Case, object: &Value) {
    let delays: Vec<f64> = object["delays"].as_array().unwrap().iter().map(|d| d.as_f64().unwrap()).collect();
    assert_eq!(delays.len(), case.waits.len(), "{who}, case {}: waits {delays:?}", case.name);
    for (delay, (low, high)) in delays.iter().zip(&case.waits) {
        assert!(delay >= low && delay <= high, "{who}, case {}: wait {delay} outside {low}...{high}", case.name);
    }
}

fn without_delays(object: &Value) -> Value {
    let mut object = object.clone();
    object.as_object_mut().unwrap().remove("delays");
    object
}

#[test]
fn send_matches_swift() {
    let cases = cases();
    let expected = expected_results("http_retry.json", |bin| {
        std::thread::scope(|scope| {
            let handles: Vec<_> = cases.iter().map(|case| (case.name, scope.spawn(|| run_swift(bin, case)))).collect();
            let mut results = BTreeMap::new();
            for (name, handle) in handles {
                let mut object = handle.join().unwrap();
                // The jittered waits differ from run to run; the fixture
                // keeps how many there were, and each run is checked
                // against its band.
                let case = cases.iter().find(|c| c.name == name).unwrap();
                check_delays("Swift", case, &object);
                object["delays"] = json!(object["delays"].as_array().unwrap().len());
                results.insert(name.to_string(), object);
            }
            results
        })
    });
    assert_eq!(expected.len(), cases.len());
    let rust: Vec<(&Case, Value)> = std::thread::scope(|scope| {
        let handles: Vec<_> = cases.iter().map(|case| (case, scope.spawn(|| run_rust(case)))).collect();
        handles.into_iter().map(|(case, handle)| (case, handle.join().unwrap())).collect()
    });
    for (case, object) in rust {
        check_delays("Rust", case, &object);
        let swift = &expected[case.name];
        assert_eq!(swift["delays"], json!(case.waits.len()), "Swift, case {}", case.name);
        assert_eq!(object["requests"], json!(case.requests), "case {}", case.name);
        assert_eq!(without_delays(&object), without_delays(swift), "case {}", case.name);
    }
}
