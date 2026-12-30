//! Port of `Sources/NtakkerCore/Config/ConfigResolver.swift`.
//!
//! The four-source configuration resolver mandated by FR-12.
//!
//! Precedence (lowest → highest):
//!   1. Shell environment   (`ProcessInfo.processInfo.environment`)
//!   2. User defaults `.env` at `~/.tool-agents/<toolName>/.env`
//!   3. Local `.env` in the current working directory
//!   4. CLI flag overrides supplied by the calling subcommand

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::PathBuf;

use jiff::Timestamp;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2_foundation::{NSLocale, NSSet};

use crate::config::dot_env_parser::DotEnvParser;
use crate::config::recording_options::{
    LogLevel, OutputFormat, RawRepresentable, RecordingOptions, RunMode, StereoChannel, TrackLayout,
    TranscriptFormat, TranscriptionProviderId,
};
use crate::errors::ntakker_error::NtakkerError;
use crate::foundation::{self, Url, date};
use crate::transcription::transcription_source::TranscriptionSource;

// `import Speech`: the resolver asks `SFSpeechRecognizer` for its locales.
#[link(name = "Speech", kind = "framework")]
unsafe extern "C" {}

/// `ElevenLabsConfig.maxKeyterms` (Transcription/Providers/ElevenLabs/ElevenLabsConfig.swift).
const ELEVEN_LABS_MAX_KEYTERMS: usize = 50;
/// `ElevenLabsConfig.maxKeytermLength`.
const ELEVEN_LABS_MAX_KEYTERM_LENGTH: usize = 20;

/// Canonical env-var names (the mapping table). `ConfigResolver.Keys`.
pub mod keys {
    pub const OUTPUT: &str = "OUTPUT_PATH";
    pub const FORMAT: &str = "UNTYPE_STUDIO_FORMAT";
    pub const LAYOUT: &str = "UNTYPE_STUDIO_LAYOUT";
    pub const MIC_CHANNEL: &str = "UNTYPE_STUDIO_MIC_CHANNEL";
    pub const SAMPLE_RATE: &str = "UNTYPE_STUDIO_SAMPLE_RATE";
    pub const BIT_DEPTH: &str = "UNTYPE_STUDIO_BIT_DEPTH";
    pub const BITRATE: &str = "UNTYPE_STUDIO_BITRATE";
    pub const MIC_DEVICE: &str = "UNTYPE_STUDIO_MIC_DEVICE";
    pub const LOG_LEVEL: &str = "UNTYPE_STUDIO_LOG_LEVEL";
    pub const MAX_DURATION: &str = "UNTYPE_STUDIO_MAX_DURATION";
    pub const OVERWRITE: &str = "UNTYPE_STUDIO_OVERWRITE";
    pub const DETACH: &str = "UNTYPE_STUDIO_DETACH";
    pub const PID_FILE: &str = "UNTYPE_STUDIO_PID_FILE";
    pub const LOG_FILE: &str = "UNTYPE_STUDIO_LOG_FILE";
    pub const STOP_TIMEOUT: &str = "UNTYPE_STUDIO_STOP_TIMEOUT";

    /// plan-013 — Microphone acoustic-echo-cancellation toggle. Accepts
    /// the standard boolean spellings (`true`/`false`, `1`/`0`, `yes`/`no`,
    /// `on`/`off`).
    pub const MIC_AEC: &str = "UNTYPE_STUDIO_MIC_AEC";

    // -- Live transcription (plan-003 Phase C; design §LT-5.2) --
    pub const TRANSCRIBE: &str = "UNTYPE_STUDIO_TRANSCRIBE";
    pub const TRANSCRIBE_SOURCE: &str = "UNTYPE_STUDIO_TRANSCRIBE_SOURCE";
    pub const TRANSCRIBE_FORMAT: &str = "UNTYPE_STUDIO_TRANSCRIBE_FORMAT";
    pub const TRANSCRIBE_MODEL: &str = "UNTYPE_STUDIO_TRANSCRIBE_MODEL";
    pub const TRANSCRIBE_LANGUAGE: &str = "UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE";
    pub const TRANSCRIBE_KEY_EXPIRES_AT: &str = "UNTYPE_STUDIO_TRANSCRIBE_KEY_EXPIRES_AT";
    /// Vendor-canonical name. Used by the Gemini provider (no `UNTYPE_STUDIO_*`
    /// prefix because the value is shared with other Google SDK consumers).
    pub const GOOGLE_API_KEY: &str = "GOOGLE_API_KEY";

    // -- Soniox provider (plan-006 Phase B; design SX-5.1) --
    /// Soniox API key (vendor-canonical). Required when `UNTYPE_STUDIO_TRANSCRIBE=soniox`.
    pub const SONIOX_API_KEY: &str = "SONIOX_API_KEY";
    /// Optional Soniox WebSocket endpoint override.
    pub const SONIOX_ENDPOINT: &str = "UNTYPE_STUDIO_SONIOX_ENDPOINT";
    /// Optional per-provider expiry override; wins over the shared
    /// `UNTYPE_STUDIO_TRANSCRIBE_KEY_EXPIRES_AT`.
    pub const SONIOX_KEY_EXPIRES_AT: &str = "UNTYPE_STUDIO_SONIOX_KEY_EXPIRES_AT";
    /// Optional Soniox speaker-diarization toggle (plan-012 Phase A5).
    pub const SONIOX_DIARIZE: &str = "UNTYPE_STUDIO_SONIOX_DIARIZE";

    // -- Parakeet (on-device, multilingual; plan-012 Phase B) --
    /// Optional Parakeet model id override.
    pub const PARAKEET_MODEL: &str = "UNTYPE_STUDIO_PARAKEET_MODEL";
    /// Optional Parakeet language hint (bare ISO-639-1, e.g. `el`).
    pub const PARAKEET_LANGUAGE: &str = "UNTYPE_STUDIO_PARAKEET_LANGUAGE";

