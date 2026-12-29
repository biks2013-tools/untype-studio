//! Port of `Sources/NtakkerCore/Errors/NtakkerError.swift`.
//!
//! The typed error enum returned by every other module.
//!
//! The stderr `description` strings and one-liner `remediation` strings are
//! LOCKED by design §2.1, so do not edit punctuation, casing, or wording.
//! Exit codes are LOCKED by design §9.5.
//!
//! NFR-7: messages MUST NOT contain raw audio samples, device serial
//! numbers, MAC addresses, or absolute home-directory paths beyond what
//! the user passed in via --output / --pid-file.
//!
//! Where the Swift case carries `underlying: Error`, the Rust case carries
//! that error's `localizedDescription` — the only part of it the Swift
//! type uses. A Swift `URL` payload is the file path.

use std::fmt;
use std::io::Write;
use std::path::PathBuf;

use jiff::Timestamp;

use crate::foundation::{self, date};

#[derive(Debug, Clone, PartialEq)]
pub enum NtakkerError {
    // Configuration
    MissingRequiredConfig { key: String, sources_checked: Vec<String> },
    InvalidConfigValue { key: String, value: String, expected: String },
    DotEnvParseError { path: String, line: i64, reason: String },

    // Output path
    OutputParentMissing(PathBuf),
    OutputAlreadyExists(PathBuf),

    // Permissions
    ScreenRecordingPermissionDenied,
    ScreenRecordingPermissionNotDetermined,
    MicrophonePermissionDenied,
    MicrophonePermissionNotDetermined,
    MicrophonePermissionRestricted,

    // Devices
    NoInputDevicesAvailable,
    MicDeviceNotFound(String),

    // Capture
    ScStreamFailedToStart { underlying: String },
    ScStreamSilentStopExceeded { restart_count: i64 },
    AvCaptureFailedToStart { underlying: String },
    /// plan-013 — Apple voice-processing AEC could not be enabled on the
    /// resolved input device. Maps to EX_SOFTWARE (70) like the other
    /// capture-startup errors.
    MicAECUnavailable { underlying: String },

    // Encoding
    WriterFailedToStart { underlying: String },
    WriterFinalizationTimeout(PathBuf),
    FinishWritingFailed { underlying: String },

    // Detach mode and `stop` subcommand (added 2026-04-26 per FR-25..FR-29)
    NoActiveRecording { pid_file_path: String },
    StaleRecording { pid: i32, pid_file_path: String },
    StopTimeout { pid: i32, seconds: i64 },
    AlreadyRecording { pid: i32, pid_file_path: String },
    PidFileWriteFailed { path: String, reason: String },

    // Live transcription (plan-003 Phase C; design §LT-4)
    //
    // No new exit codes are introduced — these cases map to the existing
    // EX_CONFIG (78) / EX_USAGE (64) / EX_SOFTWARE (70) buckets.
    TranscriptionApiKeyMissing { provider: String },
    TranscriptionPermissionDenied { provider: String },
    TranscriptionProviderUnavailable { reason: String },
    TranscriptionConfigConflict { reason: String },
    TranscriptionKeyExpired { provider: String, expired_at: Timestamp },

    // Generic
    IoError(String),
    Unknown(String),
}

impl NtakkerError {
    // MARK: - Exit codes (locked by design §9.5)

    /// POSIX-style exit code for this error. All values below 64 follow
    /// generic Unix conventions; values at or above 64 follow `sysexits.h`.
    pub fn exit_code(&self) -> i32 {
        use NtakkerError::*;
        match self {
            MissingRequiredConfig { .. }
            | MicDeviceNotFound(_)
            | AlreadyRecording { .. }
            | NoActiveRecording { .. }
            | TranscriptionApiKeyMissing { .. }
            | TranscriptionKeyExpired { .. } => 78, // EX_CONFIG

            InvalidConfigValue { .. } | DotEnvParseError { .. } | TranscriptionConfigConflict { .. } => 64, // EX_USAGE

            OutputParentMissing(_) | OutputAlreadyExists(_) | PidFileWriteFailed { .. } => 66, // EX_NOINPUT

            ScreenRecordingPermissionNotDetermined
            | MicrophonePermissionNotDetermined
            | StaleRecording { .. } => 75, // EX_TEMPFAIL

            ScreenRecordingPermissionDenied
            | MicrophonePermissionDenied
            | MicrophonePermissionRestricted
            | TranscriptionPermissionDenied { .. } => 77, // EX_NOPERM

            NoInputDevicesAvailable
            | ScStreamFailedToStart { .. }
            | ScStreamSilentStopExceeded { .. }
            | AvCaptureFailedToStart { .. }
            | MicAECUnavailable { .. }
            | WriterFailedToStart { .. }
            | StopTimeout { .. }
            | TranscriptionProviderUnavailable { .. } => 70, // EX_SOFTWARE

            WriterFinalizationTimeout(_) => 2,

            FinishWritingFailed { .. } | IoError(_) | Unknown(_) => 1,
        }
    }

