//! Port of `Sources/untype-studio/Model/PlayerController.swift` — plan-024
//! T9, echo filter added 2026-10-17.
//!
//! Plays a recording through AVAudioEngine. A reader on its own queue
//! pulls blocks of ~170 ms from every track, and keeps about 0.7 s
//! scheduled on an AVAudioPlayerNode:
//!
//! ```text
//!   mic file ─┐
//!             ├─ [echo filter: mic − echo of system] ─ mix ─ player ─ time-pitch ─ out
//!   system ───┘
//! ```
//!
//! The echo filter is ntakker's NLMS echo canceller fed with the system
//! track as the reference (`SoftwareAECProcessor.processAligned`). It
//! only exists for a split recording (separate mic and system files);
//! switching it takes effect from the next block, so within ~0.7 s.
//! Seeking drops what is scheduled and restarts the reader; the filter
//! keeps what it has learnt about the echo path.
//!
//! `current_time` is published 20 times a second for the transcript
//! follow and the waveform playhead. With `skip_ranges` set (cut
//! preview), playback jumps over them.
//!
//! 2026-10-21: each channel of a split recording can be muted while
//! listening (`muted_roles`, to hear one side alone), and ranges marked to
//! be silenced on one channel (`silence`) play as silence — the same
//! gain Export Copy applies. Both take effect from the next block.
//!
//! # How the Swift classes are carried over
//!
//! **`PlayerController`** is `@MainActor @Observable` in Swift. Here it is
//! a plain struct owned by one thread, the app's main thread (the app
//! keeps it in a GPUI entity). Every method takes `&mut self` or `&self`
//! and does at once what the Swift method does. What Swift sends to the
//! main actor from other threads arrives through a queue instead:
//!
//! * the end of the audio — the completion handler of the last block
//!   (AVFoundation's thread), Swift `Task { @MainActor in reachedEnd() }`;
//! * the measured echo delay — the background measurement started by
//!   `load`, Swift `await MainActor.run { echoDelay = lag; … }`.
//!
//! After queueing one of these, the other thread calls the `notify`
//! callback given to [`PlayerController::new`] (from that thread). The
//! owner answers by calling [`PlayerController::pump`] on the main thread,
//! soon and not from inside `notify`; `pump` applies what is queued, in
//! the order it was queued. Nothing of the controller's state changes
//! between two calls of its methods.
//!
//! **The 20 Hz timer.** Swift's `load` ends with
//! `Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { tick() }`
//! and `teardown` invalidates it. Here the owner runs the timer: from the
//! moment `load` has returned until `teardown`
//! ([`PlayerController::timer_is_scheduled`]) it calls
//! [`PlayerController::tick`] every [`PlayerController::TICK_INTERVAL`]
//! (50 ms) on the main thread. `tick` does nothing while not playing, as
//! in Swift, so calling it only while `is_playing()` is equivalent.
//!
//! `pump` and `tick` return whether an observable property may have
//! changed, for the owner's redraw (Swift's `@Observable` tracking).
//!
//! **`BlockReader`**'s serial `DispatchQueue` is a thread with a command
//! channel. `queue.async { … }` is a command; `queue.sync { … }` is a
//! command with a reply the caller waits for. Commands run in the order
//! they were sent, one at a time, as blocks on a serial queue do.

use std::collections::HashSet;
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use apple_av::{
    AudioEngine, AudioFile, AudioFormat, AudioNode, FrameCount, FramePosition, ManualRenderingStatus, PcmBuffer,
    PlayerNode, TimePitch,
};
use ntakker_core::foundation::{AnyError, FoundationError};
use untype_studio_kit::audio::echo_delay_estimator::EchoDelayEstimator;
use untype_studio_kit::audio::echo_processor::{EchoFilterSettings, EchoProcessor};
use untype_studio_kit::cutting::channel_silence::{ChannelSilence, SilenceGain};
use untype_studio_kit::library::recording::{AudioTrack, AudioTrackRole};

use crate::qos;

/// Swift's `min(a, b)` for `Double` (`b < a ? b : a`).
#[inline]
fn swift_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// Swift's `max(a, b)` for `Double` (`b >= a ? b : a`).
#[inline]
fn swift_max(a: f64, b: f64) -> f64 {
    if b >= a { b } else { a }
}

/// `CocoaError.Code.fileReadNoSuchFile`.
const FILE_READ_NO_SUCH_FILE: i64 = 260;
/// `CocoaError.Code.fileReadCorruptFile`.
const FILE_READ_CORRUPT_FILE: i64 = 259;

/// What reaches the main thread from other threads (see the module text).
enum Event {
    /// `Task { @MainActor in self?.reachedEnd() }`.
    ReachedEnd,
    /// `await MainActor.run { self?.echoDelay = lag; … }`.
    EchoDelay(f64),
}

