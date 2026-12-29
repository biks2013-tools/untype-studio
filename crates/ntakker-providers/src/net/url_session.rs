//! The Foundation types the Swift providers send their requests with —
//! `URLRequest`, `HTTPURLResponse`, `URLError`, `URLSession` — over `ureq`.
//! There is no Swift file behind this module: it is what
//! `URLSession.shared.data(for:)` is to the Swift sources.
//!
//! What is kept from URLSession:
//!   * `timeoutInterval` is an idle timeout: it limits the wait for the
//!     connection and for every read and write, not the whole request.
//!   * A response with any status is a response; only transport failures
//!     are errors, and they are `URLError`s with Foundation's codes and
//!     messages.
//!   * Server certificates are checked by macOS (the keychain's roots).
//!   * Cancelling the Swift task makes `data(for:)` throw
//!     `URLError(.cancelled)`; here a [`CancelFlag`] given to the session
//!     does.
//!
//! What is not (see the crate's report): the header fields URLSession adds
//! on its own (`User-Agent`, `Accept-Language`, `Accept-Encoding`,
//! `Connection`) are ureq's; the system proxy settings are not read.

use std::fmt;
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::Duration;

use ntakker_core::CancelFlag;
use ureq::tls::{RootCerts, TlsConfig};

/// `URLRequest`, as far as the providers use it.
#[derive(Debug, Clone, PartialEq)]
pub struct URLRequest {
    /// `url.absoluteString`.
    pub url: String,
    pub http_method: String,
    /// `setValue(_:forHTTPHeaderField:)`, in the order set.
    pub header_fields: Vec<(String, String)>,
    /// `timeoutInterval`, seconds. URLRequest's own default is 60.
    pub timeout_interval: f64,
    pub http_body: Option<Vec<u8>>,
}

impl URLRequest {
    /// `URLRequest(url:)`: a GET with a 60 s timeout.
    pub fn new(url: impl Into<String>) -> Self {
        URLRequest {
            url: url.into(),
            http_method: "GET".to_string(),
            header_fields: Vec::new(),
            timeout_interval: 60.0,
            http_body: None,
        }
    }

    /// `setValue(_:forHTTPHeaderField:)`: replaces a field of the same
    /// name (compared without case).
    pub fn set_value(&mut self, value: impl Into<String>, for_http_header_field: &str) {
        let value = value.into();
        match self.header_fields.iter_mut().find(|(name, _)| name.eq_ignore_ascii_case(for_http_header_field)) {
            Some(field) => field.1 = value,
            None => self.header_fields.push((for_http_header_field.to_string(), value)),
        }
    }

    /// `value(forHTTPHeaderField:)`.
    pub fn value(&self, for_http_header_field: &str) -> Option<&str> {
        self.header_fields
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(for_http_header_field))
            .map(|(_, value)| value.as_str())
    }
}

/// `HTTPURLResponse`, as far as the providers use it.
#[derive(Debug, Clone, PartialEq)]
pub struct HTTPURLResponse {
    pub status_code: i64,
    pub header_fields: Vec<(String, String)>,
}

impl HTTPURLResponse {
    /// `value(forHTTPHeaderField:)`: the field's value, names compared
    /// without case.
    pub fn value(&self, for_http_header_field: &str) -> Option<&str> {
        self.header_fields
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(for_http_header_field))
            .map(|(_, value)| value.as_str())
    }
}

/// `URLError`: Foundation's code and the `localizedDescription` URLSession
/// gives an error of that code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct URLError {
    /// `URLError.Code.rawValue` (an `NSURLErrorDomain` code).
    pub code: i64,
    pub localized_description: String,
}

impl URLError {
    pub const UNKNOWN: i64 = -1;
    pub const CANCELLED: i64 = -999;
    pub const BAD_URL: i64 = -1000;
    pub const TIMED_OUT: i64 = -1001;
    pub const UNSUPPORTED_URL: i64 = -1002;
    pub const CANNOT_FIND_HOST: i64 = -1003;
    pub const CANNOT_CONNECT_TO_HOST: i64 = -1004;
    pub const NETWORK_CONNECTION_LOST: i64 = -1005;
    pub const DNS_LOOKUP_FAILED: i64 = -1006;
    pub const HTTP_TOO_MANY_REDIRECTS: i64 = -1007;
    pub const NOT_CONNECTED_TO_INTERNET: i64 = -1009;
    pub const BAD_SERVER_RESPONSE: i64 = -1011;
    pub const CANNOT_DECODE_CONTENT_DATA: i64 = -1016;
    pub const SECURE_CONNECTION_FAILED: i64 = -1200;

