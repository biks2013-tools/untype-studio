//! `AVAudioEngine`, `AVAudioPlayerNode`, `AVAudioUnitTimePitch`,
//! `AVAudioTime` — what `PlayerController.swift` uses — plus the manual
//! (offline) rendering mode, which the tests use to run an engine with
//! no audio device.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2_avf_audio::{
    AVAudioEngine, AVAudioEngineManualRenderingMode, AVAudioEngineManualRenderingStatus,
    AVAudioMixerNode, AVAudioMixing, AVAudioNode, AVAudioPlayerNode, AVAudioTime,
    AVAudioUnitTimePitch,
};
use objc2_foundation::NSError;

use crate::error::{catch_exception, guarded, infallible, Error, Result};
use crate::format::AudioFormat;
use crate::pcm_buffer::PcmBuffer;
use crate::{FrameCount, FramePosition};

mod sealed {
    pub trait Sealed {}
}

/// An `AVAudioNode`: something an engine can attach and connect.
pub trait AudioNode: sealed::Sealed {
    #[doc(hidden)]
    fn av_node(&self) -> &AVAudioNode;

    /// `node.lastRenderTime`: `None` when the engine is not running or
    /// the node is not connected.
    fn last_render_time(&self) -> Option<AudioTime> {
        // SAFETY: property read on a valid object.
        infallible("AVAudioNode.lastRenderTime", || unsafe { self.av_node().lastRenderTime() })
            .map(|obj| AudioTime { obj })
    }

    /// `node.outputFormat(forBus: bus)`.
    fn output_format(&self, bus: usize) -> AudioFormat {
        infallible("AVAudioNode.outputFormat(forBus:)", || {
            // SAFETY: plain method call on a valid object.
            AudioFormat::from_retained(unsafe { self.av_node().outputFormatForBus(bus) })
        })
    }
}

/// An `AVAudioTime`. Immutable.
pub struct AudioTime {
    obj: Retained<AVAudioTime>,
}

// SAFETY: AVAudioTime is an immutable value object; reference counting
// is atomic.
unsafe impl Send for AudioTime {}
// SAFETY: as above; every method only reads.
unsafe impl Sync for AudioTime {}

impl AudioTime {
    /// `time.sampleTime`.
    pub fn sample_time(&self) -> FramePosition {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.sampleTime() }
    }

    /// `time.sampleRate`.
    pub fn sample_rate(&self) -> f64 {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.sampleRate() }
    }

    /// `time.isSampleTimeValid`.
    pub fn is_sample_time_valid(&self) -> bool {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.isSampleTimeValid() }
    }

    /// `time.hostTime`.
    pub fn host_time(&self) -> u64 {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.hostTime() }
    }

    /// `time.isHostTimeValid`.
    pub fn is_host_time_valid(&self) -> bool {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.isHostTimeValid() }
    }
}

impl std::fmt::Debug for AudioTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioTime")
            .field("sample_time", &self.sample_time())
            .field("sample_rate", &self.sample_rate())
            .field("is_sample_time_valid", &self.is_sample_time_valid())
            .finish()
    }
}

/// `AVAudioEngineManualRenderingStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualRenderingStatus {
    /// `.success`
    Success,
    /// `.insufficientDataFromInputNode`
    InsufficientDataFromInputNode,
    /// `.cannotDoInCurrentContext`
    CannotDoInCurrentContext,
    /// `.error`
    Error,
}

/// An `AVAudioEngine`.
pub struct AudioEngine {
    obj: Retained<AVAudioEngine>,
}

// SAFETY: AVAudioEngine has no thread affinity (it is not a main-thread
// class) and can be created on one thread and used on another. It is
// not documented as safe for concurrent calls, so the type is not
// `Sync`: share it behind a `Mutex`, or keep it on one thread as the
// Swift app does (the main actor).
unsafe impl Send for AudioEngine {}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine {
    /// `AVAudioEngine()`.
    pub fn new() -> Self {
        // SAFETY: plain `new`.
        AudioEngine { obj: infallible("AVAudioEngine()", || unsafe { AVAudioEngine::new() }) }
    }

    /// `engine.attach(node)`.
    pub fn attach(&self, node: &impl AudioNode) -> Result<()> {
        // SAFETY: valid engine and node objects.
        guarded(|| {
            unsafe { self.obj.attachNode(node.av_node()) };
            Ok(())
        })
    }