pub struct PlayerController {
    // Declared first so that it is dropped first: the reader's thread is
    // joined and its files are closed before the engine goes.
    reader: Option<BlockReader>,

    duration: f64,
    current_time: f64,
    is_playing: bool,
    load_error: Option<String>,
    /// Whether this recording has separate mic and system tracks, so the
    /// echo filter can run.
    can_filter_echo: bool,
    echo_filter: bool,
    /// Strength, second-stage suppression and adaptation speed.
    echo_settings: EchoFilterSettings,
    /// The echo delay set by hand (seconds); `None` = the measured one.
    echo_delay_override: Option<f64>,
    /// Measured delay of the echo behind the system track, once known.
    echo_delay: Option<f64>,
    rate: f32,
    /// Ranges playback skips (the cut preview).
    skip_ranges: Vec<RangeInclusive<f64>>,
    /// Channels left out of what is heard (listening only).
    muted_roles: HashSet<AudioTrackRole>,
    /// Ranges of a channel heard as silence (the marks for Export Copy).
    silence: ChannelSilence,

    engine: AudioEngine,
    node: Arc<PlayerNode>,
    time_pitch: TimePitch,
    sample_rate: f64,
    /// File frame at which the current schedule started.
    start_frame: FramePosition,
    /// Swift's `timer != nil`: between `load` and `teardown`.
    timer_scheduled: bool,

    events: Receiver<Event>,
    events_sender: Sender<Event>,
    notify: Arc<dyn Fn() + Send + Sync>,
    /// File frame up to which blocks of the current schedule have been
    /// handed to the player node (for the tests' pacing; not in Swift).
    scheduled_until: Arc<AtomicI64>,
}

impl PlayerController {
    /// `PlayerController.availableRates`.
    pub const AVAILABLE_RATES: [f32; 6] = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

    /// The interval of Swift's timer (`withTimeInterval: 0.05`): how often
    /// the owner calls [`tick`](Self::tick).
    pub const TICK_INTERVAL: Duration = Duration::from_millis(50);

    /// `PlayerController()`: an engine on the default output device.
    ///
    /// `notify` is called from another thread each time something for
    /// [`pump`](Self::pump) has been queued.
    ///
    /// `echo_settings` is the initial value of Swift's
    /// `var echoSettings = EchoFilterSettings.load()`: the app passes
    /// `EchoFilterSettings::load()` (the user's settings file); tests and
    /// harnesses pass fixed settings, so that they never read that file.
    pub fn new(notify: Arc<dyn Fn() + Send + Sync>, echo_settings: EchoFilterSettings) -> Self {
        Self::with_engine(AudioEngine::new(), notify, echo_settings)
    }

    /// For tests: the same controller on an engine in manual (offline)
    /// rendering mode, which renders into buffers when asked
    /// ([`render_offline`](Self::render_offline)) and makes no sound. The
    /// Swift class has no such mode.
    #[doc(hidden)]
    pub fn new_offline(
        notify: Arc<dyn Fn() + Send + Sync>,
        format: &AudioFormat,
        maximum_frame_count: FrameCount,
        echo_settings: EchoFilterSettings,
    ) -> apple_av::Result<Self> {
        let engine = AudioEngine::new();
        engine.enable_manual_rendering_offline(format, maximum_frame_count)?;
        Ok(Self::with_engine(engine, notify, echo_settings))
    }

    fn with_engine(engine: AudioEngine, notify: Arc<dyn Fn() + Send + Sync>, echo_settings: EchoFilterSettings) -> Self {
        let node = Arc::new(PlayerNode::new());
        let time_pitch = TimePitch::new();
        // init() { engine.attach(node); engine.attach(timePitch) }
        // An exception here is a crash in Swift.
        engine.attach(&*node).expect("engine.attach(node)");
        engine.attach(&time_pitch).expect("engine.attach(timePitch)");
        let (events_sender, events) = channel();
        PlayerController {
            reader: None,
            duration: 0.0,
            current_time: 0.0,
            is_playing: false,
            load_error: None,
            can_filter_echo: false,
            echo_filter: false,
            echo_settings,
            echo_delay_override: None,
            echo_delay: None,
            rate: 1.0,
            skip_ranges: Vec::new(),
            muted_roles: HashSet::new(),
            silence: ChannelSilence::new(),
            engine,
            node,
            time_pitch,
            sample_rate: 48_000.0,
            start_frame: 0,
            timer_scheduled: false,
            events,
            events_sender,
            notify,
            scheduled_until: Arc::new(AtomicI64::new(0)),
        }
    }

