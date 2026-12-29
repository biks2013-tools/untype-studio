//! What the two on-device providers share on the Rust side: one Swift
//! provider object behind `ondevice_bridge::OnDeviceProvider`, and the
//! translation of the bridge's errors back into the errors the Swift
//! provider threw. No Swift file is behind this module.
//!
//! `InferenceGate.swift` and `OnDeviceModelCache.swift` are not ported:
//! nothing on the Rust side loads a model or runs inference. They run,
//! unchanged, inside `libUntypeOnDevice.dylib`, where the Swift providers
//! use them exactly as in untype studio (one engine per model per process,
//! one inference at a time, eviction after 600 s idle).

use std::fmt;
use std::time::Duration;

use ntakker_core::foundation::date;
use ntakker_core::{AnyError, CancelFlag, ChunkPolicy, NtakkerError, SourceTag, TranscriptionMode, TranscriptionOptions};
use ondevice_bridge::{Completed, OnDeviceProvider, ProviderConfig, ProviderKind, SwiftError};

/// A Swift error that is not a `NtakkerError` (or one this crate cannot
/// rebuild). `Display` gives its `localizedDescription`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgedSwiftError {
    /// `String(reflecting: type(of: error))`, or the bridge's own kind.
    pub swift_type: String,
    /// `String(describing: error)`.
    pub description: String,
    pub localized_description: String,
}

impl fmt::Display for BridgedSwiftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.localized_description)
    }
}

impl std::error::Error for BridgedSwiftError {}

pub(crate) struct OnDeviceAdapter {
    bridge: OnDeviceProvider,
    cancel: Option<CancelFlag>,
    supported_modes: Vec<TranscriptionMode>,
    chunk_policy: ChunkPolicy,
}

impl OnDeviceAdapter {
    /// Build the Swift provider through the Swift factory. `name` is the
    /// provider's name for the "not available" message.
    pub(crate) fn create(
        kind: ProviderKind,
        name: &str,
        config: &ProviderConfig,
        cancel: Option<CancelFlag>,
    ) -> Result<Self, NtakkerError> {
        let bridge = match OnDeviceProvider::create_with_config(kind, config) {
            Ok(bridge) => bridge,
            Err(ondevice_bridge::Error::Unavailable(load_error)) => {
                return Err(NtakkerError::TranscriptionProviderUnavailable {
                    reason: format!("{name} is not available: {load_error}"),
                });
            }
            Err(ondevice_bridge::Error::Swift { error, .. }) => {
                return Err(match ntakker_error(&error) {
                    Some(error) => error,
                    None => NtakkerError::TranscriptionProviderUnavailable {
                        reason: format!("{name} could not be built: {}", error.localized_description()),
                    },
                });
            }
            Err(ondevice_bridge::Error::Protocol(message)) => {
                return Err(NtakkerError::TranscriptionProviderUnavailable {
                    reason: format!("{name} could not be built: on-device bridge protocol error: {message}"),
                });
            }
        };
        let supported_modes = bridge
            .supported_modes()
            .iter()
            .map(|mode| match mode {
                ondevice_bridge::TranscriptionMode::Batch => TranscriptionMode::Batch,
                ondevice_bridge::TranscriptionMode::Streaming => TranscriptionMode::Streaming,
            })
            .collect();
        let chunk_policy = match bridge.chunk_policy() {
            ondevice_bridge::ChunkPolicy::DrainAll => ChunkPolicy::DrainAll,
            ondevice_bridge::ChunkPolicy::SilenceCut { target_seconds, max_seconds } => {
                ChunkPolicy::SilenceCut { target_seconds, max_seconds }
            }
        };
        Ok(OnDeviceAdapter { bridge, cancel, supported_modes, chunk_policy })
    }

    pub(crate) fn bridge(&self) -> &OnDeviceProvider {
        &self.bridge
    }

    pub(crate) fn supported_modes(&self) -> &[TranscriptionMode] {
        &self.supported_modes
    }

    pub(crate) fn chunk_policy(&self) -> ChunkPolicy {
        self.chunk_policy
    }

    pub(crate) fn prepare(&self) -> Result<(), AnyError> {
        self.run(|| self.bridge.prepare()).map(|_| ())
    }