    /// `engine.connect(source, to: destination, format: format)`.
    /// AVFoundation raises an exception when a node is not attached or
    /// the format cannot be used: that comes back as
    /// [`Error::Exception`] (the Swift app would crash).
    pub fn connect(
        &self,
        source: &impl AudioNode,
        destination: &impl AudioNode,
        format: Option<&AudioFormat>,
    ) -> Result<()> {
        // SAFETY: valid engine, node and format objects.
        guarded(|| {
            unsafe {
                self.obj.connect_to_format(
                    source.av_node(),
                    destination.av_node(),
                    format.map(|f| &*f.obj),
                )
            };
            Ok(())
        })
    }

    /// `engine.mainMixerNode`. The first access creates the mixer and
    /// connects it to the output node.
    pub fn main_mixer_node(&self) -> MixerNode {
        // SAFETY: property read on a valid object.
        MixerNode { obj: infallible("AVAudioEngine.mainMixerNode", || unsafe { self.obj.mainMixerNode() }) }
    }

    /// `engine.prepare()`.
    pub fn prepare(&self) {
        // SAFETY: plain method call on a valid object.
        infallible("AVAudioEngine.prepare", || unsafe { self.obj.prepare() })
    }

    /// `try engine.start()`.
    pub fn start(&self) -> Result<()> {
        // SAFETY: plain method call on a valid object.
        guarded(|| unsafe { self.obj.startAndReturnError() })
    }

    /// `engine.pause()`.
    pub fn pause(&self) {
        // SAFETY: plain method call on a valid object.
        infallible("AVAudioEngine.pause", || unsafe { self.obj.pause() })
    }

    /// `engine.stop()`.
    pub fn stop(&self) {
        // SAFETY: plain method call on a valid object.
        infallible("AVAudioEngine.stop", || unsafe { self.obj.stop() })
    }

    /// `engine.reset()`.
    pub fn reset(&self) {
        // SAFETY: plain method call on a valid object.
        infallible("AVAudioEngine.reset", || unsafe { self.obj.reset() })
    }

    /// `engine.isRunning`.
    pub fn is_running(&self) -> bool {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.isRunning() }
    }

    /// `try engine.enableManualRenderingMode(.offline, format: format,
    /// maximumFrameCount: max)`: the engine renders when asked
    /// ([`render_offline`]) instead of to a device. The engine must be
    /// stopped.
    ///
    /// [`render_offline`]: AudioEngine::render_offline
    pub fn enable_manual_rendering_offline(
        &self,
        format: &AudioFormat,
        maximum_frame_count: FrameCount,
    ) -> Result<()> {
        // SAFETY: valid engine and format objects.
        guarded(|| unsafe {
            self.obj.enableManualRenderingMode_format_maximumFrameCount_error(
                AVAudioEngineManualRenderingMode::Offline,
                &format.obj,
                maximum_frame_count,
            )
        })
    }

    /// `engine.isInManualRenderingMode`.
    pub fn is_in_manual_rendering_mode(&self) -> bool {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.isInManualRenderingMode() }
    }

    /// `engine.manualRenderingSampleTime`: frames rendered so far.
    pub fn manual_rendering_sample_time(&self) -> FramePosition {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.manualRenderingSampleTime() }
    }

    /// `try engine.renderOffline(frames, to: buffer)`. The buffer must
    /// be of the manual rendering format with capacity for `frames`.
    pub fn render_offline(
        &self,
        frames: FrameCount,
        buffer: &mut PcmBuffer,
    ) -> Result<ManualRenderingStatus> {
        objc2::rc::autoreleasepool(|_| {
            let mut error: Option<Retained<NSError>> = None;
            let status = catch_exception(|| {
                // SAFETY: `-[AVAudioEngine renderOffline:toBuffer:error:]`
                // takes (AVAudioFrameCount, AVAudioPCMBuffer *, NSError **)
                // and returns AVAudioEngineManualRenderingStatus (the
                // generated bindings leave this method out); the objects
                // and the error out-pointer are valid for the call.
                let status: AVAudioEngineManualRenderingStatus = unsafe {
                    msg_send![
                        &*self.obj,
                        renderOffline: frames,
                        toBuffer: &*buffer.obj,
                        error: &mut error
                    ]
                };
                status
            })?;
            if status == AVAudioEngineManualRenderingStatus::Error {
                if let Some(e) = error {
                    return Err(Error::from(e));
                }
                return Ok(ManualRenderingStatus::Error);
            }
            Ok(match status {
                AVAudioEngineManualRenderingStatus::Success => ManualRenderingStatus::Success,
                AVAudioEngineManualRenderingStatus::InsufficientDataFromInputNode => {
                    ManualRenderingStatus::InsufficientDataFromInputNode
                }
                AVAudioEngineManualRenderingStatus::CannotDoInCurrentContext => {
                    ManualRenderingStatus::CannotDoInCurrentContext
                }
                _ => ManualRenderingStatus::Error,
            })
        })
    }
}

