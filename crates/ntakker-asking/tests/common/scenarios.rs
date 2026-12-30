//! The streaming scenarios both implementations are driven through: a
//! client setup, the prompts, and what the scripted server answers.

use super::server::{Finish, LAST_CHUNK, SSE_HEAD, Script, Step, chunk, response};

/// How the client's `AskConfig` comes about. `{BASE}` in a value stands
/// for the scripted server (`http://127.0.0.1:<port>`).
#[derive(Debug, Clone)]
pub enum Setup {
    /// Resolved with `AskConfigResolver.resolve(env:)`.
    Env(Vec<(&'static str, &'static str)>),
    /// Built member by member (states the resolver never produces).
    Config {
        provider: &'static str,
        model: &'static str,
        endpoint: &'static str,
        api_key: Option<&'static str>,
        azure_api_version: Option<&'static str>,
    },
}

#[derive(Debug, Clone)]
pub struct Scenario {
    pub name: &'static str,
    pub setup: Setup,
    /// `ANTHROPIC_VERSION` in the process environment.
    pub anthropic_version: Option<&'static str>,
    pub system: &'static str,
    pub user: &'static str,
    /// One per connection the server accepts.
    pub scripts: Vec<Script>,
    /// `timeoutIntervalForRequest`; `None` is `URLSession.shared` (60 s).
    pub timeout: Option<f64>,
    /// Cancel the consumer after this many tokens …
    pub cancel_after: Option<usize>,
    /// … having first waited this long, so that what the server sent is buffered.
    pub cancel_settle_ms: u64,
    /// The base URL says `https` (the server still speaks plain HTTP).
    pub https: bool,
}

impl Scenario {
    fn new(name: &'static str, setup: Setup, scripts: Vec<Script>) -> Scenario {
        Scenario {
            name,
            setup,
            anthropic_version: None,
            system: "You are terse.",
            user: "Say hello.",
            scripts,
            timeout: None,
            cancel_after: None,
            cancel_settle_ms: 0,
            https: false,
        }
    }
}

fn openai() -> Setup {
    Setup::Env(vec![
        ("UNTYPE_STUDIO_ASK_PROVIDER", "openai"),
        ("OPENAI_API_KEY", "sk-test-123"),
        ("OPENAI_BASE_URL", "{BASE}/v1"),
    ])
}

fn anthropic() -> Setup {
    Setup::Env(vec![
        ("UNTYPE_STUDIO_ASK_PROVIDER", "anthropic"),
        ("ANTHROPIC_API_KEY", "sk-ant-test"),
        ("ANTHROPIC_BASE_URL", "{BASE}/v1"),
    ])
}

fn gemini() -> Setup {
    Setup::Env(vec![
        ("UNTYPE_STUDIO_ASK_PROVIDER", "google"),
        ("GOOGLE_API_KEY", "AIza-test"),
        ("GOOGLE_BASE_URL", "{BASE}/v1beta"),
    ])
}

/// `data: {"choices":[{"delta":{"content":"<text>"}}]}\n\n`.
fn oa(text: &str) -> String {
    format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{text}\"}}}}]}}\n\n")
}

/// A chunked SSE response: head, then each piece as one chunk in its own
/// write (20 ms apart), then the last chunk.
fn sse(pieces: &[&[u8]]) -> Script {
    let mut steps = vec![Step::Send(SSE_HEAD.to_vec())];
    for piece in pieces {
        steps.push(Step::Sleep(20));
        steps.push(Step::Send(chunk(piece)));
    }
    steps.push(Step::Send(LAST_CHUNK.to_vec()));
    Script::new(steps, Finish::Close)
}

/// The same, from lines joined with `\n`.
fn sse_lines(lines: &[String]) -> Script {
    let body = lines.iter().map(|l| format!("{l}\n")).collect::<String>();
    sse(&[body.as_bytes()])
}

const GZIPPED_SSE: [u8; 84] = [
    31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 75, 73, 44, 73, 180, 82, 168, 86, 74, 206, 200, 207, 76, 78, 45, 86, 178, 138,
    174, 86, 74, 73, 205, 41, 73, 84, 178, 2, 10, 230, 231, 149, 164, 230, 149, 40, 89, 41, 85, 101, 22, 40, 213, 214,
    198, 214, 114, 113, 165, 16, 167, 161, 32, 53, 5, 69, 67, 180, 139, 191, 159, 107, 44, 23, 23, 0, 237, 1, 134, 206,
    112, 0, 0, 0,
];

