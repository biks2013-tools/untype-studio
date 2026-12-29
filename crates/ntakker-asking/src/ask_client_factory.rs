//! Port of `Sources/NtakkerCore/Asking/AskClientFactory.swift`.
//!
//! Pick the right concrete `AskClient` implementation for the resolved
//! `AskConfig.provider`. Centralised so any caller can dispatch in a
//! single line.

use crate::anthropic_ask_client::AnthropicAskClient;
use crate::ask_client::AskClient;
use crate::ask_config::AskConfig;
use crate::ask_provider::AskProvider;
use crate::google_gemini_ask_client::GoogleGeminiAskClient;
use crate::open_ai_compatible_ask_client::OpenAICompatibleAskClient;
use crate::url_session::UrlSession;

pub struct AskClientFactory;

impl AskClientFactory {
    /// `make(config:)` with its default `urlSession: .shared`.
    pub fn make(config: &AskConfig) -> Box<dyn AskClient> {
        Self::make_with_url_session(config, UrlSession::shared())
    }

    /// Build a streaming chat client for the resolved config. The
    /// concrete type is hidden so callers never see the provider-family
    /// distinction.
    pub fn make_with_url_session(config: &AskConfig, url_session: UrlSession) -> Box<dyn AskClient> {
        match config.provider {
            AskProvider::Openai
            | AskProvider::AzureOpenAI
            | AskProvider::AzureAIInference
            | AskProvider::Ollama
            | AskProvider::Litellm
            | AskProvider::Mlx => Box::new(OpenAICompatibleAskClient::new(config.clone(), url_session)),
            AskProvider::Anthropic => Box::new(AnthropicAskClient::new(config.clone(), url_session)),
            AskProvider::Google => Box::new(GoogleGeminiAskClient::new(config.clone(), url_session)),
        }
    }
}
