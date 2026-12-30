//! Port of `Sources/NtakkerCore/Config/RecordingOptions.swift`.
//!
//! Swift types map as: `URL` (a file) → `PathBuf`; `URL` (an endpoint) →
//! [`Url`]; `Date` → `jiff::Timestamp`; `Int` → `i64`; `TimeInterval` →
//! `f64`; `Float` → `f32`.

use std::path::{Path, PathBuf};

use jiff::Timestamp;

use crate::foundation::{self, Url};
use crate::transcription::transcription_source::TranscriptionSource;

/// A Swift `enum X: String, CaseIterable`: the raw value, the failable
/// initializer and `allCases`.
pub trait RawRepresentable: Sized + Copy + 'static {
    /// `allCases`, in declaration order.
    const ALL_CASES: &'static [Self];

    /// `rawValue`.
    fn raw_value(&self) -> &'static str;

    /// `init?(rawValue:)`.
    fn from_raw_value(raw: &str) -> Option<Self> {
        Self::ALL_CASES.iter().copied().find(|case| case.raw_value() == raw)
    }
}

macro_rules! raw_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $raw:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant),+
        }

        impl $crate::config::recording_options::RawRepresentable for $name {
            const ALL_CASES: &'static [Self] = &[$($name::$variant),+];

            fn raw_value(&self) -> &'static str {
                match self {
                    $($name::$variant => $raw),+
                }
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str($crate::config::recording_options::RawRepresentable::raw_value(self))
            }
        }
    };
}
pub(crate) use raw_enum;

// MARK: - Public enum aliases

raw_enum! {
    /// Output container format (FR-1, FR-2, FR-3).
    OutputFormat { M4a = "m4a", Wav = "wav", Caf = "caf" }
}

raw_enum! {
    /// Track layout of the recording (FR-4, FR-5, FR-6).
    TrackLayout { Mixed = "mixed", Split = "split", StereoSplit = "stereo-split" }
}

raw_enum! {
    /// Microphone channel pinning when `layout == .stereoSplit` (FR-6).
    StereoChannel { Left = "left", Right = "right" }
}

/// Microphone channel name accepted by the CLI / config layer. An alias
/// retained for documentation that uses the spelling `MicChannel`.
pub type MicChannel = StereoChannel;

raw_enum! {
    /// Logger verbosity (FR-11).
    LogLevel { Quiet = "quiet", Info = "info", Debug = "debug" }
}

raw_enum! {
    /// Run mode (FR-25).
    ///
    /// `Foreground` — runs in the invoking shell; logs to stderr; no PID file.
    /// `Detached`   — double-forks; logs to log file; writes PID file.
    RunMode { Foreground = "foreground", Detached = "detached" }
}

// MARK: - Live transcription configuration enums (plan-003 Phase C)

raw_enum! {
    /// Live-transcription provider identifier resolved from the
    /// `UNTYPE_STUDIO_TRANSCRIBE` env-var or `--transcribe` CLI flag.
    ///
    /// `None` means transcription is disabled. `Apple` selects Apple's
    /// on-device `SpeechAnalyzer` streaming provider and is the default.
    /// `GeminiLive` is the deprecated alias for `Gemini`; the resolver
    /// lowers it to `"gemini"` and prints a deprecation notice.
    /// `RecordingOptions.transcription_provider_id` stores the lowered
    /// string form.
    TranscriptionProviderId {
        None = "none",
        Apple = "apple",
        Gemini = "gemini",
        GeminiLive = "gemini-live",
        /// On-device WhisperKit provider.
        Whisperkit = "whisperkit",
        /// Soniox cloud streaming (WebSocket).
        Soniox = "soniox",
        /// Azure OpenAI `gpt-4o-mini-transcribe` REST batch.
        Azure = "azure",
        /// Azure OpenAI realtime transcription WebSocket (`intent=transcription`).
        AzureOpenAIRealtime = "azure-openai-realtime",
        /// ElevenLabs `scribe_v2` REST batch.
        Elevenlabs = "elevenlabs",
        /// On-device Parakeet TDT v3 (FluidAudio).
        Parakeet = "parakeet",
        /// Apple's server-based `SFSpeechRecognizer`.
        AppleCloud = "apple-cloud",
    }
}

raw_enum! {
    /// Sidecar transcript format. `jsonl` is the canonical lossless format
    /// (one JSON event per line). `txt`/`srt`/`vtt` are convenience outputs.
    TranscriptFormat { Jsonl = "jsonl", Srt = "srt", Vtt = "vtt", Txt = "txt" }
}