    // -- Azure OpenAI provider (plan-007 Phase A1 + A2; §5.2) --
    /// Azure OpenAI API key (vendor-canonical). Required when
    /// `UNTYPE_STUDIO_TRANSCRIBE=azure` or `=azure-openai-realtime`.
    pub const AZURE_OPEN_AI_API_KEY: &str = "AZURE_OPENAI_API_KEY";
    /// Azure OpenAI resource endpoint: `https://{resource-name}.openai.azure.com`.
    pub const AZURE_OPEN_AI_ENDPOINT: &str = "AZURE_OPENAI_ENDPOINT";
    /// Azure OpenAI deployment name (NOT the model name).
    pub const AZURE_OPEN_AI_DEPLOYMENT: &str = "AZURE_OPENAI_DEPLOYMENT";
    /// Azure OpenAI API version. Optional with documented starter
    /// `2025-04-01-preview`.
    pub const AZURE_OPEN_AI_API_VERSION: &str = "AZURE_OPENAI_API_VERSION";
    /// Optional ISO-8601 expiry timestamp for `AZURE_OPENAI_API_KEY`.
    pub const AZURE_OPEN_AI_API_KEY_EXPIRES_AT: &str = "AZURE_OPENAI_API_KEY_EXPIRES_AT";

    // -- Azure OpenAI Realtime tuning (plan-007 Phase A2 §A2.4) --
    /// Server-side VAD detection threshold (0.0..1.0). Default 0.5.
    pub const AZURE_OPEN_AI_REALTIME_VAD_THRESHOLD: &str = "AZURE_OPENAI_REALTIME_VAD_THRESHOLD";
    /// Server-side VAD prefix-padding in milliseconds. Default 300.
    pub const AZURE_OPEN_AI_REALTIME_VAD_PREFIX_PADDING_MS: &str =
        "AZURE_OPENAI_REALTIME_VAD_PREFIX_PADDING_MS";
    /// Server-side VAD silence-duration in milliseconds. Default 200.
    pub const AZURE_OPEN_AI_REALTIME_VAD_SILENCE_MS: &str = "AZURE_OPENAI_REALTIME_VAD_SILENCE_MS";
    /// Server-side noise-reduction profile: `near_field` (default),
    /// `far_field`, or `none`.
    pub const AZURE_OPEN_AI_REALTIME_NOISE_REDUCTION: &str = "AZURE_OPENAI_REALTIME_NOISE_REDUCTION";
    /// When true, logprobs ride on delta / completed events.
    pub const AZURE_OPEN_AI_REALTIME_INCLUDE_LOGPROBS: &str = "AZURE_OPENAI_REALTIME_INCLUDE_LOGPROBS";
    /// When true, the WebSocket URL appends `&deployment={name}`.
    pub const AZURE_OPEN_AI_REALTIME_DEPLOYMENT_IN_URL: &str = "AZURE_OPENAI_REALTIME_DEPLOYMENT_IN_URL";

    // -- ElevenLabs provider (plan-007 Phase B; §5.2) --
    /// ElevenLabs API key (vendor-canonical). Required when
    /// `UNTYPE_STUDIO_TRANSCRIBE=elevenlabs`.
    pub const ELEVEN_LABS_API_KEY: &str = "ELEVENLABS_API_KEY";
    /// ElevenLabs model id. Defaults to `scribe_v2`.
    pub const ELEVEN_LABS_MODEL_ID: &str = "ELEVENLABS_MODEL_ID";
    /// Optional ISO-639-1 or ISO-639-3 language code.
    pub const ELEVEN_LABS_LANGUAGE_CODE: &str = "ELEVENLABS_LANGUAGE_CODE";
    /// When true, response carries `speaker_id` per word. Default false.
    pub const ELEVEN_LABS_DIARIZE: &str = "ELEVENLABS_DIARIZE";
    /// Whether to tag non-speech audio events. Default true.
    pub const ELEVEN_LABS_TAG_AUDIO_EVENTS: &str = "ELEVENLABS_TAG_AUDIO_EVENTS";
    /// Optional integer 1..32 — speaker count hint when known.
    pub const ELEVEN_LABS_NUM_SPEAKERS: &str = "ELEVENLABS_NUM_SPEAKERS";
    /// File-format hint: `pcm_s16le_16` or `other`.
    pub const ELEVEN_LABS_FILE_FORMAT: &str = "ELEVENLABS_FILE_FORMAT";
    /// Entity-detection mode (`pii`, `phi`, `pci`, `all`). Unset = off.
    pub const ELEVEN_LABS_ENTITY_DETECTION: &str = "ELEVENLABS_ENTITY_DETECTION";
    /// Comma-separated list of bias terms. Hard limits: ≤50 entries, each
    /// ≤20 characters.
    pub const ELEVEN_LABS_KEYTERMS: &str = "ELEVENLABS_KEYTERMS";
    /// Optional ISO-8601 expiry timestamp for `ELEVENLABS_API_KEY`.
    pub const ELEVEN_LABS_API_KEY_EXPIRES_AT: &str = "ELEVENLABS_API_KEY_EXPIRES_AT";

    // -- WhisperKit (on-device) provider tunables --
    /// WhisperKit model id override.
    pub const WHISPER_KIT_MODEL: &str = "UNTYPE_STUDIO_WHISPERKIT_MODEL";
    /// Whisper language code override — bare ISO-639-1.
    pub const WHISPER_KIT_LANGUAGE: &str = "UNTYPE_STUDIO_WHISPERKIT_LANGUAGE";
    /// Decoding task: `transcribe` (default) or `translate`.
    pub const WHISPER_KIT_TASK: &str = "UNTYPE_STUDIO_WHISPERKIT_TASK";
    /// Decoding temperature 0.0..1.0. Default 0.
    pub const WHISPER_KIT_TEMPERATURE: &str = "UNTYPE_STUDIO_WHISPERKIT_TEMPERATURE";
    /// When true, request per-word timestamps. Default false.
    pub const WHISPER_KIT_WORD_TIMESTAMPS: &str = "UNTYPE_STUDIO_WHISPERKIT_WORD_TIMESTAMPS";
}