    // MARK: - User-facing summary (locked by design §2.1)

    /// One-line summary printed to stderr after the `ntakker-cli: error:` prefix.
    /// MUST NOT contain raw audio samples or any user PII (NFR-7).
    pub fn description(&self) -> String {
        use NtakkerError::*;
        match self {
            MissingRequiredConfig { key, sources_checked } => {
                let joined = sources_checked.join(", ");
                format!("missing required config: {key} (checked: {joined})")
            }
            InvalidConfigValue { key, value, expected } => {
                format!("invalid value for {key}: '{value}' (expected: {expected})")
            }
            DotEnvParseError { path, line, reason } => {
                format!("failed to parse .env at {path}:{line}: {reason}")
            }
            OutputParentMissing(url) => format!(
                "output parent directory does not exist: {}",
                foundation::path_string(&foundation::deleting_last_path_component(url))
            ),
            OutputAlreadyExists(url) => {
                format!("output file already exists: {}", foundation::path_string(url))
            }
            ScreenRecordingPermissionDenied => "Screen Recording permission denied".to_string(),
            ScreenRecordingPermissionNotDetermined => {
                "Screen Recording permission not yet granted; system prompt has been triggered".to_string()
            }
            MicrophonePermissionDenied => "Microphone permission denied".to_string(),
            MicrophonePermissionNotDetermined => {
                "Microphone permission not yet granted; system prompt has been triggered".to_string()
            }
            MicrophonePermissionRestricted => {
                "Microphone access is restricted by an MDM profile or parental control".to_string()
            }
            NoInputDevicesAvailable => "no input audio devices found on this system".to_string(),
            MicDeviceNotFound(identifier) => format!("microphone device not found: '{identifier}'"),
            ScStreamFailedToStart { underlying } => {
                format!("system audio capture failed to start: {underlying}")
            }
            ScStreamSilentStopExceeded { restart_count } => {
                format!("system audio capture silently stopped {restart_count} times in 60s; aborting")
            }
            AvCaptureFailedToStart { underlying } => {
                format!("microphone capture failed to start: {underlying}")
            }
            MicAECUnavailable { underlying } => {
                format!("microphone echo cancellation (AEC) could not be enabled: {underlying}")
            }
            WriterFailedToStart { underlying } => {
                format!("output writer failed to initialize: {underlying}")
            }
            WriterFinalizationTimeout(url) => format!(
                "finishWriting timed out after 30s; partial output at {}",
                foundation::path_string(url)
            ),
            FinishWritingFailed { underlying } => format!("writer finalization failed: {underlying}"),
            IoError(msg) => format!("I/O error: {msg}"),
            Unknown(msg) => format!("unexpected error: {msg}"),
            NoActiveRecording { pid_file_path } => format!(
                "No active ntakker-cli recording found (PID file at {pid_file_path} does not exist)."
            ),
            StaleRecording { pid, pid_file_path } => format!(
                "Stale PID file at {pid_file_path} referenced PID {pid} which is no longer running. The file has been removed."
            ),
            StopTimeout { pid, seconds } => format!(
                "ntakker-cli process {pid} did not exit within {seconds}s of SIGTERM. The process may still be finalizing or hung."
            ),
            AlreadyRecording { pid, pid_file_path } => format!(
                "Another ntakker-cli recording is already running (PID {pid}, PID file {pid_file_path})."
            ),
            PidFileWriteFailed { path, reason } => {
                format!("Failed to write PID file at {path}: {reason}.")
            }
            TranscriptionApiKeyMissing { provider } => {
                format!("transcription API key missing for provider '{provider}'")
            }
            TranscriptionPermissionDenied { provider } => format!(
                "transcription permission denied for provider '{provider}'. Enable in System Settings → Privacy & Security → Speech Recognition, then re-run."
            ),
            TranscriptionProviderUnavailable { reason } => {
                format!("transcription provider unavailable: {reason}")
            }
            TranscriptionConfigConflict { reason } => {
                format!("transcription configuration conflict: {reason}")
            }
            TranscriptionKeyExpired { provider, expired_at } => format!(
                "transcription API key for provider '{provider}' expired at {}",
                date::iso8601_string(*expired_at)
            ),
        }
    }