    // MARK: - Properties

    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn current_time(&self) -> f64 {
        self.current_time
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    /// Whether this recording has separate mic and system tracks, so the
    /// echo filter can run.
    pub fn can_filter_echo(&self) -> bool {
        self.can_filter_echo
    }

    pub fn echo_filter(&self) -> bool {
        self.echo_filter
    }

    /// `echoFilter = on` (`didSet { reader?.setEchoFilter(echoFilter) }`).
    pub fn set_echo_filter(&mut self, on: bool) {
        self.echo_filter = on;
        if let Some(reader) = &self.reader {
            reader.set_echo_filter(self.echo_filter);
        }
    }

    /// Strength, second-stage suppression and adaptation speed.
    pub fn echo_settings(&self) -> EchoFilterSettings {
        self.echo_settings
    }

    pub fn set_echo_settings(&mut self, settings: EchoFilterSettings) {
        let old_value = self.echo_settings;
        self.echo_settings = settings;
        if self.echo_settings != old_value {
            if let Some(reader) = &self.reader {
                reader.set_settings(self.echo_settings);
            }
        }
    }

    /// The echo delay set by hand (seconds); `None` = the measured one.
    pub fn echo_delay_override(&self) -> Option<f64> {
        self.echo_delay_override
    }

    pub fn set_echo_delay_override(&mut self, seconds: Option<f64>) {
        let old_value = self.echo_delay_override;
        self.echo_delay_override = seconds;
        if self.echo_delay_override != old_value {
            self.apply_echo_delay();
        }
    }

    /// The delay in use: the override, else the measured one.
    pub fn effective_echo_delay(&self) -> Option<f64> {
        self.echo_delay_override.or(self.echo_delay)
    }

    /// Measured delay of the echo behind the system track, once known.
    pub fn echo_delay(&self) -> Option<f64> {
        self.echo_delay
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// `rate = r` (`didSet { timePitch.rate = rate }`).
    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate;
        self.time_pitch.set_rate(self.rate);
    }

    /// Ranges playback skips (the cut preview). Swift:
    /// `[ClosedRange<Double>]`, set to `cuts.map { $0.start...$0.end }`.
    pub fn skip_ranges(&self) -> &[RangeInclusive<f64>] {
        &self.skip_ranges
    }

    pub fn set_skip_ranges(&mut self, ranges: Vec<RangeInclusive<f64>>) {
        self.skip_ranges = ranges;
    }

    /// Channels left out of what is heard (listening only).
    pub fn muted_roles(&self) -> &HashSet<AudioTrackRole> {
        &self.muted_roles
    }

    pub fn set_muted_roles(&mut self, roles: HashSet<AudioTrackRole>) {
        let changed = self.muted_roles != roles;
        self.muted_roles = roles;
        if changed {
            if let Some(reader) = &self.reader {
                reader.set_muted(self.muted_roles.clone());
            }
        }
    }

    /// Ranges of a channel heard as silence (the marks for Export Copy).
    pub fn silence(&self) -> &ChannelSilence {
        &self.silence
    }

    pub fn set_silence(&mut self, silence: ChannelSilence) {
        let changed = self.silence != silence;
        self.silence = silence;
        if changed {
            if let Some(reader) = &self.reader {
                reader.set_silence(self.silence.clone());
            }
        }
    }

    /// Whether Swift's timer exists: `true` from the end of `load` until
    /// `teardown`. While it is, the owner calls [`tick`](Self::tick) every
    /// [`TICK_INTERVAL`](Self::TICK_INTERVAL).
    pub fn timer_is_scheduled(&self) -> bool {
        self.timer_scheduled
    }

    // MARK: - Lifecycle

    pub fn teardown(&mut self) {
        // timer?.invalidate(); timer = nil
        self.timer_scheduled = false;
        if let Some(reader) = &self.reader {
            reader.cancel();
        }
        self.node.stop();
        self.engine.stop();
    }

    /// `load(tracks:)`. `async` in Swift, but it never suspends: all of
    /// it runs at once on the main actor, as here.
    pub fn load(&mut self, tracks: &[AudioTrack]) {
        match BlockReader::new(tracks) {
            Ok(r) => {
                self.sample_rate = r.format().sample_rate();
                self.duration = r.length() as f64 / r.format().sample_rate();
                self.can_filter_echo = r.has_echo_reference();
                // An exception in `connect` is a crash in Swift.
                self.engine
                    .connect(&*self.node, &self.time_pitch, Some(r.format()))
                    .expect("engine.connect(node, to: timePitch, format:)");
                self.engine
                    .connect(&self.time_pitch, &self.engine.main_mixer_node(), Some(r.format()))
                    .expect("engine.connect(timePitch, to: engine.mainMixerNode, format:)");
                self.engine.prepare();

                let node = Arc::clone(&self.node);
                let handle = r.handle();
                let events = self.events_sender.clone();
                let notify = Arc::clone(&self.notify);
                let scheduled_until = Arc::clone(&self.scheduled_until);
                r.set_on_block(Some(Box::new(move |buffer: PcmBuffer, last: bool, generation: i64| {
                    let frames = i64::from(buffer.frame_length());
                    let (handle, events, notify) = (handle.clone(), events.clone(), Arc::clone(&notify));
                    let scheduled = node.schedule_buffer(buffer, move || {
                        if !(handle.block_consumed(generation) && last) {
                            return;
                        }
                        // Task { @MainActor in self?.reachedEnd() }
                        if events.send(Event::ReachedEnd).is_ok() {
                            notify();
                        }
                    });
                    match scheduled {
                        Ok(()) => {
                            scheduled_until.fetch_add(frames, Ordering::SeqCst);
                        }
                        // An exception here is a crash in Swift.
                        Err(error) => log::error!("player: scheduleBuffer failed: {error}"),
                    }
                })));
                r.set_echo_filter(self.echo_filter);
                r.set_settings(self.echo_settings);
                r.set_muted(self.muted_roles.clone());
                r.set_silence(self.silence.clone());
                let has_echo_reference = r.has_echo_reference();
                self.reader = Some(r);
                self.apply_echo_delay();
                if has_echo_reference {
                    let mic = tracks.iter().find(|t| t.role == AudioTrackRole::Microphone);
                    let sys = tracks.iter().find(|t| t.role == AudioTrackRole::System);
                    if let (Some(mic), Some(sys)) = (mic, sys) {
                        let (mic, sys) = (mic.url.clone(), sys.url.clone());
                        let length = self.duration;
                        let events = self.events_sender.clone();
                        let notify = Arc::clone(&self.notify);
                        // Task.detached(priority: .utility)
                        let spawned = std::thread::Builder::new()
                            .name("untype-studio.player.echo-delay".to_string())
                            .spawn(move || {
                                qos::set_current_thread(qos::UTILITY);
                                let lag = EchoDelayEstimator::estimate_urls(&mic, &sys, length).ok().flatten();
                                let Some(lag) = lag else { return };
                                if events.send(Event::EchoDelay(lag)).is_ok() {
                                    notify();
                                }
                            });
                        if let Err(error) = spawned {
                            log::error!("player: the echo delay measurement could not start: {error}");
                        }
                    }
                }
            }
            Err(error) => {
                self.load_error = Some(error.to_string());
            }
        }
        // timer = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { tick() }
        self.timer_scheduled = true;
    }

    /// The audio cannot be opened (its files did not come from iCloud):
    /// what `load` does when opening them fails.
    pub fn load_failed(&mut self, message: String) {
        self.load_error = Some(message);
        self.timer_scheduled = true;
    }

    fn apply_echo_delay(&mut self) {
        let Some(d) = self.effective_echo_delay() else { return };
        if let Some(reader) = &self.reader {
            reader.set_reference_delay(d - EchoDelayEstimator::REFERENCE_MARGIN);
        }
    }

    // MARK: - Transport

    pub fn toggle_play(&mut self) {
        if self.is_playing { self.pause() } else { self.play() }
    }

    pub fn play(&mut self) {
        if self.reader.is_none() {
            return;
        }
        if self.current_time >= self.duration - 0.05 {
            self.seek(0.0);
        }
        if !self.engine.is_running() {
            if let Err(error) = self.engine.start() {
                self.load_error = Some(format!("Audio output: {}", error.localized_description()));
                return;
            }
        }
        let reader = self.reader.as_ref().expect("checked above");
        if !reader.is_running() {
            self.start_frame = (self.current_time * self.sample_rate) as FramePosition;
            self.scheduled_until.store(self.start_frame, Ordering::SeqCst);
            reader.start(self.start_frame);
        }
        self.node_play();
        self.is_playing = true;
    }

    pub fn pause(&mut self) {
        self.node.pause();
        self.is_playing = false;
    }

    /// `seek(to:)`.
    pub fn seek(&mut self, seconds: f64) {
        let t = swift_min(swift_max(0.0, seconds), swift_max(0.0, self.duration));
        self.current_time = t;
        let Some(reader) = &self.reader else { return };
        let was_playing = self.is_playing;
        reader.cancel();
        self.node.stop();
        self.start_frame = (t * self.sample_rate) as FramePosition;
        if was_playing {
            self.scheduled_until.store(self.start_frame, Ordering::SeqCst);
            reader.start(self.start_frame);
            self.node_play();
        }
    }

    /// `skip(by:)`.
    pub fn skip(&mut self, seconds: f64) {
        self.seek(self.current_time + seconds);
    }

    /// `node.play()`. AVFoundation raises an exception when the engine is
    /// not running (for example after the output device changed while
    /// playing); the Swift app crashes there, and so does this.
    fn node_play(&self) {
        if let Err(error) = self.node.play() {
            panic!("AVAudioPlayerNode.play(): {error}");
        }
    }

    fn reached_end(&mut self) {
        self.is_playing = false;
        self.node.stop();
        if let Some(reader) = &self.reader {
            reader.cancel();
        }
        self.current_time = self.duration;
    }

    /// Apply what other threads have queued for the main thread, in the
    /// order it was queued (see the module text). Returns whether
    /// anything was applied.
    pub fn pump(&mut self) -> bool {
        let mut applied = false;
        while let Ok(event) = self.events.try_recv() {
            applied = true;
            match event {
                Event::ReachedEnd => self.reached_end(),
                Event::EchoDelay(lag) => {
                    self.echo_delay = Some(lag);
                    if self.echo_delay_override.is_none() {
                        self.apply_echo_delay();
                    }
                }
            }
        }
        applied
    }

    /// One firing of Swift's 20 Hz timer. Returns whether `current_time`
    /// was set (also by a jump over a skipped range).
    pub fn tick(&mut self) -> bool {
        if !self.is_playing {
            return false;
        }
        let Some(node_time) = self.node.last_render_time() else { return false };
        let Some(player_time) = self.node.player_time(&node_time) else { return false };
        let t = (self.start_frame + player_time.sample_time()) as f64 / self.sample_rate;
        if !t.is_finite() {
            return false;
        }
        let skipped = self.skip_ranges.iter().find(|r| r.contains(&t) && t < *r.end() - 0.05).map(|r| *r.end());
        if let Some(upper_bound) = skipped {
            self.seek(upper_bound);
            return true;
        }
        self.current_time = swift_min(t, self.duration);
        true
    }

    // MARK: - For tests (not in Swift)

    /// `engine.renderOffline(frames, to: buffer)` on a controller made
    /// with [`new_offline`](Self::new_offline).
    #[doc(hidden)]
    pub fn render_offline(&self, frames: FrameCount, buffer: &mut PcmBuffer) -> apple_av::Result<ManualRenderingStatus> {
        self.engine.render_offline(frames, buffer)
    }

    /// The file frame up to which the blocks of the current schedule
    /// reach (what has been handed to the player node).
    #[doc(hidden)]
    pub fn scheduled_until_frame(&self) -> FramePosition {
        self.scheduled_until.load(Ordering::SeqCst)
    }

    /// The reader, once `load` has made one.
    #[doc(hidden)]
    pub fn reader(&self) -> Option<&BlockReader> {
        self.reader.as_ref()
    }
}

/// Called on the reader thread with each block; `last` marks the end of
/// the audio, `generation` the schedule the block belongs to.
pub type OnBlock = Box<dyn FnMut(PcmBuffer, bool, i64) + Send>;

/// A block of work for the reader's queue.
enum Command {
    // queue.async
    SetReferenceDelay(f64),
    SetSettings(EchoFilterSettings),
    SetEchoFilter(bool),
    SetMuted(HashSet<AudioTrackRole>),
    SetSilence(ChannelSilence),
    SetOnBlock(Option<OnBlock>),
    Consumed(i64),
    // queue.sync
    IsRunning(Sender<bool>),
    Start(FramePosition, Sender<()>),
    Cancel(Sender<()>),
    IsCurrent(i64, Sender<bool>),
    /// The reader is going away: end the thread, close the files.
    Shutdown,
}

/// A way to reach a [`BlockReader`]'s queue that does not keep its files
/// open: what the completion handlers of scheduled blocks hold. Once the
/// reader is gone, `block_consumed` answers `false`.
#[derive(Clone)]
pub struct BlockReaderHandle {
    queue: Sender<Command>,
}

impl BlockReaderHandle {
    /// `queue.async { … }`.
    fn dispatch(&self, command: Command) {
        // The queue is gone only when the reader is: nothing to do then.
        let _ = self.queue.send(command);
    }

