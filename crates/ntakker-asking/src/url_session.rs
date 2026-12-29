//! `URLSession.bytes(for:)` as the Asking clients use it.
//!
//! The Swift clients build a `URLRequest`, call
//! `urlSession.bytes(for: request)`, look at the status code and then read
//! the body byte by byte. This module gives the same three steps
//! ([`UrlRequest`], [`UrlSession::bytes`], [`AsyncBytes`]) and the errors
//! `URLSession` throws ([`UrlError`], with the code and the
//! `localizedDescription` of the `URLError`).
//!
//! `ureq` provides name resolution, the TCP connection and TLS (rustls with
//! the system's trust store); the HTTP/1.1 exchange itself is written here,
//! because what `URLSession` does at the edges is part of what the app's
//! user sees and is not what a general HTTP library does. Everything below
//! was recorded from the Swift client with `swiftref ask-stream` against a
//! scripted server (`tests/fixtures/stream.swift.jsonl`):
//!
//! * A request fails with "The request timed out." when nothing arrives
//!   for `timeoutIntervalForRequest` (60 s for `URLSession.shared`).
//! * A body cut off by the server closing the connection:
//!   - with `Content-Length`: "The network connection was lost." for the
//!     statuses 200 and 206, and simply the end of the body for every
//!     other status (so an error status still shows its partial message);
//!   - chunked, between two chunks: the end of the body;
//!   - chunked, inside a chunk's data: "The network connection was lost.",
//!     except for 3xx statuses, where it is the end of the body;
//!   - chunked, inside a chunk-size line, before the line end that follows
//!     a chunk's data, or before the blank line after the last chunk:
//!     "cannot parse response".
//!   What had arrived before is delivered first in every case.
//! * Redirects (301, 302, 303, 307, 308 with a `Location`) are followed:
//!   301/302/303 turn the POST into a GET without body or `Content-Type`;
//!   307/308 repeat the POST. `Authorization` is not sent again.
//! * `gzip` and `deflate` bodies are decoded.
//! * Cancelling the task closes the connection.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use ntakker_core::AnyError;
use ntakker_core::foundation::Url;
use ureq::http::Uri;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::unversioned::resolver::{DefaultResolver, Resolver};
use ureq::unversioned::transport::{
    ConnectionDetails, Connector, DefaultConnector, NextTimeout, ShutdownHandle, Transport, TransportAdapter, time,
};

use crate::async_throwing_stream::StreamTask;
use crate::sse_line_parser::ByteSource;
use crate::url_support;

/// A `URLError` (`NSURLErrorDomain`): its code and `localizedDescription`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlError {
    pub code: i64,
    pub localized_description: String,
}

impl UrlError {
    /// `NSURLErrorDomain`.
    pub const DOMAIN: &'static str = "NSURLErrorDomain";

    fn new(code: i64, text: &str) -> UrlError {
        UrlError { code, localized_description: text.to_string() }
    }

    /// `URLError(.unknown)`.
    pub fn unknown() -> UrlError {
        Self::new(-1, "unknown error")
    }

    /// `URLError(.cancelled)`.
    pub fn cancelled() -> UrlError {
        Self::new(-999, "cancelled")
    }

    /// `URLError(.timedOut)`.
    pub fn timed_out() -> UrlError {
        Self::new(-1001, "The request timed out.")
    }

    /// `URLError(.unsupportedURL)`.
    pub fn unsupported_url() -> UrlError {
        Self::new(-1002, "unsupported URL")
    }

    /// `URLError(.cannotFindHost)`.
    pub fn cannot_find_host() -> UrlError {
        Self::new(-1003, "A server with the specified hostname could not be found.")
    }

    /// `URLError(.cannotConnectToHost)`.
    pub fn cannot_connect_to_host() -> UrlError {
        Self::new(-1004, "Could not connect to the server.")
    }

    /// `URLError(.networkConnectionLost)`.
    pub fn network_connection_lost() -> UrlError {
        Self::new(-1005, "The network connection was lost.")
    }

    /// `URLError(.httpTooManyRedirects)`.
    pub fn http_too_many_redirects() -> UrlError {
        Self::new(-1007, "too many HTTP redirects")
    }

    /// `URLError(.cannotParseResponse)`.
    pub fn cannot_parse_response() -> UrlError {
        Self::new(-1017, "cannot parse response")
    }

