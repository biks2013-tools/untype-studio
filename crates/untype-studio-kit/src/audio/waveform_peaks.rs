//! Port of `Sources/UntypeStudioKit/Audio/WaveformPeaks.swift` — plan-024 T8.
//!
//! A coarse amplitude envelope of a recording for the waveform strip:
//! `bucketCount` peak values in 0…1, one per equal slice of time, taken
//! over all tracks (a split recording shows mic and system together).
//!
//! Cancellation. Swift reads `Task.isCancelled`; here the caller hands in
//! a `CancelFlag`, read at the same points.

use std::collections::HashMap;
use std::path::PathBuf;

use apple_av::{AudioFile, PcmBuffer, vdsp};
use ntakker_core::CancelFlag;
use ntakker_core::foundation::AnyError;

use crate::cutting::cut_plan::swift_max;
use crate::library::recording::{AudioTrack, AudioTrackRole};

/// Swift's `max(a, b)` for `Float` (`b >= a ? b : a`).
#[inline]
fn max_f32(a: f32, b: f32) -> f32 {
    if b >= a { b } else { a }
}

/// Swift's `min(a, b)` for `Float` (`b < a ? b : a`).
#[inline]
fn min_f32(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WaveformPeaks {
    pub peaks: Vec<f32>,
    pub duration: f64,
}

impl WaveformPeaks {
    /// `WaveformPeaks.empty`.
    pub fn empty() -> WaveformPeaks {
        WaveformPeaks { peaks: Vec::new(), duration: 0.0 }
    }

    pub fn new(peaks: Vec<f32>, duration: f64) -> WaveformPeaks {
        WaveformPeaks { peaks, duration }
    }

    /// Read every track and build the envelope. Reads the whole audio
    /// once, in 64k-frame blocks; cancellable between blocks.
    /// `fixed` sets the timeline the buckets span (default — `None` —:
    /// the longest track), so envelopes of separate tracks line up.
    ///
    /// Panics when `bucket_count` is 0 (Swift: `precondition(bucketCount > 0)`).
    pub fn load(
        tracks: &[PathBuf],
        bucket_count: usize,
        fixed: Option<f64>,
        cancel: &CancelFlag,
    ) -> Result<WaveformPeaks, AnyError> {
        assert!(bucket_count > 0);
        let mut peaks = vec![0f32; bucket_count];
        let mut duration = 0.0;
        for url in tracks {
            let file = AudioFile::for_reading(url)?;
            duration = swift_max(duration, file.length() as f64 / file.file_format().sample_rate());
        }
        if let Some(fixed) = fixed {
            duration = fixed;
        }
        if !(duration > 0.0) {
            return Ok(WaveformPeaks { peaks, duration: 0.0 });
        }

        for url in tracks {
            let mut file = AudioFile::for_reading(url)?;
            let format = file.processing_format();
            let rate = format.sample_rate();
            let Some(mut buf) = PcmBuffer::new(&format, 262_144) else { continue };
            let channels = format.channel_count() as usize;
            let mut position: i64 = 0;
            while position < file.length() {
                if cancel.is_cancelled() {
                    return Ok(WaveformPeaks::empty());
                }
                file.read(&mut buf)?;
                let n = buf.frame_length() as usize;
                if n == 0 {
                    break;
                }
                if buf.float_channel(0).is_none() {
                    break;
                }
                // Peak of each 1024-frame stride (vDSP), folded into its bucket.
                let mut i = 0;
                while i < n {
                    let len = 1024.min(n - i);
                    let mut peak: f32 = 0.0;
                    for c in 0..channels {
                        let data = buf.float_channel(c).expect("a channel of a Float32 buffer");
                        let m = vdsp::maxmgv(&data[i..i + len]);
                        peak = max_f32(peak, m);
                    }
                    let t = (position + i as i64) as f64 / rate;
                    // Swift traps where the quotient does not fit an Int; here it saturates.
                    let b = (bucket_count as i64 - 1).min((t / duration * bucket_count as f64) as i64) as usize;
                    peaks[b] = max_f32(peaks[b], min_f32(1.0, peak));
                    i += len;
                }
                position += n as i64;
            }
        }
        Ok(WaveformPeaks { peaks, duration })
    }

    /// One envelope per track, all on the timeline of the longest track
    /// (2026-10-21: the studio shows mic and system as separate lanes).
    pub fn load_per_track(
        tracks: &[AudioTrack],
        bucket_count: usize,
        cancel: &CancelFlag,
    ) -> Result<HashMap<AudioTrackRole, WaveformPeaks>, AnyError> {
        let mut duration = 0.0;
        for t in tracks {
            let file = AudioFile::for_reading(&t.url)?;
            duration = swift_max(duration, file.length() as f64 / file.file_format().sample_rate());
        }
        let mut out = HashMap::new();
        for t in tracks {
            if cancel.is_cancelled() {
                return Ok(HashMap::new());
            }
            out.insert(t.role, Self::load(std::slice::from_ref(&t.url), bucket_count, Some(duration), cancel)?);
        }
        Ok(out)
    }

    /// The louder of the envelopes at each bucket (the combined view).
    pub fn combined(parts: &[WaveformPeaks]) -> WaveformPeaks {
        let Some(first) = parts.first() else { return WaveformPeaks::empty() };
        let mut peaks = first.peaks.clone();
        for p in parts.iter().skip(1) {
            if p.peaks.len() != peaks.len() {
                continue;
            }
            for i in 0..peaks.len() {
                peaks[i] = max_f32(peaks[i], p.peaks[i]);
            }
        }
        // `parts.map(\.duration).max()`: of equal elements the later one, which is the same number.
        let mut duration = first.duration;
        for p in parts.iter().skip(1) {
            if !(p.duration < duration) {
                duration = p.duration;
            }
        }
        WaveformPeaks { peaks, duration }
    }
}