    /// `queue.sync { … }`; `None` when the reader is gone.
    fn sync<T>(&self, command: impl FnOnce(Sender<T>) -> Command) -> Option<T> {
        let (reply, answer) = channel();
        self.queue.send(command(reply)).ok()?;
        answer.recv().ok()
    }

    /// A scheduled block finished playing or was dropped (called from
    /// the audio thread). Returns whether it belonged to the current
    /// schedule; a block from before a seek is ignored.
    pub fn block_consumed(&self, generation: i64) -> bool {
        let current = self.sync(|reply| Command::IsCurrent(generation, reply)).unwrap_or(false);
        if !current {
            return false;
        }
        self.dispatch(Command::Consumed(generation));
        true
    }
}

/// Reads, filters and mixes blocks on its own queue and hands them to
/// the player, keeping `TARGET_QUEUED` blocks scheduled ahead.
pub struct BlockReader {
    format: AudioFormat,
    length: FramePosition,
    has_echo_reference: bool,
    handle: BlockReaderHandle,
    thread: Option<JoinHandle<()>>,
}

impl BlockReader {
    pub const BLOCK_FRAMES: FrameCount = 8_192;
    pub const TARGET_QUEUED: i64 = 4;

    /// `BlockReader(tracks:)`. The error's `Display` is Swift's
    /// `error.localizedDescription`.
    pub fn new(tracks: &[AudioTrack]) -> Result<Self, AnyError> {
        let mut opened: Vec<(AudioFile, AudioTrackRole)> = Vec::with_capacity(tracks.len());
        for track in tracks {
            opened.push((AudioFile::for_reading(&track.url)?, track.role));
        }
        let Some(first) = opened.first() else {
            return Err(Box::new(FoundationError::cocoa(FILE_READ_NO_SUCH_FILE, None)));
        };
        let rate = first.0.processing_format().sample_rate();
        let channels = opened.iter().map(|(file, _)| file.processing_format().channel_count()).max().unwrap_or(1);
        let same_rate = opened.iter().all(|(file, _)| file.processing_format().sample_rate() == rate);
        let format = if same_rate { AudioFormat::standard(rate, channels.clamp(1, 2)) } else { None };
        let Some(format) = format else {
            return Err(Box::new(FoundationError::cocoa(FILE_READ_CORRUPT_FILE, None)));
        };
        let length = opened.iter().map(|(file, _)| file.length()).max().unwrap_or(0);
        let has = |role: AudioTrackRole| opened.iter().any(|(_, r)| *r == role);
        let has_echo_reference = has(AudioTrackRole::Microphone) && has(AudioTrackRole::System);
        let echo = has(AudioTrackRole::Microphone) && has(AudioTrackRole::System);

        let processor = if echo { Some(EchoProcessor::new(rate, EchoFilterSettings::STANDARD)) } else { None };
        let reference_file = if echo {
            match tracks.iter().find(|t| t.role == AudioTrackRole::System) {
                Some(track) => Some(AudioFile::for_reading(&track.url)?),
                None => None,
            }
        } else {
            None
        };

        let core = ReaderCore {
            format: format.clone(),
            length,
            files: opened,
            echo: processor,
            reference_file,
            reference_delay: 0,
            running: false,
            generation: 0,
            position: 0,
            queued: 0,
            echo_filter: false,
            muted: HashSet::new(),
            silence: ChannelSilence::new(),
            on_block: None,
        };
        let (queue, commands) = channel();
        // DispatchQueue(label: "untype-studio.player.reader", qos: .userInitiated)
        let thread = std::thread::Builder::new()
            .name("untype-studio.player.reader".to_string())
            .spawn(move || {
                qos::set_current_thread(qos::USER_INITIATED);
                core.run(commands);
            })
            .map_err(|error| -> AnyError { Box::new(error) })?;
        Ok(BlockReader { format, length, has_echo_reference, handle: BlockReaderHandle { queue }, thread: Some(thread) })
    }

