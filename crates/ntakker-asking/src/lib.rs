//! Port of `Sources/NtakkerCore/Asking` — ntakker's Ask configuration and
//! the streaming chat clients untype studio uses for questions and minutes.
//!
//! One module per Swift file:
//!
//! * [`ask_config`] — `AskConfig.swift` (`AskConfig`, `AskConfigResolver`)
//! * [`ask_provider`] — `AskProvider.swift`
//! * [`ask_client_factory`] — `AskClientFactory.swift`
//! * [`ask_client`] — `AskClient.swift`
//! * [`open_ai_compatible_ask_client`] — `OpenAICompatibleAskClient.swift`
//! * [`anthropic_ask_client`] — `AnthropicAskClient.swift`
//! * [`google_gemini_ask_client`] — `GoogleGeminiAskClient.swift`
//! * [`sse_line_parser`] — `SSELineParser.swift`
//!
//! and what those files take from Swift and Foundation:
//!
//! * [`async_throwing_stream`] — `AsyncThrowingStream<String, Error>` with a
//!   producing `Task`, as a blocking iterator
//! * [`url_session`] — `URLSession.bytes(for:)`, `URLRequest`, `URLError`
//! * [`url_support`] — `URL` / `URLComponents` operations (through Foundation)
//! * [`json`] — `JSONDecoder`'s reading of a payload, `JSONEncoder`'s strings
//!
//! Not ported, because untype studio never calls them: `AskContextWindow`,
//! `AskPromptBuilder`, `AskService`, `QASessionSidecar`,
//! `QASessionSidecarReader`. No ported file uses a type of theirs.

pub mod anthropic_ask_client;
pub mod ask_client;
pub mod ask_client_factory;
pub mod ask_config;
pub mod ask_provider;
pub mod async_throwing_stream;
pub mod google_gemini_ask_client;
pub mod json;
pub mod open_ai_compatible_ask_client;
pub mod sse_line_parser;
pub mod url_session;
pub mod url_support;

pub use ask_client::{AskClient, AskTokenStream};
pub use ask_client_factory::AskClientFactory;
pub use ask_config::{AskConfig, AskConfigResolver};
pub use ask_provider::AskProvider;
pub use url_session::{UrlError, UrlRequest, UrlSession};
