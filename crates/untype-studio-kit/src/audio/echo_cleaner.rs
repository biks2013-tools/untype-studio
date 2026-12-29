//! Port of `Sources/UntypeStudioKit/Audio/EchoCleaner.swift` — 2026-10-17.
//!
//! Writes a copy of a recording's microphone track with the echo of the
//! system track removed: the same NLMS canceller the player's "Remove
//! echo" switch uses (`SoftwareAECProcessor.processAligned`, playback
//! tuning), with the system track delayed by the recording's measured
//! echo delay (`EchoDelayEstimator`) so the echo falls inside the
//! filter's window.
//!
//! Offline the filter can do better than live playback: a warm-up pass
//! over the first minute learns the echo path, then the whole track is
//! processed from the start with what was learnt, so the opening seconds
//! are clean too.
//!
//! Cancellation. Swift reads `Task.isCancelled` and throws
//! `CancellationError()`; here the caller hands in a `CancelFlag`, read at
//! the same points, and the error is [`CancellationError`].

use std::fmt;
use std::path::Path;

use apple_av::{AudioFile, PcmBuffer};
use ntakker_core::CancelFlag;
use ntakker_core::foundation::AnyError;

use crate::audio::echo_delay_estimator::EchoDelayEstimator;
use crate::audio::echo_processor::{EchoFilterSettings, EchoProcessor};
use crate::cutting::cut_plan::{swift_max, swift_min};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EchoCleanerError {
    NotSplit,
    FormatMismatch,
}

impl fmt::Display for EchoCleanerError {
    /// `errorDescription`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSplit => {
                write!(f, "Removing echo needs a recording with separate microphone and system tracks.")
            }
            Self::FormatMismatch => write!(f, "The microphone and system tracks have different sample rates."),
        }
    }
}

impl std::error::Error for EchoCleanerError {}

/// Swift's `CancellationError`: what a cancelled operation throws.
/// `Display` is its `localizedDescription`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CancellationError;

impl fmt::Display for CancellationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "The operation couldn’t be completed. (Swift.CancellationError error 1.)")
    }
}

impl std::error::Error for CancellationError {}

pub struct EchoCleaner;

impl EchoCleaner {
    pub(crate) const BLOCK_FRAMES: usize = 8_192;
    /// Seconds of audio the warm-up pass learns from.
    pub const WARM_UP_SECONDS: f64 = 60.0;

