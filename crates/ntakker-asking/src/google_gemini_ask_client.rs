//! Port of `Sources/NtakkerCore/Asking/GoogleGeminiAskClient.swift`.
//!
//! Gemini streamGenerateContent SSE client.
//!
//! Wire shape (https://ai.google.dev/api/generate-content#method:-models.streamgeneratecontent):
//!   POST  {endpoint}/models/<model>:streamGenerateContent?alt=sse&key=<apikey>
//!   Body: { systemInstruction: {parts:[{text:…}]},
//!           contents: [{ role:"user", parts:[{text:…}] }] }
//!
//! SSE events: `data: {json}\n\n` where `json.candidates[0].content.parts[*].text`
//! carries the token deltas. End-of-stream is signalled by closing the
//! connection (no explicit `[DONE]`).

use ntakker_core::{AnyError, CancelFlag, NtakkerError};

use crate::ask_client::{AskClient, AskTokenStream};
use crate::ask_config::{AskConfig, AskConfigResolver};
use crate::async_throwing_stream::{StreamTask, stream_from_task};
use crate::json;
use crate::sse_line_parser::{AsyncLineIterator, sse_data_payload};
use crate::url_session::{UrlRequest, UrlSession};
use crate::url_support::{self, UrlComponents};

#[derive(Debug, Clone)]
pub struct GoogleGeminiAskClient {
    pub config: AskConfig,
    pub url_session: UrlSession,
}

impl GoogleGeminiAskClient {
    pub fn new(config: AskConfig, url_session: UrlSession) -> Self {
        GoogleGeminiAskClient { config, url_session }
    }

    /// The body of the Swift `Task` in `streamChat`.
    fn run(&self, system: &str, user: &str, task: &StreamTask) -> Result<(), AnyError> {
        let request = self.build_request(system, user)?;
        let (mut bytes, response) = self.url_session.bytes(&request, task)?;

        if !(200..300).contains(&response.status_code) {
            let body_bytes = bytes.collect_error_body()?;
            let body = String::from_utf8_lossy(&body_bytes);
            return Err(NtakkerError::TranscriptionProviderUnavailable {
                reason: format!("HTTP {} from Gemini: {}", response.status_code, body),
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
        }
        Ok(())
    }

    // MARK: - Request

    /// The request `streamChat` sends.
    pub fn build_request(&self, system: &str, user: &str) -> Result<UrlRequest, AnyError> {
        let Some(key) = &self.config.api_key else {
            return Err(NtakkerError::MissingRequiredConfig {
                key: "GOOGLE_API_KEY".to_string(),
                sources_checked: AskConfigResolver::canonical_sources(),
            }
            .into());
        };
        let comps = UrlComponents::from_url_or_empty(&self.config.endpoint);
        let path = comps.path();
        let base_path = path.strip_suffix('/').unwrap_or(&path);
        comps.set_path(&format!(
            "{}/models/{}:streamGenerateContent",
            base_path,
            url_support::percent_encode_url_path_allowed(&self.config.model)
        ));
        let mut items = comps.query_items();
        items.push(("alt".to_string(), Some("sse".to_string())));
        items.push(("key".to_string(), Some(key.clone())));
        comps.set_query_items(&items);
        let Some(url) = comps.url() else {
            return Err(NtakkerError::InvalidConfigValue {
                key: "GOOGLE_BASE_URL".to_string(),
                value: self.config.endpoint.absolute_string().to_string(),
                expected: "absolute URL".to_string(),
            }
            .into());
        };
        let mut req = UrlRequest::new(url);
        req.http_method = "POST".to_string();
        req.set_value("application/json", "Content-Type");
        req.set_value("text/event-stream", "Accept");

        // `GeminiRequest(systemInstruction:contents:)` through `JSONEncoder`.
        let mut body = String::from("{\"systemInstruction\":{\"parts\":[{\"text\":");
        json::push_json_string(&mut body, system);
        body.push_str("}]},\"contents\":[{\"role\":\"user\",\"parts\":[{\"text\":");
        json::push_json_string(&mut body, user);
        body.push_str("}]}]}");
        req.http_body = Some(body.into_bytes());
        Ok(req)
    }

    /// Swift decodes `GeminiStreamChunk { candidates: [Candidate {
    /// content: Content? { parts: [Part { text: String? }]? } }]? }`:
    /// every candidate must decode; the first one's texts, joined, are
    /// the delta, and an empty result is no delta.
    pub fn parse_delta(payload: &str) -> Option<String> {
        let parsed = json::parse(payload)?;
        let chunk = parsed.container()?;
        let candidates = chunk.optional_array("candidates").ok()?;
        let mut texts: Vec<String> = Vec::new();
        for candidate in candidates.unwrap_or(&[]) {
            let candidate = candidate.container()?;
            let mut text = String::new();
            if let Some(content) = candidate.optional_container("content").ok()? {
                for part in content.optional_array("parts").ok()?.unwrap_or(&[]) {
                    if let Some(t) = part.container()?.optional_string("text").ok()? {
                        text.push_str(&t);
                    }
                }
            }
            texts.push(text);
        }
        let text = texts.into_iter().next()?;
        if text.is_empty() { None } else { Some(text) }
    }
}

impl AskClient for GoogleGeminiAskClient {
    fn stream_chat(&self, system: &str, user: &str, cancel: &CancelFlag) -> AskTokenStream {
        let (client, system, user) = (self.clone(), system.to_string(), user.to_string());
        stream_from_task(cancel, move |task| client.run(&system, &user, task))
    }
}
