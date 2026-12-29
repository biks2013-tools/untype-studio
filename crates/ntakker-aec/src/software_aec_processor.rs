//! Port of `Sources/NtakkerCore/Capture/SoftwareAECProcessor.swift` —
//! plan-014 (v5), the sample-aligned path.
//!
//! Stable software acoustic echo canceller: NLMS with safeguards. For each
//! mic sample in a block:
//!
//!   1. The reference window `x` is the `filterLength` reference samples
//!      ENDING at the mic sample — the audio that can have produced an echo
//!      in it.
//!
//!   2. `y_hat = w · x`, and the running envelopes (≈ 20 ms time constant):
//!      `refEnv += α(mean(|x|²) - refEnv)` (short-term ref power) and
//!      `micEnv += α(|d|² - micEnv)` (short-term mic power).
//!
//!   3. `e = d - y_hat`; `resEnv` is updated with the same time constant.
//!
//!   4. `e` is soft-limited at the knee/ceiling and written to the output
//!      (Layer E). The output is always limited, whether or not the gates
//!      below allow adaptation.
//!
//!   5. Adaptation gate (Layers A + B + C):
//!        - Layer A — `refEnv` must reach `refActivityRMSThreshold²`. No
//!          reference signal → no echo → skip.
//!        - Layer B — `micEnv ≤ refEnv · doubleTalkRatio`. When the mic
//!          dominates the reference, the user is talking and there is no
//!          real echo to learn → skip.
//!        - Layer C — if `resEnv > micEnv` has held for at least
//!          `divergenceResetSamples` samples, the filter is making things
//!          worse than no filter at all → reset weights to 0 and skip.
//!
//!   6. Layer D — calmer step. The NLMS update is
//!      `step = clamp(μ · e / (refPower + reg), ±stepMax)`, then
//!      `w := (1 - leak) · w + step · x`.
//!
//! All hot-loop math runs through Accelerate (`vDSP_dotpr`, `vDSP_svesq`,
//! `vDSP_vsmsma`, `vDSP_vclr`), the same functions the Swift code calls.
//!
//! Not ported (the studio never runs them): `feedReference`, `processMic`,
//! the reference ring and its lock, the PTS arithmetic, the `CMSampleBuffer`
//! helpers and `onCleanedMic`.
//!
//! Threading: the Swift class guards its filter state with an
//! `OSAllocatedUnfairLock` because the live path is fed from two capture
//! queues. `processAligned` itself is not safe to call from two threads in
//! Swift either (`alignedHistory` and `alignedPosition` are changed outside
//! the lock), so here the processor is a plain struct with `&mut self`
//! methods and the caller owns synchronisation.

use std::ops::Range;

use crate::accelerate::{exp, vDSP_Length, vDSP_dotpr, vDSP_svesq, vDSP_vclr, vDSP_vsmsma};
use crate::swift_description::{double_description, float_description, int_from_double};

/// The arguments of Swift's `Configuration.init`, each with the default it
/// has there. Build with struct-update syntax for the arguments a Swift
/// call names:
///
/// ```
/// use ntakker_aec::{Configuration, ConfigurationParameters};
/// let config = Configuration::new(ConfigurationParameters {
///     filter_length: 4096,
///     step_size: 0.05,
///     channels: 1,
///     sample_rate: 48_000.0,
///     step_max: 0.05,
///     leakage: 1e-6,
///     ..Default::default()
/// });
/// assert_eq!(config.step_max(), 0.05);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConfigurationParameters {
    pub filter_length: usize,
    pub step_size: f32,
    pub regularization: f32,
    pub channels: usize,
    pub sample_rate: f64,
    pub step_max: f32,
    pub leakage: f32,
    pub reference_activity_rms_threshold: f32,
    pub double_talk_ratio: f32,
    pub divergence_reset_hold_sec: f64,
    pub envelope_time_constant_sec: f64,
    pub limiter_ceiling: f32,
    pub limiter_knee: f32,
}

impl Default for ConfigurationParameters {
    fn default() -> Self {
        Self {
            filter_length: 4096,
            step_size: 0.01,
            regularization: 1e-2,
            channels: 2,
            sample_rate: 48_000.0,
            step_max: 1e-3,
            leakage: 1e-5,
            reference_activity_rms_threshold: 3e-3,
            double_talk_ratio: 4.0,
            divergence_reset_hold_sec: 0.05,
            envelope_time_constant_sec: 0.02,
            limiter_ceiling: 0.95,
            limiter_knee: 0.7,
        }
    }
}

