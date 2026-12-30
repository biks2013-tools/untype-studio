//! Port of `Sources/NtakkerCore/Asking/AskConfig.swift`.
//!
//! Single source of truth for the Q&A feature's LLM configuration.
//!
//! Resolution chain (the `~/.tool-agents/untype-studio/.env` file is already
//! loaded into the process environment at app startup by
//! `EnvFileStore.loadIntoProcess(toolName:)`, so the environment reflects
//! the merged view):
//!
//! 1. `UNTYPE_STUDIO_ASK_PROVIDER` — REQUIRED. One of the eight standard provider
//!    ids. No fallback.
//! 2. `UNTYPE_STUDIO_ASK_MODEL` — Optional. When unset, the provider's
//!    conventional default is used; provider families that have NO sane
//!    default (azure-ai-inference / ollama / litellm / mlx) raise
//!    `NtakkerError::MissingRequiredConfig`.
//! 3. Per-provider credentials — REQUIRED per provider. Vendor-canonical
//!    names: `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GOOGLE_API_KEY` (alias
//!    `GEMINI_API_KEY`), `AZURE_OPENAI_*`, `AZURE_AI_INFERENCE_*`,
//!    `OLLAMA_HOST`, `LITELLM_PROXY_URL` (alias `LITELLM_API_BASE`),
//!    `MLX_BASE_URL`.
//!
//! The resolver returns a single `AskConfig` that downstream clients can
//! consume without re-reading the environment, OR fails with a typed
//! `NtakkerError` that the UI surfaces inline (FR-IRQ-19). Neither the
//! provider selection nor any credential receives a silent default.

use std::collections::HashMap;

use ntakker_core::foundation::{self, Url};
use ntakker_core::{NtakkerError, RawRepresentable};

use crate::ask_provider::AskProvider;
use crate::url_support;

/// Fully-resolved configuration for one Q&A request. Built by
/// [`AskConfigResolver::resolve`] from the process environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskConfig {
    pub provider: AskProvider,
    /// Model identifier passed to the provider. For Azure OpenAI in
    /// deployment-based mode this is the deployment name; for Azure
    /// OpenAI v1 GA this is also the deployment name (Azure routes by
    /// deployment regardless of which URL shape we choose).
    pub model: String,
    /// Base URL of the provider's HTTP endpoint. Already includes any
    /// `/openai/v1` or `/v1` prefix the provider needs; clients append
    /// the per-route path (`/chat/completions`, `/messages`, …).
    pub endpoint: Url,
    /// Bearer / api-key used for `Authorization` (OpenAI / Anthropic) or
    /// `api-key` (Azure) headers. `None` for fully unauthenticated local
    /// endpoints (Ollama default).
    pub api_key: Option<String>,
    /// Optional Azure API version (only set for legacy deployment-based
    /// Azure OpenAI URLs).
    pub azure_api_version: Option<String>,
    /// Maximum number of transcript minutes to include in the prompt
    /// window. Sourced from `UNTYPE_STUDIO_ASK_CONTEXT_MINUTES`, default 5
    /// (FR-IRQ-6, FR-IRQ-17). Clamped to 1...30.
    pub context_minutes: i64,
}

impl AskConfig {
    pub fn new(
        provider: AskProvider,
        model: String,
        endpoint: Url,
        api_key: Option<String>,
        azure_api_version: Option<String>,
        context_minutes: i64,
    ) -> AskConfig {
        AskConfig { provider, model, endpoint, api_key, azure_api_version, context_minutes }
    }
}

/// Pure resolver for `AskConfig`. Reads from an environment map (the
/// process environment includes the values loaded out of
/// `~/.tool-agents/untype-studio/.env` at app startup — see
/// `EnvFileStore::load_into_process`).
pub struct AskConfigResolver;

