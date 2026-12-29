//! Port of `Sources/untype-studio/Model/PlayerController.swift` — the
//! `@MainActor @Observable` side. The player itself (engine, reader, echo
//! filter) is `untype_studio_player::PlayerController`, free of GPUI; this
//! is the entity the workspace owns (Swift: `workspace.player`) and views
//! observe:
//!
//!   * the engine's `notify` (reader and measurement threads) becomes a
//!     main-thread `pump()` + `cx.notify()`;
//!   * Swift's 20 Hz `Timer` is a GPUI timer task, from `load` until
//!     `teardown`;
//!   * every setter ends in `cx.notify()` (Swift's `@Observable`).
//!
//! Two things the Swift views do around the player live here, because
//! they belong to every window that shows it:
//!   * `PlayerBar`'s `@AppStorage("studio.echoFilter")`: applied when the
//!     recording can filter echo (RecordingDetailView.swift:232–234) and
//!     written by [`PlayerController::toggle_echo_filter`] (:198–201);
//!   * `RecordingDetailView`'s `.onChange(of: SharedSettingsStore.shared.values)`
//!     (:64–66): the echo settings follow the shared settings file.

use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::sync::Arc;

use apple_av::AudioFormat;
use gpui::{App, Context, Entity, Subscription, Task};
use ntakker_settings_ui::{SharedSettingsStore, UserDefaults};
use untype_studio_kit::audio::echo_processor::EchoFilterSettings;
use untype_studio_kit::cutting::channel_silence::ChannelSilence;
use untype_studio_kit::library::recording::{AudioTrack, AudioTrackRole};
use untype_studio_player::PlayerController as Engine;

use crate::model::main_signal::MainSignal;
use crate::model::studio_environment::{PlayerEngine, StudioEnvironment};
use crate::untype_studio_app::PlaybackKeyTarget;

pub struct PlayerController {
    engine: Engine,
    signal: Arc<MainSignal>,
    tick_task: Option<Task<()>>,
    _listener: Option<Task<()>>,
    defaults: UserDefaults,
    settings: Entity<SharedSettingsStore>,
    /// The shared settings the echo settings were last taken from.
    seen_values: HashMap<String, String>,
    _settings_subscription: Subscription,
}

impl PlayerController {
    /// `PlayerController.availableRates`.
    pub const AVAILABLE_RATES: [f32; 6] = Engine::AVAILABLE_RATES;
    /// `@AppStorage("studio.echoFilter")`.
    pub const ECHO_FILTER_KEY: &'static str = "studio.echoFilter";

    /// `PlayerController()`.
    pub fn new(
        environment: &StudioEnvironment,
        defaults: UserDefaults,
        settings: Entity<SharedSettingsStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        let signal = MainSignal::new();
        let notify: Arc<dyn Fn() + Send + Sync> = {
            let signal = signal.clone();
            Arc::new(move || signal.raise())
        };
        // `var echoSettings = EchoFilterSettings.load()`, through the
        // environment (the user's settings file in the app, fixed settings in tests).
        let echo_settings = (environment.echo_settings)();
        let engine = match environment.player_engine {
            PlayerEngine::Device => Engine::new(notify, echo_settings),
            PlayerEngine::Offline { sample_rate, channels, maximum_frame_count } => {
                let format = AudioFormat::standard(sample_rate, channels).expect("an offline rendering format");
                Engine::new_offline(notify, &format, maximum_frame_count, echo_settings)
                    .expect("an engine in offline rendering mode")
            }
        };
        let listener = environment.listens.then(|| {
            let signal = signal.clone();
            cx.spawn(async move |this, cx| {
                while signal.raised().await {
                    if this.update(cx, |this, cx| this.pump(cx)).is_err() {
                        break;
                    }
                }
            })
        });
        let seen_values = settings.read(cx).values().clone();
        // `.onChange(of: SharedSettingsStore.shared.values) { _, values in
        //     workspace.player.echoSettings = EchoFilterSettings.from(values) }`
        let subscription = cx.observe(&settings, |this: &mut PlayerController, settings, cx| {
            let values = settings.read(cx).values();
            if *values != this.seen_values {
                this.seen_values = values.clone();
                let new = EchoFilterSettings::from(&this.seen_values);
                this.set_echo_settings(new, cx);
            }
        });
        PlayerController {
            engine,
            signal,
            tick_task: None,
            _listener: listener,
            defaults,
            settings,
            seen_values,
            _settings_subscription: subscription,
        }
    }

