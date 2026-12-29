//! Port of `Sources/NtakkerCore/Asking/AnthropicAskClient.swift`.
//!
//! Anthropic Messages API streaming client.
//!
//! Wire shape (https://docs.anthropic.com/en/api/messages-streaming):
//!   POST  {endpoint}/messages
//!   Headers: x-api-key, anthropic-version, content-type, accept: text/event-stream
//!   Body:    { model, max_tokens, system, messages, stream: true }
//!
//! SSE events of interest:
//!   event: content_block_delta
//!   data:  { "type":"content_block_delta",
//!            "delta":{ "type":"text_delta", "text":"…" } }
//!   event: message_stop  → end-of-stream

use ntakker_core::{AnyError, CancelFlag, NtakkerError};

use crate::ask_client::{AskClient, AskTokenStream};
use crate::ask_config::AskConfig;
use crate::async_throwing_stream::{StreamTask, stream_from_task};
use crate::json;
use crate::sse_line_parser::{AsyncLineIterator, sse_data_payload};
use crate::url_session::{UrlRequest, UrlSession};
use crate::url_support;

#[derive(Debug, Clone)]
pub struct AnthropicAskClient {
    pub config: AskConfig,
    pub url_session: UrlSession,
    /// Anthropic requires a pinned `anthropic-version` header. Defaults
    /// to the date used by the SDK at time of writing; override via
    /// `ANTHROPIC_VERSION` in the env (resolved here, not in
    /// `AskConfig`, because no other provider needs it).
    pub anthropic_version: String,
}

impl AnthropicAskClient {
    /// Reads `ANTHROPIC_VERSION` from the PROCESS environment (not from
    /// the map the config was resolved from), untrimmed, as Swift does.
    pub fn new(config: AskConfig, url_session: UrlSession) -> Self {
        let anthropic_version = std::env::var("ANTHROPIC_VERSION").unwrap_or_else(|_| "2023-06-01".to_string());
        AnthropicAskClient { config, url_session, anthropic_version }
    }

    /// The body of the Swift `Task` in `streamChat`.
    fn run(&self, system: &str, user: &str, task: &StreamTask) -> Result<(), AnyError> {
        let request = self.build_request(system, user)?;
        let (mut bytes, response) = self.url_session.bytes(&request, task)?;

        if !(200..300).contains(&response.status_code) {
            let body_bytes = bytes.collect_error_body()?;
            let body = String::from_utf8_lossy(&body_bytes);
            return Err(NtakkerError::TranscriptionProviderUnavailable {
                reason: format!("HTTP {} from Anthropic: {}", response.status_code, body),
            }
            .into());
        }

        for line in AsyncLineIterator::new(bytes).lines() {
            let line = line?;
            let Some(payload) = sse_data_payload(&line) else { continue };
            if payload.is_empty() {
                continue;
            }
            if let Some(delta) = Self::parse_delta(payload) {
                task.yield_value(delta);
            }
            if Self::is_stop_event(payload) {
                return Ok(());
            }
        }
        Ok(())
    }

    // MARK: - Request

    /// The request `streamChat` sends.
    pub fn build_request(&self, system: &str, user: &str) -> Result<UrlRequest, AnyError> {
        let url = url_support::appending_path_component(&self.config.endpoint, "messages");
        let mut req = UrlRequest::new(url);
        req.http_method = "POST".to_string();
        req.set_value("application/json", "Content-Type");
        req.set_value("text/event-stream", "Accept");
        req.set_value(&self.anthropic_version, "anthropic-version");
        if let Some(key) = &self.config.api_key {
            req.set_value(key, "x-api-key");
        }
        // `AnthropicRequest(model:max_tokens:system:messages:stream:)`
        // through `JSONEncoder`.
        let mut body = String::from("{\"model\":");
        json::push_json_string(&mut body, &self.config.model);
        body.push_str(",\"max_tokens\":1024,\"system\":");
        json::push_json_string(&mut body, system);
        body.push_str(",\"messages\":[");
        body.push_str(&json::chat_message("user", user));
        body.push_str("],\"stream\":true}");
        req.http_body = Some(body.into_bytes());
        Ok(req)
    }

    // MARK: - SSE parsing

    /// Swift's `AnthropicEvent { type: String, delta: Delta? { type:
    /// String?, text: String? } }`, decoded: `(type, delta)`.
    fn decode_event(payload: &str) -> Option<(String, Option<(Option<String>, Option<String>)>)> {
        let parsed = json::parse(payload)?;
        let event = parsed.container()?;
        let event_type = event.required_string("type").ok()?;
        let delta = match event.optional_container("delta").ok()? {
            Some(delta) => Some((delta.optional_string("type").ok()?, delta.optional_string("text").ok()?)),
            None => None,
        };
        Some((event_type, delta))
    }

    pub fn parse_delta(payload: &str) -> Option<String> {
        let (event_type, delta) = Self::decode_event(payload)?;
        let (delta_type, text) = delta?;
        if event_type == "content_block_delta" && delta_type.as_deref() == Some("text_delta") { text } else { None }
    }

    pub fn is_stop_event(payload: &str) -> bool {
        matches!(Self::decode_event(payload), Some((event_type, _)) if event_type == "message_stop")
    }
}

impl AskClient for AnthropicAskClient {
    fn stream_chat(&self, system: &str, user: &str, cancel: &CancelFlag) -> AskTokenStream {
        let (client, system, user) = (self.clone(), system.to_string(), user.to_string());
        stream_from_task(cancel, move |task| client.run(&system, &user, task))
    }
}