// MARK: - RecordingOptions

/// The fully resolved, validated configuration consumed by
/// `RecordingSession`. Built by `ConfigResolver::resolve` after merging the
/// four configuration sources (FR-12).
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingOptions {
    /// Output file path. Required (FR-12 / OQ-10) — there is no default.
    pub output: PathBuf,
    /// Output container format. Default `.m4a` (FR-1).
    pub format: OutputFormat,
    /// Track layout. Default `.mixed` (FR-4).
    pub layout: TrackLayout,
    /// Mic-channel pin used only when `layout == .stereoSplit`. Default `.left`.
    pub mic_channel: StereoChannel,
    /// Sample rate in Hz. One of {44100, 48000}. Default `48000`.
    pub sample_rate: i64,
    /// PCM bit depth. One of {16, 24}. Ignored for AAC. Default `16`.
    pub bit_depth: i64,
    /// AAC bitrate in bits-per-second, in [64_000, 320_000]. Default `192_000`.
    pub bitrate: i64,
    /// Microphone device UID/name. `None` selects the system default input.
    pub mic_device: Option<String>,
    /// Logger verbosity. Default `.info`.
    pub log_level: LogLevel,
    /// Maximum recording duration in seconds. `None` runs until SIGINT.
    pub max_duration: Option<f64>,
    /// If `true`, replace `output` if it already exists (FR-15).
    pub overwrite: bool,
    /// Run mode (FR-25). Default `.foreground`.
    pub run_mode: RunMode,
    /// PID file path. Default `~/.tool-agents/ntakker-cli/ntakker-cli.pid`.
    pub pid_file: PathBuf,
    /// Log file path used in detach mode. Default
    /// `~/.tool-agents/ntakker-cli/ntakker-cli.log`.
    pub log_file: PathBuf,
    /// Stop-subcommand timeout in seconds (FR-26). Default `35`.
    pub stop_timeout: f64,

    // MARK: - Microphone acoustic echo cancellation (plan-013 / plan-014)
    /// When `true`, the microphone signal is routed through the
    /// `SoftwareAECProcessor`. **Default: `false` (plan-014).**
    pub mic_aec: bool,

    // MARK: - Live transcription (plan-003 Phase C; design §LT-5.4)
    /// Live-transcription provider identifier. `None` means transcription
    /// is disabled. Stored as a string (not `TranscriptionProviderId`).
    pub transcription_provider_id: Option<String>,
    /// Audio source fed into the transcription provider. Default `.mixed`.
    pub transcription_source: TranscriptionSource,
    /// Sidecar transcript format. Default `.jsonl`.
    pub transcription_format: TranscriptFormat,
    /// API key resolved through the four-tier env-var chain. `None` when no
    /// provider is selected or when the resolver hasn't found a key yet —
    /// the missing-key state is checked at provider-build time.
    pub transcription_api_key: Option<String>,
    /// Optional ISO-8601 expiry date for the transcription API key.
    pub transcription_key_expires_at: Option<Timestamp>,
    /// Provider-specific model id override. `None` means "use the
    /// provider's pinned default model".
    pub transcription_model_id: Option<String>,
    /// Optional list of BCP-47 language tags passed to the provider.
    pub transcription_language_hints: Vec<String>,

    // MARK: - Soniox-specific overrides (plan-006 Phase B; design SX-5)
    /// Optional Soniox WebSocket endpoint override. `None` means the
    /// provider uses its hard-coded vendor default.
    pub soniox_endpoint: Option<Url>,
    /// Optional expiry date for the Soniox API key; the resolver applies
    /// the provider-scoped > shared precedence and stores the winner here.
    pub soniox_key_expires_at: Option<Timestamp>,
    /// Optional Soniox speaker-diarization toggle. `None` means "use the
    /// provider default".
    pub soniox_diarize: Option<bool>,

    // MARK: - Parakeet (on-device, multilingual; plan-012 Phase B)
    /// Optional Parakeet-specific model id override.
    pub parakeet_model: Option<String>,
    /// Optional Parakeet language hint (bare ISO-639-1, e.g. `el`).
    pub parakeet_language: Option<String>,

    // MARK: - Azure OpenAI overrides (plan-007 Phase A1 + A2; §5.1 / §A2.4)
    /// Azure OpenAI resource endpoint.
    pub azure_open_ai_endpoint: Option<Url>,
    /// Azure OpenAI deployment name (NOT the model name).
    pub azure_open_ai_deployment: Option<String>,
    /// Azure OpenAI api-version. `None` lets the providers apply the
    /// documented starter (`2025-04-01-preview`).
    pub azure_open_ai_api_version: Option<String>,
    /// Optional expiry for `AZURE_OPENAI_API_KEY`. Falls back to the shared
    /// `transcription_key_expires_at` when unset.
    pub azure_open_ai_api_key_expires_at: Option<Timestamp>,
    /// VAD detection threshold (0.0..1.0). `None` makes the realtime
    /// provider apply 0.5.
    pub azure_open_ai_realtime_vad_threshold: Option<f32>,
    /// VAD prefix-padding ms. `None` → 300.
    pub azure_open_ai_realtime_vad_prefix_padding_ms: Option<i64>,
    /// VAD silence ms. `None` → 200.
    pub azure_open_ai_realtime_vad_silence_ms: Option<i64>,
    /// `near_field` (default), `far_field`, or `none`.
    pub azure_open_ai_realtime_noise_reduction: Option<String>,
    /// When true, request logprobs on transcription events.
    pub azure_open_ai_realtime_include_logprobs: Option<bool>,
    /// When true, append `&deployment={name}` to the realtime WebSocket URL.
    pub azure_open_ai_realtime_deployment_in_url: Option<bool>,

    // MARK: - ElevenLabs overrides (plan-007 Phase B; §5.1)
    /// Model id (`scribe_v2` default).
    pub eleven_labs_model_id: Option<String>,
    /// Optional ISO-639-1/-3 language code.
    pub eleven_labs_language_code: Option<String>,
    /// Diarisation toggle (default false).
    pub eleven_labs_diarize: Option<bool>,
    /// Tag non-speech audio events (default true).
    pub eleven_labs_tag_audio_events: Option<bool>,
    /// Optional 1..32 speaker count hint.
    pub eleven_labs_num_speakers: Option<i64>,
    /// File-format hint. Default `pcm_s16le_16`.
    pub eleven_labs_file_format: Option<String>,
    /// Entity-detection mode (`pii` | `phi` | `pci` | `all`). Unset = off.
    pub eleven_labs_entity_detection: Option<String>,
    /// Bias terms forwarded as repeated `keyterms` form-fields. Empty /
    /// `None` means no bias.
    pub eleven_labs_keyterms: Option<Vec<String>>,
    /// Optional expiry for `ELEVENLABS_API_KEY`.
    pub eleven_labs_api_key_expires_at: Option<Timestamp>,

    // MARK: - WhisperKit (on-device) tunables (added 2026-05-02)
    /// WhisperKit-only model id override. `None` → provider's pinned default.
    pub whisper_kit_model: Option<String>,
    /// Whisper bare ISO-639-1 language code. `None` → auto-detect per chunk.
    pub whisper_kit_language: Option<String>,
    /// `transcribe` (default) or `translate`. `None` → `transcribe`.
    pub whisper_kit_task: Option<String>,
    /// Decoding temperature `0.0...1.0`. `None` → `0` (verbatim).
    pub whisper_kit_temperature: Option<f32>,
    /// When true, the provider asks WhisperKit for per-word timestamps.
    pub whisper_kit_word_timestamps: Option<bool>,
}

