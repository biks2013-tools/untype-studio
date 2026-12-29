//! Port of `Sources/NtakkerCore/Transcription/Net/HTTPRetryPolicy.swift`.
//!
//! EVAL-2026-06-12 F31 + EVAL-2026-10-16 TR-16 (plan-023 T1): the one
//! retry loop for the REST batch providers (Azure batch, ElevenLabs,
//! Gemini). Each used to carry its own copy — same attempt count, same
//! jitter band, same transient-error set — and the copies had drifted:
//! only Azure honoured `Retry-After`, and it did so without a cap, so one
//! 429 asking for minutes held a transcription slot that long.
//!
//! The policy sends a request, retries retryable HTTP statuses and
//! transient `URLError`s with exponential backoff and ±20 % jitter, and
//! returns the final response — success or not — for the provider to map.
//! A transport error that is not transient, or is still failing on the
//! last attempt, is returned as the `URLError` so the provider can map it
//! to its own error type.

use std::collections::HashSet;
use std::ffi::c_void;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ntakker_core::{CancelFlag, Logger, foundation};

use crate::net::url_session::{HTTPURLResponse, URLError, URLRequest, URLSession};

/// What `HTTPRetryPolicy.send` throws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HTTPRetryError {
    /// `HTTPRetryPolicy.NonHTTPResponse`: the response was not an
    /// `HTTPURLResponse`. (The Rust transport speaks only HTTP, so nothing
    /// here produces it; the providers still map it, as in Swift.)
    NonHTTPResponse,
    /// The final `URLError`.
    URLError(URLError),
}