    pub fn format(&self) -> &AudioFormat {
        &self.format
    }

    pub fn length(&self) -> FramePosition {
        self.length
    }

    pub fn has_echo_reference(&self) -> bool {
        self.has_echo_reference
    }

    pub fn is_running(&self) -> bool {
        self.handle.sync(Command::IsRunning).unwrap_or(false)
    }

    /// `onBlock = …`. Swift assigns the property directly, before the
    /// first `start`; here the assignment takes its place in the queue.
    pub fn set_on_block(&self, on_block: Option<OnBlock>) {
        self.handle.dispatch(Command::SetOnBlock(on_block));
    }

    /// What the completion handlers of scheduled blocks keep.
    pub fn handle(&self) -> BlockReaderHandle {
        self.handle.clone()
    }

    /// Delay the echo reference by `seconds` (the measured echo delay
    /// minus a margin). Clears what the filter learnt, which no longer
    /// lines up.
    pub fn set_reference_delay(&self, seconds: f64) {
        self.handle.dispatch(Command::SetReferenceDelay(seconds));
    }

    pub fn set_settings(&self, settings: EchoFilterSettings) {
        self.handle.dispatch(Command::SetSettings(settings));
    }

    pub fn set_echo_filter(&self, on: bool) {
        self.handle.dispatch(Command::SetEchoFilter(on));
    }

