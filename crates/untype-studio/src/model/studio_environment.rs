//! What the models of the open recording take from the process, gathered
//! so that tests can give their own (no Swift file: Swift reaches for
//! `ProcessInfo.processInfo.environment`, `Retranscriber.makeProvider`,
//! `EchoFilterSettings.load()` and the output device directly).
//!
//! [`StudioEnvironment::app`] is what Swift uses, and [`Cloud::system`].

use std::collections::HashMap;
use std::sync::Arc;

use ntakker_core::foundation::{self as nf, AnyError};
use ntakker_core::{CancelFlag, NtakkerError, TranscriptionOptions, TranscriptionProvider};
use untype_studio_kit::audio::echo_processor::EchoFilterSettings;
use untype_studio_kit::library::cloud::Cloud;
use untype_studio_kit::retranscribe::retranscriber::Retranscriber;

/// Where the player's engine renders.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlayerEngine {
    /// `AVAudioEngine()` on the default output device (the app).
    Device,
    /// Manual (offline) rendering, for tests: no device, no sound.
    Offline { sample_rate: f64, channels: u32, maximum_frame_count: u32 },
}

/// `Retranscriber.makeProvider(providerId:languages:)`.
pub type MakeProvider = dyn Fn(&str, &[String], &CancelFlag) -> Result<(Box<dyn TranscriptionProvider>, TranscriptionOptions), AnyError>
    + Send
    + Sync;

#[derive(Clone)]
pub struct StudioEnvironment {
    pub player_engine: PlayerEngine,
    /// Whether notifications from other threads (the player's reader, the
    /// minutes jobs' workers) wake the main thread to `pump`. Off in tests
    /// on GPUI's deterministic scheduler, which call `pump` themselves.
    pub listens: bool,
    /// `ProcessInfo.processInfo.environment`, read when Ask or the minutes
    /// start (the settings file was loaded into the process at launch).
    pub ask_environment: Arc<dyn Fn() -> HashMap<String, String> + Send + Sync>,
    pub make_provider: Arc<MakeProvider>,
    /// `EchoFilterSettings.load()`: the settings in the shared file now.
    pub echo_settings: Arc<dyn Fn() -> EchoFilterSettings + Send + Sync>,
    /// Files that are in iCloud only (not in Swift).
    pub cloud: Cloud,
}

impl StudioEnvironment {
    /// What the Swift app uses.
    pub fn app() -> Self {
        StudioEnvironment {
            player_engine: PlayerEngine::Device,
            listens: true,
            ask_environment: Arc::new(nf::process_environment),
            make_provider: Arc::new(Retranscriber::make_provider),
            echo_settings: Arc::new(EchoFilterSettings::load),
            cloud: Cloud::system(),
        }
    }
}

/// `error.localizedDescription`. Kit and Foundation errors print it as
/// their `Display`; `NtakkerError`'s `Display` is its `description`, and
/// its `localizedDescription` is asked for separately.
pub fn localized_description(error: &AnyError) -> String {
    match error.downcast_ref::<NtakkerError>() {
        Some(e) => e.localized_description(),
        None => error.to_string(),
    }
}
