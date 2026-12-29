//! Run-time binding to `libUntypeOnDevice.dylib` (`bridge/ondevice-bridge`).
//!
//! The dylib is a small Swift library with a C ABI over the ORIGINAL Swift
//! on-device transcription providers of untype studio
//! (`Sources/NtakkerCore/Transcription/Providers/WhisperKitTranscriptionProvider.swift`
//! and `ParakeetTranscriptionProvider.swift`), built by the original
//! `TranscriptionProviderFactory`. WhisperKit and FluidAudio exist only as
//! Swift packages, so the port calls the Swift code instead of copying it.
//!
//! The library is opened with `dlopen` the first time it is needed; building
//! this crate needs neither the dylib nor a Swift toolchain. When the dylib
//! cannot be found, every entry point returns [`Error::Unavailable`] with the
//! paths that were tried.
//!
//! * [`ffi`] — the raw C functions and the loader.
//! * [`types`] — the JSON carried across the ABI.
//! * [`OnDeviceProvider`] — the safe wrapper around one Swift provider.

pub mod ffi;
mod provider;
pub mod types;

pub use ffi::{DYLIB_ENV, DYLIB_FILE_NAME, LoadError, candidate_paths};
pub use provider::{Completed, Error, OnDeviceProvider, defaults, version};
pub use types::{
    ChunkPolicy, Defaults, NtakkerErrorInfo, ProviderConfig, ProviderKind, ProviderProperties,
    SourceTag, SwiftError, TranscriptionMode, TranscriptionOptions,
};