    // MARK: - Properties

    pub fn duration(&self) -> f64 {
        self.engine.duration()
    }

    pub fn current_time(&self) -> f64 {
        self.engine.current_time()
    }

    pub fn is_playing(&self) -> bool {
        self.engine.is_playing()
    }

    pub fn load_error(&self) -> Option<&str> {
        self.engine.load_error()
    }

    /// Whether this recording has separate mic and system tracks, so the
    /// echo filter can run.
    pub fn can_filter_echo(&self) -> bool {
        self.engine.can_filter_echo()
    }

    pub fn echo_filter(&self) -> bool {
        self.engine.echo_filter()
    }

    /// `echoFilter = on` (the preference is not touched).
    pub fn set_echo_filter(&mut self, on: bool, cx: &mut Context<Self>) {
        self.engine.set_echo_filter(on);
        cx.notify();
    }

    /// The PlayerBar's ear button: `player.echoFilter.toggle();
    /// echoFilterPref = player.echoFilter`.
    pub fn toggle_echo_filter(&mut self, cx: &mut Context<Self>) {
        let on = !self.engine.echo_filter();
        self.engine.set_echo_filter(on);
        self.defaults.set_bool(Self::ECHO_FILTER_KEY, on);
        cx.notify();
    }

    /// Strength, second-stage suppression and adaptation speed.
    pub fn echo_settings(&self) -> EchoFilterSettings {
        self.engine.echo_settings()
    }

    /// `echoSettings = settings` (nothing is written to the settings file).
    pub fn set_echo_settings(&mut self, settings: EchoFilterSettings, cx: &mut Context<Self>) {
        self.engine.set_echo_settings(settings);
        cx.notify();
    }

    /// `EchoSettingsView`'s binding (RecordingDetailView.swift:391–397):
    /// `player.echoSettings = new`, then every value goes to the shared
    /// settings file. (Swift writes the three keys in its dictionary's
    /// order, which changes per run; here in key order.)
    pub fn set_echo_settings_and_save(&mut self, new: EchoFilterSettings, cx: &mut Context<Self>) {
        self.set_echo_settings(new, cx);
        let mut values: Vec<(String, String)> = new.file_values().into_iter().collect();
        values.sort();
        let settings = self.settings.clone();
        for (key, value) in values {
            SharedSettingsStore::set_in(&settings, &key, Some(&value), cx);
        }
    }

    /// The echo delay set by hand (seconds); `None` = the measured one.
    pub fn echo_delay_override(&self) -> Option<f64> {
        self.engine.echo_delay_override()
    }

    pub fn set_echo_delay_override(&mut self, seconds: Option<f64>, cx: &mut Context<Self>) {
        self.engine.set_echo_delay_override(seconds);
        cx.notify();
    }

    /// The delay in use: the override, else the measured one.
    pub fn effective_echo_delay(&self) -> Option<f64> {
        self.engine.effective_echo_delay()
    }

    /// Measured delay of the echo behind the system track, once known.
    pub fn echo_delay(&self) -> Option<f64> {
        self.engine.echo_delay()
    }

    pub fn rate(&self) -> f32 {
        self.engine.rate()
    }

    pub fn set_rate(&mut self, rate: f32, cx: &mut Context<Self>) {
        self.engine.set_rate(rate);
        cx.notify();
    }

    /// Ranges playback skips (the cut preview).
    pub fn skip_ranges(&self) -> &[RangeInclusive<f64>] {
        self.engine.skip_ranges()
    }

    pub fn set_skip_ranges(&mut self, ranges: Vec<RangeInclusive<f64>>, cx: &mut Context<Self>) {
        self.engine.set_skip_ranges(ranges);
        cx.notify();
    }

    /// Channels left out of what is heard (listening only).
    pub fn muted_roles(&self) -> &HashSet<AudioTrackRole> {
        self.engine.muted_roles()
    }

    pub fn set_muted_roles(&mut self, roles: HashSet<AudioTrackRole>, cx: &mut Context<Self>) {
        self.engine.set_muted_roles(roles);
        cx.notify();
    }