    /// Write `mic_url` cleaned of the echo of `system_url` to `destination`,
    /// in the mic file's own format.
    ///
    /// Swift's defaults: `settings: .standard`, `delayOverride: nil`.
    ///
    /// Returns the echo delay that was used, in seconds.
    pub fn clean(
        mic_url: &Path,
        system_url: &Path,
        destination: &Path,
        settings: EchoFilterSettings,
        delay_override: Option<f64>,
        cancel: &CancelFlag,
        progress: &mut dyn FnMut(f64),
    ) -> Result<f64, AnyError> {
        let mut mic = AudioFile::for_reading(mic_url)?;
        let mut sys = AudioFile::for_reading(system_url)?;
        let mic_format = mic.processing_format();
        let rate = mic_format.sample_rate();
        if sys.processing_format().sample_rate() != rate {
            return Err(EchoCleanerError::FormatMismatch.into());
        }
        let duration = mic.length() as f64 / rate;
        let lag = match delay_override {
            Some(lag) => lag,
            None => EchoDelayEstimator::estimate_urls(mic_url, system_url, duration)?.unwrap_or(0.0),
        };
        // Swift traps where a product does not fit an Int64; here it saturates.
        let delay = (swift_max(0.0, lag - EchoDelayEstimator::REFERENCE_MARGIN) * rate) as i64;

        let mut echo = EchoProcessor::new(rate, settings);
        let warm_up = mic.length().min((Self::WARM_UP_SECONDS * rate) as i64);
        let total = (warm_up + mic.length()) as f64;
        let mut done = 0.0;

        // Warm-up: learn the echo path, discard the output.
        let mut pos: i64 = 0;
        while pos < warm_up {
            if cancel.is_cancelled() {
                return Err(CancellationError.into());
            }
            let n = (Self::BLOCK_FRAMES as i64).min(warm_up - pos) as usize;
            let m = Self::mono(Self::read(&mut mic, pos, n));
            let r = Self::mono(Self::read(&mut sys, pos - delay, n));
            let _ = echo.process(&m, &r, false);
            pos += n as i64;
            done += n as f64;
            progress(done / total);
        }
        echo.reset_timeline();

        let mut out = AudioFile::for_writing(
            destination,
            &mic.file_format().settings(),
            mic_format.common_format(),
            mic_format.is_interleaved(),
        )?;
        let channels = mic_format.channel_count() as usize;
        let Some(mut buffer) = PcmBuffer::new(&mic_format, Self::BLOCK_FRAMES as u32) else {
            return Err(EchoCleanerError::FormatMismatch.into());
        };
        // The second stage delays the output by `latency` samples: skip that
        // many at the start and feed as many extra (silent) at the end, so
        // the cleaned track stays sample-aligned with the original.
        let mut skip = echo.latency();
        pos = 0;
        let end = mic.length() + echo.latency() as i64;
        while pos < end {
            if cancel.is_cancelled() {
                return Err(CancellationError.into());
            }
            let n = (Self::BLOCK_FRAMES as i64).min(end - pos) as usize;
            let m = Self::mono(Self::read(&mut mic, pos, n));
            let r = Self::mono(Self::read(&mut sys, pos - delay, n));
            let mut cleaned = echo.process(&m, &r, true);
            if skip > 0 {
                let drop = skip.min(cleaned.len());
                cleaned.drain(..drop);
                skip -= drop;
            }
            // (Swift traps on a negative `room`; the frames written never exceed the mic's.)
            let room = usize::try_from(mic.length() - out.length()).expect("the copy is not longer than the microphone track");
            if cleaned.len() > room {
                cleaned.truncate(room);
            }
            if !cleaned.is_empty() {
                buffer.set_frame_length(cleaned.len() as u32);
                for c in 0..channels {
                    buffer.float_channel_mut(c).expect("a channel of a Float32 buffer").copy_from_slice(&cleaned);
                }
                out.write(&buffer)?;
            }
            pos += n as i64;
            done += n as f64;
            progress(swift_min(1.0, done / total));
        }
        Ok(lag)
    }

    /// `n` frames from `at`; frames before 0 or past the end are silence.
    pub(crate) fn read(file: &mut AudioFile, at: i64, n: usize) -> Vec<Vec<f32>> {
        let format = file.processing_format();
        let chans = format.channel_count() as usize;
        let lead = 0.max((n as i64).min(at.saturating_neg())) as usize;
        let from = 0.max(at);
        let want = n as i64 - lead as i64;
        let mut result = vec![vec![0f32; n]; chans];
        if !(want > 0 && from < file.length()) {
            return result;
        }
        let Some(mut buf) = PcmBuffer::new(&format, want as u32) else { return result };
        file.set_frame_position(from);
        let _ = file.read_frames(&mut buf, want as u32);
        let got = buf.frame_length() as usize;
        for (c, channel) in result.iter_mut().enumerate() {
            let src = buf.float_channel(c).expect("a channel of a Float32 buffer");
            channel[lead..lead + got].copy_from_slice(&src[..got]);
        }
        result
    }

    pub(crate) fn mono(chans: Vec<Vec<f32>>) -> Vec<f32> {
        if !(chans.len() > 1) {
            return chans.into_iter().next().unwrap_or_default();
        }
        let k = 1.0 / chans.len() as f32;
        let mut m = chans[0].clone();
        for c in chans.iter().skip(1) {
            for i in 0..m.len() {
                m[i] += c[i];
            }
        }
        for v in m.iter_mut() {
            *v *= k;
        }
        m
    }
}