/// `SoftwareAECProcessor.Configuration`. Its values are fixed once checked
/// by [`Configuration::new`] (Swift: `let` properties), so they are read
/// through methods.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Configuration {
    filter_length: usize,
    step_size: f32,
    regularization: f32,
    channels: usize,
    sample_rate: f64,
    step_max: f32,
    leakage: f32,
    reference_activity_rms_threshold: f32,
    double_talk_ratio: f32,
    divergence_reset_hold_sec: f64,
    envelope_time_constant_sec: f64,
    limiter_ceiling: f32,
    limiter_knee: f32,
}

impl Configuration {
    /// Swift's `Configuration.init(…)`.
    ///
    /// # Panics
    ///
    /// Where Swift's `precondition`s fail, with the same messages.
    pub fn new(parameters: ConfigurationParameters) -> Self {
        let ConfigurationParameters {
            filter_length,
            step_size,
            regularization,
            channels,
            sample_rate,
            step_max,
            leakage,
            reference_activity_rms_threshold,
            double_talk_ratio,
            divergence_reset_hold_sec,
            envelope_time_constant_sec,
            limiter_ceiling,
            limiter_knee,
        } = parameters;
        assert!(filter_length > 0, "filterLength must be > 0");
        assert!(
            step_size > 0.0 && step_size < 2.0,
            "stepSize must be in (0, 2)"
        );
        assert!(regularization > 0.0, "regularization must be > 0");
        assert!(channels >= 1, "channels must be >= 1");
        assert!(step_max > 0.0, "stepMax must be > 0");
        assert!((0.0..1.0).contains(&leakage), "leakage must be in [0, 1)");
        assert!(
            reference_activity_rms_threshold >= 0.0,
            "ref-activity threshold must be >= 0"
        );
        assert!(double_talk_ratio > 0.0, "doubleTalkRatio must be > 0");
        assert!(
            divergence_reset_hold_sec >= 0.0,
            "divergence hold must be >= 0"
        );
        assert!(envelope_time_constant_sec > 0.0, "envelope tc must be > 0");
        assert!(
            limiter_ceiling > 0.0 && limiter_ceiling <= 1.0,
            "limiterCeiling must be in (0, 1]"
        );
        assert!(
            limiter_knee >= 0.0 && limiter_knee < limiter_ceiling,
            "limiterKnee must be in [0, limiterCeiling)"
        );
        Self {
            filter_length,
            step_size,
            regularization,
            channels,
            sample_rate,
            step_max,
            leakage,
            reference_activity_rms_threshold,
            double_talk_ratio,
            divergence_reset_hold_sec,
            envelope_time_constant_sec,
            limiter_ceiling,
            limiter_knee,
        }
    }

    // ---- Filter shape ----

    /// Filter length in samples per channel. 4096 taps at 48 kHz =
    /// ~85 ms — covers typical laptop acoustic-echo paths plus
    /// CoreAudio output latency.
    pub fn filter_length(&self) -> usize {
        self.filter_length
    }

    /// NLMS step size (`μ`). 0.01 by default in v5 — an order of
    /// magnitude slower than v3/v4's 0.1 to make divergence
    /// effectively impossible inside any single buffer.
    pub fn step_size(&self) -> f32 {
        self.step_size
    }

    /// Numerical regularisation added to the reference power
    /// before normalising. Bumped to 1e-2 in v5 (was 1e-6 in v3,
    /// 1e-3 in v4) so that a near-silent reference cannot turn
    /// the step into a five-orders-of-magnitude amplification.
    pub fn regularization(&self) -> f32 {
        self.regularization
    }

    /// Number of channels. Each channel runs an independent
    /// NLMS filter; cross-channel echo is not modelled.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Sample rate. Both inputs MUST be sample-rate-matched.
    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    // ---- Layer D — step magnitude cap + leakage ----

    /// Per-sample step-magnitude clamp: the NLMS update along the
    /// reference vector is bounded so that `‖step‖∞ ≤ stepMax`.
    /// 1e-3 means "no single sample can move any weight by more
    /// than 0.001 in either direction" — enough headroom for a
    /// real echo to converge over seconds, but enough discipline
    /// that no transient spike can blow the filter up.
    pub fn step_max(&self) -> f32 {
        self.step_max
    }

    /// Per-sample weight leakage `(1 - leak)` factor. 1e-5 ≈ ~2 s
    /// time-constant at 48 kHz — slow enough not to hurt
    /// convergence on a real echo, fast enough to bleed off
    /// stray energy.
    pub fn leakage(&self) -> f32 {
        self.leakage
    }