    /// The error URLSession reports for `code`, with its message.
    pub fn new(code: i64) -> Self {
        let text = match code {
            Self::CANCELLED => "cancelled",
            Self::BAD_URL => "bad URL",
            Self::TIMED_OUT => "The request timed out.",
            Self::UNSUPPORTED_URL => "unsupported URL",
            Self::CANNOT_FIND_HOST => "A server with the specified hostname could not be found.",
            Self::CANNOT_CONNECT_TO_HOST => "Could not connect to the server.",
            Self::NETWORK_CONNECTION_LOST => "The network connection was lost.",
            Self::DNS_LOOKUP_FAILED => "DNS lookup error",
            Self::HTTP_TOO_MANY_REDIRECTS => "too many HTTP redirects",
            Self::NOT_CONNECTED_TO_INTERNET => "The Internet connection appears to be offline.",
            Self::BAD_SERVER_RESPONSE => "There was a bad response from the server.",
            Self::CANNOT_DECODE_CONTENT_DATA => "cannot decode content data",
            Self::SECURE_CONNECTION_FAILED => {
                "An SSL error has occurred and a secure connection to the server cannot be made."
            }
            _ => {
                return URLError {
                    code,
                    localized_description: format!(
                        "The operation couldn’t be completed. (NSURLErrorDomain error {code}.)"
                    ),
                };
            }
        };
        URLError { code, localized_description: text.to_string() }
    }
}

impl fmt::Display for URLError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.localized_description)
    }
}

impl std::error::Error for URLError {}

/// `URLSession`. [`URLSession::shared`] is what the providers are built
/// with; the other two constructors exist for what Swift does from outside
/// the provider: task cancellation, and (in tests) a `URLProtocol` that
/// answers for the real host.
#[derive(Debug, Clone, Default)]
pub struct URLSession {
    redirect_origin: Option<String>,
    cancel: Option<CancelFlag>,
}

/// Header field carrying the URL the code asked for when the session
/// redirects to a test server (the Swift reference harness adds the same).
pub const ORIGINAL_URL_HEADER: &str = "X-Original-URL";

impl URLSession {
    /// `URLSession.shared`.
    pub fn shared() -> Self {
        URLSession::default()
    }

    /// A session whose `data(for:)` fails with `URLError(.cancelled)` once
    /// `flag` is cancelled — before a request, or while one is running
    /// (the running request is abandoned). This is what cancelling the
    /// Swift task does to `URLSession.data(for:)`.
    pub fn with_cancel_flag(mut self, flag: CancelFlag) -> Self {
        self.cancel = Some(flag);
        self
    }

    /// The session's cancel flag, if any.
    pub fn cancel_flag(&self) -> Option<&CancelFlag> {
        self.cancel.as_ref()
    }

    /// For tests: every request goes to `origin` (`http://127.0.0.1:port`)
    /// instead of its own scheme and host, with path, query, header fields
    /// and body unchanged, plus [`ORIGINAL_URL_HEADER`].
    pub fn redirecting_to(mut self, origin: impl Into<String>) -> Self {
        self.redirect_origin = Some(origin.into());
        self
    }

    /// `try await session.data(for: request)`.
    pub fn data(&self, request: &URLRequest) -> Result<(Vec<u8>, HTTPURLResponse), URLError> {
        let Some(flag) = &self.cancel else {
            return perform(request, self.redirect_origin.as_deref());
        };
        if flag.is_cancelled() {
            return Err(URLError::new(URLError::CANCELLED));
        }
        // The blocking call runs on its own thread so that a cancellation
        // is answered at once, as URLSession does; an abandoned request
        // ends on its own (response, error or timeout).
        let (sender, receiver) = mpsc::channel();
        let request = request.clone();
        let redirect = self.redirect_origin.clone();
        std::thread::spawn(move || {
            let _ = sender.send(perform(&request, redirect.as_deref()));
        });
        loop {
            match receiver.recv_timeout(Duration::from_millis(20)) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if flag.is_cancelled() {
                        return Err(URLError::new(URLError::CANCELLED));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(URLError::new(URLError::UNKNOWN)),
            }
        }
    }
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            // Any status is a response, as with URLSession.
            .http_status_as_error(false)
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .build()
            .into()
    })
}

/// `scheme://authority` of `url` replaced by `origin`.
fn redirected(url: &str, origin: &str) -> String {
    let after_scheme = url.find("://").map(|i| i + 3).unwrap_or(0);
    let rest_start = url[after_scheme..].find(['/', '?', '#']).map(|i| after_scheme + i).unwrap_or(url.len());
    let rest = &url[rest_start..];
    if rest.starts_with('/') { format!("{origin}{rest}") } else { format!("{origin}/{rest}") }
}