    /// `URLError(.secureConnectionFailed)`.
    /// `URLError.cannotDecodeRawData`: a `Content-Encoding` that does not decode.
    pub fn cannot_decode_raw_data() -> UrlError {
        UrlError::new(-1015, "cannot decode raw data")
    }

    pub fn secure_connection_failed() -> UrlError {
        Self::new(-1200, "An SSL error has occurred and a secure connection to the server cannot be made.")
    }

    /// `URLError(.serverCertificateUntrusted)` for `host`.
    pub fn server_certificate_untrusted(host: &str) -> UrlError {
        Self::new(
            -1202,
            &format!(
                "The certificate for this server is invalid. You might be connecting to a server that is pretending to be “{host}” which could put your confidential information at risk."
            ),
        )
    }
}

impl std::fmt::Display for UrlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.localized_description)
    }
}

impl std::error::Error for UrlError {}

/// A `URLRequest`, as far as the clients fill one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlRequest {
    /// `url.absoluteString`.
    pub url: String,
    /// `httpMethod`.
    pub http_method: String,
    /// `allHTTPHeaderFields`, in the order they were first set.
    pub headers: Vec<(String, String)>,
    /// `httpBody`.
    pub http_body: Option<Vec<u8>>,
}

impl UrlRequest {
    /// `URLRequest(url:)`.
    pub fn new(url: String) -> UrlRequest {
        UrlRequest { url, http_method: "GET".to_string(), headers: Vec::new(), http_body: None }
    }

    /// `setValue(_:forHTTPHeaderField:)`: header names are case-insensitive.
    pub fn set_value(&mut self, value: &str, for_http_header_field: &str) {
        match self.headers.iter_mut().find(|(name, _)| name.eq_ignore_ascii_case(for_http_header_field)) {
            Some(entry) => entry.1 = value.to_string(),
            None => self.headers.push((for_http_header_field.to_string(), value.to_string())),
        }
    }

    /// `value(forHTTPHeaderField:)`.
    pub fn value(&self, for_http_header_field: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(for_http_header_field))
            .map(|(_, value)| value.as_str())
    }

    fn remove_header(&mut self, name: &str) {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    }
}

/// The part of `URLSession` the clients depend on.
#[derive(Debug, Clone, PartialEq)]
pub struct UrlSession {
    /// `configuration.timeoutIntervalForRequest`, in seconds: how long a
    /// request may go without any data arriving.
    pub timeout_interval_for_request: f64,
}

/// `HTTPURLResponse`, as far as the clients read one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpUrlResponse {
    pub status_code: u16,
}

/// What this crate's requests say they are. (`URLSession` sends
/// `<app>/<build> CFNetwork/<version> Darwin/<version>`.)
const USER_AGENT: &str = concat!("untype-studio/", env!("CARGO_PKG_VERSION"));

/// Redirects `URLSession` follows for one request before it gives up.
const MAX_REDIRECTS: usize = 20;

/// A response head larger than this is not HTTP worth reading.
const MAX_HEAD_BYTES: usize = 1 << 20;

impl UrlSession {
    /// `URLSession.shared`.
    pub fn shared() -> UrlSession {
        UrlSession { timeout_interval_for_request: 60.0 }
    }

    /// `try await urlSession.bytes(for: request)`, run inside the producing
    /// task `task` (whose cancellation closes the connection).
    pub fn bytes(&self, request: &UrlRequest, task: &StreamTask) -> Result<(AsyncBytes, HttpUrlResponse), AnyError> {
        let cancel = Arc::new(ConnectionCancel::default());
        {
            let cancel = Arc::clone(&cancel);
            task.on_cancel(move || cancel.cancel());
        }
        let mut current = request.clone();
        let mut redirects = 0;
        loop {
            let (connection, head) = self.exchange(&current, &cancel)?;
            if let Some(next) = redirected_request(&current, &head) {
                redirects += 1;
                if redirects > MAX_REDIRECTS {
                    return Err(UrlError::http_too_many_redirects().into());
                }
                current = next;
                continue;
            }
            let status_code = head.status_code;
            let body = RawBody {
                connection,
                framing: head.framing(),
                status_code,
                declared_length: head.content_length(),
                decoded: 0,
                ended: false,
            };
            let reader: Box<dyn Read + Send> = match head.content_encoding().as_deref() {
                Some("gzip" | "x-gzip") => Box::new(flate2::read::MultiGzDecoder::new(body)),
                Some("deflate") => Box::new(Inflate::Undecided(Some(body))),
                _ => Box::new(body),
            };
            return Ok((AsyncBytes { reader, ended: false }, HttpUrlResponse { status_code }));
        }
    }