    // MARK: - Remediation (locked by design §2.1)

    /// User-facing actionable remediation guidance, printed on the line
    /// after the summary, indented two spaces (see `print_to_stderr`).
    pub fn remediation(&self) -> String {
        use NtakkerError::*;
        match self {
            MissingRequiredConfig { key, .. } => format!(
                "Set --{} on the command line, or define {key} in ./.env, ~/.tool-agents/ntakker-cli/.env, or your shell environment.",
                flag_name(key)
            ),
            InvalidConfigValue { .. } => "See 'ntakker-cli start --help' for the accepted values.".to_string(),
            DotEnvParseError { path, .. } => format!(
                "Fix the syntax in {path} (KEY=VALUE per line; # for comments; quoted values supported)."
            ),
            OutputParentMissing(_) => {
                "Create the parent directory (e.g. mkdir -p) before running ntakker-cli start.".to_string()
            }
            OutputAlreadyExists(_) => {
                "Pass --overwrite to replace it, or choose a different --output path.".to_string()
            }
            ScreenRecordingPermissionDenied => {
                "Open System Settings > Privacy & Security > Screen Recording and enable ntakker-cli, then re-run.".to_string()
            }
            ScreenRecordingPermissionNotDetermined => {
                "Approve the prompt that just appeared, then re-run ntakker-cli start. (Same-process state cannot be re-read; relaunch is required.)".to_string()
            }
            MicrophonePermissionDenied => {
                "Open System Settings > Privacy & Security > Microphone and enable ntakker-cli, then re-run.".to_string()
            }
            MicrophonePermissionNotDetermined => {
                "Approve the prompt that just appeared, then re-run ntakker-cli start.".to_string()
            }
            MicrophonePermissionRestricted => {
                "Contact your administrator; the tool cannot record audio under this restriction.".to_string()
            }
            NoInputDevicesAvailable => {
                "Connect a microphone or enable the built-in microphone in System Settings > Sound.".to_string()
            }
            MicDeviceNotFound(_) => {
                "Run 'ntakker-cli list-devices' to see the available UIDs and names.".to_string()
            }
            ScStreamFailedToStart { .. } => {
                "Confirm Screen Recording permission is granted; try 'tccutil reset ScreenCapture' and re-grant.".to_string()
            }
            ScStreamSilentStopExceeded { .. } => {
                "Restart the Mac, or rerun the recording. If the problem persists, please file an issue with the debug log.".to_string()
            }
            AvCaptureFailedToStart { .. } => {
                "Confirm Microphone permission and that the selected device is available (see 'ntakker-cli list-devices').".to_string()
            }
            MicAECUnavailable { .. } => {
                "Re-run with --mic-aec off to use the raw mic source (no echo cancellation), or pick a different microphone with --mic-device.".to_string()
            }
            WriterFailedToStart { .. } => {
                "Verify the output path is writable and the parent directory exists.".to_string()
            }
            WriterFinalizationTimeout(_) => {
                "The file may still be playable in VLC/ffmpeg thanks to fragmentation; re-run with shorter recordings if this recurs.".to_string()
            }
            FinishWritingFailed { .. } => {
                "The output file is likely incomplete. Re-run the recording.".to_string()
            }
            IoError(_) => "Check disk space and write permissions on the output directory.".to_string(),
            Unknown(_) => {
                "Re-run with --log-level debug and report the log to the project maintainer.".to_string()
            }
            NoActiveRecording { .. } => {
                "Start a recording with 'ntakker-cli start --detach' first.".to_string()
            }
            StaleRecording { .. } => {
                "You can start a new recording with 'ntakker-cli start --detach'.".to_string()
            }
            StopTimeout { pid, .. } => format!(
                "Inspect 'ps -p {pid}'. If it is still finalizing, wait. If it is hung, escalate to 'kill -KILL {pid}' (will lose the recording)."
            ),
            AlreadyRecording { .. } => {
                "Run 'ntakker-cli stop' first or pass '--pid-file <path>' to use a different file.".to_string()
            }
            PidFileWriteFailed { .. } => {
                "Check that the parent directory exists and is writable; try passing '--pid-file <path>' to a writable location.".to_string()
            }
            TranscriptionApiKeyMissing { .. } => {
                "Set the provider's API key (e.g. GOOGLE_API_KEY for gemini-live) in your shell, ~/.tool-agents/ntakker-cli/.env, or ./.env, then re-run.".to_string()
            }
            TranscriptionPermissionDenied { .. } => {
                "Open System Settings > Privacy & Security > Speech Recognition and enable ntakker-cli, then re-run.".to_string()
            }
            TranscriptionProviderUnavailable { .. } => {
                "Verify the provider configuration (model id, endpoint) and try again, or pass '--transcribe none' to disable live transcription.".to_string()
            }
            TranscriptionConfigConflict { .. } => {
                "Adjust the conflicting flags (e.g. set --transcribe-source mixed when --mic none, or pass --transcribe none to disable transcription).".to_string()
            }
            TranscriptionKeyExpired { .. } => {
                "Renew the API key with the provider, update the value in your shell, ~/.tool-agents/ntakker-cli/.env, or ./.env, then re-run. Update NTAKKER_TRANSCRIBE_KEY_EXPIRES_AT to the new expiry date.".to_string()
            }
        }
    }