impl fmt::Display for HTTPRetryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // `localizedDescription` of a Swift error struct without one.
            HTTPRetryError::NonHTTPResponse => f.write_str(
                "The operation couldn’t be completed. (NtakkerCore.HTTPRetryPolicy.NonHTTPResponse error 1.)",
            ),
            HTTPRetryError::URLError(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for HTTPRetryError {}

type ShouldRetry = dyn Fn(&HTTPURLResponse, &[u8]) -> bool + Send + Sync;

#[derive(Clone)]
pub struct HTTPRetryPolicy {
    /// Label used in log lines (`"azure"`, `"gemini"`, …).
    pub label: String,
    pub max_attempts: i64,
    pub retryable_statuses: HashSet<i64>,
    /// Backoff before attempt n+1 is `base_delay · 2ⁿ⁻¹`, ±20 %.
    pub base_delay: f64,
    pub honours_retry_after: bool,
    /// Return false to hand a retryable status back without retrying
    /// (ElevenLabs' `concurrent_limit_exceeded` 429).
    pub should_retry: Arc<ShouldRetry>,
}

impl HTTPRetryPolicy {
    /// `URLError` codes worth another attempt.
    pub const TRANSIENT_URL_ERROR_CODES: [i64; 5] = [
        URLError::TIMED_OUT,
        URLError::NETWORK_CONNECTION_LOST,
        URLError::NOT_CONNECTED_TO_INTERNET,
        URLError::DNS_LOOKUP_FAILED,
        URLError::CANNOT_CONNECT_TO_HOST,
    ];

    /// TR-16: the longest `Retry-After` honoured, in seconds. A server
    /// asking for longer gets this; the chunk then fails rather than
    /// holding its slot.
    pub const MAX_RETRY_AFTER_SECONDS: f64 = 30.0;

    /// The Swift initializer with its defaults: 3 attempts, a base delay
    /// of 1 s, `Retry-After` honoured, every retryable status retried.
    pub fn new(label: impl Into<String>, retryable_statuses: impl IntoIterator<Item = i64>) -> Self {
        HTTPRetryPolicy {
            label: label.into(),
            max_attempts: 3,
            retryable_statuses: retryable_statuses.into_iter().collect(),
            base_delay: 1.0,
            honours_retry_after: true,
            should_retry: Arc::new(|_, _| true),
        }
    }

    /// `maxAttempts:` — must be at least 1 (a Swift precondition).
    pub fn max_attempts(mut self, max_attempts: i64) -> Self {
        assert!(max_attempts >= 1, "maxAttempts must be >= 1");
        self.max_attempts = max_attempts;
        self
    }

    /// `baseDelay:`.
    pub fn base_delay(mut self, base_delay: f64) -> Self {
        self.base_delay = base_delay;
        self
    }

    /// `honoursRetryAfter:`.
    pub fn honours_retry_after(mut self, honours_retry_after: bool) -> Self {
        self.honours_retry_after = honours_retry_after;
        self
    }

    /// `shouldRetry:`.
    pub fn should_retry(mut self, should_retry: impl Fn(&HTTPURLResponse, &[u8]) -> bool + Send + Sync + 'static) -> Self {
        self.should_retry = Arc::new(should_retry);
        self
    }

    /// Seconds to wait before attempt `attempt + 1`.
    pub fn delay(&self, after_attempt: i64, retry_after: Option<&str>) -> f64 {
        if self.honours_retry_after
            && let Some(retry_after) = retry_after
            && let Some(seconds) = foundation::parse_double(retry_after)
            && seconds >= 0.0
        {
            return seconds.min(Self::MAX_RETRY_AFTER_SECONDS);
        }
        self.base_delay * 2f64.powf((after_attempt - 1) as f64) * random_double_in_closed_range(0.8, 1.2)
    }

    /// Send `request` with retries. Returns the last response, which may
    /// be a non-2xx status; fails with the final `URLError`.
    ///
    /// Between attempts it sleeps as Swift's default `sleep` argument does
    /// (`try? await Task.sleep`): the wait ends early when the session's
    /// cancel flag is set, and the next attempt then fails with
    /// `URLError(.cancelled)`.
    pub fn send(
        &self,
        request: &URLRequest,
        session: &URLSession,
        logger: &Logger,
    ) -> Result<(Vec<u8>, HTTPURLResponse), HTTPRetryError> {
        let cancel = session.cancel_flag().cloned();
        self.send_with_sleep(request, session, logger, &|seconds| task_sleep(seconds, cancel.as_ref()))
    }

    /// `send(_:session:logger:sleep:)` with the `sleep` argument given.
    pub fn send_with_sleep(
        &self,
        request: &URLRequest,
        session: &URLSession,
        logger: &Logger,
        sleep: &dyn Fn(f64),
    ) -> Result<(Vec<u8>, HTTPURLResponse), HTTPRetryError> {
        let mut attempt: i64 = 0;
        loop {
            attempt += 1;
            match session.data(request) {
                Ok((data, http)) => {
                    if self.retryable_statuses.contains(&http.status_code)
                        && attempt < self.max_attempts
                        && (self.should_retry)(&http, &data)
                    {
                        let wait = self.delay(attempt, http.value("Retry-After"));
                        log::warn!(
                            target: logger.label(),
                            "{}: HTTP {}; retry {}/{} after {}s",
                            self.label,
                            http.status_code,
                            attempt,
                            self.max_attempts,
                            format_2f(wait)
                        );
                        sleep(wait);
                        continue;
                    }
                    return Ok((data, http));
                }
                Err(error)
                    if Self::TRANSIENT_URL_ERROR_CODES.contains(&error.code) && attempt < self.max_attempts =>
                {
                    let wait = self.delay(attempt, None);
                    log::warn!(
                        target: logger.label(),
                        "{}: URLError {}; retry {}/{} after {}s",
                        self.label,
                        error.code,
                        attempt,
                        self.max_attempts,
                        format_2f(wait)
                    );
                    sleep(wait);
                }
                Err(error) => return Err(HTTPRetryError::URLError(error)),
            }
        }
    }
}

/// `String(format: "%.2f", value)`.
fn format_2f(value: f64) -> String {
    c_format_fixed(value, 2)
}

/// `String(format: "%.<precision>f", value)`: C's spelling of the
/// non-finite values.
pub(crate) fn c_format_fixed(value: f64, precision: usize) -> String {
    if value.is_nan() {
        "nan".to_string()
    } else if value.is_infinite() {
        if value < 0.0 { "-inf".to_string() } else { "inf".to_string() }
    } else {
        format!("{value:.precision$}")
    }
}

/// `try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))`:
/// returns early when the task is cancelled.
fn task_sleep(seconds: f64, cancel: Option<&CancelFlag>) {
    if !(seconds > 0.0) {
        return;
    }
    let deadline = Instant::now() + Duration::from_secs_f64(seconds);
    loop {
        if cancel.is_some_and(CancelFlag::is_cancelled) {
            return;
        }
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(20)));
    }
}

unsafe extern "C" {
    fn arc4random_buf(buffer: *mut c_void, count: usize);
}