    pub(crate) fn transcribe(&self, samples: &[f32], source: SourceTag, options: &TranscriptionOptions) -> Result<String, AnyError> {
        let options = bridge_options(options);
        let source = bridge_source(source);
        self.run(|| self.bridge.transcribe(samples, source, &options))
    }

    pub(crate) fn open_streaming_session_error(&self, source: SourceTag, options: &TranscriptionOptions) -> AnyError {
        match self.bridge.open_streaming_session(bridge_source(source), &bridge_options(options)) {
            Ok(never) => match never {},
            Err(error) => any_error(error),
        }
    }

    /// Runs one blocking Swift call. With a cancel flag, the Swift task is
    /// cancelled when the flag is set (also when it already is: the call
    /// then runs in a cancelled task, as a call made from a cancelled
    /// Swift task does), and the Swift provider decides what that means.
    fn run<T: Send>(&self, call: impl FnOnce() -> Result<Completed<T>, ondevice_bridge::Error> + Send) -> Result<T, AnyError> {
        let result = match &self.cancel {
            None => call(),
            Some(flag) => std::thread::scope(|scope| {
                let handle = scope.spawn(call);
                let mut cancelled = false;
                while !handle.is_finished() {
                    if !cancelled && flag.is_cancelled() {
                        self.bridge.cancel();
                        cancelled = true;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                match handle.join() {
                    Ok(result) => result,
                    Err(panic) => std::panic::resume_unwind(panic),
                }
            }),
        };
        result.map(|completed| completed.value).map_err(any_error)
    }
}

fn bridge_source(source: SourceTag) -> ondevice_bridge::SourceTag {
    match source {
        SourceTag::System => ondevice_bridge::SourceTag::System,
        SourceTag::Microphone => ondevice_bridge::SourceTag::Microphone,
    }
}

fn bridge_options(options: &TranscriptionOptions) -> ondevice_bridge::TranscriptionOptions {
    ondevice_bridge::TranscriptionOptions {
        provider_id: options.provider_id.clone(),
        api_key: options.api_key.clone(),
        model_id: options.model_id.clone(),
        language_hints: options.language_hints.clone(),
        custom_system_instruction: options.custom_system_instruction.clone(),
        key_expires_at: options.key_expires_at.map(date::time_interval_since_1970),
    }
}

/// The error the Swift call threw, as the caller of the Swift provider
/// would have caught it.
pub(crate) fn any_error(error: ondevice_bridge::Error) -> AnyError {
    match error {
        ondevice_bridge::Error::Swift { error, .. } => match ntakker_error(&error) {
            Some(error) => Box::new(error),
            None => Box::new(bridged(&error)),
        },
        ondevice_bridge::Error::Unavailable(load_error) => Box::new(NtakkerError::TranscriptionProviderUnavailable {
            reason: format!("the on-device provider is not available: {load_error}"),
        }),
        ondevice_bridge::Error::Protocol(message) => Box::new(BridgedSwiftError {
            swift_type: "ondevice_bridge::Error::Protocol".to_string(),
            description: format!("on-device bridge protocol error: {message}"),
            localized_description: format!("on-device bridge protocol error: {message}"),
        }),
    }
}

fn bridged(error: &SwiftError) -> BridgedSwiftError {
    let swift_type = match error {
        SwiftError::NtakkerError(_) => "NtakkerCore.NtakkerError".to_string(),
        SwiftError::CancellationError { .. } => "Swift.CancellationError".to_string(),
        SwiftError::BridgeError { code, .. } => format!("BridgeError.{code}"),
        SwiftError::Other { swift_type, .. } => swift_type.clone(),
    };
    BridgedSwiftError {
        swift_type,
        description: error.description().to_string(),
        localized_description: error.localized_description().to_string(),
    }
}

/// The `NtakkerError` the Swift side threw, rebuilt from its case name and
/// associated values. `None` when it was another error, or a case that
/// does not rebuild to the same description.
pub(crate) fn ntakker_error(error: &SwiftError) -> Option<NtakkerError> {
    let SwiftError::NtakkerError(info) = error else { return None };
    let string = |label: &str| info.string_value(label).map(str::to_string);
    let rebuilt = match info.case_name.as_str() {
        "transcriptionApiKeyMissing" => NtakkerError::TranscriptionApiKeyMissing { provider: string("provider")? },
        "transcriptionPermissionDenied" => NtakkerError::TranscriptionPermissionDenied { provider: string("provider")? },
        "transcriptionProviderUnavailable" => NtakkerError::TranscriptionProviderUnavailable { reason: string("reason")? },
        "transcriptionConfigConflict" => NtakkerError::TranscriptionConfigConflict { reason: string("reason")? },
        "transcriptionKeyExpired" => NtakkerError::TranscriptionKeyExpired {
            provider: string("provider")?,
            expired_at: date::from_time_interval_since_1970(info.values.get("expiredAt")?.get("unixSeconds")?.as_f64()?),
        },
        _ => return None,
    };
    (rebuilt.description() == info.description).then_some(rebuilt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ondevice_bridge::NtakkerErrorInfo;
    use serde_json::json;

    fn info(case_name: &str, values: serde_json::Value, description: &str) -> SwiftError {
        SwiftError::NtakkerError(NtakkerErrorInfo {
            case_name: case_name.to_string(),
            values: values.as_object().unwrap().clone(),
            description: description.to_string(),
            localized_description: description.to_string(),
            remediation: String::new(),
            exit_code: 70,
        })
    }

    #[test]
    fn ntakker_errors_are_rebuilt() {
        let error = info(
            "transcriptionProviderUnavailable",
            json!({"reason": "Parakeet transcribe error: x"}),
            "transcription provider unavailable: Parakeet transcribe error: x",
        );
        assert_eq!(
            ntakker_error(&error),
            Some(NtakkerError::TranscriptionProviderUnavailable { reason: "Parakeet transcribe error: x".to_string() })
        );
        let error = info(
            "transcriptionConfigConflict",
            json!({"reason": "r"}),
            "transcription configuration conflict: r",
        );
        assert_eq!(ntakker_error(&error), Some(NtakkerError::TranscriptionConfigConflict { reason: "r".to_string() }));
    }

    #[test]
    fn what_cannot_be_rebuilt_keeps_its_text() {
        // A case outside the transcription ones.
        let error = info("ioError", json!({"_0": "disk"}), "I/O error: disk");
        assert_eq!(ntakker_error(&error), None);
        let boxed = any_error(ondevice_bridge::Error::Swift { error: Box::new(error), cancelled: false });
        assert_eq!(boxed.to_string(), "I/O error: disk");
        // A description that differs from the rebuilt one is not trusted.
        let error = info("transcriptionConfigConflict", json!({"reason": "r"}), "something else");
        assert_eq!(ntakker_error(&error), None);

        let cancellation = SwiftError::CancellationError {
            description: "CancellationError()".to_string(),
            localized_description: "The operation couldn’t be completed. (Swift.CancellationError error 1.)".to_string(),
        };
        let boxed = any_error(ondevice_bridge::Error::Swift { error: Box::new(cancellation), cancelled: true });
        assert_eq!(boxed.to_string(), "The operation couldn’t be completed. (Swift.CancellationError error 1.)");
        let bridged = boxed.downcast_ref::<BridgedSwiftError>().unwrap();
        assert_eq!(bridged.swift_type, "Swift.CancellationError");
        assert_eq!(bridged.description, "CancellationError()");
    }

    #[test]
    fn options_cross_the_bridge_field_for_field() {
        let options = TranscriptionOptions::new(
            "parakeet",
            Some("k".to_string()),
            Some("m".to_string()),
            vec!["el-GR".to_string()],
            Some("i".to_string()),
            Some(date::from_time_interval_since_1970(1_800_000_000.0)),
        );
        let bridged = bridge_options(&options);
        assert_eq!(bridged.provider_id, "parakeet");
        assert_eq!(bridged.api_key.as_deref(), Some("k"));
        assert_eq!(bridged.model_id.as_deref(), Some("m"));
        assert_eq!(bridged.language_hints, ["el-GR"]);
        assert_eq!(bridged.custom_system_instruction.as_deref(), Some("i"));
        assert_eq!(bridged.key_expires_at, Some(1_800_000_000.0));
        assert_eq!(bridge_source(SourceTag::Microphone), ondevice_bridge::SourceTag::Microphone);
        assert_eq!(bridge_source(SourceTag::System), ondevice_bridge::SourceTag::System);
    }
}
