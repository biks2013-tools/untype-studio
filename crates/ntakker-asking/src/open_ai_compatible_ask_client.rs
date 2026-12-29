//! Port of `Sources/NtakkerCore/Asking/OpenAICompatibleAskClient.swift`.
//!
//! Single client that drives the six providers whose chat-completions
//! wire format matches OpenAI's:
//!
//! * `openai`             — POST {base}/chat/completions  (Bearer)
//! * `azure-openai` (v1)  — POST {base}/openai/v1/chat/completions  (api-key header)
//! * `azure-openai` (leg) — POST {base}/openai/deployments/<d>/chat/completions?api-version=…
//! * `azure-ai-inference` — POST {base}/chat/completions?api-version=…   (api-key header)
//! * `ollama`             — POST {base}/v1/chat/completions   (no auth)
//! * `litellm`            — POST {base}/chat/completions    (optional Bearer)
//! * `mlx`                — POST {base}/chat/completions   (no auth)
//!
//! All six accept the same `{ model, messages, stream }` request body
//! and emit the same `data: {json}\n` SSE format (terminated by
//! `data: [DONE]`).
//!
//! FR-IRQ-8: streamed token-by-token via SSE — the UI's typing indicator
//! reacts to each yielded delta.

use ntakker_core::{AnyError, CancelFlag, NtakkerError};

use crate::ask_client::{AskClient, AskTokenStream};
use crate::ask_config::AskConfig;
use crate::ask_provider::AskProvider;
use crate::async_throwing_stream::{StreamTask, stream_from_task};
use crate::json;
use crate::sse_line_parser::{AsyncLineIterator, sse_data_payload};
use crate::url_session::{UrlRequest, UrlSession};
use crate::url_support::{self, UrlComponents};

#[derive(Debug, Clone)]
pub struct OpenAICompatibleAskClient {
    pub config: AskConfig,
    pub url_session: UrlSession,
}

impl OpenAICompatibleAskClient {
    pub fn new(config: AskConfig, url_session: UrlSession) -> Self {
        OpenAICompatibleAskClient { config, url_session }
    }

    /// The body of the Swift `Task` in `streamChat`.
    fn run(&self, system: &str, user: &str, task: &StreamTask) -> Result<(), AnyError> {
        let request = self.build_request(system, user)?;
        let (mut bytes, response) = self.url_session.bytes(&request, task)?;

        if !(200..300).contains(&response.status_code) {
            // Try to capture the error body for surfacing in the
            // inline-error pane.
            let body_bytes = bytes.collect_error_body()?;
            let body = String::from_utf8_lossy(&body_bytes);
            return Err(NtakkerError::TranscriptionProviderUnavailable {
                reason: format!("HTTP {} from {}: {}", response.status_code, self.config.provider.display_name(), body),
            }
            .into());
        }

        for line in AsyncLineIterator::new(bytes).lines() {
            let line = line?;
            let Some(payload) = sse_data_payload(&line) else { continue };
            if payload == "[DONE]" {
                return Ok(());
            }
            if let Some(delta) = Self::parse_delta(payload) {
                task.yield_value(delta);
            }
        }
        Ok(())
    }

    // MARK: - Request construction

    /// The request `streamChat` sends.
    pub fn build_request(&self, system: &str, user: &str) -> Result<UrlRequest, AnyError> {
        let url = self.chat_completions_url()?;
        let mut req = UrlRequest::new(url);
        req.http_method = "POST".to_string();
        req.set_value("application/json", "Content-Type");
        req.set_value("text/event-stream", "Accept");
        self.apply_auth_headers(&mut req);

        // `OpenAIChatRequest(model:messages:stream:)` through `JSONEncoder`.
        let mut body = String::from("{\"model\":");
        json::push_json_string(&mut body, &self.config.model);
        body.push_str(",\"messages\":[");
        body.push_str(&json::chat_message("system", system));
        body.push(',');
        body.push_str(&json::chat_message("user", user));
        body.push_str("],\"stream\":true}");
        req.http_body = Some(body.into_bytes());
        Ok(req)
    }

