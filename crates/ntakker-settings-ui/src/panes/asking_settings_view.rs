//! Port of `Sources/NtakkerSettingsUI/Panes/AskingSettingsView.swift` —
//! plan-015 Phase 4 Settings surface. Configures the in-recording Q&A
//! (Asking) feature — provider selection, model override, transcript
//! context window, and per-provider credentials.
//!
//! All values persist to `~/.tool-agents/untype-studio/.env` (mode 0600)
//! via `EnvFileStore` so the next app launch reads them through the
//! standard four-tier resolution chain. The view re-renders its
//! credentials region whenever the provider picker changes so the
//! user only sees the fields that matter for the active selection.
//!
//! The Azure OpenAI and Gemini credential fields are intentionally NOT
//! duplicated here — they live in their dedicated panels
//! (`AzureBatchSettingsView`, `GeminiSettingsView`) and are shared
//! with the transcription side. This view links the user to those
//! panels via inline help text.

use ntakker_asking::AskProvider;
use ntakker_core::foundation;

use crate::panes::scroll_pane::{PaneItem, PendingEffect, ScrollPane};
use crate::provider_key_field::ProviderKeyField;
use crate::settings_file::SettingsFile;
use crate::settings_row_helpers::{SettingsIntRow, SettingsTextRow};

const PROVIDER_KEY: &str = "UNTYPE_STUDIO_ASK_PROVIDER";

#[derive(Clone, Debug)]
pub struct AskingSettingsView {
    file: SettingsFile,
    /// Mirrors `UNTYPE_STUDIO_ASK_PROVIDER` so the conditional credential
    /// sub-section can re-render when the user changes the picker.
    provider: String,
    pane: ScrollPane,
    caption_id: u64,
    model_row_id: u64,
    /// The number of items before the credentials.
    fixed_len: usize,
}

impl AskingSettingsView {
    /// The picker's options: stored value and label.
    pub fn provider_options() -> Vec<(&'static str, &'static str)> {
        vec![
            ("", "— Not configured —"),
            ("azure-openai", AskProvider::AzureOpenAI.display_name()),
            ("openai", AskProvider::Openai.display_name()),
            ("anthropic", AskProvider::Anthropic.display_name()),
            ("google", AskProvider::Google.display_name()),
            ("azure-ai-inference", AskProvider::AzureAIInference.display_name()),
            ("ollama", AskProvider::Ollama.display_name()),
            ("litellm", AskProvider::Litellm.display_name()),
            ("mlx", AskProvider::Mlx.display_name()),
        ]
    }