/// Payloads that probe `JSONDecoder`: an accepted one yields its number.
fn openai_json_edge_lines() -> Vec<String> {
    let wrap = |n: usize, content: &str, extra: &str| {
        format!("data: {{\"choices\":[{{\"delta\":{{\"content\":{content}}}}}]{extra}}}").replace("#", &n.to_string())
    };
    let deep = |levels: usize| format!(",\"deep\":{}{}", "[".repeat(levels), "]".repeat(levels));
    let mut payloads: Vec<String> = vec![
        /* 0 */ wrap(0, "\"#\"", ""),
        /* 1 */ "data:    {\"choices\" : [ { \"delta\" : { \"content\" : \"1\" } } ] }   ".to_string(),
        /* 2 */ wrap(2, "\"#\"", ",\"id\":\"x\",\"usage\":null,\"n\":[1,2.5,-3e2,true,false,{}]"),
        /* 3 */ "data: {\"choices\":[{\"delta\":{\"content\":\"3a\",\"content\":\"3b\"}}]}".to_string(),
        /* 4 */ "data: {\"choices\":[{\"delta\":{\"content\":\"4a\"}}],\"choices\":[{\"delta\":{\"content\":\"4b\"}}]}".to_string(),
        /* 5 */ "data: {\"choices\":[]}".to_string(),
        /* 6 */ "data: {\"choices\":[{\"delta\":{\"content\":\"6\"}},{\"index\":1}]}".to_string(),
        /* 7 */ "data: {\"choices\":[{\"delta\":{\"content\":\"7\"}},{\"delta\":{\"content\":\"7x\"}}]}".to_string(),
        /* 8 */ "data: {\"choices\":[{\"delta\":null}]}".to_string(),
        /* 9 */ wrap(9, "null", ""),
        /* 10 */ wrap(10, "10", ""),
        /* 11 */ "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}".to_string(),
        /* 12 */ "data: {\"choices\":null}".to_string(),
        /* 13 */ "data: {\"choices\":{\"delta\":{\"content\":\"13\"}}}".to_string(),
        /* 14 */ "data: [{\"choices\":[{\"delta\":{\"content\":\"14\"}}]}]".to_string(),
        /* 15 */ wrap(15, "\"# \\u00e9\\n\\t\\\"\\\\\\/ \\ud83d\\ude00\"", ""),
        /* 16 */ wrap(16, "\"# \\ud83d\"", ""),
        /* 17 */ wrap(17, "\"# \\q\"", ""),
        /* 18 */ wrap(18, "\"#\"", ",\"junk\":\"\\q\""),
        /* 19 */ wrap(19, "\"#\"", ",\"n\":01"),
        /* 20 */ wrap(20, "\"#\"", ",\"n\":1.2.3"),
        /* 21 */ wrap(21, "\"#\"", ",\"n\":-"),
        /* 22 */ wrap(22, "\"#\"", ",\"n\":1e999"),
        /* 23 */ wrap(23, "\"#\"", ",\"n\":+1"),
        /* 24 */ wrap(24, "\"#\"", ",\"n\":.5"),
        /* 25 */ wrap(25, "\"#\"", ",\"n\":1."),
        /* 26 */ wrap(26, "\"#\"", ",\"n\":0x10"),
        /* 27 */ wrap(27, "\"#\"", ",\"n\":NaN"),
        /* 28 */ wrap(28, "\"#\"", ",\"n\":Infinity"),
        /* 29 */ wrap(29, "\"#\"", ",\"n\":1,"),
        /* 30 */ wrap(30, "\"#\"", ",\"n\":[1,]"),
        /* 31 */ "data: {'choices':[{'delta':{'content':'31'}}]}".to_string(),
        /* 32 */ wrap(32, "\"#\"", ",\"n\":1 /* c */"),
        /* 33 */ format!("{} x", wrap(33, "\"#\"", "")),
        /* 34 */ format!("{}{{}}", wrap(34, "\"#\"", "")),
        /* 35 */ "data: \u{feff}{\"choices\":[{\"delta\":{\"content\":\"35\"}}]}".to_string(),
        /* 36 */ wrap(36, "\"#\tx\"", ""),
        /* 37 */ wrap(37, "\"#\u{7f}\\u0000\"", ""),
        /* 38 */ wrap(38, "\"#\"", &deep(600)),
        /* 39 */ wrap(39, "\"#\"", &deep(500)),
        /* 40 */ "data: {\"choices\":[{\"delta\":{\"\\u0063ontent\":\"40\"}}]}".to_string(),
        /* 41 */ "data: {\"choices\":[{\"delta\":{\"Content\":\"41\"}}]}".to_string(),
        /* 42 */ wrap(42, "\"\"", ""),
        /* 43 */ wrap(43, "\"#\"", ",\"n\":True"),
        /* 44 */ "data: {\"choices\" :\u{c}[{\"delta\":{\"content\":\"44\"}}]}".to_string(),
        /* 45 */ wrap(45, "\"# \\ude00\"", ""),
        /* 46 */ wrap(46, "\"# \\ud83d\\u0041\"", ""),
        /* 47 */ wrap(47, "\"# \\u00E9\"", ""),
        /* 48 */ wrap(48, "\"# \\U00e9\"", ""),
        /* 49 */ wrap(49, "\"#\"", ",\"n\":nul"),
        /* 50 */ "data: \u{a0}{\"choices\":[{\"delta\":{\"content\":\"50\"}}]}\u{a0}".to_string(),
        /* 51 */ " \t data: {\"choices\":[{\"delta\":{\"content\":\"51\"}}]}".to_string(),
        /* 52 */ "data:{\"choices\":[{\"delta\":{\"content\":\"52\"}}]}".to_string(),
        /* 53 */ "data : {\"choices\":[{\"delta\":{\"content\":\"53\"}}]}".to_string(),
        /* 54 */ "DATA: {\"choices\":[{\"delta\":{\"content\":\"54\"}}]}".to_string(),
        /* 55 */ "data: {\"choices\":5,\"choices\":[{\"delta\":{\"content\":\"55\"}}]}".to_string(),
        /* 56 */ wrap(56, "\"#\"", ",\"n\":[1E400,-0,1e5,1E+5,0.0e-0]"),
        /* 57 */ wrap(57, "\"# \u{2028} \u{e9}\"", ""),
        /* 58 */ format!("{}\r", wrap(58, "\"#\"", "")),
        /* 59 */ "data:".to_string(),
        /* 60 */ "data: ".to_string(),
        /* 61 */ "data:\u{301}{\"choices\":[{\"delta\":{\"content\":\"61\"}}]}".to_string(),
        /* 62 */ wrap(62, "\"#\"", ",\"junk\":\"\\ud83d\""),
        /* 63 */ wrap(63, "\"#\"", ",\"junk\":\"a\tb\""),
        /* 64 */ wrap(64, "\"#\"", ",\"\\q\":1"),
        /* 65 */ wrap(65, "\"#\"", ",\"n\":-01,\"m\":1e"),
        /* 66 */ wrap(66, "\"#\"", ",\"n\":12345678901234567890123456789012345678901234567890"),
        /* 67 */ wrap(67, "\"#\"", ",\"n\":truefalse"),
        /* 68 */ wrap(68, "\"#\"", ",\"n\":1 2"),
        /* 69 */ wrap(69, "\"#\"", ",\"n\":{\"a\":\"\\q\",\"b\":01}"),
        /* 70 */ "data: {\"choices\":[{\"delta\":{\"content\":\"70\"},\"n\":01}]}".to_string(),
        /* 71 */ "data: {\"choices\":[{\"delta\":{\"content\":\"71\",\"n\":\"\\q\"}}]}".to_string(),
        /* 72 */ ": data: {\"choices\":[{\"delta\":{\"content\":\"72\"}}]}".to_string(),
        /* 73 */ "event: data: {\"choices\":[{\"delta\":{\"content\":\"73\"}}]}".to_string(),
        /* 74 */ "data: \"74\"".to_string(),
        /* 75 */ "data: {\"choices\":[{\"delta\":{\"content\":\"75\"}}]}\u{0}".to_string(),
        /* 76 */ "data: {\"choices\":[{\"delta\":{\"content\":\"76\"}}],\"a\":1,\"a\":2}".to_string(),
        /* 77 */ "data: {\"choices\":[{\"delta\":{\"content\":\"77\"}}]".to_string(),
        /* 78 */ "data: {\"choices\":[{\"delta\":{\"content\":\"78\"}}],}".to_string(),
        /* 79 */ wrap(79, "\"#\"", ",\"n\":1e+,\"m\":-.5"),
    ];
    payloads.push("data: [DONE]  ".to_string());
    payloads.push(wrap(999, "\"after done\"", ""));
    payloads
}

fn anthropic_edge_lines() -> Vec<String> {
    let delta = |text: &str| {
        format!("data: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{text}\"}}}}")
    };
    vec![
        "event: message_start".to_string(),
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"usage\":{\"input_tokens\":3}}}".to_string(),
        String::new(),
        "event: ping".to_string(),
        "data: {\"type\":\"ping\"}".to_string(),
        "event: content_block_start".to_string(),
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}".to_string(),
        delta("A0"),
        "data: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"A1 no delta type\"}}".to_string(),
        "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\",\"text\":\"A2\"}}".to_string(),
        "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":null}}".to_string(),
        "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":4}}".to_string(),
        "data: {\"delta\":{\"type\":\"text_delta\",\"text\":\"A5 no type\"}}".to_string(),
        "data: {\"type\":5,\"delta\":{\"type\":\"text_delta\",\"text\":\"A6\"}}".to_string(),
        "data: {\"type\":\"message_delta\",\"delta\":null}".to_string(),
        "data: {\"type\":\"content_block_delta\",\"delta\":\"A8\"}".to_string(),
        "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"\"}}".to_string(),
        "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"A10a\"},\"delta\":{\"type\":\"text_delta\",\"text\":\"A10b\"}}".to_string(),
        "data: {\"type\":\"other\",\"delta\":{\"type\":\"text_delta\",\"text\":\"A11\"}}".to_string(),
        "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":null,\"text\":\"A12\"}}".to_string(),
        "data: [DONE]".to_string(),
        "data:".to_string(),
        "data: {\"type\":\"message_stop\",\"delta\":5}".to_string(),
        delta("A13 after a stop that does not decode"),
        "data: {\"type\":\"Message_stop\"}".to_string(),
        delta("A14 \\u00e9 \\ud83d\\ude00 \u{3b3}"),
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":9}}".to_string(),
        "event: message_stop".to_string(),
        "data: {\"type\":\"message_stop\"}".to_string(),
        delta("after stop"),
    ]
}

