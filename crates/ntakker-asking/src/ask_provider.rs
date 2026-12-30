//! Port of `Sources/NtakkerCore/Asking/AskProvider.swift`.
//!
//! Vendor-canonical identifier surface for the LLM provider driving the
//! Q&A feature. The eight supported providers use the vendors' own env-var
//! names, so keys already in `~/.tool-agents/untype-studio/.env` are reused
//! verbatim.
//!
//! The enum's raw value is the on-the-wire env-var value of
//! `UNTYPE_STUDIO_ASK_PROVIDER`; the matching legacy aliases are accepted in
//! [`AskProvider::from_env_value`] so users carrying older configs keep
//! working.

use ntakker_core::RawRepresentable;
use ntakker_core::foundation;

/// The eight standard LLM providers ntakker-cli's Q&A surface can target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AskProvider {
    Openai,
    Anthropic,
    Google,
    AzureOpenAI,
    AzureAIInference,
    Ollama,
    Litellm,
    Mlx,
}

impl RawRepresentable for AskProvider {
    const ALL_CASES: &'static [Self] = &[
        AskProvider::Openai,
        AskProvider::Anthropic,
        AskProvider::Google,
        AskProvider::AzureOpenAI,
        AskProvider::AzureAIInference,
        AskProvider::Ollama,
        AskProvider::Litellm,
        AskProvider::Mlx,
    ];

    fn raw_value(&self) -> &'static str {
        match self {
            AskProvider::Openai => "openai",
            AskProvider::Anthropic => "anthropic",
            AskProvider::Google => "google",
            AskProvider::AzureOpenAI => "azure-openai",
            AskProvider::AzureAIInference => "azure-ai-inference",
            AskProvider::Ollama => "ollama",
            AskProvider::Litellm => "litellm",
            AskProvider::Mlx => "mlx",
        }
    }
}

impl AskProvider {
    /// `allCases`, in declaration order.
    pub fn all_cases() -> &'static [AskProvider] {
        Self::ALL_CASES
    }

    /// `rawValue`.
    pub fn raw_value(&self) -> &'static str {
        RawRepresentable::raw_value(self)
    }

    /// `init?(rawValue:)`.
    pub fn from_raw_value(raw: &str) -> Option<AskProvider> {
        <Self as RawRepresentable>::from_raw_value(raw)
    }

    /// `id` (`Identifiable`): the raw value.
    pub fn id(&self) -> &'static str {
        self.raw_value()
    }

    /// `init?(envValue:)`. Parse the user-facing string (typically the
    /// `UNTYPE_STUDIO_ASK_PROVIDER` env value) into an `AskProvider`. Lowercases
    /// first and accepts a small set of legacy aliases.
    pub fn from_env_value(raw: &str) -> Option<AskProvider> {
        let trimmed = foundation::trimming_whitespaces_and_newlines(raw).to_lowercase();
        match trimmed.as_str() {
            "openai" => Some(AskProvider::Openai),
            "anthropic" | "claude" => Some(AskProvider::Anthropic),
            "google" | "gemini" => Some(AskProvider::Google),
            "azure-openai" | "azure_openai" | "azure" => Some(AskProvider::AzureOpenAI),
            "azure-ai-inference" | "azure_ai_inference" | "foundry" => Some(AskProvider::AzureAIInference),
            "ollama" => Some(AskProvider::Ollama),
            "litellm" => Some(AskProvider::Litellm),
            "mlx" | "mlx-lm" => Some(AskProvider::Mlx),
            _ => None,
        }
    }

    /// Human-readable display name used by the privacy disclosure sheet
    /// and the inline-error pane.
    pub fn display_name(&self) -> &'static str {
        match self {
            AskProvider::Openai => "OpenAI",
            AskProvider::Anthropic => "Anthropic",
            AskProvider::Google => "Google Gemini",
            AskProvider::AzureOpenAI => "Azure OpenAI",
            AskProvider::AzureAIInference => "Azure AI Foundry",
            AskProvider::Ollama => "Ollama (local)",
            AskProvider::Litellm => "LiteLLM proxy",
            AskProvider::Mlx => "MLX (local)",
        }
    }

    /// Whether sending data to this provider crosses the local boundary.
    /// Used by `FR-IRQ-18` to decide if the first-cloud-call disclosure
    /// sheet must be shown. Per the requirements doc, Ollama and MLX
    /// are local-only by construction; LiteLLM is treated as cloud
    /// because its proxy can target either local or remote backends and
    /// we cannot prove which from configuration alone.
    pub fn is_cloud(&self) -> bool {
        !matches!(self, AskProvider::Ollama | AskProvider::Mlx)
    }
}