/// The engine's `AVAudioMixerNode` (`engine.mainMixerNode`).
pub struct MixerNode {
    obj: Retained<AVAudioMixerNode>,
}

// SAFETY: as for `AudioEngine`: no thread affinity, not `Sync`.
unsafe impl Send for MixerNode {}

impl sealed::Sealed for MixerNode {}
impl AudioNode for MixerNode {
    fn av_node(&self) -> &AVAudioNode {
        &self.obj
    }
}

impl MixerNode {
    /// `mixer.outputVolume`.
    pub fn output_volume(&self) -> f32 {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.outputVolume() }
    }

    /// `mixer.outputVolume = volume` (0…1).
    pub fn set_output_volume(&self, volume: f32) {
        // SAFETY: property write on a valid object.
        infallible("AVAudioMixerNode.outputVolume", || unsafe { self.obj.setOutputVolume(volume) })
    }
}

/// An `AVAudioPlayerNode`.
pub struct PlayerNode {
    obj: Retained<AVAudioPlayerNode>,
}

// SAFETY: AVAudioPlayerNode has no thread affinity and its scheduling
// and transport methods may be called from any thread: the Swift app
// schedules buffers from the reader's dispatch queue while the main
// thread calls play / pause / stop and reads `lastRenderTime`, and the
// node synchronises that internally.
unsafe impl Send for PlayerNode {}
// SAFETY: as above: concurrent calls from several threads are how the
// Swift app uses the node.
unsafe impl Sync for PlayerNode {}

impl sealed::Sealed for PlayerNode {}
impl AudioNode for PlayerNode {
    fn av_node(&self) -> &AVAudioNode {
        &self.obj
    }
}

impl Default for PlayerNode {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayerNode {
    /// `AVAudioPlayerNode()`.
    pub fn new() -> Self {
        // SAFETY: plain `new`.
        PlayerNode { obj: infallible("AVAudioPlayerNode()", || unsafe { AVAudioPlayerNode::new() }) }
    }

    /// `node.scheduleBuffer(buffer) { … }`
    /// (`scheduleBuffer(_:completionHandler:)`): play `buffer` after
    /// what is already scheduled. The node keeps the buffer, so it is
    /// consumed here.
    ///
    /// `completion` is called once, on a thread of AVFoundation's (not
    /// the caller's, not the main thread), when the player has consumed
    /// the buffer **or** when the buffer is dropped by `stop()` — the
    /// Swift code tells the two apart with its generation counter.
    ///
    /// AVFoundation raises an exception when the buffer's channel count
    /// differs from the node's output format: that comes back as
    /// [`Error::Exception`] (the Swift app would crash).
    pub fn schedule_buffer<F>(&self, buffer: PcmBuffer, completion: F) -> Result<()>
    where
        F: FnOnce() + Send + 'static,
    {
        let once = Mutex::new(Some(completion));
        let block = RcBlock::new(move || {
            let taken = once.lock().unwrap_or_else(|p| p.into_inner()).take();
            if let Some(f) = taken {
                // A panic must not unwind into AVFoundation's thread.
                if catch_unwind(AssertUnwindSafe(f)).is_err() {
                    eprintln!("apple-av: a scheduleBuffer completion handler panicked");
                }
            }
        });
        // SAFETY: valid node and buffer; the node copies the block and
        // retains the buffer for as long as it needs them. The buffer
        // wrapper is consumed, so Rust keeps no access to memory the
        // audio thread reads.
        guarded(|| {
            unsafe {
                self.obj.scheduleBuffer_completionHandler(&buffer.obj, RcBlock::as_ptr(&block))
            };
            Ok(())
        })
    }

