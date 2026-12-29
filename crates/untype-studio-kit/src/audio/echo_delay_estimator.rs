//! Port of `Sources/UntypeStudioKit/Audio/EchoDelayEstimator.swift` — echo filter, 2026-10-17.
//!
//! How long after the system audio its echo reaches the microphone. On
//! real recordings this is 110–135 ms (output latency + room), longer
//! than the echo filter's 85 ms window, so the player delays the system
//! reference by the estimate (minus a margin) before filtering.
//!
//! Method: 1 ms RMS envelopes of both tracks over a stretch of the
//! recording, mean removed, cross-correlated over 0…`maxLagMs`. Envelopes
//! make this cheap (two minutes of audio is 120 000 points) and robust to
//! the echo's colouring.

use std::path::Path;

use apple_av::{AudioFile, PcmBuffer, vdsp};
use ntakker_core::foundation::AnyError;

use crate::cutting::cut_plan::{swift_max, swift_min};

pub struct EchoDelayEstimator;

impl EchoDelayEstimator {
    pub const MAX_LAG_MS: usize = 500;
    /// The reference is delayed by the estimate minus this, so the echo
    /// path sits inside the filter's 85 ms window with room before it.
    pub const REFERENCE_MARGIN: f64 = 0.02;

    /// Lag (seconds) at which the mic envelope best matches the system
    /// envelope; positive = mic later. `None` when there is no usable
    /// correlation (e.g. a silent track).
    pub fn estimate(mic: &[f32], system: &[f32]) -> Option<f64> {
        let n = mic.len().min(system.len());
        if !(n > Self::MAX_LAG_MS * 4) {
            return None;
        }
        let centred = |x: &[f32]| -> Vec<f32> {
            let m = x[..n].iter().fold(0f32, |acc, v| acc + v) / n as f32;
            x[..n].iter().map(|v| v - m).collect()
        };
        let (m, s) = (centred(mic), centred(system));
        let mut best: (usize, f32) = (0, f32::NEG_INFINITY);
        let mut zero: f32 = 0.0;
        for lag in 0..=Self::MAX_LAG_MS {
            let c = vdsp::dotpr(&s[..n - lag], &m[lag..n]);
            if lag == 0 {
                zero = c;
            }
            if c > best.1 {
                best = (lag, c);
            }
        }
        if !(best.1 > 0.0 && best.1 >= zero) {
            return None;
        }
        Some(best.0 as f64 / 1000.0)
    }

    /// 1 ms RMS envelope of channel 0 of `url`, from `start` for `seconds`.
    pub fn envelope(url: &Path, start: f64, seconds: f64) -> Result<Vec<f32>, AnyError> {
        let mut f = AudioFile::for_reading(url)?;
        let format = f.processing_format();
        let rate = format.sample_rate();
        // Swift traps where a product does not fit the integer; here it saturates.
        let hop = 1.max((rate / 1000.0) as i64) as usize;
        let from = (start * rate) as i64;
        if !(from < f.length()) {
            return Ok(Vec::new());
        }
        f.set_frame_position(from);
        let n = ((seconds * rate) as i64).min(f.length() - from) as u32;
        let Some(mut b) = PcmBuffer::new(&format, n) else { return Ok(Vec::new()) };
        f.read_frames(&mut b, n)?;
        let d = b.float_channel(0).expect("channel 0 of a Float32 buffer");
        let frames = b.frame_length() as i64;
        let mut out = Vec::new();
        let mut s: i64 = 0;
        while s < frames - hop as i64 {
            let at = s as usize;
            let mut e: f32 = 0.0;
            for v in &d[at..at + hop] {
                e += v * v;
            }
            out.push((e / hop as f32).sqrt());
            s += hop as i64;
        }
        Ok(out)
    }

    /// Estimate the echo delay of a split recording from two minutes of
    /// audio a quarter of the way in (past the introductions).
    pub fn estimate_urls(mic_url: &Path, system_url: &Path, duration: f64) -> Result<Option<f64>, AnyError> {
        let length = swift_min(120.0, duration);
        let start = swift_max(0.0, swift_min(duration * 0.25, duration - length));
        let mic = Self::envelope(mic_url, start, length)?;
        let system = Self::envelope(system_url, start, length)?;
        Ok(Self::estimate(&mic, &system))
    }
}