/// The system random number generator (`SystemRandomNumberGenerator`).
fn random_u64() -> u64 {
    let mut value = 0u64;
    // SAFETY: writes exactly 8 bytes into `value`.
    unsafe { arc4random_buf((&raw mut value).cast(), size_of::<u64>()) };
    value
}

/// `Double.random(in: lower...upper)`, as the standard library computes
/// it: an integer drawn uniformly from `0...2^53`, scaled into the range.
fn random_double_in_closed_range(lower: f64, upper: f64) -> f64 {
    let max_significand: u64 = 1 << 53;
    let bound = max_significand + 1;
    // Uniform in 0..bound, without modulo bias.
    let zone = u64::MAX - (u64::MAX % bound);
    let rand = loop {
        let candidate = random_u64();
        if candidate < zone {
            break candidate % bound;
        }
    };
    if rand == max_significand {
        return upper;
    }
    let unit_random = rand as f64 * (f64::EPSILON / 2.0);
    (upper - lower) * unit_random + lower
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_is_honoured_and_capped() {
        let policy = HTTPRetryPolicy::new("t", [429]);
        assert_eq!(policy.delay(1, Some("7")), 7.0);
        assert_eq!(policy.delay(2, Some("0")), 0.0);
        assert_eq!(policy.delay(1, Some("1.5")), 1.5);
        assert_eq!(policy.delay(1, Some("120")), 30.0);
        assert_eq!(policy.delay(1, Some("inf")), 30.0);
    }

    #[test]
    fn unusable_retry_after_falls_back_to_backoff() {
        let policy = HTTPRetryPolicy::new("t", [429]);
        // Negative, not a number, an HTTP date, leading space: Swift's
        // `Double(String)` refuses or the value is below zero.
        for header in [Some("-1"), Some("soon"), Some("Wed, 21 Oct 2026 07:28:00 GMT"), Some(" 3"), Some("nan"), None] {
            let wait = policy.delay(1, header);
            assert!((0.8..=1.2).contains(&wait), "{header:?} -> {wait}");
        }
    }

    #[test]
    fn backoff_doubles_within_the_jitter_band() {
        let policy = HTTPRetryPolicy::new("t", [500]).base_delay(0.5);
        for _ in 0..200 {
            let first = policy.delay(1, None);
            let second = policy.delay(2, None);
            let third = policy.delay(3, None);
            assert!((0.4..=0.6).contains(&first), "{first}");
            assert!((0.8..=1.2).contains(&second), "{second}");
            assert!((1.6..=2.4).contains(&third), "{third}");
        }
    }

    #[test]
    fn retry_after_is_ignored_when_not_honoured() {
        let policy = HTTPRetryPolicy::new("t", [429]).honours_retry_after(false);
        let wait = policy.delay(1, Some("25"));
        assert!((0.8..=1.2).contains(&wait), "{wait}");
    }

    #[test]
    fn jitter_is_spread() {
        let values: Vec<f64> = (0..64).map(|_| random_double_in_closed_range(0.8, 1.2)).collect();
        assert!(values.iter().all(|v| (0.8..=1.2).contains(v)));
        let min = values.iter().copied().fold(f64::INFINITY, f64::min);
        let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        assert!(max - min > 0.05, "64 draws within {min}..{max}");
    }

    #[test]
    fn defaults_and_constants() {
        let policy = HTTPRetryPolicy::new("azure", [408, 429, 500, 503]);
        assert_eq!(policy.max_attempts, 3);
        assert_eq!(policy.base_delay, 1.0);
        assert!(policy.honours_retry_after);
        assert_eq!(HTTPRetryPolicy::MAX_RETRY_AFTER_SECONDS, 30.0);
        assert_eq!(HTTPRetryPolicy::TRANSIENT_URL_ERROR_CODES, [-1001, -1005, -1009, -1006, -1004]);
    }

    #[test]
    fn fixed_formatting() {
        assert_eq!(c_format_fixed(1.005, 2), "1.00");
        assert_eq!(c_format_fixed(0.0, 1), "0.0");
        assert_eq!(c_format_fixed(f64::NAN, 1), "nan");
        assert_eq!(c_format_fixed(f64::INFINITY, 1), "inf");
    }

    #[test]
    #[should_panic(expected = "maxAttempts must be >= 1")]
    fn zero_attempts_is_a_precondition_failure() {
        let _ = HTTPRetryPolicy::new("t", [500]).max_attempts(0);
    }
}