    pub fn new(file: &SettingsFile) -> Self {
        let mut pane = ScrollPane::new(file);
        // ------------------------------------------------------
        // Header
        // ------------------------------------------------------
        pane.push(PaneItem::Title("Asking — in-recording Q&A".into()));
        pane.push(PaneItem::HelperText(
            "Configures the Asking pane in the popover. Each question you submit, together with the last N minutes of your live transcript, is sent to the selected LLM provider over HTTPS. untype studio stores no chat history server-side — answers are streamed locally and persisted only in the Q&A sidecar next to the audio file.".into(),
        ));
        // ------------------------------------------------------
        // Provider + tuning
        // ------------------------------------------------------
        pane.push(PaneItem::SectionHeader("Provider".into()));
        pane.push(PaneItem::ProviderPicker);
        let caption_id = pane.push(PaneItem::Caption(Self::provider_caption("").to_string()));
        let model_row_id = pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Model override",
            "UNTYPE_STUDIO_ASK_MODEL",
            Self::model_placeholder(""),
            Some(Self::model_help_text("")),
            None,
        )));
        pane.push(PaneItem::IntRow(SettingsIntRow::new(
            file,
            "Context window (min)",
            "UNTYPE_STUDIO_ASK_CONTEXT_MINUTES",
            1..=30,
            Some("How many minutes of the recent transcript to include with every question. Larger windows give better answers but cost more tokens and slow first-token latency."),
            Some(5),
        )));
        let fixed_len = pane.len();
        AskingSettingsView { file: file.clone(), provider: String::new(), pane, caption_id, model_row_id, fixed_len }
    }

    /// The rows the pane has with `provider` chosen. Nothing is read or
    /// written: they have not come on screen.
    pub(crate) fn rows_with(file: &SettingsFile, provider: AskProvider) -> ScrollPane {
        let mut view = Self::new(file);
        view.credentials_section(provider);
        view.pane
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    /// The index of the selected option of [`provider_options`](Self::provider_options).
    pub fn selected_index(&self) -> Option<usize> {
        Self::provider_options().iter().position(|(id, _)| *id == self.provider)
    }

    pub fn pane(&self) -> &ScrollPane {
        &self.pane
    }

    pub fn pane_mut(&mut self) -> &mut ScrollPane {
        &mut self.pane
    }

    /// The pane came on screen: the rows' `.onAppear`, then
    /// `.onAppear(perform: reload)` and, when a provider is stored, the
    /// `.onChange(of: provider)` that follows it — which writes the
    /// provider's canonical name back to the file.
    pub fn appear(&mut self) -> Vec<PendingEffect> {
        let mut pending = self.pane.appear();
        let before = self.provider.clone();
        self.reload();
        if self.provider != before {
            self.commit_provider();
            pending.extend(self.provider_changed());
        }
        pending
    }

    /// The user chose option `index` of the picker.
    pub fn select(&mut self, index: usize) -> Vec<PendingEffect> {
        let Some((id, _)) = Self::provider_options().get(index).copied() else { return Vec::new() };
        if self.provider == id {
            return Vec::new();
        }
        self.provider = id.to_string();
        self.commit_provider();
        self.provider_changed()
    }

    /// What the body shows differently for another provider: the caption,
    /// the model row's placeholder and help, and the credentials.
    fn provider_changed(&mut self) -> Vec<PendingEffect> {
        let provider = self.provider.clone();
        if let Some(PaneItem::Caption(caption)) = self.pane.item_mut(self.caption_id) {
            *caption = Self::provider_caption(&provider).to_string();
        }
        if let Some(PaneItem::TextRow(row)) = self.pane.item_mut(self.model_row_id) {
            row.placeholder = Self::model_placeholder(&provider).to_string();
            row.help_text = Some(Self::model_help_text(&provider).to_string());
        }
        self.pane.truncate(self.fixed_len);
        // ------------------------------------------------------
        // Credentials (provider-conditional)
        // ------------------------------------------------------
        if !provider.is_empty() {
            if let Some(resolved) = AskProvider::from_env_value(&provider) {
                self.pane.push(PaneItem::Divider);
                self.credentials_section(resolved);
            }
        }
        self.pane.appear_from(self.fixed_len)
    }

    fn provider_caption(provider: &str) -> &'static str {
        let resolved = if provider.is_empty() { None } else { AskProvider::from_env_value(provider) };
        match resolved {
            Some(provider) if provider.is_cloud() => "Cloud provider — first question opens a one-time privacy disclosure.",
            Some(_) => "Local provider — no data leaves your machine.",
            None => "Required. Without a provider the Asking pane shows an inline configuration error.",
        }
    }

    // MARK: - Credentials sub-section

    fn credentials_section(&mut self, resolved: AskProvider) {
        let file = self.file.clone();
        let file = &file;
        let pane = &mut self.pane;
        pane.push(PaneItem::SectionHeader("Credentials".into()));

        match resolved {
            AskProvider::Openai => {
                pane.push(PaneItem::KeyField(ProviderKeyField::new(
                    file,
                    "openai",
                    "OPENAI_API_KEY",
                    "OpenAI API key",
                    Some("https://platform.openai.com/api-keys"),
                )));
                pane.push(PaneItem::TextRow(SettingsTextRow::new(
                    file,
                    "Base URL",
                    "OPENAI_BASE_URL",
                    "https://api.openai.com/v1",
                    Some("Optional. Override only when routing through an OpenAI-compatible proxy."),
                    None,
                )));
            }
            AskProvider::Anthropic => {
                pane.push(PaneItem::KeyField(ProviderKeyField::new(
                    file,
                    "anthropic",
                    "ANTHROPIC_API_KEY",
                    "Anthropic API key",
                    Some("https://console.anthropic.com/settings/keys"),
                )));
                pane.push(PaneItem::TextRow(SettingsTextRow::new(
                    file,
                    "Base URL",
                    "ANTHROPIC_BASE_URL",
                    "https://api.anthropic.com/v1",
                    Some("Optional. Override only when using Anthropic's region-specific or proxy endpoints."),
                    None,
                )));
                pane.push(PaneItem::TextRow(SettingsTextRow::new(
                    file,
                    "API version",
                    "ANTHROPIC_VERSION",
                    "2023-06-01",
                    Some("Optional. Pinned by Anthropic; only change when migrating to a new version."),
                    None,
                )));
            }
            AskProvider::Google => {
                pane.push(PaneItem::KeyField(ProviderKeyField::new(
                    file,
                    "gemini",
                    "GOOGLE_API_KEY",
                    "Google AI API key",
                    Some("https://aistudio.google.com/app/apikey"),
                )));
                pane.push(PaneItem::HelperText("Shared with the Gemini transcription provider. `GEMINI_API_KEY` is also accepted as an alias.".into()));
                pane.push(PaneItem::TextRow(SettingsTextRow::new(
                    file,
                    "Base URL",
                    "GOOGLE_BASE_URL",
                    "https://generativelanguage.googleapis.com/v1beta",
                    Some("Optional. Override only for region-specific endpoints."),
                    None,
                )));
            }
            AskProvider::AzureOpenAI => {
                pane.push(PaneItem::HelperText("Uses the same `AZURE_OPENAI_*` credentials as the Azure OpenAI transcription provider — manage them in the **Azure OpenAI** section in the sidebar. If your transcription deployment is a chat model (e.g. `gpt-5.1`), it works for Q&A as-is. If it's a transcription model (e.g. `gpt-4o-mini-transcribe`), set **Model override** above to point Q&A at a chat-capable deployment.".into()));
                pane.push(Self::key_status_row(file, "AZURE_OPENAI_API_KEY", "AZURE_OPENAI_API_KEY", None));
                pane.push(Self::key_status_row(file, "AZURE_OPENAI_ENDPOINT", "AZURE_OPENAI_ENDPOINT", None));
                pane.push(Self::key_status_row(file, "AZURE_OPENAI_DEPLOYMENT", "AZURE_OPENAI_DEPLOYMENT", None));
                pane.push(Self::key_status_row(
                    file,
                    "AZURE_OPENAI_API_VERSION",
                    "AZURE_OPENAI_API_VERSION",
                    Some("When set, uses the legacy deployment-based URL. When unset, uses the v1 GA path (recommended for current models)."),
                ));
            }
            AskProvider::AzureAIInference => {
                pane.push(PaneItem::KeyField(ProviderKeyField::new(
                    file,
                    "azure-ai-inference",
                    "AZURE_AI_INFERENCE_KEY",
                    "Azure AI Foundry key",
                    Some("https://ai.azure.com/"),
                )));
                pane.push(PaneItem::TextRow(SettingsTextRow::new(
                    file,
                    "Endpoint",
                    "AZURE_AI_INFERENCE_ENDPOINT",
                    "https://<resource>.services.ai.azure.com/models",
                    Some("Foundry inference endpoint, ending in `/models`. Find it in the Foundry portal → Deployment → Endpoint."),
                    None,
                )));
                pane.push(PaneItem::TextRow(SettingsTextRow::new(
                    file,
                    "API version",
                    "AZURE_AI_INFERENCE_API_VERSION",
                    "2024-05-01-preview",
                    Some("Optional. Defaults to 2024-05-01-preview when unset."),
                    Some("2024-05-01-preview"),
                )));
            }
            AskProvider::Ollama => {
                pane.push(PaneItem::TextRow(SettingsTextRow::new(
                    file,
                    "Host",
                    "OLLAMA_HOST",
                    "http://127.0.0.1:11434",
                    Some("Optional. Defaults to localhost when unset. Ollama must be running and the model loaded."),
                    None,
                )));
            }
            AskProvider::Litellm => {
                pane.push(PaneItem::TextRow(SettingsTextRow::new(
                    file,
                    "Proxy URL",
                    "LITELLM_PROXY_URL",
                    "https://litellm.example.com",
                    Some("Required. Base URL of your LiteLLM proxy. `LITELLM_API_BASE` is also accepted as an alias."),
                    None,
                )));
                pane.push(PaneItem::KeyField(ProviderKeyField::new(
                    file,
                    "litellm",
                    "LITELLM_API_KEY",
                    "Proxy API key",
                    Some("https://docs.litellm.ai/"),
                )));
                pane.push(PaneItem::HelperText("Optional. Sent as `Bearer` token to your LiteLLM proxy. Leave blank for unauthenticated local proxies.".into()));
            }
            AskProvider::Mlx => {
                pane.push(PaneItem::TextRow(SettingsTextRow::new(
                    file,
                    "Base URL",
                    "MLX_BASE_URL",
                    "http://127.0.0.1:8080/v1",
                    Some("Required. Base URL of your local `mlx_lm.server`. Start it with `mlx_lm.server --model <model-id>`."),
                    None,
                )));
            }
        }
    }

    /// Read-only status row for env vars whose canonical edit surface
    /// lives on another Settings panel (e.g. Azure OpenAI batch). We
    /// show the user that the value IS present without letting them
    /// edit it from two places.
    fn key_status_row(file: &SettingsFile, label: &str, env_var_name: &str, hint: Option<&str>) -> PaneItem {
        PaneItem::KeyStatusRow {
            label: label.to_string(),
            configured: file.read(env_var_name).is_some_and(|value| !value.is_empty()),
            hint: hint.map(str::to_string),
        }
    }

    // MARK: - Reactive labels

    pub fn model_placeholder(provider: &str) -> &'static str {
        let Some(p) = AskProvider::from_env_value(provider) else { return "(default)" };
        match p {
            AskProvider::Openai => "gpt-4o-mini",
            AskProvider::Anthropic => "claude-haiku-4-5-20251001",
            AskProvider::Google => "gemini-2.5-flash",
            AskProvider::AzureOpenAI => "(falls back to AZURE_OPENAI_DEPLOYMENT)",
            AskProvider::AzureAIInference => "(required for Foundry)",
            AskProvider::Ollama => "llama3.1:8b",
            AskProvider::Litellm => "gpt-4o",
            AskProvider::Mlx => "mlx-community/…",
        }
    }

    pub fn model_help_text(provider: &str) -> &'static str {
        let Some(p) = AskProvider::from_env_value(provider) else {
            return "Optional. Provider-specific defaults are used when unset.";
        };
        match p {
            AskProvider::Openai | AskProvider::Anthropic | AskProvider::Google => {
                "Optional. Falls back to the provider's documented default when unset."
            }
            AskProvider::AzureOpenAI => {
                "Optional. Defaults to your AZURE_OPENAI_DEPLOYMENT. Set this when your transcription deployment is NOT a chat model and you have a separate chat-capable deployment."
            }
            AskProvider::AzureAIInference | AskProvider::Ollama | AskProvider::Litellm | AskProvider::Mlx => {
                "Required. No fallback — without an explicit model the Asking pane raises a configuration error."
            }
        }
    }

    // MARK: - Provider commit / reload

    fn reload(&mut self) {
        let stored = self.file.read(PROVIDER_KEY).unwrap_or_default();
        let normalised = foundation::trimming_whitespaces_and_newlines(&stored).to_lowercase();
        // Accept the same legacy aliases as `AskProvider.init(envValue:)`
        // so an `azure` or `gemini` value displays as the canonical option.
        self.provider = match AskProvider::from_env_value(&normalised) {
            Some(canonical) => canonical.raw_value().to_string(),
            None => String::new(),
        };
    }

    fn commit_provider(&mut self) {
        let _ = self.file.upsert(PROVIDER_KEY, &self.provider);
    }
}