    /// One request sent and its response head read.
    fn exchange(&self, request: &UrlRequest, cancel: &Arc<ConnectionCancel>) -> Result<(Connection, ResponseHead), UrlError> {
        // What `URLSession` does with a URL that is not http(s) depends on
        // the scheme; the common outcome is "unsupported URL".
        let parsed = Url::from_string(&request.url).ok_or_else(UrlError::unsupported_url)?;
        let scheme = parsed.scheme().map(str::to_ascii_lowercase);
        let default_port = match scheme.as_deref() {
            Some("http") => 80,
            Some("https") => 443,
            _ => return Err(UrlError::unsupported_url()),
        };
        if url_support::host(&parsed).unwrap_or_default().is_empty() {
            return Err(UrlError::cannot_connect_to_host());
        }
        let uri: Uri = request.url.parse().map_err(|_| UrlError::unsupported_url())?;
        let (Some(host), Some(_)) = (uri.host().map(str::to_string), uri.authority()) else {
            return Err(UrlError::unsupported_url());
        };

        let mut connection = self.connect(&uri, &host, cancel)?;

        // The request.
        let target = uri.path_and_query().map(|p| p.as_str()).filter(|p| !p.is_empty()).unwrap_or("/");
        let host_header = match uri.port_u16() {
            Some(port) if port != default_port => format!("{host}:{port}"),
            _ => host.clone(),
        };
        let mut head = format!("{} {} HTTP/1.1\r\nHost: {}\r\n", request.http_method, target, host_header);
        for (name, value) in &request.headers {
            if name.eq_ignore_ascii_case("host") || name.eq_ignore_ascii_case("content-length") {
                continue;
            }
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str(&format!("User-Agent: {USER_AGENT}\r\nConnection: keep-alive\r\nAccept-Encoding: gzip, deflate\r\n"));
        if let Some(body) = &request.http_body {
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("\r\n");
        let mut bytes = head.into_bytes();
        if let Some(body) = &request.http_body {
            bytes.extend_from_slice(body);
        }
        if let Err(error) = connection.io.write_all(&bytes) {
            return Err(match classify_io(&error, cancel) {
                Failure::Timeout => UrlError::timed_out(),
                Failure::Cancelled => UrlError::cancelled(),
                _ => UrlError::network_connection_lost(),
            });
        }

        let head = connection.read_head(cancel)?;
        Ok((connection, head))
    }

    /// Resolve the host, connect, and (for https) complete the TLS handshake.
    fn connect(&self, uri: &Uri, host: &str, cancel: &Arc<ConnectionCancel>) -> Result<Connection, UrlError> {
        let limit = Duration::from_secs_f64(self.timeout_interval_for_request);
        let config = ureq::Agent::config_builder()
            // `URLSession` takes proxies from the system settings, never
            // from `HTTP_PROXY` and the like.
            .proxy(None)
            // The system's trust store, as `URLSession` uses it.
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .timeout_per_read(Some(limit))
            .timeout_per_write(Some(limit))
            .build();
        let limit: time::Duration = limit.into();
        let timeout = |reason| NextTimeout { after: limit, reason, per_read: Some(limit), per_write: Some(limit) };

        let resolver = DefaultResolver::default();
        let addrs = resolver.resolve(uri, &config, timeout(ureq::Timeout::Resolve)).map_err(|error| match error {
            ureq::Error::Timeout(_) => UrlError::timed_out(),
            ureq::Error::BadUri(_) => UrlError::unsupported_url(),
            _ => UrlError::cannot_find_host(),
        })?;
        if cancel.is_cancelled() {
            return Err(UrlError::cancelled());
        }

        let current_time: Arc<dyn Fn() -> time::Instant + Send + Sync + 'static> = Arc::new(time::Instant::now);
        let register = {
            let cancel = Arc::clone(cancel);
            Arc::new(move |handle: Weak<dyn ShutdownHandle>| cancel.register(handle))
        };
        let details = ConnectionDetails {
            uri,
            addrs,
            config: &config,
            request_level: false,
            resolver: &resolver,
            now: time::Instant::now(),
            timeout: timeout(ureq::Timeout::Connect),
            current_time: Arc::clone(&current_time),
            // Only a CONNECT proxy asks for a second connection, and there is none.
            run_connector: Arc::new(|_: &ConnectionDetails| Err(ureq::Error::ConnectionFailed)),
            register_shutdown: register,
        };
        let transport = match DefaultConnector::default().connect(&details, None) {
            Ok(Some(transport)) => transport,
            Ok(None) => return Err(UrlError::cannot_connect_to_host()),
            Err(_) if cancel.is_cancelled() => return Err(UrlError::cancelled()),
            Err(ureq::Error::Timeout(_)) => return Err(UrlError::timed_out()),
            Err(ureq::Error::Tls(_)) => return Err(UrlError::secure_connection_failed()),
            Err(ureq::Error::Rustls(error)) => return Err(tls_error(&error.to_string(), host)),
            Err(ureq::Error::Io(error)) => {
                return Err(match error.kind() {
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => UrlError::timed_out(),
                    // A TLS failure arrives as an I/O error that holds rustls's.
                    std::io::ErrorKind::InvalidData => tls_error(&error.to_string(), host),
                    _ => UrlError::cannot_connect_to_host(),
                });
            }
            Err(_) => return Err(UrlError::cannot_connect_to_host()),
        };

        let mut io = TransportAdapter::new(transport, current_time);
        io.set_timeout(NextTimeout {
            after: time::Duration::NotHappening,
            reason: ureq::Timeout::Global,
            per_read: Some(limit),
            per_write: Some(limit),
        });
        Ok(Connection { io, buffer: Vec::new(), position: 0 })
    }
}

/// The `URLError` for a rustls failure, from its text (ureq does not
/// re-export the type).
fn tls_error(text: &str, host: &str) -> UrlError {
    if text.contains("invalid peer certificate") {
        UrlError::server_certificate_untrusted(host)
    } else if text.contains("corrupt message") || text.contains("InvalidContentType") {
        // The peer does not speak TLS: recorded from Swift as -1004.
        UrlError::cannot_connect_to_host()
    } else {
        UrlError::secure_connection_failed()
    }
}

/// `task.cancel()` for the connection in use: shuts the socket down, so a
/// blocked read or write returns at once.
#[derive(Default)]
struct ConnectionCancel {
    cancelled: AtomicBool,
    handles: Mutex<Vec<Weak<dyn ShutdownHandle>>>,
}

impl ConnectionCancel {
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        for handle in self.handles.lock().unwrap().drain(..) {
            if let Some(handle) = handle.upgrade() {
                handle.shutdown();
            }
        }
    }

    fn register(&self, handle: Weak<dyn ShutdownHandle>) -> Result<(), ureq::Error> {
        let mut handles = self.handles.lock().unwrap();
        if self.is_cancelled() {
            return Err(ureq::Error::ConnectionFailed);
        }
        handles.retain(|h| h.strong_count() > 0);
        handles.push(handle);
        Ok(())
    }
}

enum Failure {
    /// The peer closed the connection.
    Eof,
    Timeout,
    Cancelled,
    /// Reset, or any other failure of the connection.
    Lost,
}

fn classify_io(error: &std::io::Error, cancel: &ConnectionCancel) -> Failure {
    if cancel.is_cancelled() {
        return Failure::Cancelled;
    }
    let wrapped_timeout =
        error.get_ref().and_then(|inner| inner.downcast_ref::<ureq::Error>()).is_some_and(|e| matches!(e, ureq::Error::Timeout(_)));
    match error.kind() {
        _ if wrapped_timeout => Failure::Timeout,
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => Failure::Timeout,
        // TLS: the peer closed without a close_notify.
        std::io::ErrorKind::UnexpectedEof => Failure::Eof,
        _ => Failure::Lost,
    }
}

/// An open connection and the bytes read from it but not yet used.
struct Connection {
    io: TransportAdapter<Box<dyn Transport>>,
    buffer: Vec<u8>,
    position: usize,
}

impl Connection {
    fn buffered(&self) -> &[u8] {
        &self.buffer[self.position..]
    }

