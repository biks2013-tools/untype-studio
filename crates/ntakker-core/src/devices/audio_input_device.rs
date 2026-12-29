//! Port of `Sources/NtakkerCore/Devices/AudioInputDevice.swift`.

use std::hash::{Hash, Hasher};
use std::ops::RangeInclusive;

/// An input-capable audio device. `sample_rate_range` is the span of the
/// *available* nominal rates (`kAudioDevicePropertyAvailableNominalSampleRates`).
#[derive(Debug, Clone, PartialEq)]
pub struct AudioInputDevice {
    pub name: String,
    pub uid: String,
    pub sample_rate_range: RangeInclusive<f64>,
    pub channel_count: i64,
}

impl AudioInputDevice {
    pub fn new(name: impl Into<String>, uid: impl Into<String>, sample_rate_range: RangeInclusive<f64>, channel_count: i64) -> Self {
        AudioInputDevice { name: name.into(), uid: uid.into(), sample_rate_range, channel_count }
    }
}

// Swift's `Hashable` on a struct holding `ClosedRange<Double>`.
impl Eq for AudioInputDevice {}

impl Hash for AudioInputDevice {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
        self.uid.hash(state);
        // +0.0 and -0.0 are equal and must hash alike.
        (self.sample_rate_range.start() + 0.0).to_bits().hash(state);
        (self.sample_rate_range.end() + 0.0).to_bits().hash(state);
        self.channel_count.hash(state);
    }
}
