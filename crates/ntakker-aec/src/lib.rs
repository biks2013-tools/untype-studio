//! Port of `Sources/NtakkerCore/Capture/SoftwareAECProcessor.swift` — the
//! NLMS echo canceller, sample-aligned path (the only path untype studio
//! uses).
//!
//! The live-capture path of the Swift file (`feedReference`, `processMic`,
//! the reference ring, PTS arithmetic, the `CMSampleBuffer` helpers,
//! `onCleanedMic`) is not ported: the studio never runs it.
//!
//! Every vector operation calls the same Accelerate function as the Swift
//! code, with the same strides and lengths, and every scalar operation keeps
//! Swift's order and width, so the output samples are bit-identical
//! (checked by `tests/differential.rs` against the Swift implementation).

mod accelerate;
pub mod software_aec_processor;
mod swift_description;

pub use software_aec_processor::{
    AECStatistics, Configuration, ConfigurationParameters, SoftwareAECProcessor,
};
