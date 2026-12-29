//! The JSON carried across the C ABI (shapes: `untype_ondevice.h`).

use serde::{Deserialize, Serialize};

/// Which Swift provider to build — the factory's `providerId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    /// `WhisperKitTranscriptionProvider`.
    WhisperKit,
    /// `ParakeetTranscriptionProvider`.
    Parakeet,
}

impl ProviderKind {
    /// The provider id: `"whisperkit"` or `"parakeet"`.
    pub fn as_str(self) -> &'static str {
        match self {
            ProviderKind::WhisperKit => "whisperkit",
            ProviderKind::Parakeet => "parakeet",
        }
    }
}

/// The `TranscriptionProviderFactoryInput` fields the `whisperkit` and
/// `parakeet` arms of `TranscriptionProviderFactory.build` read, plus the
/// label of the `Logger` handed to the provider. `None` is Swift's `nil`;
/// the model-name defaults are applied by the Swift factory
/// (`whisperKitModel ?? modelId ?? defaultModelName`, the same for Parakeet).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderConfig {
    /// Label of the swift-log `Logger` (Retranscriber uses
    /// `"untype-studio.retranscribe.provider"`).
    pub logger_label: String,
    /// `modelId` (`NTAKKER_TRANSCRIBE_MODEL`).
    pub model_id: Option<String>,
    /// `languageHints`. Carried by the factory input; neither on-device arm
    /// reads it at build time.
    pub language_hints: Vec<String>,
    pub whisper_kit_model: Option<String>,
    pub whisper_kit_language: Option<String>,
    pub whisper_kit_task: Option<String>,
    pub whisper_kit_temperature: Option<f32>,
    pub whisper_kit_word_timestamps: Option<bool>,
    pub parakeet_model: Option<String>,
    pub parakeet_language: Option<String>,
}

impl ProviderConfig {
    /// A factory input with every optional field `nil`.
    pub fn new(logger_label: impl Into<String>) -> Self {
        ProviderConfig {
            logger_label: logger_label.into(),
            model_id: None,
            language_hints: Vec::new(),
            whisper_kit_model: None,
            whisper_kit_language: None,
            whisper_kit_task: None,
            whisper_kit_temperature: None,
            whisper_kit_word_timestamps: None,
            parakeet_model: None,
            parakeet_language: None,
        }
    }
}

/// Swift `SourceTag` (`CaptureSourceTag`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceTag {
    System,
    Microphone,
}

/// Swift `TranscriptionOptions`, field for field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TranscriptionOptions {
    pub provider_id: String,
    pub api_key: Option<String>,
    pub model_id: Option<String>,
    pub language_hints: Vec<String>,
    pub custom_system_instruction: Option<String>,
    /// Swift `Date?`, as seconds since 1970-01-01T00:00:00Z.
    pub key_expires_at: Option<f64>,
}

/// `request_json` of transcribe and open_streaming_session.
#[derive(Debug, Serialize)]
pub(crate) struct CallRequest<'a> {
    pub source: SourceTag,
    pub options: &'a TranscriptionOptions,
}

/// Swift `TranscriptionMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranscriptionMode {
    Batch,
    Streaming,
}

/// Swift `ChunkPolicy`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ChunkPolicy {
    #[serde(rename = "drainAll")]
    DrainAll,
    #[serde(rename = "silenceCut", rename_all = "camelCase")]
    SilenceCut {
        target_seconds: f64,
        max_seconds: f64,
    },
}

/// What the Swift provider object exposes without loading a model.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderProperties {
    /// The kind the provider was created with.
    pub kind: String,
    /// `provider.id`.
    pub id: String,
    /// `provider.displayName`.
    pub display_name: String,
    /// `provider.supportedModes` (a Swift `Set`; here batch before streaming).
    pub supported_modes: Vec<TranscriptionMode>,
    /// `provider.chunkPolicy`.
    pub chunk_policy: ChunkPolicy,
    /// The provider's private `modelName`: the model the factory resolved.
    pub model_name: Option<String>,
    /// Below this many samples `transcribe` returns `""` without running the
    /// model: 6 400 (WhisperKit), 16 000 (Parakeet). The check itself runs
    /// in the Swift provider.
    pub minimum_samples: usize,
}