    pub fn set_muted(&self, roles: HashSet<AudioTrackRole>) {
        self.handle.dispatch(Command::SetMuted(roles));
    }

    pub fn set_silence(&self, s: ChannelSilence) {
        self.handle.dispatch(Command::SetSilence(s));
    }

    /// `start(at:)`.
    pub fn start(&self, frame: FramePosition) {
        self.handle.sync(|reply| Command::Start(frame, reply));
    }

    pub fn cancel(&self) {
        self.handle.sync(Command::Cancel);
    }

    /// A scheduled block finished playing or was dropped (called from
    /// the audio thread). Returns whether it belonged to the current
    /// schedule; a block from before a seek is ignored.
    pub fn block_consumed(&self, generation: i64) -> bool {
        self.handle.block_consumed(generation)
    }
}

impl Drop for BlockReader {
    /// Ends the queue's thread and waits for it, so the files are closed
    /// when the reader is gone. (In Swift the reader is released with the
    /// controller — see the report on the reference cycle through
    /// `onBlock`, `PlayerController.swift:106-110`.)
    fn drop(&mut self) {
        self.handle.dispatch(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::error!("player: the reader thread panicked");
            }
        }
    }
}

/// The reader's state, owned by its queue's thread.
struct ReaderCore {
    format: AudioFormat,
    length: FramePosition,
    files: Vec<(AudioFile, AudioTrackRole)>,
    echo: Option<EchoProcessor>,
    /// A second reader of the system track for the echo reference, read
    /// `reference_delay` frames behind the playback position.
    reference_file: Option<AudioFile>,
    reference_delay: FramePosition,
    running: bool,
    generation: i64,
    position: FramePosition,
    queued: i64,
    echo_filter: bool,
    muted: HashSet<AudioTrackRole>,
    silence: ChannelSilence,
    on_block: Option<OnBlock>,
}