type Env = HashMap<String, String>;

pub struct ConfigResolver {
    tool_name: String,
    cwd_provider: Box<dyn Fn() -> PathBuf + Send + Sync>,
    injected_shell_env: Option<Env>,
    injected_user_env: Option<Env>,
    injected_local_env: Option<Env>,
}

impl ConfigResolver {
    /// Names of the four sources, in the order used in error messages when
    /// a required value is missing.
    pub const SOURCE_LABELS: [&'static str; 4] =
        ["--<flag>", "./.env", "~/.tool-agents/<toolName>/.env", "shell"];

    /// Production initializer.
    pub fn new(tool_name: impl Into<String>) -> Self {
        Self::with_cwd_provider(tool_name, || foundation::file_url_with_path(&foundation::current_directory_path()))
    }

    /// Production initializer with the Swift `cwdProvider` argument.
    pub fn with_cwd_provider(
        tool_name: impl Into<String>,
        cwd_provider: impl Fn() -> PathBuf + Send + Sync + 'static,
    ) -> Self {
        ConfigResolver {
            tool_name: tool_name.into(),
            cwd_provider: Box::new(cwd_provider),
            injected_shell_env: None,
            injected_user_env: None,
            injected_local_env: None,
        }
    }

    /// Test-only initializer — allows the three env-variable sources to be
    /// injected verbatim, sidestepping the filesystem and the live process
    /// environment. The CLI overrides remain a `resolve(...)` argument so
    /// tests still exercise the full precedence merge.
    pub fn with_env(tool_name: impl Into<String>, shell_env: Env, user_env: Env, local_env: Env) -> Self {
        ConfigResolver {
            tool_name: tool_name.into(),
            cwd_provider: Box::new(|| foundation::file_url_with_path(&foundation::current_directory_path())),
            injected_shell_env: Some(shell_env),
            injected_user_env: Some(user_env),
            injected_local_env: Some(local_env),
        }
    }

    // MARK: - Public API

    /// Resolves all configuration sources and returns a fully-validated
    /// `RecordingOptions`. CLI overrides (highest priority) are expressed
    /// as a dictionary keyed by env-var name.
    ///
    /// Fails with `NtakkerError::MissingRequiredConfig` if `output` cannot
    /// be resolved from any source, and `NtakkerError::InvalidConfigValue`
    /// on type-coercion or range-validation failure.
    pub fn resolve(&self, cli_overrides: &Env) -> Result<RecordingOptions, NtakkerError> {
        let shell_env = match &self.injected_shell_env {
            Some(env) => env.clone(),
            None => foundation::process_environment(),
        };
        let user_env = match &self.injected_user_env {
            Some(env) => env.clone(),
            None => DotEnvParser::parse_file(&self.user_env_url())?,
        };
        let local_env = match &self.injected_local_env {
            Some(env) => env.clone(),
            None => DotEnvParser::parse_file(&self.local_env_url())?,
        };

        // Merge per FR-12: cliOverrides > localEnv > userEnv > shellEnv.
        let value = |key: &str| -> Option<String> {
            [cli_overrides, &local_env, &user_env, &shell_env]
                .into_iter()
                .find_map(|source| source.get(key).filter(|v| !v.is_empty()).cloned())
        };

        // --- output (required) -------------------------------------------------
        let Some(output_raw) = value(keys::OUTPUT) else {
            return Err(NtakkerError::MissingRequiredConfig {
                key: keys::OUTPUT.to_string(),
                sources_checked: vec![
                    "--output".to_string(),
                    "./.env".to_string(),
                    format!("~/.tool-agents/{}/.env", self.tool_name),
                    "shell".to_string(),
                ],
            });
        };
        if output_raw == "-" {
            return Err(invalid(
                keys::OUTPUT,
                "-",
                "a writable file path (stdout streaming is not supported in v1)",
            ));
        }
        let output = expand_tilde(&output_raw);

        // --- format / layout / micChannel ------------------------------------
        let format: OutputFormat = parse_enum(keys::FORMAT, value(keys::FORMAT), OutputFormat::M4a)?;
        let layout: TrackLayout = parse_enum(keys::LAYOUT, value(keys::LAYOUT), TrackLayout::Mixed)?;
        let mic_channel: StereoChannel =
            parse_enum(keys::MIC_CHANNEL, value(keys::MIC_CHANNEL), StereoChannel::Left)?;

        // --- sampleRate / bitDepth / bitrate ---------------------------------
        let sample_rate = parse_int(keys::SAMPLE_RATE, value(keys::SAMPLE_RATE), 48_000, &[44_100, 48_000])?;
        let bit_depth = parse_int(keys::BIT_DEPTH, value(keys::BIT_DEPTH), 16, &[16, 24])?;
        let bitrate = parse_bitrate(value(keys::BITRATE))?;

        // --- micDevice ---------------------------------------------------------
        let mic_device: Option<String> = value(keys::MIC_DEVICE).filter(|v| !v.is_empty());

        // --- logLevel ----------------------------------------------------------
        let log_level: LogLevel = parse_enum(keys::LOG_LEVEL, value(keys::LOG_LEVEL), LogLevel::Info)?;

        // --- maxDuration -------------------------------------------------------
        let max_duration = parse_optional_positive_double(keys::MAX_DURATION, value(keys::MAX_DURATION))?;

        // --- overwrite ---------------------------------------------------------
        let overwrite = parse_bool(keys::OVERWRITE, value(keys::OVERWRITE), false)?;

        // --- detach / runMode --------------------------------------------------
        let detach = parse_bool(keys::DETACH, value(keys::DETACH), false)?;
        let run_mode = if detach { RunMode::Detached } else { RunMode::Foreground };

        // --- pidFile / logFile -------------------------------------------------
        let pid_file = match value(keys::PID_FILE) {
            Some(raw) => expand_tilde(&raw),
            None => RecordingOptions::default_pid_file(),
        };
        let log_file = match value(keys::LOG_FILE) {
            Some(raw) => expand_tilde(&raw),
            None => RecordingOptions::default_log_file(),
        };

        // --- stopTimeout -------------------------------------------------------
        let stop_timeout = parse_positive_double(
            keys::STOP_TIMEOUT,
            value(keys::STOP_TIMEOUT),
            RecordingOptions::DEFAULT_STOP_TIMEOUT,
            600.0,
        )?;

        // --- micAEC (plan-013 / plan-014) ----------------------------------
        //
        // Microphone acoustic-echo-cancellation toggle. **Default: `false`
        // (plan-014).** AEC is opt-in.
        let mic_aec = parse_bool(keys::MIC_AEC, value(keys::MIC_AEC), false)?;

        // --- Live transcription (plan-003 Phase C; design §LT-5.5) -----------
        //
        // Step 1: resolve the provider id. `none` ⇒ no transcription.
        // `gemini-live` is a deprecated alias for `gemini`: the resolver
        // lowers both to the canonical wire id `"gemini"` and emits a
        // deprecation notice on stderr. When `UNTYPE_STUDIO_TRANSCRIBE` is unset
        // across the entire four-tier chain, the resolver defaults to
        // `.apple` (plan-005 Phase G default flip).
        let transcribe_raw = value(keys::TRANSCRIBE);
        let transcribe_provider_enum: TranscriptionProviderId =
            parse_enum(keys::TRANSCRIBE, transcribe_raw, TranscriptionProviderId::Apple)?;
        let transcribe_is_active = transcribe_provider_enum != TranscriptionProviderId::None;
        let transcription_provider_id: Option<String> = match transcribe_provider_enum {
            TranscriptionProviderId::None => None,
            TranscriptionProviderId::Apple => Some("apple"),
            TranscriptionProviderId::Gemini => Some("gemini"),
            TranscriptionProviderId::GeminiLive => {
                // Deprecation warning to stderr (no Logger plumbed into
                // ConfigResolver).
                let msg = "untype-studio: notice: UNTYPE_STUDIO_TRANSCRIBE=gemini-live is deprecated; use 'gemini'. Resolving to 'gemini'.\n";
                let _ = std::io::stderr().write_all(msg.as_bytes());
                Some("gemini")
            }
            TranscriptionProviderId::Whisperkit => Some("whisperkit"),
            TranscriptionProviderId::Soniox => Some("soniox"),
            TranscriptionProviderId::Azure => Some("azure"),
            TranscriptionProviderId::AzureOpenAIRealtime => Some("azure-openai-realtime"),
            TranscriptionProviderId::Elevenlabs => Some("elevenlabs"),
            TranscriptionProviderId::Parakeet => Some("parakeet"),
            TranscriptionProviderId::AppleCloud => Some("apple-cloud"),
        }
        .map(str::to_string);

        // Step 2: resolve the audio source. Default `.mixed` per OQ-LT-2.
        let transcribe_source_enum: TranscriptionSource = parse_enum(
            keys::TRANSCRIBE_SOURCE,
            value(keys::TRANSCRIBE_SOURCE),
            TranscriptionSource::Mixed,
        )?;

        // Step 3: resolve the sidecar format. Default `.jsonl`. Validated
        //         even when the provider is `.none` so a typo in
        //         `UNTYPE_STUDIO_TRANSCRIBE_FORMAT` always raises a clear error.
        let transcribe_format_enum: TranscriptFormat = parse_enum(
            keys::TRANSCRIBE_FORMAT,
            value(keys::TRANSCRIBE_FORMAT),
            TranscriptFormat::Jsonl,
        )?;

        // Step 4: resolve optional model id (no default; nil = provider's
        //         pinned default).
        let transcription_model_id: Option<String> = value(keys::TRANSCRIBE_MODEL).filter(|v| !v.is_empty());

        // Step 5: resolve the optional language-hint list: a comma-
        // separated list (e.g. `en-US,el-GR`); a single value parses to a
        // one-element list; an empty / unset value parses to `[]`.
        let transcription_language_hints: Vec<String> = match value(keys::TRANSCRIBE_LANGUAGE) {
            Some(raw) => {
                let raw = foundation::trimming_whitespaces(&raw);
                if raw.is_empty() {
                    Vec::new()
                } else {
                    foundation::split_character(raw, ",", true)
                        .into_iter()
                        .map(|part| foundation::trimming_whitespaces(part).to_string())
                        .filter(|part| !part.is_empty())
                        .collect()
                }
            }
            None => Vec::new(),
        };

        // Step 5b: when the active provider is Apple Speech, pre-validate
        //          every locale against the Speech-framework supported set
        //          so the user gets a deterministic config-load failure
        //          instead of a runtime `noModel` error from the analyzer.
        //          (The Swift `#available(macOS 26.0, *)` guard is always
        //          true: the deployment target is macOS 26.)
        if transcribe_provider_enum == TranscriptionProviderId::Apple && !transcription_language_hints.is_empty() {
            let supported = apple_speech_supported_locales();
            for hint in &transcription_language_hints {
                if !supported.contains(&foundation::canonical_key(hint)) {
                    let mut sorted: Vec<&String> = supported.iter().collect();
                    sorted.sort();
                    let preview = sorted.into_iter().take(20).cloned().collect::<Vec<_>>().join(", ");
                    return Err(NtakkerError::TranscriptionConfigConflict {
                        reason: format!(
                            "language '{hint}' not supported by Apple Speech on this Mac. Add it via System Settings > General > Language & Region > Add Language. First few supported: {preview}…"
                        ),
                    });
                }
            }
        }

        // Step 6: resolve provider-specific API key. Vendor-canonical name:
        //         `GOOGLE_API_KEY` for Gemini, `SONIOX_API_KEY` for Soniox.
        //
        //         **Project rule (NO fallback)**: a missing key is a hard
        //         error. For Gemini the resolver returns `None` here and
        //         the provider factory raises `TranscriptionApiKeyMissing`
        //         before any audio capture begins. For Soniox, Azure and
        //         ElevenLabs the resolver raises it immediately. Apple
        //         Speech is on-device — no API key is required.
        let transcription_api_key: Option<String> = if !transcribe_is_active {
            None
        } else {
            let require = |key: &str, provider: &str| -> Result<Option<String>, NtakkerError> {
                match value(key).filter(|v| !v.is_empty()) {
                    Some(key) => Ok(Some(key)),
                    None => Err(NtakkerError::TranscriptionApiKeyMissing { provider: provider.to_string() }),
                }
            };
            match transcribe_provider_enum {
                TranscriptionProviderId::Gemini | TranscriptionProviderId::GeminiLive => {
                    value(keys::GOOGLE_API_KEY).filter(|v| !v.is_empty())
                }
                TranscriptionProviderId::Soniox => require(keys::SONIOX_API_KEY, "soniox")?,
                TranscriptionProviderId::Azure => require(keys::AZURE_OPEN_AI_API_KEY, "azure")?,
                TranscriptionProviderId::AzureOpenAIRealtime => {
                    require(keys::AZURE_OPEN_AI_API_KEY, "azure-openai-realtime")?
                }
                TranscriptionProviderId::Elevenlabs => require(keys::ELEVEN_LABS_API_KEY, "elevenlabs")?,
                TranscriptionProviderId::Apple
                | TranscriptionProviderId::AppleCloud
                | TranscriptionProviderId::Whisperkit
                | TranscriptionProviderId::Parakeet
                | TranscriptionProviderId::None => None,
            }
        };

        // Step 7: resolve optional ISO-8601 expiry timestamp (shared key).
        let transcription_key_expires_at =
            parse_optional_iso8601_date(keys::TRANSCRIBE_KEY_EXPIRES_AT, value(keys::TRANSCRIBE_KEY_EXPIRES_AT))?;

        // Step 7b: optional Soniox WebSocket endpoint override. When set,
        //         the value MUST parse as a ws:// or wss:// URL.
        let soniox_endpoint: Option<Url> = match value(keys::SONIOX_ENDPOINT) {
            Some(raw) if !foundation::trimming_whitespaces(&raw).is_empty() => {
                match Url::from_string(&raw).filter(|url| {
                    matches!(url.scheme().map(str::to_lowercase).as_deref(), Some("ws") | Some("wss"))
                }) {
                    Some(url) => Some(url),
                    None => {
                        return Err(invalid(
                            keys::SONIOX_ENDPOINT,
                            &raw,
                            "valid wss:// or ws:// URL (e.g. wss://stt-rt.soniox.com/transcribe-websocket)",
                        ));
                    }
                }
            }
            _ => None,
        };

        // Step 7c: the Soniox expiry timestamp with provider-scoped >
        //         shared precedence.
        let soniox_key_expires_at: Option<Timestamp> =
            parse_optional_iso8601_date(keys::SONIOX_KEY_EXPIRES_AT, value(keys::SONIOX_KEY_EXPIRES_AT))?
                .or(transcription_key_expires_at);

        // Step 7c.1: the optional Soniox diarization toggle. `None` means
        //         "use the provider default".
        let soniox_diarize = parse_optional_bool(keys::SONIOX_DIARIZE, value(keys::SONIOX_DIARIZE))?;

        // Step 7c.2: Parakeet on-device provider knobs.
        let parakeet_model: Option<String> = value(keys::PARAKEET_MODEL).filter(|v| !v.is_empty());
        let parakeet_language: Option<String> = value(keys::PARAKEET_LANGUAGE)
            .map(|raw| foundation::trimming_whitespaces(&raw).to_string())
            .filter(|raw| !raw.is_empty());

        // Step 7d: the Azure OpenAI endpoint, deployment name, and
        //         api-version. Endpoint and deployment are REQUIRED only
        //         when the active provider is Azure; the factory raises
        //         `TranscriptionConfigConflict` if either is missing.
        let azure_open_ai_endpoint: Option<Url> = match value(keys::AZURE_OPEN_AI_ENDPOINT) {
            Some(raw) if !foundation::trimming_whitespaces(&raw).is_empty() => {
                match Url::from_string(&raw)
                    .filter(|url| url.scheme().map(str::to_lowercase).as_deref() == Some("https"))
                {
                    Some(url) => Some(url),
                    None => {
                        return Err(invalid(
                            keys::AZURE_OPEN_AI_ENDPOINT,
                            &raw,
                            "valid https:// URL (e.g. https://my-resource.openai.azure.com)",
                        ));
                    }
                }
            }
            _ => None,
        };
        let azure_open_ai_deployment: Option<String> =
            value(keys::AZURE_OPEN_AI_DEPLOYMENT).filter(|v| !v.is_empty());
        let azure_open_ai_api_version: Option<String> =
            value(keys::AZURE_OPEN_AI_API_VERSION).filter(|v| !v.is_empty());

        // Step 7e: per-provider expiry override for `AZURE_OPENAI_API_KEY`
        //         with shared-key fallback.
        let azure_open_ai_api_key_expires_at: Option<Timestamp> = parse_optional_iso8601_date(
            keys::AZURE_OPEN_AI_API_KEY_EXPIRES_AT,
            value(keys::AZURE_OPEN_AI_API_KEY_EXPIRES_AT),
        )?
        .or(transcription_key_expires_at);

        // Step 7f: realtime-only VAD + noise-reduction + include-logprobs
        //         + deployment-in-URL knobs. All optional.
        let azure_open_ai_realtime_vad_threshold = parse_optional_float(
            keys::AZURE_OPEN_AI_REALTIME_VAD_THRESHOLD,
            value(keys::AZURE_OPEN_AI_REALTIME_VAD_THRESHOLD),
            0.0,
            1.0,
        )?;
        let azure_open_ai_realtime_vad_prefix_padding_ms = parse_optional_non_negative_int(
            keys::AZURE_OPEN_AI_REALTIME_VAD_PREFIX_PADDING_MS,
            value(keys::AZURE_OPEN_AI_REALTIME_VAD_PREFIX_PADDING_MS),
        )?;
        let azure_open_ai_realtime_vad_silence_ms = parse_optional_non_negative_int(
            keys::AZURE_OPEN_AI_REALTIME_VAD_SILENCE_MS,
            value(keys::AZURE_OPEN_AI_REALTIME_VAD_SILENCE_MS),
        )?;
        let azure_open_ai_realtime_noise_reduction = parse_optional_choice(
            keys::AZURE_OPEN_AI_REALTIME_NOISE_REDUCTION,
            value(keys::AZURE_OPEN_AI_REALTIME_NOISE_REDUCTION),
            &["near_field", "far_field", "none"],
            false,
        )?;
        let azure_open_ai_realtime_include_logprobs = parse_optional_bool(
            keys::AZURE_OPEN_AI_REALTIME_INCLUDE_LOGPROBS,
            value(keys::AZURE_OPEN_AI_REALTIME_INCLUDE_LOGPROBS),
        )?;
        let azure_open_ai_realtime_deployment_in_url = parse_optional_bool(
            keys::AZURE_OPEN_AI_REALTIME_DEPLOYMENT_IN_URL,
            value(keys::AZURE_OPEN_AI_REALTIME_DEPLOYMENT_IN_URL),
        )?;

        // Step 7g: ElevenLabs optional config.
        let eleven_labs_model_id: Option<String> = value(keys::ELEVEN_LABS_MODEL_ID).filter(|v| !v.is_empty());
        let eleven_labs_language_code: Option<String> =
            value(keys::ELEVEN_LABS_LANGUAGE_CODE).filter(|v| !v.is_empty());
        let eleven_labs_diarize = parse_optional_bool(keys::ELEVEN_LABS_DIARIZE, value(keys::ELEVEN_LABS_DIARIZE))?;
        let eleven_labs_tag_audio_events =
            parse_optional_bool(keys::ELEVEN_LABS_TAG_AUDIO_EVENTS, value(keys::ELEVEN_LABS_TAG_AUDIO_EVENTS))?;
        let eleven_labs_num_speakers: Option<i64> = match value(keys::ELEVEN_LABS_NUM_SPEAKERS) {
            Some(raw) if !raw.is_empty() => match foundation::parse_int(&raw).filter(|n| (1..=32).contains(n)) {
                Some(n) => Some(n),
                None => return Err(invalid(keys::ELEVEN_LABS_NUM_SPEAKERS, &raw, "integer in 1..32")),
            },
            _ => None,
        };
        let eleven_labs_file_format = parse_optional_choice(
            keys::ELEVEN_LABS_FILE_FORMAT,
            value(keys::ELEVEN_LABS_FILE_FORMAT),
            &["pcm_s16le_16", "other"],
            false,
        )?;
        let eleven_labs_entity_detection = parse_optional_choice(
            keys::ELEVEN_LABS_ENTITY_DETECTION,
            value(keys::ELEVEN_LABS_ENTITY_DETECTION),
            &["pii", "phi", "pci", "all"],
            false,
        )?;
        // `ELEVENLABS_KEYTERMS`: comma-separated. Each entry trimmed;
        // empties + duplicates dropped. Hard limits (≤50 entries, ≤20
        // chars each).
        let eleven_labs_keyterms: Option<Vec<String>> = match value(keys::ELEVEN_LABS_KEYTERMS) {
            Some(raw) if !raw.is_empty() => {
                let mut seen: HashSet<String> = HashSet::new();
                let mut out: Vec<String> = Vec::new();
                for piece in foundation::split_character(&raw, ",", true) {
                    let trimmed = foundation::trimming_whitespaces_and_newlines(piece);
                    if trimmed.is_empty() {
                        continue;
                    }
                    if foundation::character_count(trimmed) > ELEVEN_LABS_MAX_KEYTERM_LENGTH {
                        return Err(invalid(
                            keys::ELEVEN_LABS_KEYTERMS,
                            trimmed,
                            &format!("each entry ≤ {ELEVEN_LABS_MAX_KEYTERM_LENGTH} chars"),
                        ));
                    }
                    if seen.insert(foundation::canonical_key(trimmed)) {
                        out.push(trimmed.to_string());
                    }
                }
                if out.len() > ELEVEN_LABS_MAX_KEYTERMS {
                    return Err(invalid(
                        keys::ELEVEN_LABS_KEYTERMS,
                        &raw,
                        &format!("at most {ELEVEN_LABS_MAX_KEYTERMS} comma-separated entries"),
                    ));
                }
                if out.is_empty() { None } else { Some(out) }
            }
            _ => None,
        };
        let eleven_labs_api_key_expires_at: Option<Timestamp> = parse_optional_iso8601_date(
            keys::ELEVEN_LABS_API_KEY_EXPIRES_AT,
            value(keys::ELEVEN_LABS_API_KEY_EXPIRES_AT),
        )?
        .or(transcription_key_expires_at);

        // -- WhisperKit (on-device) tunables (added 2026-05-02) --
        //
        // All five values are OPTIONAL. Out-of-range / unknown values
        // raise `InvalidConfigValue` per the project's no-fallback rule.
        let whisper_kit_model: Option<String> = value(keys::WHISPER_KIT_MODEL).filter(|v| !v.is_empty());
        let whisper_kit_language: Option<String> = value(keys::WHISPER_KIT_LANGUAGE)
            .map(|raw| foundation::trimming_whitespaces(&raw).to_string())
            .filter(|raw| !raw.is_empty())
            .map(|raw| raw.to_lowercase());
        let whisper_kit_task = parse_optional_choice(
            keys::WHISPER_KIT_TASK,
            value(keys::WHISPER_KIT_TASK),
            &["transcribe", "translate"],
            true,
        )?;
        let whisper_kit_temperature = parse_optional_float(
            keys::WHISPER_KIT_TEMPERATURE,
            value(keys::WHISPER_KIT_TEMPERATURE),
            0.0,
            1.0,
        )?;
        let whisper_kit_word_timestamps = parse_optional_bool(
            keys::WHISPER_KIT_WORD_TIMESTAMPS,
            value(keys::WHISPER_KIT_WORD_TIMESTAMPS),
        )?;

        // Step 8 (cross-check): transcribing the microphone with the
        //         microphone disabled is a configuration conflict. An
        //         UNSET mic device means "the system default input", not
        //         "disabled".
        if transcribe_is_active
            && transcribe_source_enum == TranscriptionSource::Mic
            && mic_device.as_deref().map(str::to_lowercase).as_deref() == Some("none")
        {
            return Err(NtakkerError::TranscriptionConfigConflict {
                reason: "--transcribe-source mic requires a microphone (current --mic is disabled)".to_string(),
            });
        }

        Ok(RecordingOptions {
            output,
            format,
            layout,
            mic_channel,
            sample_rate,
            bit_depth,
            bitrate,
            mic_device,
            log_level,
            max_duration,
            overwrite,
            run_mode,
            pid_file,
            log_file,
            stop_timeout,
            mic_aec,
            transcription_provider_id,
            transcription_source: transcribe_source_enum,
            transcription_format: transcribe_format_enum,
            transcription_api_key,
            transcription_key_expires_at,
            transcription_model_id,
            transcription_language_hints,
            soniox_endpoint,
            soniox_key_expires_at,
            soniox_diarize,
            parakeet_model,
            parakeet_language,
            azure_open_ai_endpoint,
            azure_open_ai_deployment,
            azure_open_ai_api_version,
            azure_open_ai_api_key_expires_at,
            azure_open_ai_realtime_vad_threshold,
            azure_open_ai_realtime_vad_prefix_padding_ms,
            azure_open_ai_realtime_vad_silence_ms,
            azure_open_ai_realtime_noise_reduction,
            azure_open_ai_realtime_include_logprobs,
            azure_open_ai_realtime_deployment_in_url,
            eleven_labs_model_id,
            eleven_labs_language_code,
            eleven_labs_diarize,
            eleven_labs_tag_audio_events,
            eleven_labs_num_speakers,
            eleven_labs_file_format,
            eleven_labs_entity_detection,
            eleven_labs_keyterms,
            eleven_labs_api_key_expires_at,
            whisper_kit_model,
            whisper_kit_language,
            whisper_kit_task,
            whisper_kit_temperature,
            whisper_kit_word_timestamps,
        })
    }

    // MARK: - Helpers

    fn user_env_url(&self) -> PathBuf {
        foundation::home_directory_for_current_user()
            .join(".tool-agents")
            .join(&self.tool_name)
            .join(".env")
    }

    fn local_env_url(&self) -> PathBuf {
        (self.cwd_provider)().join(".env")
    }
}

/// `SFSpeechRecognizer.supportedLocales().map { $0.identifier }`, as the
/// keys of a Swift `Set<String>`.
pub fn apple_speech_supported_locales() -> HashSet<String> {
    let class = objc2::class!(SFSpeechRecognizer);
    // SAFETY: `+[SFSpeechRecognizer supportedLocales]` returns an
    // autoreleased `NSSet<NSLocale *>`.
    let locales: Retained<NSSet<NSLocale>> = unsafe { msg_send![class, supportedLocales] };
    locales
        .allObjects()
        .to_vec()
        .iter()
        .map(|locale| foundation::canonical_key(&locale.localeIdentifier().to_string()))
        .collect()
}

fn invalid(key: &str, value: &str, expected: &str) -> NtakkerError {
    NtakkerError::InvalidConfigValue {
        key: key.to_string(),
        value: value.to_string(),
        expected: expected.to_string(),
    }
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = foundation::trimming_whitespaces(raw);
    if let Some(suffix) = trimmed.strip_prefix("~/") {
        let home = foundation::path_string(&foundation::home_directory_for_current_user());
        return foundation::file_url_with_path(&format!("{home}/{suffix}"));
    }
    if trimmed == "~" {
        return foundation::home_directory_for_current_user();
    }
    foundation::file_url_with_path(trimmed)
}

fn parse_enum<E: RawRepresentable>(key: &str, raw: Option<String>, default_value: E) -> Result<E, NtakkerError> {
    let Some(raw) = raw else { return Ok(default_value) };
    if let Some(parsed) = E::from_raw_value(&raw) {
        return Ok(parsed);
    }
    let allowed = E::ALL_CASES.iter().map(|c| c.raw_value()).collect::<Vec<_>>().join(", ");
    Err(invalid(key, &raw, &format!("one of: {allowed}")))
}

fn parse_int(key: &str, raw: Option<String>, default_value: i64, allowed: &[i64]) -> Result<i64, NtakkerError> {
    let Some(raw) = raw else { return Ok(default_value) };
    let list = allowed.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
    let Some(v) = foundation::parse_int(&raw) else {
        return Err(invalid(key, &raw, &format!("integer in {{{list}}}")));
    };
    if !allowed.contains(&v) {
        return Err(invalid(key, &raw, &format!("one of: {list}")));
    }
    Ok(v)
}

fn parse_bitrate(raw: Option<String>) -> Result<i64, NtakkerError> {
    let Some(raw) = raw else { return Ok(192_000) };
    let Some(v) = foundation::parse_int(&raw) else {
        return Err(invalid(
            keys::BITRATE,
            &raw,
            "integer (kbps in [64, 320] or bits-per-second in [64000, 320000])",
        ));
    };
    // Accept both kbps (e.g. 192) and bps (e.g. 192000) per FR-17.
    // (Swift integer arithmetic traps on overflow; so does this.)
    let bps: i64 = if v >= 1_000 { v } else { v.checked_mul(1_000).expect("arithmetic overflow") };
    if !(64_000..=320_000).contains(&bps) {
        return Err(invalid(keys::BITRATE, &raw, "kbps in [64, 320] or bps in [64000, 320000]"));
    }
    Ok(bps)
}

fn parse_optional_positive_double(key: &str, raw: Option<String>) -> Result<Option<f64>, NtakkerError> {
    let Some(raw) = raw else { return Ok(None) };
    let Some(v) = foundation::parse_double(&raw) else {
        return Err(invalid(key, &raw, "positive number of seconds"));
    };
    // `guard v > 0`: NaN fails it too.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(v > 0.0) {
        return Err(invalid(key, &raw, "positive number of seconds (> 0)"));
    }
    Ok(Some(v))
}