/// Constants of the Swift sources (`untype_ondevice_defaults`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Defaults {
    pub bridge_version: String,
    /// `WhisperKitTranscriptionProvider.defaultModelName`.
    pub whisper_kit_default_model_name: String,
    /// `ParakeetTranscriptionProvider.defaultModelName`.
    pub parakeet_default_model_name: String,
    /// `ChunkPolicy.onDevice`.
    pub on_device_chunk_policy: ChunkPolicy,
    /// `OnDeviceModelCache.defaultIdleEviction`, in seconds.
    pub model_cache_idle_eviction_seconds: f64,
}

/// An error thrown on the Swift side.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type")]
pub enum SwiftError {
    /// A `NtakkerError`.
    NtakkerError(NtakkerErrorInfo),
    /// Swift's `CancellationError`.
    #[serde(rename_all = "camelCase")]
    CancellationError {
        description: String,
        localized_description: String,
    },
    /// The bridge refused its input (`invalidArgument`, `invalidJSON`,
    /// `unsupported`, `encoding`).
    #[serde(rename_all = "camelCase")]
    BridgeError {
        code: String,
        description: String,
        localized_description: String,
    },
    /// Any other Swift `Error`.
    #[serde(rename_all = "camelCase")]
    Other {
        swift_type: String,
        description: String,
        localized_description: String,
    },
}

impl SwiftError {
    /// The error's Swift `description` (`String(describing:)`).
    pub fn description(&self) -> &str {
        match self {
            SwiftError::NtakkerError(info) => &info.description,
            SwiftError::CancellationError { description, .. }
            | SwiftError::BridgeError { description, .. }
            | SwiftError::Other { description, .. } => description,
        }
    }

    /// The error's Swift `localizedDescription`.
    pub fn localized_description(&self) -> &str {
        match self {
            SwiftError::NtakkerError(info) => &info.localized_description,
            SwiftError::CancellationError {
                localized_description,
                ..
            }
            | SwiftError::BridgeError {
                localized_description,
                ..
            }
            | SwiftError::Other {
                localized_description,
                ..
            } => localized_description,
        }
    }
}

impl std::fmt::Display for SwiftError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.description())
    }
}

/// A Swift `NtakkerError` value, enough to rebuild it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NtakkerErrorInfo {
    /// The Swift case name, e.g. `transcriptionProviderUnavailable`.
    #[serde(rename = "case")]
    pub case_name: String,
    /// The associated values under their Swift labels (`_0` for an
    /// unlabelled one). Strings, integers and string arrays are plain JSON;
    /// a `URL` is `{"absoluteString","path"}`, a `Date`
    /// `{"unixSeconds","iso8601"}`, an underlying `Error`
    /// `{"swiftType","description","localizedDescription"}`.
    pub values: serde_json::Map<String, serde_json::Value>,
    /// `NtakkerError.description`, verbatim.
    pub description: String,
    pub localized_description: String,
    /// `NtakkerError.remediation`.
    pub remediation: String,
    /// `NtakkerError.exitCode`.
    pub exit_code: i32,
}

impl NtakkerErrorInfo {
    /// A string associated value, e.g. `string_value("reason")`.
    pub fn string_value(&self, label: &str) -> Option<&str> {
        self.values.get(label).and_then(serde_json::Value::as_str)
    }
}