impl RecordingOptions {
    /// `RecordingOptions(output:)`: every other field at the default the
    /// Swift initializer gives it. Set the public fields to change them.
    pub fn new(output: impl Into<PathBuf>) -> Self {
        RecordingOptions {
            output: output.into(),
            format: OutputFormat::M4a,
            layout: TrackLayout::Mixed,
            mic_channel: StereoChannel::Left,
            sample_rate: 48_000,
            bit_depth: 16,
            bitrate: 192_000,
            mic_device: None,
            log_level: LogLevel::Info,
            max_duration: None,
            overwrite: false,
            run_mode: RunMode::Foreground,
            pid_file: Self::default_pid_file(),
            log_file: Self::default_log_file(),
            stop_timeout: Self::DEFAULT_STOP_TIMEOUT,
            mic_aec: false,
            transcription_provider_id: None,
            transcription_source: TranscriptionSource::Mixed,
            transcription_format: TranscriptFormat::Jsonl,
            transcription_api_key: None,
            transcription_key_expires_at: None,
            transcription_model_id: None,
            transcription_language_hints: Vec::new(),
            soniox_endpoint: None,
            soniox_key_expires_at: None,
            soniox_diarize: None,
            parakeet_model: None,
            parakeet_language: None,
            azure_open_ai_endpoint: None,
            azure_open_ai_deployment: None,
            azure_open_ai_api_version: None,
            azure_open_ai_api_key_expires_at: None,
            azure_open_ai_realtime_vad_threshold: None,
            azure_open_ai_realtime_vad_prefix_padding_ms: None,
            azure_open_ai_realtime_vad_silence_ms: None,
            azure_open_ai_realtime_noise_reduction: None,
            azure_open_ai_realtime_include_logprobs: None,
            azure_open_ai_realtime_deployment_in_url: None,
            eleven_labs_model_id: None,
            eleven_labs_language_code: None,
            eleven_labs_diarize: None,
            eleven_labs_tag_audio_events: None,
            eleven_labs_num_speakers: None,
            eleven_labs_file_format: None,
            eleven_labs_entity_detection: None,
            eleven_labs_keyterms: None,
            eleven_labs_api_key_expires_at: None,
            whisper_kit_model: None,
            whisper_kit_language: None,
            whisper_kit_task: None,
            whisper_kit_temperature: None,
            whisper_kit_word_timestamps: None,
        }
    }

