//! Port of `Tests/UntypeStudioTests/AskSearchRetranscribeTests.swift`: the
//! suites "EchoDelayEstimator" (`EchoDelayEstimatorTests`) and "Echo
//! filter settings and residual suppression" (`EchoProcessorTests`).

use crate::audio::echo_delay_estimator::EchoDelayEstimator;
use crate::audio::echo_processor::{Adaptation, EchoFilterSettings, EchoProcessor, Suppression};
use crate::audio::residual_echo_suppressor::ResidualEchoSuppressor;

fn lcg(state: &mut u64) -> u64 {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    *state
}

fn noise(n: usize, seed: u64, amp: f32) -> Vec<f32> {
    let mut s = seed;
    (0..n).map(|_| ((lcg(&mut s) >> 40) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * amp).collect()
}

fn power(x: &[f32]) -> f32 {
    x.iter().fold(0f32, |acc, v| acc + v * v) / x.len().max(1) as f32
}

fn db(a: f32, b: f32) -> f32 {
    10.0 * (a / b.max(1e-12)).log10()
}

fn settings(strength: f64, suppression: Suppression, adaptation: Adaptation) -> EchoFilterSettings {
    EchoFilterSettings::new(strength, suppression, adaptation)
}

/// `EchoDelayEstimatorTests.lag`: finds the lag of a delayed envelope; nil for unrelated or silent tracks
#[test]
fn lag() {
    let mut state: u64 = 5;
    let sys: Vec<f32> = (0..20_000).map(|_| (lcg(&mut state) >> 40) as f32 / (1u32 << 24) as f32).collect();
    let mut mic = vec![0f32; 120];
    mic.extend(sys[..sys.len() - 120].iter().map(|v| v * 0.4));
    assert_eq!(EchoDelayEstimator::estimate(&mic, &sys), Some(0.12));
    assert_eq!(EchoDelayEstimator::estimate(&vec![0f32; 20_000], &sys), None);
}

/// with no echo estimate the suppressor reconstructs its input, 512 samples late
#[test]
fn reconstruction() {
    let x = noise(20_000, 1, 0.4);
    let mut res = ResidualEchoSuppressor::new(1.6, 0.08);
    let mut out: Vec<f32> = Vec::new();
    for i in (0..x.len()).step_by(3_000) {
        let j = x.len().min(i + 3_000);
        out.extend(res.process(&x[i..j], &vec![0f32; j - i]));
    }
    assert_eq!(out.len(), x.len());
    let err = (1_024..x.len()).map(|i| (out[i] - x[i - 512]).abs()).fold(0f32, f32::max);
    assert!(err < 1e-4, "max reconstruction error {err}");
}

/// a residual that follows the echo estimate is suppressed
#[test]
fn suppresses() {
    let echo = noise(48_000, 2, 0.4);
    let residual: Vec<f32> = echo.iter().map(|v| v * 0.2).collect();
    let mut res = ResidualEchoSuppressor::new(1.6, 0.08);
    let out = res.process(&residual, &echo);
    assert!(db(power(&residual[10_000..]), power(&out[10_000..])) > 10.0);
}

/// strength 0 returns the mic, 0.5 sits halfway
#[test]
fn strength() {
    let (rate, delay) = (16_000.0, 80);
    let reference = noise(32_000, 3, 0.3);
    let mic: Vec<f32> = (0..reference.len()).map(|i| if i >= delay { 0.5 * reference[i - delay] } else { 0.0 }).collect();
    let mut zero = EchoProcessor::new(rate, settings(0.0, Suppression::Off, Adaptation::Fast));
    assert_eq!(zero.process(&mic, &reference, true), mic);
    let mut full = EchoProcessor::new(rate, settings(1.0, Suppression::Off, Adaptation::Fast));
    let mut half = EchoProcessor::new(rate, settings(0.5, Suppression::Off, Adaptation::Fast));
    let (f, h) = (full.process(&mic, &reference, true), half.process(&mic, &reference, true));
    let err = (0..mic.len()).map(|i| (h[i] - (0.5 * mic[i] + 0.5 * f[i])).abs()).fold(0f32, f32::max);
    assert!(err < 1e-5);
}

/// on a distorted echo, high suppression removes more than the canceller alone
#[test]
fn nonlinear_echo() {
    let (rate, delay) = (16_000.0, 80);
    let reference = noise(16_000 * 10, 4, 0.5);
    // Loudspeaker distortion: the canceller can only model the linear part.
    let mic: Vec<f32> =
        (0..reference.len()).map(|i| if i >= delay { 0.5 * (2.5 * reference[i - delay]).tanh() } else { 0.0 }).collect();
    let run = |s: Suppression| -> f32 {
        let mut p = EchoProcessor::new(rate, settings(1.0, s, Adaptation::Fast));
        let mut out: Vec<f32> = Vec::new();
        for i in (0..mic.len()).step_by(4_096) {
            let j = mic.len().min(i + 4_096);
            out.extend(p.process(&mic[i..j], &reference[i..j], true));
        }
        let tail = (mic.len() - 32_000)..mic.len();
        db(power(&mic[tail.clone()]), power(&out[tail]))
    };
    let (off, high, low) = (run(Suppression::Off), run(Suppression::High), run(Suppression::Low));
    assert!(high > off + 3.0, "off {off} dB, low {low} dB, high {high} dB");
    assert!(low > off, "off {off} dB, low {low} dB");
}

/// local speech over the echo keeps most of its level with suppression
#[test]
fn double_talk() {
    let (rate, delay) = (16_000.0f64, 80);
    let reference = noise(16_000 * 10, 6, 0.3);
    let echo: Vec<f32> = (0..reference.len()).map(|i| if i >= delay { 0.3 * reference[i - delay] } else { 0.0 }).collect();
    // A 300 Hz tone stands in for local speech in the last 3 s, over the echo.
    let speech: Vec<f32> = (0..reference.len())
        .map(|i| if i >= 16_000 * 7 { 0.3 * (i as f32 * 2.0 * crate::audio::residual_echo_suppressor::SWIFT_FLOAT_PI * 300.0 / rate as f32).sin() } else { 0.0 })
        .collect();
    let mic: Vec<f32> = echo.iter().zip(&speech).map(|(a, b)| a + b).collect();
    for (s, max_loss) in [(Suppression::Low, 1.5f32), (Suppression::High, 3.0f32)] {
        let mut p = EchoProcessor::new(rate, settings(1.0, s, Adaptation::Fast));
        let mut out: Vec<f32> = Vec::new();
        for i in (0..mic.len()).step_by(4_096) {
            let j = mic.len().min(i + 4_096);
            out.extend(p.process(&mic[i..j], &reference[i..j], true));
        }
        // Speech level: correlate the output with the tone (delayed by the latency).
        let lat = p.latency();
        let range = (16_000 * 8)..(mic.len() - lat);
        let num = range.clone().fold(0f32, |acc, i| acc + out[i + lat] * speech[i]);
        let den = range.fold(0f32, |acc, i| acc + speech[i] * speech[i]);
        let loss = -20.0 * (num / den).max(1e-6).log10();
        assert!(loss < max_loss, "{s:?}: speech level down {loss} dB");
    }
}

/// stable adaptation still converges, more slowly than fast
#[test]
fn adaptation() {
    let (rate, delay) = (16_000.0, 80);
    let reference = noise(16_000 * 3, 5, 0.3);
    let mic: Vec<f32> = (0..reference.len()).map(|i| if i >= delay { 0.5 * reference[i - delay] } else { 0.0 }).collect();
    let reduction = |a: Adaptation| -> f32 {
        let mut p = EchoProcessor::new(rate, settings(1.0, Suppression::Off, a));
        let out = p.process(&mic, &reference, true);
        let tail = 32_000..mic.len();
        db(power(&mic[tail.clone()]), power(&out[tail]))
    };
    let (fast, stable) = (reduction(Adaptation::Fast), reduction(Adaptation::Stable));
    assert!(stable > 3.0, "stable {stable} dB");
    assert!(fast > stable, "fast {fast} dB vs stable {stable} dB after 2 s");
}