/// The result envelope of the blocking calls.
#[derive(Debug, Deserialize)]
pub(crate) struct Envelope {
    pub ok: bool,
    pub cancelled: bool,
    #[serde(default)]
    pub value: serde_json::Value,
    #[serde(default)]
    pub error: Option<SwiftError>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TranscribeValue {
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn provider_config_serializes_with_the_factory_input_names() {
        let mut config = ProviderConfig::new("untype-studio.retranscribe.provider");
        config.model_id = Some("m".into());
        config.language_hints = vec!["el-GR".into(), "en-US".into()];
        config.whisper_kit_model = Some("openai_whisper-small".into());
        config.whisper_kit_language = Some("el".into());
        config.whisper_kit_task = Some("translate".into());
        config.whisper_kit_temperature = Some(0.2);
        config.whisper_kit_word_timestamps = Some(true);
        config.parakeet_model = Some("p".into());
        config.parakeet_language = Some("el".into());
        assert_eq!(
            serde_json::to_string(&config).unwrap(),
            r#"{"loggerLabel":"untype-studio.retranscribe.provider","modelId":"m","languageHints":["el-GR","en-US"],"whisperKitModel":"openai_whisper-small","whisperKitLanguage":"el","whisperKitTask":"translate","whisperKitTemperature":0.2,"whisperKitWordTimestamps":true,"parakeetModel":"p","parakeetLanguage":"el"}"#
        );
    }

    #[test]
    fn provider_config_nil_fields_are_null() {
        let config = ProviderConfig::new("l");
        assert_eq!(
            serde_json::to_value(&config).unwrap(),
            json!({
                "loggerLabel": "l", "modelId": null, "languageHints": [],
                "whisperKitModel": null, "whisperKitLanguage": null, "whisperKitTask": null,
                "whisperKitTemperature": null, "whisperKitWordTimestamps": null,
                "parakeetModel": null, "parakeetLanguage": null
            })
        );
    }

    #[test]
    fn call_request_serializes_source_and_options() {
        let options = TranscriptionOptions {
            provider_id: "parakeet".into(),
            api_key: None,
            model_id: None,
            language_hints: vec!["el-GR".into()],
            custom_system_instruction: None,
            key_expires_at: Some(1_800_000_000.5),
        };
        let request = CallRequest {
            source: SourceTag::Microphone,
            options: &options,
        };
        assert_eq!(
            serde_json::to_string(&request).unwrap(),
            r#"{"source":"microphone","options":{"providerId":"parakeet","apiKey":null,"modelId":null,"languageHints":["el-GR"],"customSystemInstruction":null,"keyExpiresAt":1800000000.5}}"#
        );
        let request = CallRequest {
            source: SourceTag::System,
            options: &options,
        };
        assert!(
            serde_json::to_string(&request)
                .unwrap()
                .starts_with(r#"{"source":"system","#)
        );
    }

    #[test]
    fn properties_deserialize() {
        let properties: ProviderProperties = serde_json::from_str(
            r#"{"chunkPolicy":{"kind":"silenceCut","maxSeconds":14,"targetSeconds":10},"displayName":"WhisperKit (openai_whisper-large-v3)","id":"whisperkit","kind":"whisperkit","minimumSamples":6400,"modelName":"openai_whisper-large-v3-v20240930_626MB","supportedModes":["batch"]}"#,
        )
        .unwrap();
        assert_eq!(
            properties,
            ProviderProperties {
                kind: "whisperkit".into(),
                id: "whisperkit".into(),
                display_name: "WhisperKit (openai_whisper-large-v3)".into(),
                supported_modes: vec![TranscriptionMode::Batch],
                chunk_policy: ChunkPolicy::SilenceCut {
                    target_seconds: 10.0,
                    max_seconds: 14.0
                },
                model_name: Some("openai_whisper-large-v3-v20240930_626MB".into()),
                minimum_samples: 6400,
            }
        );
    }

    #[test]
    fn chunk_policy_drain_all_deserializes() {
        let policy: ChunkPolicy = serde_json::from_str(r#"{"kind":"drainAll"}"#).unwrap();
        assert_eq!(policy, ChunkPolicy::DrainAll);
    }

    #[test]
    fn defaults_deserialize() {
        let defaults: Defaults = serde_json::from_str(
            r#"{"bridgeVersion":"1.0.0","modelCacheIdleEvictionSeconds":600,"onDeviceChunkPolicy":{"kind":"silenceCut","maxSeconds":14,"targetSeconds":10},"parakeetDefaultModelName":"parakeet-tdt-0.6b-v3","whisperKitDefaultModelName":"openai_whisper-large-v3-v20240930_626MB"}"#,
        )
        .unwrap();
        assert_eq!(
            defaults.whisper_kit_default_model_name,
            "openai_whisper-large-v3-v20240930_626MB"
        );
        assert_eq!(defaults.parakeet_default_model_name, "parakeet-tdt-0.6b-v3");
        assert_eq!(defaults.model_cache_idle_eviction_seconds, 600.0);
        assert_eq!(
            defaults.on_device_chunk_policy,
            ChunkPolicy::SilenceCut {
                target_seconds: 10.0,
                max_seconds: 14.0
            }
        );
    }

    #[test]
    fn success_envelope_deserializes() {
        let envelope: Envelope =
            serde_json::from_str(r#"{"cancelled":false,"ok":true,"value":{"text":"Γειά σου"}}"#)
                .unwrap();
        assert!(envelope.ok);
        assert!(!envelope.cancelled);
        assert!(envelope.error.is_none());
        let value: TranscribeValue = serde_json::from_value(envelope.value).unwrap();
        assert_eq!(value.text, "Γειά σου");
    }

    #[test]
    fn prepare_envelope_has_a_null_value() {
        let envelope: Envelope =
            serde_json::from_str(r#"{"cancelled":true,"ok":true,"value":null}"#).unwrap();
        assert!(envelope.ok && envelope.cancelled);
        assert!(envelope.value.is_null());
    }

    #[test]
    fn ntakker_error_deserializes_with_case_values_and_description() {
        let envelope: Envelope = serde_json::from_str(
            r#"{"cancelled":false,"error":{"case":"transcriptionProviderUnavailable","description":"transcription provider unavailable: Parakeet transcribe error: x","exitCode":70,"localizedDescription":"transcription provider unavailable: Parakeet transcribe error: x","remediation":"Verify the provider configuration (model id, endpoint) and try again, or pass '--transcribe none' to disable live transcription.","type":"NtakkerError","values":{"reason":"Parakeet transcribe error: x"}},"ok":false}"#,
        )
        .unwrap();
        assert!(!envelope.ok);
        let Some(SwiftError::NtakkerError(info)) = envelope.error else {
            panic!("expected a NtakkerError");
        };
        assert_eq!(info.case_name, "transcriptionProviderUnavailable");
        assert_eq!(
            info.string_value("reason"),
            Some("Parakeet transcribe error: x")
        );
        assert_eq!(
            info.description,
            "transcription provider unavailable: Parakeet transcribe error: x"
        );
        assert_eq!(info.exit_code, 70);
        assert_eq!(
            SwiftError::NtakkerError(info).to_string(),
            "transcription provider unavailable: Parakeet transcribe error: x"
        );
    }

    #[test]
    fn other_error_kinds_deserialize() {
        let cancellation: SwiftError = serde_json::from_str(
            r#"{"type":"CancellationError","description":"CancellationError()","localizedDescription":"The operation couldn’t be completed. (Swift.CancellationError error 1.)"}"#,
        )
        .unwrap();
        assert_eq!(cancellation.description(), "CancellationError()");

        let bridge: SwiftError = serde_json::from_str(
            r#"{"type":"BridgeError","code":"invalidJSON","description":"d","localizedDescription":"d"}"#,
        )
        .unwrap();
        assert_eq!(
            bridge,
            SwiftError::BridgeError {
                code: "invalidJSON".into(),
                description: "d".into(),
                localized_description: "d".into()
            }
        );

        let other: SwiftError = serde_json::from_str(
            r#"{"type":"Other","swiftType":"Foundation.NSError","description":"e","localizedDescription":"le"}"#,
        )
        .unwrap();
        assert_eq!(other.localized_description(), "le");
    }

    #[test]
    fn ntakker_error_values_keep_urls_dates_and_underlying_errors() {
        let error: SwiftError = serde_json::from_value(json!({
            "type": "NtakkerError", "case": "transcriptionKeyExpired",
            "values": {"provider": "gemini", "expiredAt": {"unixSeconds": 0.0, "iso8601": "1970-01-01T00:00:00Z"}},
            "description": "transcription API key for provider 'gemini' expired at 1970-01-01T00:00:00Z",
            "localizedDescription": "x", "remediation": "r", "exitCode": 78
        }))
        .unwrap();
        let SwiftError::NtakkerError(info) = error else {
            panic!()
        };
        assert_eq!(info.values["expiredAt"]["iso8601"], "1970-01-01T00:00:00Z");
        assert_eq!(info.string_value("provider"), Some("gemini"));
    }

    #[test]
    fn provider_kind_ids() {
        assert_eq!(ProviderKind::WhisperKit.as_str(), "whisperkit");
        assert_eq!(ProviderKind::Parakeet.as_str(), "parakeet");
    }
}
