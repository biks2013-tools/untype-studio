//! Safe, small wrappers over exactly the AVFoundation / Accelerate /
//! Foundation calls the Swift app (`../untype-studio-s`) makes.
//!
//! Porting rule 3 of the project design: where Swift calls `AVAudioFile`,
//! `AVAudioConverter`, `AVAudioEngine` or `vDSP_*`, Rust calls the same
//! class or function, so files come out sample for sample the same. This
//! crate is that boundary: every `unsafe` block of the audio path lives
//! here, and the modules above it are ported line by line against the
//! safe API.
//!
//! | Module | Swift API |
//! |---|---|
//! | [`format`] | `AVAudioFormat`, `AVAudioCommonFormat`, the settings dictionary |
//! | [`pcm_buffer`] | `AVAudioPCMBuffer` |
//! | [`audio_file`] | `AVAudioFile` |
//! | [`converter`] | `AVAudioConverter` |
//! | [`engine`] | `AVAudioEngine`, `AVAudioPlayerNode`, `AVAudioUnitTimePitch`, `AVAudioTime` |
//! | [`vdsp`] | `vDSP_*` (Accelerate) |
//! | [`files`] | `FileManager`, `URL` resource values |
//! | [`error`] | `NSError`, Objective-C exceptions |
//!
//! Objective-C exceptions. AVFoundation raises `NSException` on misuse
//! (a buffer of the wrong format, a player started on a stopped engine).
//! Swift cannot catch these: the app would crash. Here every call that
//! can raise runs inside `objc2::exception::catch`; calls that return
//! `Result` give [`Error::Exception`], the few that are infallible in
//! Swift (property setters) panic with the exception's text.
//!
//! Autorelease pools. Every wrapper call that can create autoreleased
//! objects runs in its own pool, so loops that read thousands of buffers
//! on a thread without a run loop do not accumulate memory, and an
//! `AudioFile` is closed (its AAC file finalised) at the moment it is
//! dropped, as with Swift's ARC.

#![cfg(target_os = "macos")]

pub mod audio_file;
pub mod converter;
pub mod engine;
pub mod error;
pub mod files;
pub mod format;
pub mod pcm_buffer;
pub mod vdsp;

pub use audio_file::AudioFile;
pub use converter::{AudioConverter, ConvertOutcome, ConverterInputStatus, ConverterOutputStatus};
pub use engine::{
    AudioEngine, AudioNode, AudioTime, ManualRenderingStatus, MixerNode, PlayerNode, TimePitch,
};
pub use error::{Error, NsError, Result};
pub use format::{AudioFormat, AudioSettings, CommonFormat, SettingValue};
pub use pcm_buffer::PcmBuffer;

/// `AVAudioFramePosition` (`Int64`).
pub type FramePosition = i64;
/// `AVAudioFrameCount` (`UInt32`).
pub type FrameCount = u32;

/// Run `f` inside an autorelease pool (Swift's `autoreleasepool { }`).
/// The wrappers already do this per call; use it around a longer piece
/// of work only when that work talks to Objective-C through other crates.
pub fn autoreleasepool<R>(f: impl FnOnce() -> R) -> R {
    objc2::rc::autoreleasepool(|_| f())
}