impl ReaderCore {
    /// The serial queue: one command at a time, in the order sent.
    fn run(mut self, commands: Receiver<Command>) {
        while let Ok(command) = commands.recv() {
            let go_on = apple_av::autoreleasepool(|| self.perform(command));
            if !go_on {
                break;
            }
        }
    }

    /// Returns `false` for `Shutdown`.
    fn perform(&mut self, command: Command) -> bool {
        match command {
            Command::SetReferenceDelay(seconds) => {
                self.reference_delay = (swift_max(0.0, seconds) * self.format.sample_rate()) as FramePosition;
                if let Some(echo) = self.echo.as_mut() {
                    echo.reset_echo_path();
                }
            }
            Command::SetSettings(settings) => {
                if let Some(echo) = self.echo.as_mut() {
                    echo.update(settings);
                }
            }
            Command::SetEchoFilter(on) => self.echo_filter = on,
            Command::SetMuted(roles) => self.muted = roles,
            Command::SetSilence(s) => self.silence = s,
            Command::SetOnBlock(on_block) => self.on_block = on_block,
            Command::Consumed(generation) => {
                if generation == self.generation && self.running {
                    self.queued = (self.queued - 1).max(0);
                    self.produce();
                }
            }
            Command::IsRunning(reply) => {
                let _ = reply.send(self.running);
            }
            Command::Start(frame, reply) => {
                self.generation += 1;
                self.running = true;
                self.position = frame.min(self.length).max(0);
                self.queued = 0;
                if let Some(echo) = self.echo.as_mut() {
                    echo.reset_timeline();
                }
                for _ in 0..BlockReader::TARGET_QUEUED {
                    self.produce();
                }
                let _ = reply.send(());
            }
            Command::Cancel(reply) => {
                self.generation += 1;
                self.running = false;
                self.queued = 0;
                let _ = reply.send(());
            }
            Command::IsCurrent(generation, reply) => {
                let _ = reply.send(self.generation == generation && self.running);
            }
            Command::Shutdown => return false,
        }
        true
    }