    // ---- Layers A / B / C — gating ----

    /// Layer A — minimum reference RMS for adaptation. Linear
    /// amplitude. 3e-3 ≈ -50 dBFS — well below normal reference
    /// levels (-15 to -25 dBFS) so the gate only kicks in during
    /// genuine system silence.
    pub fn reference_activity_rms_threshold(&self) -> f32 {
        self.reference_activity_rms_threshold
    }

    /// Layer B — double-talk ratio. Adaptation freezes when
    /// `micEnv > refEnv * doubleTalkRatio`. 4.0 means "skip when
    /// the mic is more than 12 dB above the ref" — a reliable
    /// sign that the user is talking and there is no real echo
    /// to learn from this sample.
    pub fn double_talk_ratio(&self) -> f32 {
        self.double_talk_ratio
    }

    /// Layer C — sustained-violation duration before the
    /// divergence reset fires. 0.05 s = 50 ms. Long enough to
    /// reject a single noisy sample, short enough that a real
    /// runaway is contained before it reaches audible levels.
    pub fn divergence_reset_hold_sec(&self) -> f64 {
        self.divergence_reset_hold_sec
    }

    /// Envelope time constant in seconds. Used for refEnv,
    /// micEnv, resEnv. 0.02 = 20 ms — fast enough to track
    /// sentence-level dynamics, slow enough to ignore single
    /// samples.
    pub fn envelope_time_constant_sec(&self) -> f64 {
        self.envelope_time_constant_sec
    }

    // ---- Layer E — soft limiter ----

    /// Soft-limit ceiling: |output| never exceeds this value.
    /// Default 0.95 — ~ -0.45 dBFS, with enough headroom under 1.0
    /// that even AAC's MDCT overshoot can't push the decoded
    /// output past 0 dBFS.
    pub fn limiter_ceiling(&self) -> f32 {
        self.limiter_ceiling
    }

    /// Soft-limit knee: below this amplitude the output is
    /// pass-through; between knee and ceiling, a smooth quadratic
    /// roll-off applies. 0.7 ≈ -3 dBFS keeps normal speech
    /// untouched.
    pub fn limiter_knee(&self) -> f32 {
        self.limiter_knee
    }
}

impl Default for Configuration {
    /// Swift's `Configuration()`.
    fn default() -> Self {
        Self::new(ConfigurationParameters::default())
    }
}

/// Snapshot of run-time statistics (`SoftwareAECProcessor.AECStatistics`).
/// The sample-aligned path counts `samples_processed`,
/// `updates_skipped_ref_silence`, `updates_skipped_double_talk` and
/// `divergence_resets`; the other counters belong to the live path and stay
/// 0 here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AECStatistics {
    pub samples_processed: u64,
    /// ref window unavailable
    pub samples_passed_through: u64,
    /// Layer A
    pub updates_skipped_ref_silence: u64,
    /// Layer B
    pub updates_skipped_double_talk: u64,
    /// Layer C
    pub divergence_resets: u64,
    pub ref_buffers_received: u64,
    pub ref_buffers_dropped_out_of_order: u64,
    pub ref_gaps_zero_filled: u64,
    /// Mic buffers processed with one filter because every mic
    /// channel carried the same samples (an upmixed mono mic).
    pub mono_mic_buffers: u64,
}

#[derive(Default)]
struct FilterCounts {
    pass_through: u64,
    skipped_ref_silence: u64,
    skipped_double_talk: u64,
    resets: u64,
}

/// `SoftwareAECProcessor`, the sample-aligned path.
#[allow(clippy::upper_case_acronyms)]
#[derive(Debug, Clone)]
pub struct SoftwareAECProcessor {
    config: Configuration,

    /// Per-filter adaptive weights. Each is `filterLength` long. The
    /// aligned path uses filter 0 only.
    weights: Vec<Vec<f32>>,

    /// Per-filter envelopes — exponential moving averages of |x|²,
    /// |d|², |e|² respectively. Used by Layers A / B / C.
    ref_env: Vec<f32>,
    mic_env: Vec<f32>,
    res_env: Vec<f32>,

    /// Per-filter running counter of consecutive samples with
    /// `resEnv > micEnv`. When it reaches `divergenceResetSamples`,
    /// the weights are reset to zero. Reset to 0 every time the
    /// inequality fails.
    divergent_sample_count: Vec<isize>,

    /// Mic-side counters.
    mic_stats: AECStatistics,

    /// Constants derived from `config`. Computed once.
    /// exp-MA coefficient α
    env_coeff: f32,
    /// Layer C samples threshold
    divergence_reset_samples: isize,