    /// Read more into the buffer. `Ok(false)` is the end of the stream.
    fn fill(&mut self, cancel: &ConnectionCancel) -> Result<bool, Failure> {
        if self.position > 0 {
            self.buffer.drain(..self.position);
            self.position = 0;
        }
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match self.io.read(&mut chunk) {
                Ok(0) => return Ok(false),
                Ok(n) => {
                    self.buffer.extend_from_slice(&chunk[..n]);
                    return Ok(true);
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    return match classify_io(&error, cancel) {
                        Failure::Eof => Ok(false),
                        failure => Err(failure),
                    };
                }
            }
        }
    }

    /// Read a response head (skipping `1xx` interim responses), with
    /// `URLSession`'s tolerance for what is not quite one. All of it was
    /// recorded from the Swift clients (`tests/fixtures/stream.swift.jsonl`,
    /// scenarios `openai-head-*`, `openai-status-*`, `openai-garbage-*`):
    ///
    /// - Lines end with a line feed, with or without a carriage return
    ///   before it; the head ends with an empty line.
    /// - When the first line is not a status line (`HTTP/1.1 200 …`), the
    ///   response is taken as status 200 with everything received — that
    ///   first line included — as its body, up to the end of the connection.
    /// - When the connection closes before the empty line: a head that
    ///   began as a status line gives a response without a body if it
    ///   stopped at the end of a line, "cannot parse response" if it
    ///   stopped inside one; anything else is "connection lost".
    fn read_head(&mut self, cancel: &ConnectionCancel) -> Result<ResponseHead, UrlError> {
        loop {
            if let Some(end) = head_end(self.buffered()) {
                let Some(mut head) = ResponseHead::parse(&self.buffered()[..end]) else {
                    return Ok(ResponseHead { status_code: 200, headers: Vec::new(), shape: HeadShape::AllIsBody });
                };
                self.position += end;
                if (100..200).contains(&head.status_code) && head.status_code != 101 {
                    continue;
                }
                head.shape = HeadShape::Complete;
                return Ok(head);
            }
            if self.buffered().len() > MAX_HEAD_BYTES {
                return Err(UrlError::cannot_parse_response());
            }
            match self.fill(cancel) {
                Ok(true) => {}
                // Closed before the end of the head.
                Ok(false) | Err(Failure::Eof) => {
                    let received = self.buffered();
                    if !begins_as_status_line(received) {
                        return Err(UrlError::network_connection_lost());
                    }
                    if received.last() != Some(&b'\n') {
                        return Err(UrlError::cannot_parse_response());
                    }
                    let Some(mut head) = ResponseHead::parse(received) else {
                        return Err(UrlError::cannot_parse_response());
                    };
                    self.position = self.buffer.len();
                    head.shape = HeadShape::CutOff;
                    return Ok(head);
                }
                Err(Failure::Lost) => return Err(UrlError::network_connection_lost()),
                Err(Failure::Timeout) => return Err(UrlError::timed_out()),
                Err(Failure::Cancelled) => return Err(UrlError::cancelled()),
            }
        }
    }
}