    /// Read, filter and mix the next block. On the reader queue.
    fn produce(&mut self) {
        if !(self.running && self.queued < BlockReader::TARGET_QUEUED && self.position < self.length) {
            return;
        }
        let n = i64::from(BlockReader::BLOCK_FRAMES).min(self.length - self.position) as FrameCount;
        let Some(mut out) = PcmBuffer::new(&self.format, n) else { return };
        out.set_frame_length(n);
        let out_ch = self.format.channel_count() as usize;
        for c in 0..out_ch {
            out.float_channel_mut(c).expect("floatChannelData of a standard-format buffer").fill(0.0);
        }

        let mut mic: Option<Vec<f32>> = None;
        let mut system: Option<Vec<f32>> = None;
        let mut mic_stereo: Vec<Vec<f32>> = Vec::new();
        let rate = self.format.sample_rate();
        let position = self.position;
        for (file, role) in self.files.iter_mut() {
            let chans = Self::read(file, n, position);
            match role {
                AudioTrackRole::Microphone => {
                    mic = Some(Self::mono(&chans, n));
                    mic_stereo = chans;
                    SilenceGain::apply_channels(
                        self.silence.ranges(AudioTrackRole::Microphone),
                        &mut mic_stereo,
                        position,
                        rate,
                    );
                }
                AudioTrackRole::System => {
                    // The unsilenced track stays the echo reference.
                    system = Some(Self::mono(&chans, n));
                    let mut heard = chans;
                    SilenceGain::apply_channels(self.silence.ranges(AudioTrackRole::System), &mut heard, position, rate);
                    if !self.muted.contains(&AudioTrackRole::System) {
                        Self::add(&heard, &mut out, out_ch, n);
                    }
                }
                AudioTrackRole::Mixed => Self::add(&chans, &mut out, out_ch, n),
            }
        }
        if let Some(mic) = mic {
            // The reference is the system track `reference_delay` frames
            // earlier, so the echo falls inside the filter's window.
            let reference = match self.reference_file.as_mut() {
                Some(file) => Some(Self::mono(&Self::read(file, n, position - self.reference_delay), n)),
                None => system,
            };
            match (self.echo.as_mut(), reference) {
                (Some(echo), Some(reference)) => {
                    // While the filter is off it keeps learning, so switching
                    // it on is instant.
                    let mut cleaned = vec![echo.process(&mic, &reference, self.echo_filter)];
                    SilenceGain::apply_channels(
                        self.silence.ranges(AudioTrackRole::Microphone),
                        &mut cleaned,
                        position,
                        rate,
                    );
                    if !self.muted.contains(&AudioTrackRole::Microphone) {
                        Self::add(if self.echo_filter { &cleaned } else { &mic_stereo }, &mut out, out_ch, n);
                    }
                }
                _ => {
                    if !self.muted.contains(&AudioTrackRole::Microphone) {
                        Self::add(&mic_stereo, &mut out, out_ch, n);
                    }
                }
            }
        }
        self.position += i64::from(n);
        self.queued += 1;
        let (last, generation) = (self.position >= self.length, self.generation);
        if let Some(on_block) = self.on_block.as_mut() {
            on_block(out, last, generation);
        }
    }

    /// `n` frames of `file` from `from` (Swift: `at ?? position`).
    /// Frames before 0 or past the end read as silence.
    fn read(file: &mut AudioFile, n: FrameCount, from: FramePosition) -> Vec<Vec<f32>> {
        let format = file.processing_format();
        let chans = format.channel_count() as usize;
        let lead = i64::from(n).min(from.saturating_neg()).max(0) as usize; // frames before 0
        let read_from = from.max(0);
        let want = (n as usize - lead) as FrameCount;
        let silence = || vec![vec![0f32; n as usize]; chans];
        if !(want > 0 && read_from < file.length()) {
            return silence();
        }
        let Some(mut buf) = PcmBuffer::new(&format, want) else { return silence() };
        file.set_frame_position(read_from);
        // try? file.read(into: buf, frameCount: want)
        let _ = file.read_frames(&mut buf, want);
        (0..chans)
            .map(|c| {
                let mut a = vec![0f32; lead];
                a.extend_from_slice(buf.float_channel(c).expect("floatChannelData of a processing-format buffer"));
                if a.len() < n as usize {
                    a.resize(n as usize, 0.0);
                }
                a
            })
            .collect()
    }

    fn mono(chans: &[Vec<f32>], n: FrameCount) -> Vec<f32> {
        let n = n as usize;
        if chans.len() <= 1 {
            return chans.first().cloned().unwrap_or_else(|| vec![0f32; n]);
        }
        let mut m = vec![0f32; n];
        for c in chans {
            for i in 0..n {
                m[i] += c[i];
            }
        }
        let k = 1.0 / chans.len() as f32;
        for v in m.iter_mut() {
            *v *= k;
        }
        m
    }

    /// Add `chans` into `out`; a mono source goes to every output channel.
    fn add(chans: &[Vec<f32>], out: &mut PcmBuffer, out_ch: usize, n: FrameCount) {
        for c in 0..out_ch {
            if chans.is_empty() {
                continue;
            }
            let src = &chans[c.min(chans.len() - 1)];
            let dst = out.float_channel_mut(c).expect("floatChannelData of a standard-format buffer");
            for i in 0..n as usize {
                dst[i] += src[i];
            }
        }
    }
}

// The controller can be made on one thread and owned by another (it is
// `Send`), but it is not `Sync`: one thread owns it, as the main actor
// does in Swift. A handle is what other threads hold.
const _: () = {
    const fn assert_send<T: Send>() {}
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send::<PlayerController>();
    assert_send_sync::<BlockReader>();
    assert_send_sync::<BlockReaderHandle>();
};
