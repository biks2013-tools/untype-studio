//! Port of `Sources/NtakkerCore/Asking/AskClient.swift`.
//!
//! Streaming-chat surface implemented by the three provider-family
//! clients (OpenAI-compatible / Anthropic / Gemini).
//!
//! The stream intentionally carries *raw token deltas* — not whole
//! answers. The UI accumulates the stream into a single answer string,
//! which gives the in-progress "streaming…" indicator something to react
//! to (FR-IRQ-8) without forcing a richer event surface on every provider.

use ntakker_core::{AnyError, CancelFlag};

/// Swift's `AsyncThrowingStream<String, Error>`: a blocking iterator of
/// token deltas. An `Err` item is the stream's thrown error and is its
/// last item. The errors are the ones the Swift clients throw:
/// `ntakker_core::NtakkerError` (configuration, HTTP status) and
/// [`crate::UrlError`] (what `URLSession` throws).
pub type AskTokenStream = Box<dyn Iterator<Item = Result<String, AnyError>> + Send>;

/// Streaming-chat client. One concrete implementation per provider family.
pub trait AskClient: Send + Sync {
    /// Stream a chat completion. The request starts at once, on its own
    /// thread; the returned stream yields incremental text deltas —
    /// concatenate them in order to obtain the full answer. The stream
    /// terminates normally on `[DONE]` / end-of-body and fails on
    /// HTTP-error / network failure.
    ///
    /// `cancel` is the cancellation of the consuming Swift task: once it
    /// is raised the stream gives what it had already received and then
    /// ends, WITHOUT an error (as `for try await` over an
    /// `AsyncThrowingStream` does in a cancelled task), and the connection
    /// is closed. Dropping the stream closes the connection too.
    fn stream_chat(&self, system: &str, user: &str, cancel: &CancelFlag) -> AskTokenStream;
}