/// Where the head in `bytes` ends: the offset just after its empty line.
fn head_end(bytes: &[u8]) -> Option<usize> {
    let mut line_start = 0;
    while let Some(offset) = bytes[line_start..].iter().position(|b| *b == b'\n') {
        let line = &bytes[line_start..line_start + offset];
        let next = line_start + offset + 1;
        if line.is_empty() || line == b"\r" {
            return Some(next);
        }
        line_start = next;
    }
    None
}

/// `HTTP/1.1 2`: a version, a space and the first digit of a status.
fn begins_as_status_line(bytes: &[u8]) -> bool {
    let Some(rest) = after_http_version(bytes) else { return false };
    let digits = rest.iter().position(|b| *b != b' ').map(|i| &rest[i..]).unwrap_or(&[]);
    rest.first() == Some(&b' ') && digits.first().is_some_and(u8::is_ascii_digit)
}

/// What follows `HTTP/<digit>.<digit>` (in either case) at the start of `bytes`.
fn after_http_version(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < 8 || !bytes[..5].eq_ignore_ascii_case(b"HTTP/") {
        return None;
    }
    (bytes[5].is_ascii_digit() && bytes[6] == b'.' && bytes[7].is_ascii_digit()).then(|| &bytes[8..])
}

/// A status line's code: `HTTP/1.1`, spaces, one to three digits, then a
/// space or the end of the line.
fn status_code_of(line: &[u8]) -> Option<u16> {
    let rest = after_http_version(line)?;
    if rest.first() != Some(&b' ') {
        return None;
    }
    let start = rest.iter().position(|b| *b != b' ')?;
    let rest = &rest[start..];
    let count = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    if count == 0 || count > 3 || !matches!(rest.get(count), None | Some(b' ')) {
        return None;
    }
    std::str::from_utf8(&rest[..count]).ok()?.parse().ok()
}