    /// The last `filterLength - 1` reference samples fed to
    /// `process_aligned`, so a block's window can reach back into the
    /// previous block. Zero before the first block (silence).
    aligned_history: Vec<f32>,
    /// Logical position of the next aligned block's first sample.
    aligned_position: isize,
}

impl SoftwareAECProcessor {
    /// CAP-3: the window energy is updated incrementally per sample
    /// (add the entering sample², subtract the leaving one) and
    /// recomputed exactly this often to bound Float drift.
    const ENERGY_RECOMPUTE_INTERVAL: isize = 512;

    /// Swift's `init(config:logger:)`. The Swift `logger` argument has no
    /// counterpart: the `log` crate has one logger for the process, and the
    /// lines go to it under the target `ntakker-cli.aec` (the name of the
    /// logger Swift makes when none is given).
    pub fn new(config: Configuration) -> Self {
        let ring_capacity = config.filter_length * 4;
        let weights = vec![vec![0.0_f32; config.filter_length]; config.channels];
        let ref_env = vec![0.0_f32; config.channels];
        let mic_env = vec![0.0_f32; config.channels];
        let res_env = vec![0.0_f32; config.channels];
        let divergent_sample_count = vec![0_isize; config.channels];

        // 1-pole exp-MA: α = 1 - exp(-T/τ) where T = 1/sr, τ = tc.
        // SAFETY: `exp` is the C library's function of one `double`.
        let alpha = (1.0
            - unsafe { exp(-1.0 / (config.sample_rate * config.envelope_time_constant_sec)) })
            as f32;

        let divergence_reset_samples =
            int_from_double(config.divergence_reset_hold_sec * config.sample_rate).max(1);

        log::info!(
            target: "ntakker-cli.aec",
            "SoftwareAECProcessor v5 (plan-014: PTS-aligned NLMS + ref-activity gate \
             + double-talk detector + divergence reset + soft limiter) initialised: \
             filterLength={} (~{} ms) \
             μ={} reg={} stepMax={} leak={} \
             refActivityRMS={} doubleTalkRatio={} \
             divergenceHold={} ms envelopeTC={} ms \
             limiterKnee={} limiterCeiling={} \
             channels={} sampleRate={} ringCapacity={}",
            config.filter_length,
            int_from_double(config.filter_length as f64 / config.sample_rate * 1000.0),
            float_description(config.step_size),
            float_description(config.regularization),
            float_description(config.step_max),
            float_description(config.leakage),
            float_description(config.reference_activity_rms_threshold),
            float_description(config.double_talk_ratio),
            int_from_double(config.divergence_reset_hold_sec * 1000.0),
            int_from_double(config.envelope_time_constant_sec * 1000.0),
            float_description(config.limiter_knee),
            float_description(config.limiter_ceiling),
            config.channels,
            double_description(config.sample_rate),
            ring_capacity,
        );

        Self {
            config,
            weights,
            ref_env,
            mic_env,
            res_env,
            divergent_sample_count,
            mic_stats: AECStatistics::default(),
            env_coeff: alpha,
            divergence_reset_samples,
            aligned_history: Vec::new(),
            aligned_position: 0,
        }
    }

    /// The configuration given to [`SoftwareAECProcessor::new`].
    pub fn config(&self) -> &Configuration {
        &self.config
    }

    /// Snapshot of run-time statistics. Useful for tests and logging.
    pub fn snapshot_statistics(&self) -> AECStatistics {
        self.mic_stats
    }

    // MARK: - Sample-aligned blocks (recorded files)

    /// Swift's `playbackConfiguration(sampleRate:)` (filter length 4096).
    ///
    /// Tuning for cleaning a recording on playback. The live defaults
    /// adapt very slowly (μ = 0.01, steps capped at 1e-3) because a
    /// diverging filter there would damage the recording; on playback
    /// nothing is written, so the filter can converge in about a second.
    /// The double-talk gate and the divergence reset still apply.
    pub fn playback_configuration(sample_rate: f64) -> Configuration {
        Self::playback_configuration_with_filter_length(sample_rate, 4096)
    }

    /// Swift's `playbackConfiguration(sampleRate:filterLength:)`.
    pub fn playback_configuration_with_filter_length(
        sample_rate: f64,
        filter_length: usize,
    ) -> Configuration {
        Configuration::new(ConfigurationParameters {
            filter_length,
            step_size: 0.3,
            channels: 1,
            sample_rate,
            step_max: 1.0,
            leakage: 1e-6,
            ..Default::default()
        })
    }