fn gemini_edge_lines() -> Vec<String> {
    vec![
        "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"G0\"}]},\"index\":0}],\"usageMetadata\":{\"totalTokenCount\":3}}".to_string(),
        String::new(),
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"G1a\"},{\"text\":\"G1b\"},{},{\"text\":null},{\"thought\":true,\"text\":\"G1c\"}]}}]}".to_string(),
        "data: {\"candidates\":[]}".to_string(),
        "data: {\"usageMetadata\":{}}".to_string(),
        "data: {\"candidates\":null}".to_string(),
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"G5 first\"}]}},{\"content\":{\"parts\":[{\"text\":\"second\"}]}}]}".to_string(),
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"G6\"}]}},{\"content\":5}]}".to_string(),
        "data: {\"candidates\":[{\"content\":{\"parts\":null}}]}".to_string(),
        "data: {\"candidates\":[{\"content\":{}}]}".to_string(),
        "data: {\"candidates\":[{\"content\":null,\"finishReason\":\"STOP\"}]}".to_string(),
        "data: {\"candidates\":[{\"finishReason\":\"SAFETY\"}]}".to_string(),
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":11}]}}]}".to_string(),
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"\"},{\"text\":\"\"}]}}]}".to_string(),
        "data: {\"candidates\":[{\"content\":{\"parts\":[\"G13\"]}}]}".to_string(),
        "data: {\"candidates\":[null]}".to_string(),
        "data: {\"candidates\":{\"content\":{\"parts\":[{\"text\":\"G15\"}]}}}".to_string(),
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"G16a\",\"text\":\"G16b\"}]}}]}".to_string(),
        "data: {\"candidates\":[{\"content\":{\"parts\":{\"text\":\"G17\"}}}]}".to_string(),
        "data: {\"candidates\":[{\"content\":[]}]}".to_string(),
        "data: [DONE]".to_string(),
        "data:   ".to_string(),
        ": keep-alive".to_string(),
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\" G18 \\n \u{3b3}\u{3b5}\u{3b9}\u{3ac} \"}]}}]}".to_string(),
    ]
}

/// A redirect to `/elsewhere?x=1`, then (second connection) a plain stream.
fn redirect(status: &str) -> Vec<Script> {
    let head = format!("HTTP/1.1 {status}\r\nLocation: /elsewhere?x=1\r\nContent-Length: 0\r\n\r\n");
    vec![
        Script::new(vec![Step::Send(head.into_bytes())], Finish::Close),
        sse(&[oa("redirected").as_bytes(), b"data: [DONE]\n\n"]),
    ]
}

