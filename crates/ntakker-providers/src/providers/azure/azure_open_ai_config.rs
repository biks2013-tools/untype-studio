//! Port of `Sources/NtakkerCore/Transcription/Providers/Azure/AzureOpenAIConfig.swift`
//! — plan-007 Phase A1 §A.2.
//!
//! Resolved configuration for the Azure OpenAI batch (REST) provider.
//! Captured at provider construction so per-call `TranscriptionOptions`
//! stays stable. The struct validates URL shape and required-field
//! non-emptiness; missing required values fail with
//! `NtakkerError::TranscriptionConfigConflict` (factory level — `new` is
//! fallible).

use jiff::Timestamp;
use ntakker_core::{NtakkerError, Url, foundation};
use objc2_foundation::{NSString, NSURL};

use crate::providers::swift_strings;

#[derive(Debug, Clone, PartialEq)]
pub struct AzureOpenAIConfig {
    /// Resource endpoint, e.g. `https://my-resource.openai.azure.com` (no
    /// trailing slash).
    pub endpoint: Url,

    /// User-chosen deployment name backing `gpt-4o-mini-transcribe` (NOT
    /// the model name).
    pub deployment: String,

    /// API version. Plan-007 Phase A2 standardises on `2025-04-01-preview`
    /// (covers both batch and realtime); the provider applies that
    /// constant when the resolver forwards nothing.
    pub api_version: String,

    /// Resolved API key (`AZURE_OPENAI_API_KEY`). Non-empty.
    pub api_key: String,

    /// Optional ISO-8601 expiry; surfaces a warning ~7 days before expiry
    /// through the standard `transcriptionKeyExpired` warning path
    /// (consumed by ntakker's `TranscriptionManager`, which the studio
    /// does not run).
    pub api_key_expires_at: Option<Timestamp>,
}

impl AzureOpenAIConfig {
    /// Plan-007 §A.2 — recommended starter for the api-version when the
    /// user does not pin one (Open Decision Az-1, raised to
    /// `2025-04-01-preview` in Phase A2 §A.4.update so the same constant
    /// covers both batch and realtime).
    pub const DEFAULT_API_VERSION: &'static str = "2025-04-01-preview";

    pub fn new(
        endpoint: Url,
        deployment: &str,
        api_version: &str,
        api_key: &str,
        api_key_expires_at: Option<Timestamp>,
    ) -> Result<Self, NtakkerError> {
        // 1. Endpoint scheme + host shape — warn-don't-throw on host
        //    mismatch per §A.2 (some users may use a custom domain).
        if endpoint.scheme().map(swift_strings::lowercased).as_deref() != Some("https") {
            return Err(NtakkerError::TranscriptionConfigConflict {
                reason: format!(
                    "Azure provider requires AZURE_OPENAI_ENDPOINT to be https:// (got: {})",
                    endpoint.absolute_string()
                ),
            });
        }
        // 2. Deployment non-empty.
        let trimmed_deployment = foundation::trimming_whitespaces(deployment);
        if trimmed_deployment.is_empty() {
            return Err(NtakkerError::TranscriptionConfigConflict {
                reason: "Azure provider requires AZURE_OPENAI_DEPLOYMENT (got empty value)".to_string(),
            });
        }
        // 3. API version shape — warn-don't-throw on mismatch.
        let trimmed_version = foundation::trimming_whitespaces(api_version);
        if trimmed_version.is_empty() {
            return Err(NtakkerError::TranscriptionConfigConflict {
                reason: format!(
                    "Azure provider requires AZURE_OPENAI_API_VERSION (got empty); recommended starter '{}'",
                    Self::DEFAULT_API_VERSION
                ),
            });
        }
        // 4. API key non-empty (caller already enforced; defensive).
        if api_key.is_empty() {
            return Err(NtakkerError::TranscriptionApiKeyMissing { provider: "azure".to_string() });
        }

        Ok(AzureOpenAIConfig {
            endpoint,
            deployment: trimmed_deployment.to_string(),
            api_version: trimmed_version.to_string(),
            api_key: api_key.to_string(),
            api_key_expires_at,
        })
    }
}

/// `url.host`.
pub fn url_host(url: &Url) -> Option<String> {
    NSURL::URLWithString(&NSString::from_str(url.absolute_string()))?.host().map(|host| host.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::from_string(text).unwrap()
    }

    #[test]
    fn valid_config_is_trimmed() {
        let config = AzureOpenAIConfig::new(url("HTTPS://r.openai.azure.com"), " dep ", " v1 ", "k", None).unwrap();
        assert_eq!(config.deployment, "dep");
        assert_eq!(config.api_version, "v1");
        assert_eq!(config.api_key, "k");
        assert_eq!(url_host(&config.endpoint).as_deref(), Some("r.openai.azure.com"));
    }

    #[test]
    fn validation_errors() {
        let err = |r: Result<AzureOpenAIConfig, NtakkerError>| r.unwrap_err().to_string();
        assert_eq!(
            err(AzureOpenAIConfig::new(url("http://r.openai.azure.com"), "d", "v", "k", None)),
            "transcription configuration conflict: Azure provider requires AZURE_OPENAI_ENDPOINT to be https:// (got: http://r.openai.azure.com)"
        );
        assert_eq!(
            err(AzureOpenAIConfig::new(url("https://r"), "  ", "v", "k", None)),
            "transcription configuration conflict: Azure provider requires AZURE_OPENAI_DEPLOYMENT (got empty value)"
        );
        assert_eq!(
            err(AzureOpenAIConfig::new(url("https://r"), "d", " ", "k", None)),
            "transcription configuration conflict: Azure provider requires AZURE_OPENAI_API_VERSION (got empty); recommended starter '2025-04-01-preview'"
        );
        assert_eq!(
            AzureOpenAIConfig::new(url("https://r"), "d", "v", "", None).unwrap_err(),
            NtakkerError::TranscriptionApiKeyMissing { provider: "azure".to_string() }
        );
    }
}