fn perform(request: &URLRequest, redirect_origin: Option<&str>) -> Result<(Vec<u8>, HTTPURLResponse), URLError> {
    let target = match redirect_origin {
        Some(origin) => redirected(&request.url, origin),
        None => request.url.clone(),
    };
    let mut builder = ureq::http::Request::builder().method(request.http_method.as_str()).uri(target.as_str());
    for (name, value) in &request.header_fields {
        builder = builder.header(name.as_str(), value.as_str());
    }
    if redirect_origin.is_some() {
        builder = builder.header(ORIGINAL_URL_HEADER, request.url.as_str());
    }
    let body: &[u8] = request.http_body.as_deref().unwrap_or(&[]);
    let http_request = builder.body(body).map_err(|_| URLError::new(URLError::BAD_URL))?;

    let timeout = if request.timeout_interval.is_finite() && request.timeout_interval > 0.0 {
        Some(Duration::from_secs_f64(request.timeout_interval))
    } else {
        None
    };
    let agent = agent();
    let configured = agent
        .configure_request(http_request)
        .timeout_resolve(timeout)
        .timeout_connect(timeout)
        .timeout_per_read(timeout)
        .timeout_per_write(timeout)
        .build();

    let response = agent.run(configured).map_err(|error| url_error(&error))?;
    let status_code = i64::from(response.status().as_u16());
    let header_fields = response
        .headers()
        .iter()
        .map(|(name, value)| (name.as_str().to_string(), String::from_utf8_lossy(value.as_bytes()).into_owned()))
        .collect();
    let data = response
        .into_body()
        .into_with_config()
        .limit(u64::MAX)
        .read_to_vec()
        .map_err(|error| url_error(&error))?;
    Ok((data, HTTPURLResponse { status_code, header_fields }))
}

/// The `URLError` URLSession reports for the failure `error` describes.
fn url_error(error: &ureq::Error) -> URLError {
    use std::io::ErrorKind;
    let code = match error {
        ureq::Error::Timeout(_) => URLError::TIMED_OUT,
        ureq::Error::HostNotFound => {
            if has_route_to_internet() {
                URLError::CANNOT_FIND_HOST
            } else {
                URLError::NOT_CONNECTED_TO_INTERNET
            }
        }
        ureq::Error::Io(io) => match io.kind() {
            ErrorKind::TimedOut | ErrorKind::WouldBlock => URLError::TIMED_OUT,
            ErrorKind::ConnectionRefused => URLError::CANNOT_CONNECT_TO_HOST,
            ErrorKind::NetworkUnreachable | ErrorKind::NetworkDown | ErrorKind::HostUnreachable => {
                if has_route_to_internet() {
                    URLError::CANNOT_CONNECT_TO_HOST
                } else {
                    URLError::NOT_CONNECTED_TO_INTERNET
                }
            }
            _ => URLError::NETWORK_CONNECTION_LOST,
        },
        ureq::Error::ConnectionFailed => URLError::CANNOT_CONNECT_TO_HOST,
        ureq::Error::Protocol(_) => URLError::NETWORK_CONNECTION_LOST,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::Pem(_) | ureq::Error::TlsRequired => {
            URLError::SECURE_CONNECTION_FAILED
        }
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => URLError::UNSUPPORTED_URL,
        ureq::Error::TooManyRedirects | ureq::Error::RedirectFailed => URLError::HTTP_TOO_MANY_REDIRECTS,
        ureq::Error::Decompress(_, _) => URLError::CANNOT_DECODE_CONTENT_DATA,
        _ => URLError::UNKNOWN,
    };
    log::debug!(target: "ntakker.net", "transport error {error} reported as URLError {code}");
    URLError::new(code)
}

/// Whether the machine has a route off the local network. URLSession tells
/// "offline" from "no such host" with the system's reachability; this asks
/// the routing table (connecting a UDP socket sends nothing).
fn has_route_to_internet() -> bool {
    std::net::UdpSocket::bind("0.0.0.0:0").and_then(|socket| socket.connect("1.1.1.1:53")).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_keeps_path_and_query() {
        assert_eq!(
            redirected("https://x.openai.azure.com/openai/d/a?api-version=1", "http://127.0.0.1:9"),
            "http://127.0.0.1:9/openai/d/a?api-version=1"
        );
        assert_eq!(redirected("https://host", "http://127.0.0.1:9"), "http://127.0.0.1:9/");
        assert_eq!(redirected("https://host?x=1", "http://127.0.0.1:9"), "http://127.0.0.1:9/?x=1");
    }

    #[test]
    fn set_value_replaces_without_case() {
        let mut request = URLRequest::new("https://h/");
        request.set_value("a", "Content-Type");
        request.set_value("b", "content-type");
        assert_eq!(request.header_fields, vec![("Content-Type".to_string(), "b".to_string())]);
        assert_eq!(request.value("CONTENT-TYPE"), Some("b"));
        assert_eq!(request.timeout_interval, 60.0);
        assert_eq!(request.http_method, "GET");
    }

    #[test]
    fn a_cancelled_session_fails_before_sending() {
        let flag = CancelFlag::new();
        flag.cancel();
        let session = URLSession::shared().with_cancel_flag(flag);
        let error = session.data(&URLRequest::new("http://127.0.0.1:1/")).unwrap_err();
        assert_eq!(error.code, URLError::CANCELLED);
        assert_eq!(error.to_string(), "cancelled");
    }
}