    /// `ChannelLane`'s button: `mutedRoles.remove(role)` when muted, else
    /// `mutedRoles.insert(role)`.
    pub fn toggle_muted(&mut self, role: AudioTrackRole, cx: &mut Context<Self>) {
        let mut roles = self.engine.muted_roles().clone();
        if !roles.remove(&role) {
            roles.insert(role);
        }
        self.set_muted_roles(roles, cx);
    }

    /// Ranges of a channel heard as silence (the marks for Export Copy).
    pub fn silence(&self) -> &ChannelSilence {
        self.engine.silence()
    }

    pub fn set_silence(&mut self, silence: ChannelSilence, cx: &mut Context<Self>) {
        self.engine.set_silence(silence);
        cx.notify();
    }

    // MARK: - Lifecycle

    /// `teardown()`: the timer ends, the reader and the engine stop. The
    /// files are closed when the entity is released.
    pub fn teardown(&mut self, cx: &mut Context<Self>) {
        self.tick_task = None;
        self.engine.teardown();
        cx.notify();
    }

    /// `load(tracks:)`, then the timer.
    pub fn load(&mut self, tracks: &[AudioTrack], cx: &mut Context<Self>) {
        self.engine.load(tracks);
        // `.onChange(of: player.canFilterEcho, initial: true) { _, can in
        //     if can { player.echoFilter = echoFilterPref } }`
        if self.engine.can_filter_echo() {
            self.engine.set_echo_filter(self.defaults.bool(Self::ECHO_FILTER_KEY));
        }
        // timer = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { tick() }
        self.tick_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Engine::TICK_INTERVAL).await;
                let scheduled = this.update(cx, |this, cx| {
                    if !this.engine.timer_is_scheduled() {
                        return false;
                    }
                    if this.engine.tick() {
                        cx.notify();
                    }
                    true
                });
                if !matches!(scheduled, Ok(true)) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// The audio did not come from iCloud.
    pub fn load_failed(&mut self, message: String, cx: &mut Context<Self>) {
        self.engine.load_failed(message);
        cx.notify();
    }

    /// Apply what the reader and the echo-delay measurement queued for
    /// the main thread (the end of the audio, the measured delay). Called
    /// by the listener; tests without one call it themselves.
    pub fn pump(&mut self, cx: &mut Context<Self>) {
        if self.engine.pump() {
            cx.notify();
        }
    }

    /// One firing of the timer (tests; the app's timer task does this).
    pub fn tick(&mut self, cx: &mut Context<Self>) {
        if self.engine.tick() {
            cx.notify();
        }
    }

    // MARK: - Transport

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        self.engine.toggle_play();
        cx.notify();
    }

    pub fn play(&mut self, cx: &mut Context<Self>) {
        self.engine.play();
        cx.notify();
    }

    pub fn pause(&mut self, cx: &mut Context<Self>) {
        self.engine.pause();
        cx.notify();
    }

    /// `seek(to:)`.
    pub fn seek(&mut self, seconds: f64, cx: &mut Context<Self>) {
        self.engine.seek(seconds);
        cx.notify();
    }

    /// `skip(by:)`.
    pub fn skip(&mut self, seconds: f64, cx: &mut Context<Self>) {
        self.engine.skip(seconds);
        cx.notify();
    }

    /// The engine underneath (tests: offline rendering).
    #[doc(hidden)]
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Whether the 20 Hz timer task exists (from `load` until `teardown`).
    #[doc(hidden)]
    pub fn timer_is_running(&self) -> bool {
        self.tick_task.is_some()
    }
}

impl Drop for PlayerController {
    fn drop(&mut self) {
        self.signal.close();
    }
}

/// `PlaybackKeys.player`'s target: Space / ←/→ and the Playback menu.
pub struct PlayerKeys(pub Entity<PlayerController>);

impl PlaybackKeyTarget for PlayerKeys {
    fn toggle_play(&self, cx: &mut App) {
        self.0.update(cx, |player, cx| player.toggle_play(cx));
    }

    fn skip(&self, by: f64, cx: &mut App) {
        self.0.update(cx, |player, cx| player.skip(by, cx));
    }
}