    // MARK: - LocalizedError conformance

    /// `errorDescription` (and so `localizedDescription`).
    pub fn error_description(&self) -> String {
        self.description()
    }

    /// The single-line summary is also our underlying-reason explanation.
    pub fn failure_reason(&self) -> String {
        self.description()
    }

    pub fn recovery_suggestion(&self) -> String {
        self.remediation()
    }

    /// `error.localizedDescription`.
    pub fn localized_description(&self) -> String {
        self.description()
    }

    // MARK: - stderr emission

    /// Writes the formatted error to stderr in the locked format:
    ///
    /// ```text
    /// ntakker-cli: error: <description>\n
    ///   <remediation>\n
    /// ```
    pub fn print_to_stderr(&self) {
        let line = format!("ntakker-cli: error: {}\n  {}\n", self.description(), self.remediation());
        let _ = std::io::stderr().write_all(line.as_bytes());
    }
}

/// Best-effort mapping from an env-var-style config key (e.g.
/// `NTAKKER_OUTPUT`) to the corresponding CLI flag name (e.g. `output`)
/// used in remediation messages. Strips a leading `NTAKKER_` prefix and
/// lowercases-with-dashes the remainder. `OUTPUT_PATH` (the only env-var
/// key that pre-dates the `NTAKKER_*` prefix convention) → `output`.
fn flag_name(key: &str) -> String {
    if key == "OUTPUT_PATH" {
        return "output".to_string();
    }
    let stripped = key.strip_prefix("NTAKKER_").unwrap_or(key);
    stripped.to_lowercase().replace('_', "-")
}

impl fmt::Display for NtakkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.description())
    }
}

impl std::error::Error for NtakkerError {}

/// EVAL-2026-06-12 C7: `RecordingSession.split(nextOutput:)` completed —
/// the new segment is recording and the transcript follows it — but the
/// previous segment's file failed to finalize and may be incomplete.
/// Callers should treat the split as done and report the error.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitPreviousSegmentError {
    /// `localizedDescription` of the Swift `underlying` error.
    pub underlying: String,
}

impl SplitPreviousSegmentError {
    pub fn new(underlying: impl Into<String>) -> Self {
        SplitPreviousSegmentError { underlying: underlying.into() }
    }

    pub fn description(&self) -> String {
        format!(
            "split: the new segment is recording, but the previous segment failed to finalize and may be incomplete: {}",
            self.underlying
        )
    }

    pub fn error_description(&self) -> String {
        self.description()
    }
}

impl fmt::Display for SplitPreviousSegmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.description())
    }
}

impl std::error::Error for SplitPreviousSegmentError {}