fn parse_positive_double(
    key: &str,
    raw: Option<String>,
    default_value: f64,
    upper_bound: f64,
) -> Result<f64, NtakkerError> {
    let Some(raw) = raw else { return Ok(default_value) };
    let bound = upper_bound as i64;
    let Some(v) = foundation::parse_double(&raw) else {
        return Err(invalid(key, &raw, &format!("positive number of seconds (<= {bound})")));
    };
    if !(v > 0.0 && v <= upper_bound) {
        return Err(invalid(key, &raw, &format!("positive number of seconds (> 0 and <= {bound})")));
    }
    Ok(v)
}

fn bool_value(raw: &str) -> Option<bool> {
    match raw.to_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_bool(key: &str, raw: Option<String>, default_value: bool) -> Result<bool, NtakkerError> {
    let Some(raw) = raw else { return Ok(default_value) };
    bool_value(&raw).ok_or_else(|| invalid(key, &raw, "boolean (true/false, 1/0, yes/no, on/off)"))
}

/// Plan-007 §A2.4: parse an optional float in `lower...upper`. `None` when
/// the env var is unset; `InvalidConfigValue` when set but malformed or
/// out of range.
fn parse_optional_float(key: &str, raw: Option<String>, lower: f32, upper: f32) -> Result<Option<f32>, NtakkerError> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else { return Ok(None) };
    match foundation::parse_float(&raw).filter(|v| *v >= lower && *v <= upper) {
        Some(v) => Ok(Some(v)),
        None => Err(invalid(
            key,
            &raw,
            &format!(
                "decimal in [{}, {}]",
                foundation::double_description(lower as f64),
                foundation::double_description(upper as f64)
            ),
        )),
    }
}