pub fn all() -> Vec<Scenario> {
    let mut list: Vec<Scenario> = Vec::new();

    // ---- OpenAI-compatible family: the stream ---------------------------

    // Chunks cut inside a JSON payload, inside a multi-byte character and
    // between CR and LF; comment, event and blank lines; an empty delta;
    // `[DONE]`, and data after it.
    let mut s = Scenario::new(
        "openai-basic",
        openai(),
        vec![sse(&[
            b": stream opened\n\ndata: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\ndata: {\"choices\":[{\"del",
            b"ta\":{\"content\":\"Hel\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"lo \xce",
            b"\xb3\xce\xb5\xce\xb9\xce\xac \xf0\x9f",
            b"\x98\x80\"}}]}\r",
            b"\n\r\nevent: note\nid: 7\nretry: 100\ndata: {\"choices\":[{\"delta\":{\"content\":\"\"}}]}\n",
            b"data: {\"choices\":[{\"delta\":{\"content\":\" world\"},\"finish_reason\":null}],\"usage\":null}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"after done\"}}]}\n\n",
        ])],
    );
    s.system = "System with \"quotes\", a </tag>, a back\\slash, a tab\t, a newline\n, \u{1} control, \u{7f} DEL, \u{3b3}\u{3b5}\u{3b9}\u{3ac} and \u{1f600} and \u{2028}.";
    s.user = "User / question?\r\n\u{0}end";
    list.push(s);

    // No `[DONE]`, no chunking: the body ends when the server closes, and
    // its last line has no newline.
    list.push(Scenario::new(
        "openai-close-delimited",
        openai(),
        vec![Script::pieces(&[
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            oa("one").as_bytes(),
            b"data: {\"choices\":[{\"delta\":{\"content\":\"last line without newline\"}}]}",
        ])],
    ));

    let body = format!("{}{}data: [DONE]\n\n", oa("with"), oa(" length"));
    list.push(Scenario::new(
        "openai-content-length",
        openai(),
        vec![Script::pieces(&[&response("200 OK", "text/event-stream", body.as_bytes())])],
    ));

    // One byte per write.
    let body = format!("{}{}data: [DONE]\n\n", oa("drip \u{3b3}"), oa("drop"));
    let mut steps = vec![Step::Send(SSE_HEAD.to_vec())];
    for byte in chunk(body.as_bytes()) {
        steps.push(Step::Send(vec![byte]));
        steps.push(Step::Sleep(1));
    }
    steps.push(Step::Send(LAST_CHUNK.to_vec()));
    list.push(Scenario::new("openai-byte-by-byte", openai(), vec![Script::new(steps, Finish::Close)]));

    list.push(Scenario::new("openai-json-edge-cases", openai(), vec![sse_lines(&openai_json_edge_lines())]));

    // `[DONE]` followed by a carriage return only (no line feed): not a
    // terminator, and the stream ends with the body.
    list.push(Scenario::new(
        "openai-done-variants",
        openai(),
        vec![sse(&[
            oa("a").as_bytes(),
            b"data: [done]\ndata: [DONE]x\ndata: \"[DONE]\"\n",
            oa("b").as_bytes(),
            b"data: [DONE]\r",
        ])],
    ));

    // An empty 200.
    list.push(Scenario::new(
        "openai-empty-200",
        openai(),
        vec![Script::pieces(&[&response("200 OK", "text/event-stream", b"")])],
    ));

    // 204 is a success for `(200..<300)`.
    list.push(Scenario::new(
        "openai-204",
        openai(),
        vec![Script::pieces(&[b"HTTP/1.1 204 No Content\r\n\r\n"])],
    ));

    // A gzip-compressed body (URLSession decodes it).
    let mut gz = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Encoding: gzip\r\nContent-Length: 84\r\n\r\n".to_vec();
    gz.extend_from_slice(&GZIPPED_SSE);
    list.push(Scenario::new("openai-gzip", openai(), vec![Script::pieces(&[&gz])]));

    // ---- OpenAI-compatible family: error statuses ------------------------

    list.push(Scenario::new(
        "openai-401-json",
        openai(),
        vec![Script::pieces(&[&response(
            "401 Unauthorized",
            "application/json",
            b"{\n  \"error\": {\n    \"message\": \"Incorrect API key provided: sk-test-123.\",\n    \"type\": \"invalid_request_error\",\n    \"code\": \"invalid_api_key\"\n  }\n}\n",
        )])],
    ));
    list.push(Scenario::new(
        "openai-500-long-text",
        openai(),
        vec![Script::pieces(&[&response(
            "500 Internal Server Error",
            "text/plain",
            "0123456789".repeat(500).as_bytes(),
        )])],
    ));
    // Exactly 2049 and 2048 bytes, and a multi-byte character cut by the limit.
    list.push(Scenario::new(
        "openai-502-2049-bytes",
        openai(),
        vec![Script::pieces(&[&response("502 Bad Gateway", "text/plain", "x".repeat(2049).as_bytes())])],
    ));
    list.push(Scenario::new(
        "openai-503-2048-bytes",
        openai(),
        vec![Script::pieces(&[&response("503 Service Unavailable", "text/plain", "y".repeat(2048).as_bytes())])],
    ));
    list.push(Scenario::new(
        "openai-429-cut-character",
        openai(),
        vec![Script::pieces(&[&response(
            "429 Too Many Requests",
            "text/plain; charset=utf-8",
            format!("{}\u{3b3}\u{3b3}", "z".repeat(2048)).as_bytes(),
        )])],
    ));
    list.push(Scenario::new(
        "openai-404-empty",
        openai(),
        vec![Script::pieces(&[&response("404 Not Found", "text/plain", b"")])],
    ));
    list.push(Scenario::new(
        "openai-400-invalid-utf8",
        openai(),
        vec![Script::pieces(&[&response(
            "400 Bad Request",
            "application/octet-stream",
            b"bad \xff\xe2\x82 \xed\xa0\x80 \xc0\xaf \xf0\x9f\x98 end",
        )])],
    ));
    // An error body that arrives chunked, in pieces.
    let mut steps = vec![Step::Send(
        b"HTTP/1.1 403 Forbidden\r\nContent-Type: text/html\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec(),
    )];
    for piece in ["<html>", "denied \u{3b3}", "</html>\n"] {
        steps.push(Step::Sleep(20));
        steps.push(Step::Send(chunk(piece.as_bytes())));
    }
    steps.push(Step::Send(LAST_CHUNK.to_vec()));
    list.push(Scenario::new("openai-403-chunked-html", openai(), vec![Script::new(steps, Finish::Close)]));
    // An error body cut off by the connection closing.
    list.push(Scenario::new(
        "openai-500-body-cut-off",
        openai(),
        vec![Script::pieces(&[
            b"HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/plain\r\nContent-Length: 100\r\n\r\npartial",
        ])],
    ));
    // A redirect status without a Location is not followed.
    list.push(Scenario::new(
        "openai-300-no-location",
        openai(),
        vec![Script::pieces(&[&response("300 Multiple Choices", "text/plain", b"choose")])],
    ));

    // ---- OpenAI-compatible family: the connection ------------------------

    // Chunked, and the server closes without the last chunk.
    list.push(Scenario::new(
        "openai-chunked-closed-early",
        openai(),
        vec![Script::pieces(&[SSE_HEAD, &chunk(format!("{}data: {{\"choi", oa("before")).as_bytes())])],
    ));
    // Chunked, closed in the middle of a chunk.
    let mut cut = b"40\r\n".to_vec();
    cut.extend_from_slice(oa("in a cut chunk").as_bytes());
    list.push(Scenario::new(
        "openai-chunked-closed-mid-chunk",
        openai(),
        vec![Script::pieces(&[SSE_HEAD, &chunk(oa("before").as_bytes()), &cut])],
    ));
    // Chunked, connection reset.
    list.push(Scenario::new(
        "openai-chunked-reset",
        openai(),
        vec![Script::new(
            vec![
                Step::Send(SSE_HEAD.to_vec()),
                Step::Send(chunk(oa("before").as_bytes())),
                Step::Sleep(300),
            ],
            Finish::Reset,
        )],
    ));
    // A body shorter than its Content-Length.
    let mut short = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 1000\r\n\r\n".to_vec();
    short.extend_from_slice(oa("before").as_bytes());
    list.push(Scenario::new(
        "openai-content-length-short",
        openai(),
        vec![Script::new(vec![Step::Send(short), Step::Sleep(300)], Finish::Close)],
    ));
    // Closed before any response.
    list.push(Scenario::new(
        "openai-closed-before-response",
        openai(),
        vec![Script::new(vec![], Finish::Close)],
    ));
    // Not HTTP.
    list.push(Scenario::new(
        "openai-garbage-response",
        openai(),
        vec![Script::pieces(&[b"SSH-2.0-OpenSSH_9.9\r\n\r\n"])],
    ));
    // Nobody listens on the port.
    list.push(Scenario::new(
        "openai-connection-refused",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "openai"),
            ("OPENAI_API_KEY", "k"),
            ("OPENAI_BASE_URL", "http://127.0.0.1:1/v1"),
        ]),
        vec![],
    ));
    // The name does not resolve.
    list.push(Scenario::new(
        "openai-host-not-found",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "openai"),
            ("OPENAI_API_KEY", "k"),
            ("OPENAI_BASE_URL", "http://no-such-host.invalid/v1"),
        ]),
        vec![],
    ));
    // TLS asked of a server that speaks plain HTTP.
    let mut s = Scenario::new(
        "openai-https-to-plain-server",
        openai(),
        vec![Script::pieces(&[b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n"])],
    );
    s.https = true;
    list.push(s);
    // Nothing arrives within the request timeout: no response at all …
    let mut s = Scenario::new(
        "openai-timeout-no-response",
        openai(),
        vec![Script::new(vec![Step::Sleep(2500)], Finish::Close)],
    );
    s.timeout = Some(1.0);
    list.push(s);
    // … and silence in the middle of the body.
    let mut s = Scenario::new(
        "openai-timeout-mid-body",
        openai(),
        vec![Script::new(
            vec![Step::Send(SSE_HEAD.to_vec()), Step::Send(chunk(oa("before").as_bytes())), Step::Sleep(2500)],
            Finish::Close,
        )],
    );
    s.timeout = Some(1.0);
    list.push(s);
    // Slow but never silent for the whole timeout: no error.
    let mut steps = vec![Step::Send(SSE_HEAD.to_vec())];
    for word in ["slow", " but", " alive"] {
        steps.push(Step::Sleep(600));
        steps.push(Step::Send(chunk(oa(word).as_bytes())));
    }
    steps.push(Step::Send(chunk(b"data: [DONE]\n\n")));
    steps.push(Step::Send(LAST_CHUNK.to_vec()));
    let mut s = Scenario::new("openai-slow-within-timeout", openai(), vec![Script::new(steps, Finish::Close)]);
    s.timeout = Some(1.0);
    list.push(s);

    // ---- Cancellation ------------------------------------------------------

    let five: String = (1..=5).map(|i| oa(&format!("t{i}"))).collect();
    let hold = || Script::new(vec![Step::Send(SSE_HEAD.to_vec()), Step::Send(chunk(five.as_bytes()))], Finish::Hold);
    let mut s = Scenario::new("openai-cancel-after-first-token", openai(), vec![hold()]);
    s.cancel_after = Some(1);
    s.cancel_settle_ms = 300;
    list.push(s);
    let mut s = Scenario::new("openai-cancel-after-all-tokens", openai(), vec![hold()]);
    s.cancel_after = Some(5);
    s.cancel_settle_ms = 100;
    list.push(s);

    // ---- Redirects -----------------------------------------------------------

    list.push(Scenario::new("openai-redirect-301", openai(), redirect("301 Moved Permanently")));
    list.push(Scenario::new("openai-redirect-302", openai(), redirect("302 Found")));
    list.push(Scenario::new("openai-redirect-303", openai(), redirect("303 See Other")));
    list.push(Scenario::new("openai-redirect-307", openai(), redirect("307 Temporary Redirect")));
    list.push(Scenario::new("openai-redirect-308", openai(), redirect("308 Permanent Redirect")));

    // ---- The other OpenAI-compatible providers ------------------------------

    let simple = || sse(&[oa("ok").as_bytes(), b"data: [DONE]\n\n"]);
    let fail = || Script::pieces(&[&response("418 I'm a teapot", "text/plain", b"short and stout")]);

    list.push(Scenario::new(
        "openai-default-model-and-custom-model",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", " OpenAI "),
            ("OPENAI_API_KEY", " sk-padded \n"),
            ("OPENAI_BASE_URL", "{BASE}/custom/v1/"),
            ("UNTYPE_STUDIO_ASK_MODEL", "gpt-5.1/preview x"),
        ]),
        vec![simple()],
    ));
    list.push(Scenario::new(
        "azure-openai-v1",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "azure-openai"),
            ("AZURE_OPENAI_API_KEY", "azure-key"),
            ("AZURE_OPENAI_ENDPOINT", "{BASE}/"),
            ("AZURE_OPENAI_DEPLOYMENT", "my-deployment"),
        ]),
        vec![simple()],
    ));
    list.push(Scenario::new(
        "azure-openai-legacy-api-version",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "azure"),
            ("AZURE_OPENAI_API_KEY", "azure-key"),
            ("AZURE_OPENAI_ENDPOINT", "{BASE}/base%20path/?ignored=1"),
            ("AZURE_OPENAI_DEPLOYMENT", "my deployment"),
            ("AZURE_OPENAI_API_VERSION", "2024-06-01"),
        ]),
        vec![simple()],
    ));
    list.push(Scenario::new(
        "azure-openai-legacy-model-override",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "azure_openai"),
            ("AZURE_OPENAI_API_KEY", "azure-key"),
            ("AZURE_OPENAI_ENDPOINT", "{BASE}"),
            ("AZURE_OPENAI_DEPLOYMENT", "dep"),
            ("AZURE_OPENAI_API_VERSION", "2025-01-01-preview&x=y z"),
            ("UNTYPE_STUDIO_ASK_MODEL", "gpt-4o%20x/\u{3b3}?#"),
        ]),
        vec![simple()],
    ));
    list.push(Scenario::new(
        "azure-openai-error",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "azure-openai"),
            ("AZURE_OPENAI_API_KEY", "azure-key"),
            ("AZURE_OPENAI_ENDPOINT", "{BASE}"),
            ("AZURE_OPENAI_DEPLOYMENT", "dep"),
        ]),
        vec![fail()],
    ));
    list.push(Scenario::new(
        "azure-ai-inference-default-version",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "azure-ai-inference"),
            ("AZURE_AI_INFERENCE_KEY", "foundry-key"),
            ("AZURE_AI_INFERENCE_ENDPOINT", "{BASE}/models/"),
            ("UNTYPE_STUDIO_ASK_MODEL", "Phi-4"),
        ]),
        vec![simple()],
    ));
    list.push(Scenario::new(
        "azure-ai-inference-foundry-aliases",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "foundry"),
            ("ANTHROPIC_FOUNDRY_API_KEY", "foundry-alias-key"),
            ("ANTHROPIC_FOUNDRY_ENDPOINT", "{BASE}/anthropic?keep=no"),
            ("AZURE_AI_INFERENCE_API_VERSION", "2025-04-01"),
            ("UNTYPE_STUDIO_ASK_MODEL", "claude-sonnet"),
        ]),
        vec![simple()],
    ));
    list.push(Scenario::new(
        "azure-ai-inference-error",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "azure_ai_inference"),
            ("AZURE_AI_INFERENCE_KEY", "foundry-key"),
            ("AZURE_AI_INFERENCE_ENDPOINT", "{BASE}"),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
        ]),
        vec![fail()],
    ));
    list.push(Scenario::new(
        "ollama",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "ollama"),
            ("OLLAMA_HOST", "{BASE}"),
            ("UNTYPE_STUDIO_ASK_MODEL", "llama3.2:3b"),
            ("OPENAI_API_KEY", "must-not-be-sent"),
        ]),
        vec![simple()],
    ));
    list.push(Scenario::new(
        "ollama-error",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "ollama"),
            ("OLLAMA_HOST", "{BASE}/"),
            ("UNTYPE_STUDIO_ASK_MODEL", "missing-model"),
        ]),
        vec![Script::pieces(&[&response(
            "404 Not Found",
            "application/json",
            b"{\"error\":{\"message\":\"model \\\"missing-model\\\" not found, try pulling it first\",\"type\":\"api_error\"}}",
        )])],
    ));
    list.push(Scenario::new(
        "litellm-with-key",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"),
            ("LITELLM_PROXY_URL", "{BASE}/v1"),
            ("LITELLM_API_KEY", "sk-litellm"),
            ("UNTYPE_STUDIO_ASK_MODEL", "anthropic/claude"),
        ]),
        vec![simple()],
    ));
    list.push(Scenario::new(
        "litellm-api-base-alias-without-key",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"),
            ("LITELLM_API_BASE", "{BASE}"),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
        ]),
        vec![simple()],
    ));
    list.push(Scenario::new(
        "litellm-error",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"),
            ("LITELLM_PROXY_URL", "{BASE}"),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
        ]),
        vec![fail()],
    ));
    // A base URL that `URL(string:)` accepts and URLSession cannot load.
    list.push(Scenario::new(
        "litellm-unsupported-url",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"),
            ("LITELLM_PROXY_URL", "localhost:4000"),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
        ]),
        vec![],
    ));
    list.push(Scenario::new(
        "mlx",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "mlx-lm"),
            ("MLX_BASE_URL", "{BASE}/v1"),
            ("UNTYPE_STUDIO_ASK_MODEL", "mlx-community/Qwen3-4B"),
        ]),
        vec![simple()],
    ));
    list.push(Scenario::new(
        "mlx-error",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "mlx"),
            ("MLX_BASE_URL", "{BASE}/v1"),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
        ]),
        vec![fail()],
    ));

    // ---- Anthropic --------------------------------------------------------------

    let mut s = Scenario::new(
        "anthropic-basic",
        anthropic(),
        vec![sse(&[
            b"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"role\":\"assistant\",\"content\":[]}}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\nevent: ping\ndata: {\"type\": \"ping\"}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_de",
            b"lta\",\"text\":\"Hello\"}}\n\nevent: content_block_delta\r\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\" \xce\xb3\xce\xb5\xce\xb9\xce\xac\"}}\r\n\r\n",
            b"event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"after stop\"}}\n\n",
        ])],
    );
    s.system = "System with \"quotes\", a </tag> and \u{3b3}.";
    s.user = "User\nquestion / two";
    list.push(s);
    list.push(Scenario::new("anthropic-edge-cases", anthropic(), vec![sse_lines(&anthropic_edge_lines())]));
    // No message_stop: the stream ends with the body.
    list.push(Scenario::new(
        "anthropic-no-stop-close-delimited",
        anthropic(),
        vec![Script::pieces(&[
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            b"data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"one\"}}\n\n",
            b"data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"two\"}}",
        ])],
    ));
    let mut s = Scenario::new(
        "anthropic-version-from-environment",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "claude"),
            ("ANTHROPIC_API_KEY", "sk-ant-test"),
            ("ANTHROPIC_BASE_URL", "{BASE}"),
            ("UNTYPE_STUDIO_ASK_MODEL", "claude-opus-4-5"),
            ("ANTHROPIC_VERSION", "ignored: only the process environment counts"),
        ]),
        vec![sse(&[b"data: {\"type\":\"message_stop\"}\n\n"])],
    );
    s.anthropic_version = Some("2024-10-22");
    list.push(s);
    list.push(Scenario::new(
        "anthropic-400-json",
        anthropic(),
        vec![Script::pieces(&[&response(
            "400 Bad Request",
            "application/json",
            b"{\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"max_tokens: Field required\"}}",
        )])],
    ));
    list.push(Scenario::new(
        "anthropic-529-long-html",
        anthropic(),
        vec![Script::pieces(&[&response(
            "529 Overloaded",
            "text/html",
            format!("<html>{}</html>", "overloaded ".repeat(300)).as_bytes(),
        )])],
    ));
    list.push(Scenario::new(
        "anthropic-chunked-closed-early",
        anthropic(),
        vec![Script::pieces(&[
            SSE_HEAD,
            &chunk(b"data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"before\"}}\n\ndata: {\"type\":\"mess"),
        ])],
    ));
    let mut short = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 1000\r\n\r\n".to_vec();
    short.extend_from_slice(b"data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"before\"}}\n\n");
    list.push(Scenario::new(
        "anthropic-content-length-short",
        anthropic(),
        vec![Script::new(vec![Step::Send(short), Step::Sleep(300)], Finish::Close)],
    ));
    let three = "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"a\"}}\n\n".repeat(3);
    let mut s = Scenario::new(
        "anthropic-cancel-after-first-token",
        anthropic(),
        vec![Script::new(vec![Step::Send(SSE_HEAD.to_vec()), Step::Send(chunk(three.as_bytes()))], Finish::Hold)],
    );
    s.cancel_after = Some(1);
    s.cancel_settle_ms = 300;
    list.push(s);

    // ---- Gemini ---------------------------------------------------------------------

    let mut s = Scenario::new(
        "gemini-basic",
        gemini(),
        vec![sse(&[
            b"data: {\"candidates\": [{\"content\": {\"parts\": [{\"text\": \"Hel\"}],\"role\": \"model\"},\"index\": 0}],\"usageMetadata\": {\"promptTokenCount\": 4},\"modelVersion\": \"gemini-2.5-flash\"}\r\n\r\ndata: {\"candidates\": [{\"content\": {\"parts\": [{\"text\": \"lo \xce\xb3",
            b"\xce\xb5\"},{\"text\": \" world\"}],\"role\": \"model\"},\"finishReason\": \"STOP\",\"index\": 0}]}\r\n\r\n",
        ])],
    );
    s.system = "System with \"quotes\", a </tag> and \u{3b3}.";
    s.user = "User\nquestion / two";
    list.push(s);
    list.push(Scenario::new("gemini-edge-cases", gemini(), vec![sse_lines(&gemini_edge_lines())]));
    list.push(Scenario::new(
        "gemini-key-alias-model-and-query",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "gemini"),
            ("GEMINI_API_KEY", "key with &=+%/? \u{3b3}"),
            ("GOOGLE_BASE_URL", "{BASE}/v1beta/?existing=1&b=two%20words"),
            ("UNTYPE_STUDIO_ASK_MODEL", "tuned/my model%20x"),
        ]),
        vec![sse(&[b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"ok\"}]}}]}\n\n"])],
    ));
    list.push(Scenario::new(
        "gemini-close-delimited-last-line",
        gemini(),
        vec![Script::pieces(&[
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"one\"}]}}]}\r\n\r\n",
            b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"two\"}]}}]}",
        ])],
    ));
    list.push(Scenario::new(
        "gemini-403-json",
        gemini(),
        vec![Script::pieces(&[&response(
            "403 Forbidden",
            "application/json; charset=UTF-8",
            b"{\n  \"error\": {\n    \"code\": 403,\n    \"message\": \"Method doesn't allow unregistered callers.\",\n    \"status\": \"PERMISSION_DENIED\"\n  }\n}\n",
        )])],
    ));
    list.push(Scenario::new(
        "gemini-503-text",
        gemini(),
        vec![Script::pieces(&[&response("503 Service Unavailable", "text/plain", b"upstream connect error")])],
    ));
    list.push(Scenario::new(
        "gemini-chunked-closed-early",
        gemini(),
        vec![Script::pieces(&[
            SSE_HEAD,
            &chunk(b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"before\"}]}}]}\n\ndata: {\"cand"),
        ])],
    ));
    // A config without a key (the resolver never gives one).
    list.push(Scenario::new(
        "gemini-no-key",
        Setup::Config {
            provider: "google",
            model: "gemini-2.5-flash",
            endpoint: "{BASE}/v1beta",
            api_key: None,
            azure_api_version: None,
        },
        vec![],
    ));
    let three = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"a\"}]}}]}\n\n".repeat(3);
    let mut s = Scenario::new(
        "gemini-cancel-after-first-token",
        gemini(),
        vec![Script::new(vec![Step::Send(SSE_HEAD.to_vec()), Step::Send(chunk(three.as_bytes()))], Finish::Hold)],
    );
    s.cancel_after = Some(1);
    s.cancel_settle_ms = 300;
    list.push(s);

    more(&mut list);
    list
}