impl AskConfigResolver {
    /// The conventional sources we report in
    /// `NtakkerError::MissingRequiredConfig.sources_checked` so the inline
    /// error surface can point the user at where to set the missing key.
    pub const CANONICAL_SOURCES: [&'static str; 2] = ["shell environment", "~/.tool-agents/untype-studio/.env"];

    /// `canonicalSources`, as owned strings.
    pub fn canonical_sources() -> Vec<String> {
        Self::CANONICAL_SOURCES.iter().map(|s| s.to_string()).collect()
    }

    /// `resolve()` with its default argument: the process environment.
    pub fn resolve_from_process_environment() -> Result<AskConfig, NtakkerError> {
        Self::resolve(&foundation::process_environment())
    }

    /// Resolve a fully-populated `AskConfig` from the environment.
    /// Fails with `NtakkerError::MissingRequiredConfig` when a required
    /// slot is unset; the caller is responsible for surfacing the error
    /// inline (FR-IRQ-19).
    pub fn resolve(env: &HashMap<String, String>) -> Result<AskConfig, NtakkerError> {
        let get = |key: &str| Self::non_empty(env.get(key).map(String::as_str));

        // 1. Provider — required.
        let Some(provider_raw) = get("UNTYPE_STUDIO_ASK_PROVIDER") else {
            return Err(Self::missing("UNTYPE_STUDIO_ASK_PROVIDER"));
        };
        let Some(provider) = AskProvider::from_env_value(&provider_raw) else {
            return Err(NtakkerError::InvalidConfigValue {
                key: "UNTYPE_STUDIO_ASK_PROVIDER".to_string(),
                value: provider_raw,
                expected: AskProvider::ALL_CASES.iter().map(|p| p.raw_value()).collect::<Vec<_>>().join(" | "),
            });
        };

        // 2. Context-minutes (optional, default 5, clamp 1...30).
        let context_minutes: i64 = match get("UNTYPE_STUDIO_ASK_CONTEXT_MINUTES").and_then(|raw| foundation::parse_int(&raw)) {
            Some(n) => n.clamp(1, 30),
            None => 5,
        };

        // 3. Per-provider resolution.
        match provider {
            AskProvider::Openai => {
                let key = Self::required(env, "OPENAI_API_KEY")?;
                let base = Self::url(env, "OPENAI_BASE_URL", "https://api.openai.com/v1")?;
                let model = get("UNTYPE_STUDIO_ASK_MODEL").unwrap_or_else(|| "gpt-4o-mini".to_string());
                Ok(AskConfig::new(provider, model, base, Some(key), None, context_minutes))
            }

            AskProvider::Anthropic => {
                let key = Self::required(env, "ANTHROPIC_API_KEY")?;
                let base = Self::url(env, "ANTHROPIC_BASE_URL", "https://api.anthropic.com/v1")?;
                let model = get("UNTYPE_STUDIO_ASK_MODEL").unwrap_or_else(|| "claude-haiku-4-5-20251001".to_string());
                Ok(AskConfig::new(provider, model, base, Some(key), None, context_minutes))
            }

            AskProvider::Google => {
                let Some(resolved) = get("GOOGLE_API_KEY").or_else(|| get("GEMINI_API_KEY")) else {
                    return Err(Self::missing("GOOGLE_API_KEY (or GEMINI_API_KEY)"));
                };
                let base = Self::url(env, "GOOGLE_BASE_URL", "https://generativelanguage.googleapis.com/v1beta")?;
                let model = get("UNTYPE_STUDIO_ASK_MODEL").unwrap_or_else(|| "gemini-2.5-flash".to_string());
                Ok(AskConfig::new(provider, model, base, Some(resolved), None, context_minutes))
            }

            AskProvider::AzureOpenAI => {
                let key = Self::required(env, "AZURE_OPENAI_API_KEY")?;
                let endpoint_raw = Self::required(env, "AZURE_OPENAI_ENDPOINT")?;
                let Some(base) = Url::from_string(&endpoint_raw) else {
                    return Err(NtakkerError::InvalidConfigValue {
                        key: "AZURE_OPENAI_ENDPOINT".to_string(),
                        value: endpoint_raw,
                        expected: "absolute URL (e.g. https://<resource>.openai.azure.com)".to_string(),
                    });
                };
                let deployment = Self::required(env, "AZURE_OPENAI_DEPLOYMENT")?;
                // An unset api-version selects the new `v1` GA path; a set
                // value preserves the legacy deployment-based URL pattern.
                let api_version = get("AZURE_OPENAI_API_VERSION");
                // For Azure, model id == deployment name (the SDK passes it
                // through as the `model` field even in deployment-based URLs).
                let model = get("UNTYPE_STUDIO_ASK_MODEL").unwrap_or(deployment);
                Ok(AskConfig::new(provider, model, base, Some(key), api_version, context_minutes))
            }

            AskProvider::AzureAIInference => {
                let Some(resolved_key) = get("AZURE_AI_INFERENCE_KEY").or_else(|| get("ANTHROPIC_FOUNDRY_API_KEY")) else {
                    return Err(Self::missing("AZURE_AI_INFERENCE_KEY (or ANTHROPIC_FOUNDRY_API_KEY)"));
                };
                let endpoint_raw = get("AZURE_AI_INFERENCE_ENDPOINT").or_else(|| get("ANTHROPIC_FOUNDRY_ENDPOINT"));
                let Some(base) = endpoint_raw.as_deref().and_then(Url::from_string) else {
                    return Err(Self::missing("AZURE_AI_INFERENCE_ENDPOINT (or ANTHROPIC_FOUNDRY_ENDPOINT)"));
                };
                let Some(model) = get("UNTYPE_STUDIO_ASK_MODEL") else {
                    return Err(Self::missing("UNTYPE_STUDIO_ASK_MODEL"));
                };
                // Foundry exposes a fixed api-version param on its inference
                // endpoint. Use the documented default but allow override.
                let api_version =
                    get("AZURE_AI_INFERENCE_API_VERSION").unwrap_or_else(|| "2024-05-01-preview".to_string());
                Ok(AskConfig::new(provider, model, base, Some(resolved_key), Some(api_version), context_minutes))
            }

            AskProvider::Ollama => {
                let base = Self::url(env, "OLLAMA_HOST", "http://127.0.0.1:11434")?;
                let Some(model) = get("UNTYPE_STUDIO_ASK_MODEL") else {
                    return Err(Self::missing("UNTYPE_STUDIO_ASK_MODEL"));
                };
                Ok(AskConfig::new(provider, model, base, None, None, context_minutes))
            }

            AskProvider::Litellm => {
                let base_raw = get("LITELLM_PROXY_URL").or_else(|| get("LITELLM_API_BASE"));
                let Some(base) = base_raw.as_deref().and_then(Url::from_string) else {
                    return Err(Self::missing("LITELLM_PROXY_URL (or LITELLM_API_BASE)"));
                };
                let Some(model) = get("UNTYPE_STUDIO_ASK_MODEL") else {
                    return Err(Self::missing("UNTYPE_STUDIO_ASK_MODEL"));
                };
                Ok(AskConfig::new(provider, model, base, get("LITELLM_API_KEY"), None, context_minutes))
            }

            AskProvider::Mlx => {
                let base_raw = get("MLX_BASE_URL").unwrap_or_else(|| "http://127.0.0.1:8080/v1".to_string());
                let Some(base) = Url::from_string(&base_raw) else {
                    return Err(NtakkerError::InvalidConfigValue {
                        key: "MLX_BASE_URL".to_string(),
                        value: base_raw,
                        expected: "absolute URL of the local MLX-LM server".to_string(),
                    });
                };
                let Some(model) = get("UNTYPE_STUDIO_ASK_MODEL") else {
                    return Err(Self::missing("UNTYPE_STUDIO_ASK_MODEL"));
                };
                Ok(AskConfig::new(provider, model, base, None, None, context_minutes))
            }
        }
    }

    // MARK: - Helpers

    fn missing(key: &str) -> NtakkerError {
        NtakkerError::MissingRequiredConfig { key: key.to_string(), sources_checked: Self::canonical_sources() }
    }

    fn required(env: &HashMap<String, String>, key: &str) -> Result<String, NtakkerError> {
        Self::non_empty(env.get(key).map(String::as_str)).ok_or_else(|| Self::missing(key))
    }

    /// Parse an endpoint override. A malformed value used to crash the
    /// app through a force-unwrap (EVAL-2026-10-16 INF-7); it now raises
    /// `InvalidConfigValue`. Requires an absolute URL (scheme + host) —
    /// `URL(string:)` alone accepts relative strings such as "abc".
    fn url(env: &HashMap<String, String>, key: &str, fallback: &str) -> Result<Url, NtakkerError> {
        let raw = Self::non_empty(env.get(key).map(String::as_str)).unwrap_or_else(|| fallback.to_string());
        match Url::from_string(&raw) {
            Some(parsed) if parsed.scheme().is_some() && url_support::host(&parsed).is_some() => Ok(parsed),
            _ => Err(NtakkerError::InvalidConfigValue {
                key: key.to_string(),
                value: raw,
                expected: format!("absolute URL (e.g. {fallback})"),
            }),
        }
    }

    fn non_empty(raw: Option<&str>) -> Option<String> {
        let t = foundation::trimming_whitespaces_and_newlines(raw?);
        if t.is_empty() { None } else { Some(t.to_string()) }
    }
}