    /// Cancel echo in a block of microphone samples, given the reference
    /// (system audio) samples recorded at the same moments. For audio
    /// that is already sample-aligned — the mic and system tracks of one
    /// recording read from disk — so no PTS anchoring is involved.
    /// Consecutive calls continue the same timeline; call
    /// `reset_aligned_timeline(false)` after a jump (a seek). Uses filter 0
    /// only: pass mono mic and mono reference.
    ///
    /// Returns `mic.len()` samples: the first `min(mic.len(),
    /// reference.len())` are filtered, the rest are `mic`'s, unchanged.
    ///
    /// Added for untype-studio's playback echo filter (2026-10-17).
    pub fn process_aligned(&mut self, mic: &[f32], reference: &[f32]) -> Vec<f32> {
        let n = mic.len().min(reference.len());
        if n == 0 {
            return mic.to_vec();
        }
        let l = self.config.filter_length;
        if self.aligned_history.len() != l - 1 {
            self.aligned_history = vec![0.0; l - 1];
        }
        let mut span = std::mem::take(&mut self.aligned_history);
        span.extend_from_slice(&reference[..n]);
        let mut out = vec![0.0_f32; n];
        let start = self.aligned_position;
        let mic_block = &mic[..n];
        let counts = self.run_filter(
            0,
            mic_block,
            &span,
            (start - l as isize + 1)..(start + n as isize),
            start,
            n,
            &mut out,
        );
        self.mic_stats.samples_processed = self.mic_stats.samples_processed.wrapping_add(n as u64);
        self.mic_stats.updates_skipped_ref_silence = self
            .mic_stats
            .updates_skipped_ref_silence
            .wrapping_add(counts.skipped_ref_silence);
        self.mic_stats.updates_skipped_double_talk = self
            .mic_stats
            .updates_skipped_double_talk
            .wrapping_add(counts.skipped_double_talk);
        self.mic_stats.divergence_resets =
            self.mic_stats.divergence_resets.wrapping_add(counts.resets);
        self.aligned_history = span[span.len() - (l - 1)..].to_vec();
        self.aligned_position += n as isize;
        if mic.len() > n {
            out.extend_from_slice(&mic[n..]);
        }
        out
    }

    /// Start a new aligned timeline (after a seek). The learnt echo path
    /// (the weights) is kept, since it does not change with position,
    /// unless `clearing_echo_path` (the reference was shifted, so what was
    /// learnt no longer lines up); the reference history and envelopes
    /// are always cleared. Swift's default for the argument is `false`.
    pub fn reset_aligned_timeline(&mut self, clearing_echo_path: bool) {
        self.aligned_history = Vec::new();
        self.aligned_position = 0;
        if clearing_echo_path {
            self.weights[0] = vec![0.0; self.config.filter_length];
        }
        self.ref_env[0] = 0.0;
        self.mic_env[0] = 0.0;
        self.res_env[0] = 0.0;
        self.divergent_sample_count[0] = 0;
    }