/// How much of a response head arrived.
#[derive(Clone, Copy, PartialEq)]
enum HeadShape {
    /// Status line, header fields, empty line.
    Complete,
    /// The connection closed at the end of a line of the head: no body.
    CutOff,
    /// No status line: status 200, and all that was received is the body.
    AllIsBody,
}

/// Status line and header fields of a response.
struct ResponseHead {
    status_code: u16,
    headers: Vec<(String, String)>,
    shape: HeadShape,
}

impl ResponseHead {
    /// `None` when the first line is not a status line. Lines without a
    /// colon are passed over.
    fn parse(bytes: &[u8]) -> Option<ResponseHead> {
        let mut lines = bytes.split(|b| *b == b'\n').map(|line| line.strip_suffix(b"\r").unwrap_or(line));
        let status_code = status_code_of(lines.next()?)?;
        let headers = lines
            .filter_map(|line| {
                let text = String::from_utf8_lossy(line).into_owned();
                let (name, value) = text.split_once(':')?;
                Some((name.trim().to_ascii_lowercase(), value.trim().to_string()))
            })
            .collect();
        Some(ResponseHead { status_code, headers, shape: HeadShape::Complete })
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn content_encoding(&self) -> Option<String> {
        if matches!(self.framing(), Framing::None) {
            return None;
        }
        self.header("content-encoding").map(|v| v.trim().to_ascii_lowercase())
    }

    fn content_length(&self) -> Option<u64> {
        self.header("content-length").and_then(|v| v.parse::<u64>().ok())
    }

    /// How the body is delimited (RFC 9112 §6.3).
    fn framing(&self) -> Framing {
        match self.shape {
            HeadShape::CutOff => return Framing::None,
            HeadShape::AllIsBody => return Framing::UntilClose,
            HeadShape::Complete => {}
        }
        if self.status_code == 204 || self.status_code == 304 {
            return Framing::None;
        }
        if self.header("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked")) {
            return Framing::Chunked(ChunkState::SizeLine(Vec::new()));
        }
        match self.content_length() {
            Some(0) => Framing::None,
            Some(length) => Framing::Length(length),
            None => Framing::UntilClose,
        }
    }
}