    fn chat_completions_url(&self) -> Result<String, AnyError> {
        let config = &self.config;
        match config.provider {
            // base already ends with /v1 by default.
            AskProvider::Openai => Ok(url_support::appending_path_component(&config.endpoint, "chat/completions")),

            AskProvider::AzureOpenAI => {
                // Two URL shapes (legacy deployment-based vs. v1 GA path).
                let comps = UrlComponents::from_url_or_empty(&config.endpoint);
                if comps.scheme().is_none() {
                    comps.set_scheme("https");
                }
                if comps.host().is_none()
                    && let Some(host) = url_support::host(&config.endpoint)
                {
                    comps.set_host(&host);
                }
                if let Some(api_version) = &config.azure_api_version {
                    // Legacy: /openai/deployments/<deployment>/chat/completions?api-version=…
                    let path = format!(
                        "{}/openai/deployments/{}/chat/completions",
                        trim_trailing_slash(&comps.path()),
                        url_support::percent_encode_url_path_allowed(&config.model)
                    );
                    comps.set_path(&path);
                    comps.set_query_items(&[("api-version".to_string(), Some(api_version.clone()))]);
                } else {
                    // v1 GA: /openai/v1/chat/completions  (no api-version).
                    let path = format!("{}/openai/v1/chat/completions", trim_trailing_slash(&comps.path()));
                    comps.set_path(&path);
                }
                comps.url().ok_or_else(|| -> AnyError {
                    NtakkerError::InvalidConfigValue {
                        key: "AZURE_OPENAI_ENDPOINT".to_string(),
                        value: config.endpoint.absolute_string().to_string(),
                        expected: "absolute URL".to_string(),
                    }
                    .into()
                })
            }

            AskProvider::AzureAIInference => {
                // Foundry inference endpoint: <base>/chat/completions?api-version=…
                let comps = UrlComponents::from_url_or_empty(&config.endpoint);
                let path = format!("{}/chat/completions", trim_trailing_slash(&comps.path()));
                comps.set_path(&path);
                if let Some(v) = &config.azure_api_version {
                    comps.set_query_items(&[("api-version".to_string(), Some(v.clone()))]);
                }
                comps.url().ok_or_else(|| -> AnyError {
                    NtakkerError::InvalidConfigValue {
                        key: "AZURE_AI_INFERENCE_ENDPOINT".to_string(),
                        value: config.endpoint.absolute_string().to_string(),
                        expected: "absolute URL".to_string(),
                    }
                    .into()
                })
            }

            // Ollama exposes the OpenAI-compat surface at /v1/chat/completions.
            AskProvider::Ollama => Ok(url_support::appending_path_component(&config.endpoint, "v1/chat/completions")),

            // Both sit behind an OpenAI-compatible reverse proxy.
            AskProvider::Litellm | AskProvider::Mlx => {
                Ok(url_support::appending_path_component(&config.endpoint, "chat/completions"))
            }

            AskProvider::Anthropic | AskProvider::Google => panic!(
                "OpenAICompatibleAskClient called for non-OpenAI provider {}",
                config.provider.raw_value()
            ),
        }
    }

    fn apply_auth_headers(&self, req: &mut UrlRequest) {
        match self.config.provider {
            AskProvider::AzureOpenAI | AskProvider::AzureAIInference => {
                if let Some(key) = &self.config.api_key {
                    req.set_value(key, "api-key");
                }
            }
            AskProvider::Openai | AskProvider::Litellm => {
                if let Some(key) = &self.config.api_key {
                    req.set_value(&format!("Bearer {key}"), "Authorization");
                }
            }
            // No auth header by convention.
            AskProvider::Ollama | AskProvider::Mlx => {}
            AskProvider::Anthropic | AskProvider::Google => {}
        }
    }

    // MARK: - SSE parsing

    /// Parse one OpenAI streaming chunk JSON into a token delta string.
    /// Returns `None` when the chunk carries no text (e.g. role-only
    /// preamble, function-call deltas).
    ///
    /// Swift decodes `OpenAIStreamChunk { choices: [Choice { delta: Delta
    /// { content: String? } }] }`: every choice must decode, the first
    /// one's content is the delta.
    pub fn parse_delta(payload: &str) -> Option<String> {
        let parsed = json::parse(payload)?;
        let chunk = parsed.container()?;
        let choices = chunk.required_array("choices").ok()?;
        let mut contents: Vec<Option<String>> = Vec::with_capacity(choices.len());
        for choice in choices {
            let delta = choice.container()?.required_container("delta").ok()?;
            contents.push(delta.optional_string("content").ok()?);
        }
        contents.into_iter().next().flatten()
    }
}

fn trim_trailing_slash(s: &str) -> &str {
    s.strip_suffix('/').unwrap_or(s)
}

impl AskClient for OpenAICompatibleAskClient {
    fn stream_chat(&self, system: &str, user: &str, cancel: &CancelFlag) -> AskTokenStream {
        let (client, system, user) = (self.clone(), system.to_string(), user.to_string());
        stream_from_task(cancel, move |task| client.run(&system, &user, task))
    }
}