    /// Run filter `f` over one mic buffer. `reference[j]` is reference
    /// logical `mic_first_logical - L + 1 + j`; `available` is the range
    /// of logical positions actually copied into it.
    ///
    /// CAP-3: per sample this is two vector passes over the taps — the
    /// `vDSP_dotpr` for ŷ and one fused `vDSP_vsmsma` for leakage plus
    /// update (`w = (1 - leak)·w + step·x`) — instead of four (dotpr,
    /// svesq, vsmul, vsma). The window energy `‖x‖²` is kept as a
    /// running sum.
    #[allow(clippy::too_many_arguments)]
    fn run_filter(
        &mut self,
        f: usize,
        mic: &[f32],
        reference: &[f32],
        available: Range<isize>,
        mic_first_logical: isize,
        frame_count: usize,
        output: &mut [f32],
    ) -> FilterCounts {
        let config = &self.config;
        let l = config.filter_length;
        let mu = config.step_size;
        let reg = config.regularization;
        let step_max_abs = config.step_max;
        let retain: f32 = 1.0 - config.leakage;
        let alpha = self.env_coeff;
        let one_minus_alpha = 1.0 - alpha;
        let inv_l = 1.0 / (l as f32);
        // Gate envelopes live on per-sample mean-power scale.
        // `ref_power` below is the full L-sample window energy and
        // remains the correct NLMS denominator, but comparing that
        // directly to `d*d` makes the reference side about `L`
        // times larger (~36 dB for L=4096). That disables the
        // double-talk detector in exactly the case it must catch:
        // local speech over system playback.
        let ref_activity_power =
            config.reference_activity_rms_threshold * config.reference_activity_rms_threshold;
        let dt_ratio = config.double_talk_ratio;
        let diverge_limit = self.divergence_reset_samples;

        let mut counts = FilterCounts::default();
        let mut ref_env = self.ref_env[f];
        let mut mic_env = self.mic_env[f];
        let mut res_env = self.res_env[f];
        let mut div_count = self.divergent_sample_count[f];

        let w = self.weights[f].as_mut_slice();
        assert_eq!(w.len(), l);
        let length = l as vDSP_Length;
        let mut ref_power: f32 = 0.0;
        let mut power_valid = false;
        let mut since_recompute: isize = 0;

        for n in 0..frame_count {
            let p = mic_first_logical + n as isize;

            // --- Window availability ---
            // The whole window p-L+1 … p must have been
            // copied out of the ring.
            if !(p - l as isize + 1 >= available.start && p < available.end) {
                // Pass mic through (still soft-limited).
                // No envelope updates, no adaptation.
                output[n] = Self::soft_limit(config, mic[n]);
                counts.pass_through = counts.pass_through.wrapping_add(1);
                power_valid = false;
                continue;
            }
            let window = &reference[n..n + l];

            // ‖x‖², incrementally: the window gained
            // x[L-1] and lost the sample before x[0].
            if power_valid && since_recompute < Self::ENERGY_RECOMPUTE_INTERVAL {
                let entering = window[l - 1];
                let leaving = reference[n - 1];
                ref_power += entering * entering - leaving * leaving;
                if ref_power < 0.0 {
                    ref_power = 0.0;
                }
                since_recompute += 1;
            } else {
                // SAFETY: `window` holds `l` samples; `ref_power` is one f32.
                unsafe { vDSP_svesq(window.as_ptr(), 1, &mut ref_power, length) };
                power_valid = true;
                since_recompute = 0;
            }
            let ref_mean_power = ref_power * inv_l;

            // y_hat = w · x
            let mut y_hat: f32 = 0.0;
            // SAFETY: `w` and `window` hold `l` samples each.
            unsafe { vDSP_dotpr(w.as_ptr(), 1, window.as_ptr(), 1, &mut y_hat, length) };

            let d = mic[n];
            let e = d - y_hat;

            // --- Envelopes ---
            ref_env = one_minus_alpha * ref_env + alpha * ref_mean_power;
            mic_env = one_minus_alpha * mic_env + alpha * (d * d);
            res_env = one_minus_alpha * res_env + alpha * (e * e);

            // --- Soft-limit + write output ---
            output[n] = Self::soft_limit(config, e);

            // --- Layer A: ref-silence gate ---
            if ref_env < ref_activity_power {
                counts.skipped_ref_silence = counts.skipped_ref_silence.wrapping_add(1);
                div_count = 0;
                continue;
            }

            // --- Layer B: double-talk gate ---
            if mic_env > ref_env * dt_ratio {
                counts.skipped_double_talk = counts.skipped_double_talk.wrapping_add(1);
                div_count = 0;
                continue;
            }

            // --- Layer C: divergence reset ---
            if res_env > mic_env {
                div_count = div_count.wrapping_add(1);
                if div_count >= diverge_limit {
                    // Zero out weights — let the filter
                    // rebuild from scratch. Skip this
                    // sample's update so the reset is
                    // visible at the next iteration.
                    // SAFETY: `w` holds `l` samples.
                    unsafe { vDSP_vclr(w.as_mut_ptr(), 1, length) };
                    div_count = 0;
                    counts.resets = counts.resets.wrapping_add(1);
                    continue;
                }
            } else {
                div_count = 0;
            }

            // --- Layer D: NLMS step (clamped + leakage) ---
            let mut step = mu * e / (ref_power + reg);
            if step > step_max_abs {
                step = step_max_abs;
            } else if step < -step_max_abs {
                step = -step_max_abs;
            }

            // w = (1 - leak)·w + step·x, one pass.
            let w_ptr = w.as_mut_ptr();
            // SAFETY: `w` and `window` hold `l` samples each; vDSP_vsmsma
            // works in place when the output is its first input, as in Swift.
            unsafe {
                vDSP_vsmsma(
                    w_ptr,
                    1,
                    &retain,
                    window.as_ptr(),
                    1,
                    &step,
                    w_ptr,
                    1,
                    length,
                )
            };
        }

        self.ref_env[f] = ref_env;
        self.mic_env[f] = mic_env;
        self.res_env[f] = res_env;
        self.divergent_sample_count[f] = div_count;
        counts
    }

