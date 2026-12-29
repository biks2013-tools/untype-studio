//! Port of `Sources/UntypeStudioKit/Audio/EchoProcessor.swift` — PART 1 ONLY.
//!
//! The studio's echo filter, used by the player and by the cleaned export:
//!
//!   mic, delayed reference ─► NLMS canceller ─► [residual suppressor] ─► strength mix ─► out
//!
//! Settings (all adjustable by the user):
//!   * strength     — how much of the removed echo to take out (0…1);
//!                    out = (1 − s)·mic + s·processed.
//!   * suppression  — the second stage (`ResidualEchoSuppressor`): off,
//!                    low or high. Adds `ResidualEchoSuppressor.latency`
//!                    samples of delay when on.
//!   * adaptation   — how fast the canceller learns: stable or fast.
//! The echo delay (how far the reference is shifted) is applied by the
//! caller when it reads the system track; see `EchoDelayEstimator`.
//!
//! `EchoProcessor` is `Send` (a compile-time check below): the player
//! makes it on one thread and runs it on its audio queue. It is not `Sync`
//! by use — every method that changes it takes `&mut self`.

use ntakker_aec::{Configuration, ConfigurationParameters, SoftwareAECProcessor};

use crate::audio::residual_echo_suppressor::ResidualEchoSuppressor;
use crate::cutting::cut_plan::{swift_max, swift_min};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Suppression {
    Off,
    Low,
    High,
}

impl Suppression {
    pub const ALL_CASES: [Suppression; 3] = [Suppression::Off, Suppression::Low, Suppression::High];

    pub fn raw_value(self) -> &'static str {
        match self {
            Suppression::Off => "off",
            Suppression::Low => "low",
            Suppression::High => "high",
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<Suppression> {
        Self::ALL_CASES.into_iter().find(|s| s.raw_value() == raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Adaptation {
    Stable,
    Fast,
}

impl Adaptation {
    pub const ALL_CASES: [Adaptation; 2] = [Adaptation::Stable, Adaptation::Fast];

    pub fn raw_value(self) -> &'static str {
        match self {
            Adaptation::Stable => "stable",
            Adaptation::Fast => "fast",
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<Adaptation> {
        Self::ALL_CASES.into_iter().find(|s| s.raw_value() == raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EchoFilterSettings {
    pub strength: f64,
    pub suppression: Suppression,
    pub adaptation: Adaptation,
}

impl EchoFilterSettings {
    /// What unset settings mean: full strength, high suppression, fast
    /// learning. Suppression was off until 2026-11-21; on four real
    /// recordings high takes out 6–8 dB more of the echo and changes the
    /// mic by at most 0.5 dB while the system side is silent.
    pub const STANDARD: EchoFilterSettings =
        EchoFilterSettings { strength: 1.0, suppression: Suppression::High, adaptation: Adaptation::Fast };

    pub fn new(strength: f64, suppression: Suppression, adaptation: Adaptation) -> Self {
        EchoFilterSettings { strength: swift_min(1.0, swift_max(0.0, strength)), suppression, adaptation }
    }
}

pub struct EchoProcessor {
    settings: EchoFilterSettings,
    sample_rate: f64,
    aec: SoftwareAECProcessor,
    suppressor: Option<ResidualEchoSuppressor>,
    /// The mic delayed by the suppressor's latency, for the strength mix.
    dry_delay: Vec<f32>,
}

const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<EchoProcessor>();
};

impl EchoProcessor {
    pub fn new(sample_rate: f64, settings: EchoFilterSettings) -> Self {
        let mut processor = EchoProcessor {
            settings,
            sample_rate,
            aec: Self::make_canceller(sample_rate, settings.adaptation),
            suppressor: None,
            dry_delay: Vec::new(),
        };
        processor.configure_suppressor();
        processor
    }

    pub fn settings(&self) -> EchoFilterSettings {
        self.settings
    }

    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    /// Delay the output adds on top of the input (0 without the second stage).
    pub fn latency(&self) -> usize {
        self.suppressor.as_ref().map(|s| s.latency()).unwrap_or(0)
    }

    pub(crate) fn make_canceller(sample_rate: f64, adaptation: Adaptation) -> SoftwareAECProcessor {
        match adaptation {
            Adaptation::Fast => SoftwareAECProcessor::new(SoftwareAECProcessor::playback_configuration(sample_rate)),
            // Slower, steadier learning: a sixth of the step, smaller per-sample
            // moves. Holds up better when the room is noisy; re-learns more
            // slowly after the echo changes.
            Adaptation::Stable => SoftwareAECProcessor::new(Configuration::new(ConfigurationParameters {
                filter_length: 4096,
                step_size: 0.05,
                channels: 1,
                sample_rate,
                step_max: 0.05,
                leakage: 1e-6,
                ..Default::default()
            })),
        }
    }

    fn configure_suppressor(&mut self) {
        self.suppressor = match self.settings.suppression {
            Suppression::Off => None,
            Suppression::Low => Some(ResidualEchoSuppressor::new(0.6, 0.3)),
            Suppression::High => Some(ResidualEchoSuppressor::new(1.6, 0.08)),
        };
        self.dry_delay = vec![0.0; self.latency()];
    }

    /// Apply new settings. A new adaptation speed starts the canceller
    /// afresh; the other settings take effect from the next block.
    pub fn update(&mut self, new: EchoFilterSettings) {
        let old = self.settings;
        self.settings = new;
        if new.adaptation != old.adaptation {
            self.aec = Self::make_canceller(self.sample_rate, new.adaptation);
        }
        if new.suppression != old.suppression {
            self.configure_suppressor();
        }
    }

    /// After a seek: keep what was learnt about the echo path, clear the rest.
    pub fn reset_timeline(&mut self) {
        self.aec.reset_aligned_timeline(false);
        if let Some(s) = self.suppressor.as_mut() {
            s.reset();
        }
        self.dry_delay = vec![0.0; self.latency()];
    }

    /// After the reference delay changed: what was learnt no longer lines up.
    pub fn reset_echo_path(&mut self) {
        self.aec.reset_aligned_timeline(true);
        if let Some(s) = self.suppressor.as_mut() {
            s.reset();
        }
        self.dry_delay = vec![0.0; self.latency()];
    }

    /// Filter one block. With `produce_output: false` the canceller still
    /// learns (so switching the filter on is instant) but the second stage
    /// is skipped and the mic is returned unchanged. (Swift's default for
    /// `produceOutput` is `true`.)
    pub fn process(&mut self, mic: &[f32], reference: &[f32], produce_output: bool) -> Vec<f32> {
        let cleaned = self.aec.process_aligned(mic, reference);
        if !produce_output {
            return mic.to_vec();
        }
        let s = self.settings.strength as f32;
        let (processed, dry): (Vec<f32>, Vec<f32>) = match self.suppressor.as_mut() {
            Some(suppressor) => {
                let echo: Vec<f32> = mic.iter().zip(&cleaned).map(|(m, c)| m - c).collect();
                let processed = suppressor.process(&cleaned, &echo);
                // Delay the dry mic by the same latency.
                self.dry_delay.extend_from_slice(mic);
                let dry: Vec<f32> = self.dry_delay.drain(..mic.len()).collect();
                (processed, dry)
            }
            None => {
                if s >= 1.0 {
                    return cleaned;
                }
                (cleaned, mic.to_vec())
            }
        };
        if s >= 1.0 {
            return processed;
        }
        dry.iter().zip(&processed).map(|(d, p)| (1.0 - s) * d + s * p).collect()
    }
}