/// Plan-007 §A2.4: parse an optional non-negative integer.
fn parse_optional_non_negative_int(key: &str, raw: Option<String>) -> Result<Option<i64>, NtakkerError> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else { return Ok(None) };
    match foundation::parse_int(&raw).filter(|v| *v >= 0) {
        Some(v) => Ok(Some(v)),
        None => Err(invalid(key, &raw, "non-negative integer")),
    }
}

/// Plan-007 §A2.4 / §B.7: parse an optional boolean (same vocabulary as
/// `parse_bool` but `None` instead of a default when unset).
fn parse_optional_bool(key: &str, raw: Option<String>) -> Result<Option<bool>, NtakkerError> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else { return Ok(None) };
    bool_value(&raw)
        .map(Some)
        .ok_or_else(|| invalid(key, &raw, "boolean (true/false, 1/0, yes/no, on/off)"))
}

/// The Swift closures of the shape "lowercase the value and require it to
/// be one of `allowed`" (noise reduction, file format, entity detection,
/// WhisperKit task). `trim` is set where Swift trims whitespace first (the
/// WhisperKit task); the error then reports the trimmed value, as Swift does.
fn parse_optional_choice(
    key: &str,
    raw: Option<String>,
    allowed: &[&str],
    trim: bool,
) -> Result<Option<String>, NtakkerError> {
    let Some(raw) = raw else { return Ok(None) };
    let raw = if trim { foundation::trimming_whitespaces(&raw).to_string() } else { raw };
    if raw.is_empty() {
        return Ok(None);
    }
    let lower = raw.to_lowercase();
    if !allowed.contains(&lower.as_str()) {
        return Err(invalid(key, &raw, &format!("one of: {}", allowed.join(", "))));
    }
    Ok(Some(lower))
}

/// Parses an optional ISO-8601 timestamp. Accepts both date-only
/// (`YYYY-MM-DD`) and full date-time (`YYYY-MM-DDTHH:MM:SS[Z|±HH:MM]`).
/// Used to surface "key expires in N days" warnings.
fn parse_optional_iso8601_date(key: &str, raw: Option<String>) -> Result<Option<Timestamp>, NtakkerError> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else { return Ok(None) };
    // Try full ISO-8601 first (with time + zone).
    if let Some(date) = date::iso8601_fractional_date(&raw) {
        return Ok(Some(date));
    }
    if let Some(date) = date::iso8601_date(&raw) {
        return Ok(Some(date));
    }
    // Fall back to date-only YYYY-MM-DD parsed as UTC midnight.
    if let Some(date) = date::date_only_utc(&raw) {
        return Ok(Some(date));
    }
    Err(invalid(key, &raw, "ISO-8601 timestamp (e.g. 2026-12-31 or 2026-12-31T23:59:59Z)"))
}