    /// `node.scheduleBuffer(buffer)` with no completion handler.
    pub fn schedule_buffer_without_completion(&self, buffer: PcmBuffer) -> Result<()> {
        // SAFETY: as in `schedule_buffer`; a nil handler is allowed.
        guarded(|| {
            unsafe { self.obj.scheduleBuffer_completionHandler(&buffer.obj, std::ptr::null_mut()) };
            Ok(())
        })
    }

    /// `node.play()`. AVFoundation raises an exception when the engine
    /// is not running or the node is not connected: that comes back as
    /// [`Error::Exception`] (the Swift app would crash; it starts the
    /// engine first).
    pub fn play(&self) -> Result<()> {
        // SAFETY: plain method call on a valid object.
        guarded(|| {
            unsafe { self.obj.play() };
            Ok(())
        })
    }

    /// `node.pause()`.
    pub fn pause(&self) {
        // SAFETY: plain method call on a valid object.
        infallible("AVAudioPlayerNode.pause", || unsafe { self.obj.pause() })
    }

    /// `node.stop()`: drops everything scheduled (their completion
    /// handlers are called) and resets the player's timeline to 0.
    pub fn stop(&self) {
        // SAFETY: plain method call on a valid object.
        infallible("AVAudioPlayerNode.stop", || unsafe { self.obj.stop() })
    }

    /// `node.isPlaying`.
    pub fn is_playing(&self) -> bool {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.isPlaying() }
    }

    /// `node.playerTime(forNodeTime: nodeTime)`: `None` when the player
    /// is not playing. `sample_time()` of the result counts the frames
    /// played since the last `play()` after a `stop()`, at the node's
    /// output sample rate.
    pub fn player_time(&self, for_node_time: &AudioTime) -> Option<AudioTime> {
        infallible("AVAudioPlayerNode.playerTime(forNodeTime:)", || {
            // SAFETY: valid node and time objects.
            unsafe { self.obj.playerTimeForNodeTime(&for_node_time.obj) }
        })
        .map(|obj| AudioTime { obj })
    }

    /// `node.volume` (`AVAudioMixing`).
    pub fn volume(&self) -> f32 {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.volume() }
    }

    /// `node.volume = volume` (0…1, `AVAudioMixing`).
    pub fn set_volume(&self, volume: f32) {
        // SAFETY: property write on a valid object.
        infallible("AVAudioPlayerNode.volume", || unsafe { self.obj.setVolume(volume) })
    }
}

/// An `AVAudioUnitTimePitch`.
pub struct TimePitch {
    obj: Retained<AVAudioUnitTimePitch>,
}

// SAFETY: as for `AudioEngine`: no thread affinity, not `Sync`. The
// parameters set here are audio-unit parameters, which may be changed
// while the engine renders.
unsafe impl Send for TimePitch {}

impl sealed::Sealed for TimePitch {}
impl AudioNode for TimePitch {
    fn av_node(&self) -> &AVAudioNode {
        &self.obj
    }
}

impl Default for TimePitch {
    fn default() -> Self {
        Self::new()
    }
}

impl TimePitch {
    /// `AVAudioUnitTimePitch()`.
    pub fn new() -> Self {
        // SAFETY: plain `new`.
        TimePitch { obj: infallible("AVAudioUnitTimePitch()", || unsafe { AVAudioUnitTimePitch::new() }) }
    }

    /// `timePitch.rate`.
    pub fn rate(&self) -> f32 {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.rate() }
    }

    /// `timePitch.rate = rate` (1/32…32; 1 = normal speed).
    pub fn set_rate(&self, rate: f32) {
        // SAFETY: property write on a valid object.
        infallible("AVAudioUnitTimePitch.rate", || unsafe { self.obj.setRate(rate) })
    }

    /// `timePitch.pitch` (cents).
    pub fn pitch(&self) -> f32 {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.pitch() }
    }

    /// `timePitch.pitch = pitch` (cents, −2400…2400).
    pub fn set_pitch(&self, pitch: f32) {
        // SAFETY: property write on a valid object.
        infallible("AVAudioUnitTimePitch.pitch", || unsafe { self.obj.setPitch(pitch) })
    }
}