/// The request `URLSession` makes next when `head` is a redirect it follows.
fn redirected_request(request: &UrlRequest, head: &ResponseHead) -> Option<UrlRequest> {
    if !matches!(head.status_code, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    // An empty Location is not followed.
    let location = head.header("location").filter(|location| !location.is_empty())?;
    let url = url_support::absolute_string_relative_to(location, &request.url)?;
    let mut next = request.clone();
    next.url = url;
    next.remove_header("Authorization");
    if matches!(head.status_code, 301 | 302 | 303) && !next.http_method.eq_ignore_ascii_case("HEAD") {
        next.http_method = "GET".to_string();
        next.http_body = None;
        next.remove_header("Content-Type");
    }
    Some(next)
}

enum Framing {
    /// No body.
    None,
    /// `Content-Length`: this many bytes are left.
    Length(u64),
    Chunked(ChunkState),
    /// Up to the end of the connection.
    UntilClose,
}

enum ChunkState {
    /// Reading a chunk-size line; what was read of it so far.
    SizeLine(Vec<u8>),
    /// Inside a chunk's data: this many bytes are left.
    Data(u64),
    /// After a chunk's data: this many bytes of its CRLF are left.
    DataEnd(u8),
    /// After the last chunk: reading trailer lines; the current line so far.
    Trailer(Vec<u8>),
    Done,
}

/// The body of a response, undone from its framing (not from its
/// content-encoding). Its errors are `UrlError`s inside `io::Error`s.
struct RawBody {
    connection: Connection,
    framing: Framing,
    status_code: u16,
    /// The `Content-Length` field, for a chunked body that also has one.
    declared_length: Option<u64>,
    /// Bytes of a chunked body handed out so far.
    decoded: u64,
    ended: bool,
}

fn io_error(error: UrlError) -> std::io::Error {
    std::io::Error::other(error)
}

impl RawBody {
    /// More bytes for the framing to look at; `Ok(false)` when the server
    /// closed the connection.
    fn more(&mut self) -> std::io::Result<bool> {
        // The task's cancellation shuts the socket down, which is all
        // `fill` needs to notice: it has no flag of its own to look at.
        match self.connection.fill(&NOT_CANCELLED) {
            Ok(more) => Ok(more),
            Err(Failure::Timeout) => Err(io_error(UrlError::timed_out())),
            Err(_) => Err(io_error(UrlError::network_connection_lost())),
        }
    }

    /// Hand out up to `out.len()` buffered bytes, at most `limit`.
    fn take(&mut self, out: &mut [u8], limit: u64) -> usize {
        let available = self.connection.buffered();
        let n = available.len().min(out.len()).min(usize::try_from(limit).unwrap_or(usize::MAX));
        out[..n].copy_from_slice(&available[..n]);
        self.connection.position += n;
        n
    }
}

static NOT_CANCELLED: ConnectionCancel =
    ConnectionCancel { cancelled: AtomicBool::new(false), handles: Mutex::new(Vec::new()) };

impl Read for RawBody {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.ended || out.is_empty() {
            return Ok(0);
        }
        let end = |body: &mut RawBody| {
            body.ended = true;
            Ok(0)
        };
        let fail = |body: &mut RawBody, error: UrlError| {
            body.ended = true;
            Err(io_error(error))
        };
        loop {
            match &mut self.framing {
                Framing::None => return end(self),

                Framing::UntilClose => {
                    if self.connection.buffered().is_empty() && !self.more()? {
                        return end(self);
                    }
                    return Ok(self.take(out, u64::MAX));
                }

                Framing::Length(remaining) => {
                    let remaining = *remaining;
                    if remaining == 0 {
                        return end(self);
                    }
                    if self.connection.buffered().is_empty() && !self.more()? {
                        // Cut off: an error for 200 and 206 only.
                        return if matches!(self.status_code, 200 | 206) {
                            fail(self, UrlError::network_connection_lost())
                        } else {
                            end(self)
                        };
                    }
                    let n = self.take(out, remaining);
                    self.framing = Framing::Length(remaining - n as u64);
                    return Ok(n);
                }

                Framing::Chunked(ChunkState::Done) => return end(self),

                Framing::Chunked(ChunkState::SizeLine(line)) => {
                    // Collect the line up to its line feed.
                    let buffered = &self.connection.buffer[self.connection.position..];
                    match buffered.iter().position(|b| *b == b'\n') {
                        Some(index) => {
                            line.extend_from_slice(&buffered[..index]);
                            self.connection.position += index + 1;
                            if line.last() != Some(&b'\r') {
                                return fail(self, UrlError::cannot_parse_response());
                            }
                            line.pop();
                            // Hex digits and nothing else: a chunk
                            // extension (`;name=value`) is an error too.
                            let digits = String::from_utf8_lossy(line).into_owned();
                            let size = match u64::from_str_radix(&digits, 16) {
                                Ok(size) if digits.bytes().all(|b| b.is_ascii_hexdigit()) => size,
                                _ => return fail(self, UrlError::cannot_parse_response()),
                            };
                            self.framing = Framing::Chunked(if size == 0 {
                                ChunkState::Trailer(Vec::new())
                            } else {
                                ChunkState::Data(size)
                            });
                        }
                        None => {
                            line.extend_from_slice(buffered);
                            let empty = line.is_empty();
                            self.connection.position = self.connection.buffer.len();
                            if !self.more()? {
                                // Closed between two chunks: the body is
                                // over. Closed inside the size line: not.
                                return if empty { end(self) } else { fail(self, UrlError::cannot_parse_response()) };
                            }
                        }
                    }
                }

                Framing::Chunked(ChunkState::Data(remaining)) => {
                    let remaining = *remaining;
                    if self.connection.buffered().is_empty() && !self.more()? {
                        // Cut off inside a chunk: an error, except for 3xx.
                        return if (300..400).contains(&self.status_code) {
                            end(self)
                        } else {
                            fail(self, UrlError::network_connection_lost())
                        };
                    }
                    let n = self.take(out, remaining);
                    self.decoded += n as u64;
                    self.framing = Framing::Chunked(if remaining == n as u64 {
                        ChunkState::DataEnd(2)
                    } else {
                        ChunkState::Data(remaining - n as u64)
                    });
                    return Ok(n);
                }

                Framing::Chunked(ChunkState::DataEnd(left)) => {
                    let left = *left;
                    if self.connection.buffered().is_empty() && !self.more()? {
                        return fail(self, UrlError::cannot_parse_response());
                    }
                    let expected = if left == 2 { b'\r' } else { b'\n' };
                    if self.connection.buffered()[0] != expected {
                        return fail(self, UrlError::cannot_parse_response());
                    }
                    self.connection.position += 1;
                    self.framing = Framing::Chunked(if left == 2 {
                        ChunkState::DataEnd(1)
                    } else {
                        ChunkState::SizeLine(Vec::new())
                    });
                }

                Framing::Chunked(ChunkState::Trailer(line)) => {
                    let buffered = &self.connection.buffer[self.connection.position..];
                    match buffered.iter().position(|b| *b == b'\n') {
                        Some(index) => {
                            line.extend_from_slice(&buffered[..index]);
                            self.connection.position += index + 1;
                            let blank = line.is_empty() || line.as_slice() == b"\r";
                            line.clear();
                            if blank {
                                self.framing = Framing::Chunked(ChunkState::Done);
                                // A Content-Length next to the chunking
                                // that the body did not keep: an error
                                // for 200 and 206, as with a cut-off body.
                                let kept = self.declared_length.is_none_or(|length| length == self.decoded);
                                if !kept && matches!(self.status_code, 200 | 206) {
                                    return fail(self, UrlError::network_connection_lost());
                                }
                            }
                        }
                        None => {
                            line.extend_from_slice(buffered);
                            self.connection.position = self.connection.buffer.len();
                            if !self.more()? {
                                // Closed before the blank line after the last chunk.
                                return fail(self, UrlError::cannot_parse_response());
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A `Content-Encoding: deflate` body. `URLSession` reads it with or
/// without the zlib wrapper; which one it is shows in the first two bytes.
enum Inflate {
    Undecided(Option<RawBody>),
    Zlib(flate2::read::ZlibDecoder<std::io::Chain<std::io::Cursor<Vec<u8>>, RawBody>>),
    Raw(flate2::read::DeflateDecoder<std::io::Chain<std::io::Cursor<Vec<u8>>, RawBody>>),
}

impl Read for Inflate {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            match self {
                Inflate::Zlib(decoder) => return decoder.read(out),
                Inflate::Raw(decoder) => return decoder.read(out),
                Inflate::Undecided(body) => {
                    let mut body = body.take().expect("decided once");
                    let mut first = Vec::with_capacity(2);
                    let mut byte = [0u8; 1];
                    while first.len() < 2 && body.read(&mut byte)? == 1 {
                        first.push(byte[0]);
                    }
                    // RFC 1950: compression method 8, and the two bytes a
                    // multiple of 31.
                    let zlib = first.len() == 2
                        && first[0] & 0x0f == 8
                        && (u16::from(first[0]) << 8 | u16::from(first[1])) % 31 == 0;
                    let source = std::io::Cursor::new(first).chain(body);
                    *self = if zlib {
                        Inflate::Zlib(flate2::read::ZlibDecoder::new(source))
                    } else {
                        Inflate::Raw(flate2::read::DeflateDecoder::new(source))
                    };
                }
            }
        }
    }
}

/// `URLSession.AsyncBytes`: the body of a response, as it arrives.
pub struct AsyncBytes {
    reader: Box<dyn Read + Send>,
    ended: bool,
}

impl ByteSource for AsyncBytes {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, AnyError> {
        if self.ended {
            return Ok(0);
        }
        loop {
            match self.reader.read(buffer) {
                Ok(0) => {
                    self.ended = true;
                    return Ok(0);
                }
                Ok(n) => return Ok(n),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    self.ended = true;
                    let url_error = match error.get_ref().and_then(|inner| inner.downcast_ref::<UrlError>()) {
                        Some(url_error) => url_error.clone(),
                        // A content-encoding that does not decode.
                        None => UrlError::cannot_decode_raw_data(),
                    };
                    return Err(url_error.into());
                }
            }
        }
    }
}

impl AsyncBytes {
    /// The Swift loop that collects an error body:
    ///
    /// ```swift
    /// for try await b in bytes { bodyBytes.append(b); if bodyBytes.count > 2048 { break } }
    /// ```
    pub fn collect_error_body(&mut self) -> Result<Vec<u8>, AnyError> {
        const LIMIT: usize = 2049;
        let mut body = Vec::new();
        let mut buffer = [0u8; LIMIT];
        while body.len() < LIMIT {
            let want = LIMIT - body.len();
            let n = self.read(&mut buffer[..want])?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&buffer[..n]);
        }
        Ok(body)
    }
}
