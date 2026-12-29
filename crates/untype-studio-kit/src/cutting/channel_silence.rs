//! Port of `Sources/UntypeStudioKit/Cutting/ChannelSilence.swift`.
//!
//! Ranges of one channel (the mic or the system track of a split
//! recording) to replace with silence — to take out a noise heard on one
//! side only — and the gain that does it. Used while listening (the
//! player silences them live) and by Export Copy (`AudioCutter`), so what
//! is heard is what is written. Each silenced range fades out and back
//! in over `fadeSeconds` at its edges, so there is no click.

use std::collections::HashMap;

use crate::cutting::cut_plan::{CutPlan, CutRange, swift_max, swift_min};
use crate::library::recording::AudioTrackRole;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChannelSilence {
    /// Sorted, non-overlapping ranges per channel.
    ranges: HashMap<AudioTrackRole, Vec<CutRange>>,
}

impl ChannelSilence {
    pub fn new() -> Self {
        Self::default()
    }

    /// The ranges of every channel that has (or had) some.
    pub fn all_ranges(&self) -> &HashMap<AudioTrackRole, Vec<CutRange>> {
        &self.ranges
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.values().all(Vec::is_empty)
    }

    pub fn ranges(&self, role: AudioTrackRole) -> &[CutRange] {
        self.ranges.get(&role).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Seconds silenced on `role`.
    pub fn silenced_duration(&self, role: AudioTrackRole) -> f64 {
        self.ranges(role).iter().fold(0.0, |acc, r| acc + r.duration())
    }

    /// Add `range` to `role`, merged with the ranges it touches and
    /// clamped to `[0, duration]`.
    pub fn add(&mut self, range: CutRange, role: AudioTrackRole, duration: f64) {
        let mut all = self.ranges(role).to_vec();
        all.push(range);
        self.ranges.insert(role, CutPlan::new(&all, duration).ranges().to_vec());
    }

    pub fn remove(&mut self, range: CutRange, role: AudioTrackRole) {
        if let Some(list) = self.ranges.get_mut(&role) {
            list.retain(|r| *r != range);
        }
    }

    pub fn clear(&mut self) {
        self.ranges = HashMap::new();
    }
}

pub struct SilenceGain;

impl SilenceGain {
    /// Fade length at each edge of a silenced range.
    pub const FADE_SECONDS: f64 = 0.01;

    /// The gain at file frame `frame`: 1 outside every range, 0 inside,
    /// ramping linearly over the first and last `fadeSeconds` of a range
    /// (shorter for a range under twice that).
    pub fn gain(frame: i64, ranges: &[CutRange], rate: f64) -> f32 {
        for r in ranges {
            let (s, e) = (r.start * rate, r.end * rate);
            let f = frame as f64;
            if !(f >= s && f < e) {
                continue;
            }
            let fade = swift_max(1.0, swift_min(Self::FADE_SECONDS * rate, (e - s) / 2.0));
            return (1.0 - swift_min(1.0, swift_min(f - s, e - f) / fade)) as f32;
        }
        1.0
    }

    /// Apply the silencing to the samples of one channel that start
    /// at file frame `startFrame`. Only the overlapping frames are
    /// touched. (Swift takes a pointer and a frame count; here the slice
    /// is both.)
    pub fn apply(ranges: &[CutRange], samples: &mut [f32], start_frame: i64, rate: f64) {
        let frames = samples.len();
        if frames == 0 || ranges.is_empty() {
            return;
        }
        let block_end = start_frame + frames as i64;
        for r in ranges {
            // Swift traps where the product does not fit an Int64; here it saturates.
            let s = (r.start * rate).floor() as i64;
            let e = (r.end * rate).ceil() as i64;
            let (from, to) = (s.max(start_frame), e.min(block_end));
            if to <= from {
                continue;
            }
            for frame in from..to {
                samples[(frame - start_frame) as usize] *= Self::gain(frame, std::slice::from_ref(r), rate);
            }
        }
    }

    /// Same, on per-channel arrays.
    pub fn apply_channels(ranges: &[CutRange], channels: &mut [Vec<f32>], start_frame: i64, rate: f64) {
        if ranges.is_empty() {
            return;
        }
        for channel in channels.iter_mut() {
            Self::apply(ranges, channel, start_frame, rate);
        }
    }
}