const DEFLATED_ZLIB: [u8; 70] = [
    120, 156, 75, 73, 44, 73, 180, 82, 168, 86, 74, 206, 200, 207, 76, 78, 45, 86, 178, 138, 174, 86, 74, 73, 205, 41,
    73, 84, 178, 2, 10, 230, 231, 149, 164, 230, 149, 40, 89, 1, 133, 210, 114, 18, 75, 82, 83, 148, 106, 107, 99, 107,
    185, 184, 82, 192, 186, 162, 93, 252, 253, 92, 99, 185, 184, 0, 40, 35, 22, 105,
];
const DEFLATED_RAW: [u8; 64] = [
    75, 73, 44, 73, 180, 82, 168, 86, 74, 206, 200, 207, 76, 78, 45, 86, 178, 138, 174, 86, 74, 73, 205, 41, 73, 84,
    178, 2, 10, 230, 231, 149, 164, 230, 149, 40, 89, 1, 133, 210, 114, 18, 75, 82, 83, 148, 106, 107, 99, 107, 185,
    184, 82, 192, 186, 162, 93, 252, 253, 92, 99, 185, 184, 0,
];

/// Scenarios added after the first recording: how URLSession treats the
/// rarer shapes of a response.
fn more(list: &mut Vec<Scenario>) {
    let head_of = |status: &str| {
        format!("HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n")
            .into_bytes()
    };
    let before = chunk(oa("before").as_bytes());

    // ---- Not HTTP ----------------------------------------------------------
    let mut garbage = b"SSH-2.0-OpenSSH_9.9\r\n".to_vec();
    garbage.extend_from_slice(oa("inside garbage").as_bytes());
    list.push(Scenario::new("openai-garbage-with-data-line", openai(), vec![Script::pieces(&[&garbage])]));
    list.push(Scenario::new(
        "openai-garbage-data-line-first",
        openai(),
        vec![Script::pieces(&[oa("no head at all").as_bytes()])],
    ));
    list.push(Scenario::new(
        "openai-garbage-status-line-only",
        openai(),
        vec![Script::pieces(&[b"HTTP/1.1 200 OK\r\n"])],
    ));
    list.push(Scenario::new(
        "openai-garbage-bad-version",
        openai(),
        vec![Script::pieces(&[b"HTTP/9.9 200 OK\r\nContent-Type: text/event-stream\r\n\r\n", oa("v99").as_bytes()])],
    ));
    list.push(Scenario::new(
        "openai-garbage-bad-status",
        openai(),
        vec![Script::pieces(&[b"HTTP/1.1 abc OK\r\nContent-Type: text/event-stream\r\n\r\n", oa("abc").as_bytes()])],
    ));

    // ---- Framing -------------------------------------------------------------
    // HTTP/1.0, no length: the body ends when the connection closes.
    list.push(Scenario::new(
        "openai-http10-until-close",
        openai(),
        vec![Script::pieces(&[
            b"HTTP/1.0 200 OK\r\nContent-Type: text/event-stream\r\n\r\n",
            oa("one").as_bytes(),
            oa("two").as_bytes(),
        ])],
    ));
    // HTTP/1.1, neither length nor chunking.
    list.push(Scenario::new(
        "openai-http11-until-close",
        openai(),
        vec![Script::pieces(&[
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            oa("one").as_bytes(),
        ])],
    ));
    // An interim response first.
    list.push(Scenario::new(
        "openai-100-continue-first",
        openai(),
        vec![Script::pieces(&[b"HTTP/1.1 100 Continue\r\n\r\n", SSE_HEAD, &before, LAST_CHUNK])],
    ));
    // Header names in odd case, chunk extensions, upper-case hex, trailers.
    let text = oa("extended");
    let mut body = format!("{:X};name=value\r\n", text.len()).into_bytes();
    body.extend_from_slice(text.as_bytes());
    body.extend_from_slice(b"\r\n0\r\nX-Trailer: yes\r\n\r\n");
    list.push(Scenario::new(
        "openai-chunk-extensions-and-trailers",
        openai(),
        vec![Script::pieces(&[
            b"HTTP/1.1 200 OK\r\ncontent-TYPE: text/event-stream\r\ntransfer-ENCODING:   Chunked  \r\n\r\n",
            &body,
        ])],
    ));
    // Bytes after the Content-Length are not part of the body.
    let one = oa("counted");
    let mut over = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n", one.len())
        .into_bytes();
    over.extend_from_slice(one.as_bytes());
    over.extend_from_slice(oa("beyond the length").as_bytes());
    list.push(Scenario::new("openai-bytes-after-content-length", openai(), vec![Script::pieces(&[&over])]));

    // The same oddities one at a time.
    list.push(Scenario::new(
        "openai-header-names-odd-case",
        openai(),
        vec![Script::pieces(&[
            b"HTTP/1.1 200 OK\r\ncontent-TYPE: text/event-stream\r\ntransfer-ENCODING:   Chunked  \r\n\r\n",
            &before,
            LAST_CHUNK,
        ])],
    ));
    let text = oa("with an extension");
    let mut body = format!("{:x};name=value\r\n", text.len()).into_bytes();
    body.extend_from_slice(text.as_bytes());
    body.extend_from_slice(b"\r\n");
    list.push(Scenario::new(
        "openai-chunk-extension",
        openai(),
        vec![Script::pieces(&[SSE_HEAD, &body, LAST_CHUNK])],
    ));
    let text = oa("upper-case hex size, a longer one");
    assert_eq!(format!("{:X}", text.len()), "4F");
    let mut body = b"4F\r\n".to_vec();
    body.extend_from_slice(text.as_bytes());
    body.extend_from_slice(b"\r\n");
    list.push(Scenario::new(
        "openai-chunk-size-upper-case",
        openai(),
        vec![Script::pieces(&[SSE_HEAD, &body, LAST_CHUNK])],
    ));
    list.push(Scenario::new(
        "openai-chunk-trailer",
        openai(),
        vec![Script::pieces(&[SSE_HEAD, &before, b"0\r\nX-Trailer: yes\r\n\r\n"])],
    ));
    let mut both = b"HTTP/1.1 500 Oops\r\nContent-Type: text/plain\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
    both.extend_from_slice(&chunk(b"both, on an error"));
    both.extend_from_slice(LAST_CHUNK);
    list.push(Scenario::new("openai-length-and-chunked-500", openai(), vec![Script::pieces(&[&both])]));
    // A head that never ends.
    list.push(Scenario::new(
        "openai-head-cut-in-headers",
        openai(),
        vec![Script::pieces(&[b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Half: he"])],
    ));
    list.push(Scenario::new(
        "openai-head-cut-in-headers-500",
        openai(),
        vec![Script::pieces(&[b"HTTP/1.1 500 Oops\r\nContent-Type: text/plain\r\n"])],
    ));
    list.push(Scenario::new("openai-head-two-bytes", openai(), vec![Script::pieces(&[b"HT"])]));
    // Bare line feeds in the head.
    list.push(Scenario::new(
        "openai-head-bare-line-feeds",
        openai(),
        vec![Script::pieces(&[b"HTTP/1.1 200 OK\nContent-Type: text/event-stream\n\n", oa("lf head").as_bytes()])],
    ));
    // Status lines of unusual shape.
    for (name, line) in [
        ("openai-status-no-reason", "HTTP/1.1 200"),
        ("openai-status-four-digits", "HTTP/1.1 2000 OK"),
        ("openai-status-two-digits", "HTTP/1.1 20 OK"),
        ("openai-status-999", "HTTP/1.1 999 Odd"),
        ("openai-status-099", "HTTP/1.1 099 Odd"),
        ("openai-status-lower-case-http", "http/1.1 200 OK"),
        ("openai-status-http2-claimed", "HTTP/2 200 OK"),
        ("openai-status-garbage-500-shape", "HELLO 500 there"),
    ] {
        let head = format!("{line}\r\nContent-Type: text/event-stream\r\n\r\n");
        list.push(Scenario::new(name, openai(), vec![Script::pieces(&[head.as_bytes(), oa(name).as_bytes()])]));
    }

    // The same status lines with a Content-Length that ends the body
    // inside the data line: no token unless the head was not taken as one.
    for (name, line) in [
        ("openai-status-plain-with-length", "HTTP/1.1 200 OK"),
        ("openai-status-letters-with-length", "HTTP/1.1 abc OK"),
        ("openai-status-four-digits-with-length", "HTTP/1.1 2000 OK"),
        ("openai-status-lower-case-http-with-length", "http/1.1 200 OK"),
        ("openai-status-http2-claimed-with-length", "HTTP/2 200 OK"),
        ("openai-status-no-version-with-length", "HTTP 200 OK"),
        ("openai-status-garbage-with-length", "HELLO 200 there"),
        ("openai-status-two-spaces-with-length", "HTTP/1.1  200 OK"),
        ("openai-status-only-version-with-length", "HTTP/1.1"),
    ] {
        let head = format!("{line}\r\nContent-Type: text/event-stream\r\nContent-Length: 10\r\n\r\n");
        list.push(Scenario::new(name, openai(), vec![Script::pieces(&[head.as_bytes(), oa(name).as_bytes()])]));
    }
    // More heads that never end.
    list.push(Scenario::new(
        "openai-head-cut-after-header-line",
        openai(),
        vec![Script::pieces(&[b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n"])],
    ));
    list.push(Scenario::new(
        "openai-head-cut-in-headers-500-mid-line",
        openai(),
        vec![Script::pieces(&[b"HTTP/1.1 500 Oops\r\nContent-Type: text/plain\r\nX-Half: he"])],
    ));
    list.push(Scenario::new(
        "openai-head-cut-in-status-line",
        openai(),
        vec![Script::pieces(&[b"HTTP/1.1 20"])],
    ));
    for (name, bytes) in [
        ("openai-head-cut-6", &b"HTTP/1"[..]),
        ("openai-head-cut-7", b"HTTP/1."),
        ("openai-head-cut-8", b"HTTP/1.1"),
        ("openai-head-cut-9", b"HTTP/1.1 "),
        ("openai-head-cut-10", b"HTTP/1.1 2"),
        ("openai-head-cut-12", b"HTTP/1.1 200"),
        ("openai-head-cut-garbage-4", b"SSH-"),
        ("openai-head-cut-garbage-5", b"SSH-2"),
        ("openai-head-cut-garbage-8", b"SSH-2.0-"),
        ("openai-head-cut-garbage-15", b"SSH-2.0-OpenSSH"),
        ("openai-head-cut-garbage-data", b"data: {\"choices\":[{\"delta\":{\"content\":\"no line end\"}}]}"),
        ("openai-head-garbage-one-line", b"SSH-2.0-OpenSSH\n"),
        ("openai-head-status-then-garbage-line", b"HTTP/1.1 200 OK\r\nthis is no header field\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"odd field\"}}]}\n\n"),
    ] {
        list.push(Scenario::new(name, openai(), vec![Script::pieces(&[bytes])]));
    }
    list.push(Scenario::new("openai-head-two-other-bytes", openai(), vec![Script::pieces(&[b"SS"])]));
    list.push(Scenario::new("openai-head-five-bytes", openai(), vec![Script::pieces(&[b"HTTP/"])]));
    list.push(Scenario::new("openai-head-one-line-feed", openai(), vec![Script::pieces(&[b"\r\n"])]));
    // Length and chunking together, with time between the pieces.
    // (Sent in one piece, Swift reports the error and drops the tokens that
    // came with it; that depends on timing and is not recorded.)
    for (name, fields) in [
        ("openai-length-5-and-chunked-slow", "Content-Length: 5\r\nTransfer-Encoding: chunked"),
        ("openai-length-1000-and-chunked-slow", "Content-Length: 1000\r\nTransfer-Encoding: chunked"),
        ("openai-chunked-and-length-5-slow", "Transfer-Encoding: chunked\r\nContent-Length: 5"),
    ] {
        let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n{fields}\r\n\r\n");
        list.push(Scenario::new(
            name,
            openai(),
            vec![Script::new(
                vec![
                    Step::Send(head.into_bytes()),
                    Step::Send(before.clone()),
                    Step::Sleep(300),
                    Step::Send(chunk(oa("second").as_bytes())),
                    Step::Sleep(300),
                    Step::Send(LAST_CHUNK.to_vec()),
                    Step::Sleep(300),
                ],
                Finish::Close,
            )],
        ));
    }
    // … and with a Content-Length that is exactly the decoded length.
    let exact = oa("before").len();
    let mut both = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {exact}\r\nTransfer-Encoding: chunked\r\n\r\n"
    )
    .into_bytes();
    both.extend_from_slice(&before);
    both.extend_from_slice(LAST_CHUNK);
    list.push(Scenario::new("openai-length-exact-and-chunked", openai(), vec![Script::pieces(&[&both])]));

    // ---- Where a body is cut off ------------------------------------------
    let cut_mid = {
        let mut cut = b"40\r\n".to_vec();
        cut.extend_from_slice(oa("in a cut chunk").as_bytes());
        cut
    };
    let no_crlf = {
        let text = oa("no crlf after data");
        let mut bytes = format!("{:x}\r\n", text.len()).into_bytes();
        bytes.extend_from_slice(text.as_bytes());
        bytes
    };
    let cases: [(&'static str, &str, Vec<u8>); 9] = [
        ("openai-cut-200-after-size-line", "200 OK", b"40\r\n".to_vec()),
        ("openai-cut-200-in-size-line", "200 OK", b"4".to_vec()),
        ("openai-cut-200-no-crlf-after-data", "200 OK", no_crlf),
        ("openai-cut-200-last-chunk-unfinished", "200 OK", b"0\r\n".to_vec()),
        ("openai-cut-201-mid-chunk", "201 Created", cut_mid.clone()),
        ("openai-cut-300-mid-chunk", "300 Multiple Choices", cut_mid.clone()),
        ("openai-cut-300-in-size-line", "300 Multiple Choices", b"4".to_vec()),
        ("openai-cut-500-mid-chunk", "500 Internal Server Error", cut_mid.clone()),
        ("openai-cut-404-in-size-line", "404 Not Found", b"4".to_vec()),
    ];
    for (name, status, tail) in cases {
        list.push(Scenario::new(
            name,
            openai(),
            vec![Script::new(
                vec![Step::Send(head_of(status)), Step::Send(before.clone()), Step::Sleep(150), Step::Send(tail), Step::Sleep(150)],
                Finish::Close,
            )],
        ));
    }
    for (name, status) in [
        ("openai-cut-201-content-length", "201 Created"),
        ("openai-cut-206-content-length", "206 Partial Content"),
        ("openai-cut-404-content-length", "404 Not Found"),
    ] {
        let mut short =
            format!("HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\nContent-Length: 1000\r\n\r\n").into_bytes();
        short.extend_from_slice(oa("before").as_bytes());
        list.push(Scenario::new(name, openai(), vec![Script::new(vec![Step::Send(short), Step::Sleep(300)], Finish::Close)]));
    }

    // ---- Content-Encoding --------------------------------------------------
    for (name, coding, bytes) in [
        ("openai-deflate-zlib", "deflate", &DEFLATED_ZLIB[..]),
        ("openai-deflate-raw", "deflate", &DEFLATED_RAW[..]),
        ("openai-encoding-identity", "identity", oa("identity").as_bytes()),
        ("openai-encoding-unknown", "zstd-unknown", oa("unknown coding").as_bytes()),
        ("openai-gzip-not-gzip", "gzip", oa("not gzip").as_bytes()),
    ] {
        let mut all = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Encoding: {coding}\r\nContent-Length: {}\r\n\r\n",
            bytes.len()
        )
        .into_bytes();
        all.extend_from_slice(bytes);
        list.push(Scenario::new(name, openai(), vec![Script::pieces(&[&all])]));
    }

    // ---- Redirects: which headers go along, where they lead, how many ------
    let azure = || {
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "azure-openai"),
            ("AZURE_OPENAI_API_KEY", "azure-key"),
            ("AZURE_OPENAI_ENDPOINT", "{BASE}/"),
            ("AZURE_OPENAI_DEPLOYMENT", "my-deployment"),
        ])
    };
    list.push(Scenario::new("azure-redirect-302", azure(), redirect("302 Found")));
    list.push(Scenario::new("azure-redirect-307", azure(), redirect("307 Temporary Redirect")));
    let claude = |status: &str| {
        vec![
            redirect(status).remove(0),
            sse_lines(&[
                "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"moved\"}}".to_string(),
                "data: {\"type\":\"message_stop\"}".to_string(),
            ]),
        ]
    };
    list.push(Scenario::new("anthropic-redirect-302", anthropic(), claude("302 Found")));
    list.push(Scenario::new("anthropic-redirect-307", anthropic(), claude("307 Temporary Redirect")));
    list.push(Scenario::new(
        "gemini-redirect-307",
        gemini(),
        vec![
            redirect("307 Temporary Redirect").remove(0),
            sse_lines(&["data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"moved\"}]}}]}".to_string()]),
        ],
    ));
    let to = |status: &str, location: &str| {
        vec![
            Script::new(
                vec![Step::Send(
                    format!("HTTP/1.1 {status}\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n").into_bytes(),
                )],
                Finish::Close,
            ),
            sse(&[oa("redirected").as_bytes(), b"data: [DONE]\n\n"]),
        ]
    };
    list.push(Scenario::new("openai-redirect-relative-path", openai(), to("307 Temporary Redirect", "sub/next?y=2")));
    list.push(Scenario::new("openai-redirect-dot-segments", openai(), to("307 Temporary Redirect", "../../up/./x")));
    list.push(Scenario::new("openai-redirect-query-only", openai(), to("307 Temporary Redirect", "?only=query")));
    list.push(Scenario::new("openai-redirect-with-space", openai(), to("307 Temporary Redirect", "/a b/\u{3b3}")));
    list.push(Scenario::new("openai-redirect-empty-location", openai(), to("307 Temporary Redirect", "")));
    list.push(Scenario::new("openai-redirect-to-unsupported-scheme", openai(), to("302 Found", "abc://x/y")));
    list.push(Scenario::new("openai-redirect-304", openai(), to("304 Not Modified", "/elsewhere")));
    list.push(Scenario::new("openai-redirect-305", openai(), to("305 Use Proxy", "/elsewhere")));
    list.push(Scenario::new("openai-redirect-306", openai(), to("306 Switch Proxy", "/elsewhere")));
    // A redirect that carries a body of its own.
    list.push(Scenario::new(
        "openai-redirect-with-body",
        openai(),
        vec![
            Script::pieces(&[b"HTTP/1.1 302 Found\r\nLocation: /elsewhere\r\nContent-Type: text/plain\r\nContent-Length: 5\r\n\r\nmoved"]),
            sse(&[oa("redirected").as_bytes(), b"data: [DONE]\n\n"]),
        ],
    ));
    // Redirects without end: how many are followed, and how it ends.
    let mut endless = Vec::new();
    for _ in 0..40 {
        endless.push(redirect("307 Temporary Redirect").remove(0));
    }
    list.push(Scenario::new("openai-redirect-endless-307", openai(), endless));
    let mut endless = Vec::new();
    for _ in 0..40 {
        endless.push(redirect("302 Found").remove(0));
    }
    list.push(Scenario::new("openai-redirect-endless-302", openai(), endless));

    // ---- TLS --------------------------------------------------------------
    // The server closes as soon as the hello arrives.
    let mut s = Scenario::new("openai-https-closed-in-handshake", openai(), vec![Script::new(vec![], Finish::Close)]);
    s.https = true;
    list.push(s);
    // The server answers the hello with bytes that are not TLS.
    let mut s = Scenario::new(
        "openai-https-garbage-in-handshake",
        openai(),
        vec![Script::pieces(&[b"\x01\x02\x03\x04\x05\x06\x07\x08 not a tls record at all"])],
    );
    s.https = true;
    list.push(s);
}