    // MARK: - Defaults

    /// Default stop-timeout in seconds (FR-26).
    pub const DEFAULT_STOP_TIMEOUT: f64 = 35.0;

    /// Default PID file location: `~/.tool-agents/ntakker-cli/ntakker-cli.pid`.
    pub fn default_pid_file() -> PathBuf {
        tool_agents_home().join("ntakker-cli.pid")
    }

    /// Default log file location: `~/.tool-agents/ntakker-cli/ntakker-cli.log`.
    pub fn default_log_file() -> PathBuf {
        tool_agents_home().join("ntakker-cli.log")
    }

    // MARK: - Derivation helpers

    /// Returns a copy of this `RecordingOptions` with `output` replaced and
    /// every other field preserved verbatim. Pure value-type derivation;
    /// performs no I/O and no validation.
    pub fn with_output(&self, url: impl AsRef<Path>) -> RecordingOptions {
        RecordingOptions { output: url.as_ref().to_path_buf(), ..self.clone() }
    }
}

/// `~/.tool-agents/ntakker-cli/`. Pure path computation — no I/O.
fn tool_agents_home() -> PathBuf {
    foundation::home_directory_for_current_user().join(".tool-agents").join("ntakker-cli")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_values_and_all_cases() {
        assert_eq!(TrackLayout::StereoSplit.raw_value(), "stereo-split");
        assert_eq!(TrackLayout::from_raw_value("stereo-split"), Some(TrackLayout::StereoSplit));
        assert_eq!(TrackLayout::from_raw_value("Mixed"), None);
        let ids: Vec<&str> = TranscriptionProviderId::ALL_CASES.iter().map(|c| c.raw_value()).collect();
        assert_eq!(
            ids,
            [
                "none", "apple", "gemini", "gemini-live", "whisperkit", "soniox", "azure",
                "azure-openai-realtime", "elevenlabs", "parakeet", "apple-cloud"
            ]
        );
        let formats: Vec<&str> = TranscriptFormat::ALL_CASES.iter().map(|c| c.raw_value()).collect();
        assert_eq!(formats, ["jsonl", "srt", "vtt", "txt"]);
        assert_eq!(OutputFormat::Caf.to_string(), "caf");
    }

    #[test]
    fn defaults_and_with_output() {
        let mut o = RecordingOptions::new("/tmp/a.m4a");
        assert_eq!(o.format, OutputFormat::M4a);
        assert_eq!(o.sample_rate, 48_000);
        assert_eq!(o.bitrate, 192_000);
        assert_eq!(o.stop_timeout, 35.0);
        assert!(o.pid_file.ends_with(".tool-agents/ntakker-cli/ntakker-cli.pid"));
        assert!(o.log_file.ends_with(".tool-agents/ntakker-cli/ntakker-cli.log"));
        o.transcription_provider_id = Some("soniox".into());
        o.eleven_labs_keyterms = Some(vec!["a".into()]);
        o.whisper_kit_temperature = Some(0.25);
        let p = o.with_output("/tmp/b.m4a");
        assert_eq!(p.output, PathBuf::from("/tmp/b.m4a"));
        assert_eq!(RecordingOptions { output: o.output.clone(), ..p }, o);
    }
}