    // MARK: - Soft limiter (Layer E)

    /// Tanh-style soft limiter with explicit knee + ceiling. Below
    /// the knee → identity. Between knee and ceiling → smooth quadratic
    /// roll-off (`y = knee + range · (1 - (1-t)²)`). Above the ceiling
    /// → ±ceiling. Output is bounded to ±ceiling at all times.
    #[inline(always)]
    fn soft_limit(config: &Configuration, x: f32) -> f32 {
        let knee = config.limiter_knee;
        let ceiling = config.limiter_ceiling;
        let abs_x = x.abs();
        if abs_x <= knee {
            return x;
        }
        if abs_x >= ceiling {
            return if x >= 0.0 { ceiling } else { -ceiling };
        }
        let range = ceiling - knee;
        let t = (abs_x - knee) / range; // 0..1
        let one_minus_t = 1.0 - t;
        let mapped = knee + range * (1.0 - one_minus_t * one_minus_t);
        if x >= 0.0 { mapped } else { -mapped }
    }
}

impl Default for SoftwareAECProcessor {
    /// Swift's `SoftwareAECProcessor()`: the default configuration.
    fn default() -> Self {
        Self::new(Configuration::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_defaults_are_swifts() {
        let c = Configuration::default();
        assert_eq!(c.filter_length(), 4096);
        assert_eq!(c.step_size().to_bits(), 0.01_f32.to_bits());
        assert_eq!(c.regularization().to_bits(), 1e-2_f32.to_bits());
        assert_eq!(c.channels(), 2);
        assert_eq!(c.sample_rate(), 48_000.0);
        assert_eq!(c.step_max().to_bits(), 1e-3_f32.to_bits());
        assert_eq!(c.leakage().to_bits(), 1e-5_f32.to_bits());
        assert_eq!(
            c.reference_activity_rms_threshold().to_bits(),
            3e-3_f32.to_bits()
        );
        assert_eq!(c.double_talk_ratio(), 4.0);
        assert_eq!(c.divergence_reset_hold_sec(), 0.05);
        assert_eq!(c.envelope_time_constant_sec(), 0.02);
        assert_eq!(c.limiter_ceiling().to_bits(), 0.95_f32.to_bits());
        assert_eq!(c.limiter_knee().to_bits(), 0.7_f32.to_bits());
    }

    #[test]
    fn playback_configuration_is_swifts() {
        let c = SoftwareAECProcessor::playback_configuration(16_000.0);
        assert_eq!(c.filter_length(), 4096);
        assert_eq!(c.step_size().to_bits(), 0.3_f32.to_bits());
        assert_eq!(c.channels(), 1);
        assert_eq!(c.sample_rate(), 16_000.0);
        assert_eq!(c.step_max(), 1.0);
        assert_eq!(c.leakage().to_bits(), 1e-6_f32.to_bits());
        // The arguments Swift leaves at their defaults.
        let d = Configuration::default();
        assert_eq!(c.regularization(), d.regularization());
        assert_eq!(
            c.reference_activity_rms_threshold(),
            d.reference_activity_rms_threshold()
        );
        assert_eq!(c.double_talk_ratio(), d.double_talk_ratio());
        assert_eq!(c.divergence_reset_hold_sec(), d.divergence_reset_hold_sec());
        assert_eq!(
            c.envelope_time_constant_sec(),
            d.envelope_time_constant_sec()
        );
        assert_eq!(c.limiter_ceiling(), d.limiter_ceiling());
        assert_eq!(c.limiter_knee(), d.limiter_knee());

        let short = SoftwareAECProcessor::playback_configuration_with_filter_length(48_000.0, 512);
        assert_eq!(short.filter_length(), 512);
        assert_eq!(short.step_size().to_bits(), 0.3_f32.to_bits());
    }

    #[test]
    fn derived_constants() {
        let aec = SoftwareAECProcessor::new(SoftwareAECProcessor::playback_configuration(48_000.0));
        // 0.05 s at 48 kHz.
        assert_eq!(aec.divergence_reset_samples, 2400);
        // α = 1 - exp(-1 / (48000 · 0.02)), as a Float.
        let alpha = (1.0 - (-1.0_f64 / 960.0).exp()) as f32;
        assert_eq!(aec.env_coeff.to_bits(), alpha.to_bits());
        assert_eq!(aec.weights.len(), 1);
        assert_eq!(aec.weights[0].len(), 4096);

        // A hold shorter than one sample still waits one sample.
        let zero_hold = SoftwareAECProcessor::new(Configuration::new(ConfigurationParameters {
            divergence_reset_hold_sec: 0.0,
            ..Default::default()
        }));
        assert_eq!(zero_hold.divergence_reset_samples, 1);
        assert_eq!(zero_hold.weights.len(), 2);
    }

    #[test]
    #[should_panic(expected = "filterLength must be > 0")]
    fn configuration_refuses_an_empty_filter() {
        Configuration::new(ConfigurationParameters {
            filter_length: 0,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "stepSize must be in (0, 2)")]
    fn configuration_refuses_a_step_size_of_two() {
        Configuration::new(ConfigurationParameters {
            step_size: 2.0,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "stepSize must be in (0, 2)")]
    fn configuration_refuses_a_nan_step_size() {
        Configuration::new(ConfigurationParameters {
            step_size: f32::NAN,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "regularization must be > 0")]
    fn configuration_refuses_zero_regularization() {
        Configuration::new(ConfigurationParameters {
            regularization: 0.0,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "channels must be >= 1")]
    fn configuration_refuses_no_channels() {
        Configuration::new(ConfigurationParameters {
            channels: 0,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "stepMax must be > 0")]
    fn configuration_refuses_zero_step_max() {
        Configuration::new(ConfigurationParameters {
            step_max: 0.0,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "leakage must be in [0, 1)")]
    fn configuration_refuses_full_leakage() {
        Configuration::new(ConfigurationParameters {
            leakage: 1.0,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "ref-activity threshold must be >= 0")]
    fn configuration_refuses_a_negative_activity_threshold() {
        Configuration::new(ConfigurationParameters {
            reference_activity_rms_threshold: -1.0,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "doubleTalkRatio must be > 0")]
    fn configuration_refuses_zero_double_talk_ratio() {
        Configuration::new(ConfigurationParameters {
            double_talk_ratio: 0.0,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "divergence hold must be >= 0")]
    fn configuration_refuses_a_negative_hold() {
        Configuration::new(ConfigurationParameters {
            divergence_reset_hold_sec: -0.1,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "envelope tc must be > 0")]
    fn configuration_refuses_zero_envelope_time() {
        Configuration::new(ConfigurationParameters {
            envelope_time_constant_sec: 0.0,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "limiterCeiling must be in (0, 1]")]
    fn configuration_refuses_a_ceiling_above_one() {
        Configuration::new(ConfigurationParameters {
            limiter_ceiling: 1.5,
            ..Default::default()
        });
    }

    #[test]
    #[should_panic(expected = "limiterKnee must be in [0, limiterCeiling)")]
    fn configuration_refuses_a_knee_at_the_ceiling() {
        Configuration::new(ConfigurationParameters {
            limiter_knee: 0.95,
            ..Default::default()
        });
    }

    #[test]
    fn soft_limit_regions() {
        let c = Configuration::default();
        assert_eq!(SoftwareAECProcessor::soft_limit(&c, 0.5), 0.5);
        assert_eq!(SoftwareAECProcessor::soft_limit(&c, -0.7), -0.7);
        assert_eq!(SoftwareAECProcessor::soft_limit(&c, 3.0), 0.95);
        assert_eq!(SoftwareAECProcessor::soft_limit(&c, -0.95), -0.95);
        let mid = SoftwareAECProcessor::soft_limit(&c, 0.8);
        assert!(mid > 0.7 && mid < 0.95);
        assert_eq!(SoftwareAECProcessor::soft_limit(&c, -0.8), -mid);
    }

    #[test]
    fn empty_input_and_longer_mic() {
        let mut aec =
            SoftwareAECProcessor::new(SoftwareAECProcessor::playback_configuration(48_000.0));
        // No reference: the mic comes back unchanged, nothing is counted.
        assert_eq!(aec.process_aligned(&[0.25, 2.0], &[]), vec![0.25, 2.0]);
        assert_eq!(aec.process_aligned(&[], &[0.1]), Vec::<f32>::new());
        assert_eq!(aec.snapshot_statistics(), AECStatistics::default());
        // A mic longer than the reference: the rest is the mic's, unlimited.
        let out = aec.process_aligned(&[0.25, 2.0, 3.0], &[0.0]);
        assert_eq!(out, vec![0.25, 2.0, 3.0]);
        assert_eq!(aec.snapshot_statistics().samples_processed, 1);
        assert_eq!(aec.snapshot_statistics().updates_skipped_ref_silence, 1);
        // Within the reference, a loud mic is limited.
        assert_eq!(aec.process_aligned(&[2.0], &[0.0]), vec![0.95]);
    }
}
