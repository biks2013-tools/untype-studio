//! Differential test: `ntakker_aec::SoftwareAECProcessor` against the Swift
//! `SoftwareAECProcessor`, sample for sample (`to_bits()` equality).
//!
//! Two checks:
//!
//! * `golden_outputs_are_bit_identical` — always runs. The outputs the
//!   Swift implementation produced for the golden cases are committed under
//!   `tests/fixtures/` (written by `swiftref aec`); the Rust output must
//!   equal them bit for bit, and so must the statistics line.
//! * `swiftref_outputs_are_bit_identical` — runs when the environment
//!   variable `SWIFTREF_BIN` holds the path of the `swiftref` executable
//!   (`test_scripts/swift-reference`); skipped with a printed notice
//!   otherwise. Runs the golden cases and a wider matrix (48 kHz and
//!   16 kHz, every configuration the studio builds, several block sizes,
//!   resets, a reference shorter than the microphone) through `swiftref
//!   aec` and through the Rust port and compares every sample. It also
//!   checks that the committed fixtures are what `swiftref` produces now.
//!
//! To write the fixtures again:
//! `SWIFTREF_BIN=… NTAKKER_AEC_UPDATE_FIXTURES=1 cargo test -p ntakker-aec --test differential`.
//!
//! The test signals are made with integer random numbers and plain `f32`
//! arithmetic only (no library functions), so they are the same everywhere.

use std::path::{Path, PathBuf};
use std::process::Command;

use ntakker_aec::{AECStatistics, Configuration, ConfigurationParameters, SoftwareAECProcessor};

// ---------------------------------------------------------------------
// Test signals
// ---------------------------------------------------------------------

/// A 64-bit linear congruential generator (Knuth's MMIX constants).
struct Lcg(u64);

impl Lcg {
    fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 32) as u32
    }

    /// Uniform in [-1, 1), on a 24-bit grid (exact in `f32`).
    fn next_f32(&mut self) -> f32 {
        ((self.next_u32() >> 8) as f32) / 8_388_608.0 - 1.0
    }

    /// Uniform in `0..bound`.
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u32() as usize) % bound
    }
}

/// Speech-like noise: bursts of band-limited noise (100–200 ms) with short
/// ramps, separated by silent gaps (25–75 ms), each burst at its own level.
fn bursts(seed: u64, len: usize, rate: usize, amplitude: f32) -> Vec<f32> {
    let mut rng = Lcg(seed);
    let mut out = vec![0.0_f32; len];
    let ramp = rate / 200; // 5 ms
    let mut low1 = 0.0_f32;
    let mut low2 = 0.0_f32;
    let mut i = 0;
    while i < len {
        let burst = rate / 10 + rng.below(rate / 10);
        let gap = rate / 40 + rng.below(rate / 20);
        let level = amplitude * (0.4 + 0.6 * (0.5 * (rng.next_f32() + 1.0)));
        for k in 0..burst {
            if i + k >= len {
                break;
            }
            // Two one-pole low-passes over white noise, then gain back up.
            let white = rng.next_f32();
            low1 += 0.35 * (white - low1);
            low2 += 0.35 * (low1 - low2);
            let mut gain = level * 3.0;
            if k < ramp {
                gain *= k as f32 / ramp as f32;
            } else if burst - k <= ramp {
                gain *= (burst - k) as f32 / ramp as f32;
            }
            out[i + k] = gain * low2;
        }
        i += burst + gap;
    }
    out
}

/// The reference through an echo path: delayed and filtered.
fn echo(reference: &[f32], delay: usize, taps: &[(usize, f32)]) -> Vec<f32> {
    let mut out = vec![0.0_f32; reference.len()];
    for (i, sample) in out.iter_mut().enumerate() {
        let mut acc = 0.0_f32;
        for &(offset, gain) in taps {
            if i >= delay + offset {
                acc += gain * reference[i - delay - offset];
            }
        }
        *sample = acc;
    }
    out
}

/// One recording: microphone and reference, `total` frames at `rate`.
///
/// | part of the length | reference | microphone                                   |
/// |--------------------|-----------|----------------------------------------------|
/// | 0.00 – 0.05        | silent    | silent                                       |
/// | 0.05 – 0.40        | bursts    | echo (delayed, filtered reference)           |
/// | 0.40 – 0.55        | bursts    | echo + near-end talk (double talk; the       |
/// |                    |           | second half loud enough for the limiter)     |
/// | 0.55 – 0.65        | silent    | near-end talk only                           |
/// | 0.65 – 0.80        | bursts    | echo                                         |
/// | 0.80 – 0.90        | bursts    | the echo path jumps: inverted, 2.5× louder,  |
/// |                    |           | another delay (provokes the divergence reset)|
/// | 0.90 – 1.00        | bursts    | silent (the filter's output is all residual) |
fn scenario(rate: usize, total: usize, seed: u64) -> (Vec<f32>, Vec<f32>) {
    let at = |fraction_percent: usize| total * fraction_percent / 100;
    let (s1, s2, s3, s4, s5, s6) = (at(5), at(40), at(55), at(65), at(80), at(90));

    let mut reference = bursts(seed, total, rate, 0.25);
    for (i, sample) in reference.iter_mut().enumerate() {
        if i < s1 || (s3..s4).contains(&i) {
            *sample = 0.0;
        }
    }
    let near = bursts(seed ^ 0x9E37_79B9_7F4A_7C15, total, rate, 0.6);

    let delay_a = rate / 200; // 5 ms
    let delay_b = rate / 125; // 8 ms
    let echo_a = echo(
        &reference,
        delay_a,
        &[(0, 0.6), (7, -0.25), (19, 0.12), (45, 0.05)],
    );
    let echo_b = echo(&reference, delay_b, &[(0, -1.5), (3, -0.6), (11, 0.3)]);

    let loud_from = s2 + (s3 - s2) / 2;
    let mut mic = vec![0.0_f32; total];
    for (i, sample) in mic.iter_mut().enumerate() {
        *sample = if i < s1 {
            0.0
        } else if i < s2 {
            echo_a[i]
        } else if i < s3 {
            let talk = if i >= loud_from {
                2.5 * near[i]
            } else {
                near[i]
            };
            echo_a[i] + talk
        } else if i < s4 {
            near[i]
        } else if i < s5 {
            echo_a[i]
        } else if i < s6 {
            echo_b[i]
        } else {
            0.0
        };
    }
    (mic, reference)
}

// ---------------------------------------------------------------------
// Cases
// ---------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Case {
    rate: usize,
    /// One of `swiftref aec --config`: standard, playback, fast, stable.
    config: &'static str,
    block: usize,
    total: usize,
    /// `--reset-at <frame>[:clear]`.
    resets: Vec<(usize, bool)>,
    /// Frames of the reference file; less than `total` leaves the last
    /// microphone frames without a reference.
    reference_len: usize,
}

impl Case {
    fn new(rate: usize, config: &'static str, block: usize, total: usize) -> Self {
        Self {
            rate,
            config,
            block,
            total,
            resets: Vec::new(),
            reference_len: total,
        }
    }

    fn resets(mut self, resets: &[(usize, bool)]) -> Self {
        self.resets = resets.to_vec();
        self
    }

    fn reference_len(mut self, len: usize) -> Self {
        self.reference_len = len;
        self
    }

    fn name(&self) -> String {
        let mut name = format!(
            "r{}-{}-b{}-n{}",
            self.rate, self.config, self.block, self.total
        );
        for (frame, clear) in &self.resets {
            name.push_str(&format!("-reset{frame}{}", if *clear { "c" } else { "" }));
        }
        if self.reference_len != self.total {
            name.push_str(&format!("-ref{}", self.reference_len));
        }
        name
    }

    fn signals(&self) -> (Vec<f32>, Vec<f32>) {
        let seed = 0x0AEC_0000_0000_0000 ^ ((self.rate as u64) << 20) ^ (self.total as u64);
        let (mic, mut reference) = scenario(self.rate, self.total, seed);
        reference.truncate(self.reference_len);
        (mic, reference)
    }

    /// The configurations the studio builds, as `swiftref aec` names them.
    fn configuration(&self) -> Configuration {
        let sample_rate = self.rate as f64;
        match self.config {
            // `Configuration(sampleRate:)`: the live defaults.
            "standard" => Configuration::new(ConfigurationParameters {
                sample_rate,
                ..Default::default()
            }),
            // `playbackConfiguration(sampleRate:)`, which is also what
            // `EchoProcessor.makeCanceller(adaptation: .fast)` builds.
            "playback" | "fast" => SoftwareAECProcessor::playback_configuration(sample_rate),
            // `EchoProcessor.makeCanceller(adaptation: .stable)`.
            "stable" => Configuration::new(ConfigurationParameters {
                filter_length: 4096,
                step_size: 0.05,
                channels: 1,
                sample_rate,
                step_max: 0.05,
                leakage: 1e-6,
                ..Default::default()
            }),
            other => panic!("unknown configuration {other}"),
        }
    }
}

/// The cases whose Swift output is committed under `tests/fixtures/`.
fn golden_cases() -> Vec<Case> {
    vec![
        // The player's block size, the studio's default (fast) tuning.
        Case::new(48_000, "playback", 8192, 36_000),
        // A seek (history cleared) and a delay change (echo path cleared).
        Case::new(48_000, "stable", 4096, 36_000).resets(&[(12_000, false), (24_000, true)]),
        Case::new(48_000, "standard", 480, 24_000),
        Case::new(16_000, "fast", 8192, 24_000),
        // Odd block size; the reference file ends 700 frames early.
        Case::new(16_000, "stable", 333, 16_000).reference_len(15_300),
        Case::new(16_000, "standard", 1024, 16_000),
        // One frame per call, with a reset before the first block.
        Case::new(16_000, "playback", 1, 4_000).resets(&[(0, true), (2_000, false)]),
    ]
}

/// The wider matrix, run only against the `swiftref` executable.
fn matrix_cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for (rate, total) in [(48_000, 72_000), (16_000, 32_000)] {
        for config in ["standard", "playback", "fast", "stable"] {
            for block in [8192, 4096, 1024, 480, 333] {
                cases.push(Case::new(rate, config, block, total));
            }
        }
        for config in ["playback", "stable"] {
            cases.push(Case::new(rate, config, 8192, total).resets(&[
                (total / 3, false),
                (total / 2 + 17, true),
                (total - 5, false),
            ]));
            cases.push(Case::new(rate, config, 8192, total).reference_len(total - 3 * 8192 - 1));
        }
        cases.push(Case::new(rate, "playback", 1, 6_000));
        cases.push(Case::new(rate, "stable", 7, 9_000).resets(&[(4_000, true)]));
    }
    cases
}

// ---------------------------------------------------------------------
// The Rust side — the same block plan as `swiftref aec`
// ---------------------------------------------------------------------

fn clipped(samples: &[f32], start: usize, end: usize) -> &[f32] {
    &samples[start.min(samples.len())..end.min(samples.len())]
}

/// What `swiftref aec` does: blocks of `block` frames, cut short at a
/// reset's frame; the resets of a frame run before the block starting there.
fn run_rust(case: &Case, mic: &[f32], reference: &[f32]) -> (Vec<f32>, String) {
    let mut aec = SoftwareAECProcessor::new(case.configuration());
    let mut cuts: Vec<usize> = case.resets.iter().map(|r| r.0).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = Vec::with_capacity(mic.len());
    let mut position = 0;
    while position < mic.len() {
        let mut end = (position + case.block).min(mic.len());
        if let Some(&cut) = cuts.iter().find(|&&cut| cut > position) {
            end = end.min(cut);
        }
        for &(frame, clear) in &case.resets {
            if frame == position {
                aec.reset_aligned_timeline(clear);
            }
        }
        out.extend(aec.process_aligned(
            clipped(mic, position, end),
            clipped(reference, position, end),
        ));
        position = end;
    }
    (out, statistics_line(&aec.snapshot_statistics()))
}

/// The line `swiftref aec` prints.
fn statistics_line(stats: &AECStatistics) -> String {
    format!(
        "samplesProcessed={} updatesSkippedRefSilence={} updatesSkippedDoubleTalk={} divergenceResets={}",
        stats.samples_processed,
        stats.updates_skipped_ref_silence,
        stats.updates_skipped_double_talk,
        stats.divergence_resets
    )
}

// ---------------------------------------------------------------------
// The Swift side
// ---------------------------------------------------------------------

fn to_bytes(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

fn from_bytes(bytes: &[u8]) -> Vec<f32> {
    let (samples, rest) = bytes.as_chunks::<4>();
    assert!(rest.is_empty(), "not a whole number of Float32 samples");
    samples.iter().map(|c| f32::from_le_bytes(*c)).collect()
}

fn run_swift(swiftref: &Path, case: &Case, mic: &[f32], reference: &[f32]) -> (Vec<f32>, String) {
    let dir = tempfile::tempdir().expect("temporary folder");
    let mic_path = dir.path().join("mic.f32");
    let ref_path = dir.path().join("ref.f32");
    let out_path = dir.path().join("out.f32");
    std::fs::write(&mic_path, to_bytes(mic)).unwrap();
    std::fs::write(&ref_path, to_bytes(reference)).unwrap();

    let mut command = Command::new(swiftref);
    command
        .arg("aec")
        .args(["--rate", &case.rate.to_string()])
        .args(["--config", case.config])
        .args(["--block", &case.block.to_string()])
        .arg(&mic_path)
        .arg(&ref_path)
        .arg(&out_path);
    for (frame, clear) in &case.resets {
        command
            .arg("--reset-at")
            .arg(format!("{frame}{}", if *clear { ":clear" } else { "" }));
    }
    let output = command
        .output()
        .unwrap_or_else(|e| panic!("cannot run {}: {e}", swiftref.display()));
    assert!(
        output.status.success(),
        "swiftref aec failed for {}: {}",
        case.name(),
        String::from_utf8_lossy(&output.stderr)
    );
    let stats = String::from_utf8(output.stdout).unwrap().trim().to_string();
    (from_bytes(&std::fs::read(&out_path).unwrap()), stats)
}

// ---------------------------------------------------------------------
// Comparison
// ---------------------------------------------------------------------

/// `None` when every sample has the same bits; otherwise what differs.
fn difference(rust: &[f32], swift: &[f32]) -> Option<String> {
    if rust.len() != swift.len() {
        return Some(format!(
            "{} samples from Rust, {} from Swift",
            rust.len(),
            swift.len()
        ));
    }
    let mut differing = 0usize;
    let mut first = None;
    let mut max_abs = 0.0_f32;
    for (i, (r, s)) in rust.iter().zip(swift).enumerate() {
        if r.to_bits() != s.to_bits() {
            differing += 1;
            first.get_or_insert(i);
            max_abs = max_abs.max((r - s).abs());
        }
    }
    first.map(|i| {
        format!(
            "{differing} of {} samples differ; first at {i} (Rust {:e} = {:#010x}, Swift {:e} = {:#010x}); \
             largest difference {max_abs:e}",
            rust.len(),
            rust[i],
            rust[i].to_bits(),
            swift[i],
            swift[i].to_bits()
        )
    })
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

fn swiftref_bin() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("SWIFTREF_BIN")?);
    assert!(
        path.is_file(),
        "SWIFTREF_BIN={} is not a file",
        path.display()
    );
    Some(path)
}

fn field(stats: &str, key: &str) -> u64 {
    stats
        .split_whitespace()
        .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('=')?.parse().ok())
        .unwrap_or_else(|| panic!("no {key} in '{stats}'"))
}

// ---------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------

#[test]
fn golden_outputs_are_bit_identical() {
    let update = std::env::var_os("NTAKKER_AEC_UPDATE_FIXTURES").is_some();
    let swiftref = swiftref_bin();
    if update {
        assert!(
            swiftref.is_some(),
            "NTAKKER_AEC_UPDATE_FIXTURES needs SWIFTREF_BIN"
        );
        std::fs::create_dir_all(fixtures_dir()).unwrap();
    }

    let mut failures = Vec::new();
    let (mut silence, mut double_talk, mut resets) = (0, 0, 0);
    for case in golden_cases() {
        let name = case.name();
        let out_path = fixtures_dir().join(format!("{name}.out.f32"));
        let stats_path = fixtures_dir().join(format!("{name}.stats.txt"));
        let (mic, reference) = case.signals();

        if update {
            let (swift_out, swift_stats) =
                run_swift(swiftref.as_deref().unwrap(), &case, &mic, &reference);
            std::fs::write(&out_path, to_bytes(&swift_out)).unwrap();
            std::fs::write(&stats_path, format!("{swift_stats}\n")).unwrap();
            println!("wrote {}", out_path.display());
        }

        let golden_out = from_bytes(&std::fs::read(&out_path).unwrap_or_else(|e| {
            panic!(
                "{}: {e} — write the fixtures (see the top of this file)",
                out_path.display()
            )
        }));
        let golden_stats = std::fs::read_to_string(&stats_path)
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(golden_out.len(), case.total, "{name}: fixture length");

        let (rust_out, rust_stats) = run_rust(&case, &mic, &reference);
        if let Some(what) = difference(&rust_out, &golden_out) {
            failures.push(format!("{name}: {what}"));
        }
        if rust_stats != golden_stats {
            failures.push(format!(
                "{name}: statistics: Rust '{rust_stats}', Swift '{golden_stats}'"
            ));
        }
        // The output is not simply the input: the filter did something.
        assert!(
            difference(&golden_out, &mic).is_some(),
            "{name}: the fixture equals the microphone"
        );

        silence += field(&golden_stats, "updatesSkippedRefSilence");
        double_talk += field(&golden_stats, "updatesSkippedDoubleTalk");
        resets += field(&golden_stats, "divergenceResets");
        println!("{name}: {} samples, {golden_stats}", golden_out.len());
    }
    // Every gate of the filter is reached by the golden cases.
    assert!(
        silence > 0,
        "no golden case reaches the reference-silence gate"
    );
    assert!(
        double_talk > 0,
        "no golden case reaches the double-talk gate"
    );
    assert!(resets > 0, "no golden case reaches the divergence reset");
    assert!(
        failures.is_empty(),
        "not bit-identical with Swift:\n{}",
        failures.join("\n")
    );
}

#[test]
fn swiftref_outputs_are_bit_identical() {
    let Some(swiftref) = swiftref_bin() else {
        println!(
            "SKIPPED: SWIFTREF_BIN is not set — the comparison with a fresh run of the Swift \
             implementation did not run (build test_scripts/swift-reference and set SWIFTREF_BIN \
             to its swiftref executable). The committed Swift outputs are still checked by \
             golden_outputs_are_bit_identical."
        );
        return;
    };

    let golden = golden_cases();
    let golden_count = golden.len();
    let mut failures = Vec::new();
    let mut samples = 0usize;
    let mut count = 0usize;
    for (index, case) in golden.into_iter().chain(matrix_cases()).enumerate() {
        let name = case.name();
        let (mic, reference) = case.signals();
        let (swift_out, swift_stats) = run_swift(&swiftref, &case, &mic, &reference);
        let (rust_out, rust_stats) = run_rust(&case, &mic, &reference);
        assert_eq!(
            swift_out.len(),
            case.total,
            "{name}: swiftref output length"
        );
        if let Some(what) = difference(&rust_out, &swift_out) {
            failures.push(format!("{name}: {what}"));
        }
        if rust_stats != swift_stats {
            failures.push(format!(
                "{name}: statistics: Rust '{rust_stats}', Swift '{swift_stats}'"
            ));
        }
        // The committed fixtures are what Swift produces now.
        if index < golden_count && std::env::var_os("NTAKKER_AEC_UPDATE_FIXTURES").is_none() {
            let fixture = std::fs::read(fixtures_dir().join(format!("{name}.out.f32")))
                .unwrap_or_else(|e| panic!("{name}: fixture: {e}"));
            if let Some(what) = difference(&from_bytes(&fixture), &swift_out) {
                failures.push(format!(
                    "{name}: the committed fixture is not swiftref's output: {what}"
                ));
            }
        }
        samples += swift_out.len();
        count += 1;
        println!("{name}: {swift_stats}");
    }
    println!(
        "{count} cases, {samples} samples compared with {}",
        swiftref.display()
    );
    assert!(
        failures.is_empty(),
        "not bit-identical with Swift:\n{}",
        failures.join("\n")
    );
}

/// The test signals themselves: the parts the scenario promises are there.
#[test]
fn scenario_has_its_parts() {
    for (rate, total) in [(48_000, 36_000), (16_000, 24_000)] {
        let (mic, reference) = scenario(rate, total, 1);
        assert_eq!(mic.len(), total);
        assert_eq!(reference.len(), total);
        let peak = |s: &[f32]| s.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
        let part =
            |s: &[f32], from: usize, to: usize| peak(&s[total * from / 100..total * to / 100]);
        // Silence at the start, on both sides.
        assert_eq!(part(&mic, 0, 5), 0.0);
        assert_eq!(part(&reference, 0, 5), 0.0);
        // Reference well above the activity threshold (3e-3).
        assert!(part(&reference, 5, 40) > 0.05);
        // Loud double talk reaches the limiter's knee (0.7) and ceiling (0.95).
        assert!(part(&mic, 47, 55) > 0.95, "peak {}", part(&mic, 47, 55));
        // Near-end only: the reference is silent.
        assert_eq!(part(&reference, 55, 65), 0.0);
        assert!(part(&mic, 55, 65) > 0.05);
        // The microphone is muted at the end while the reference plays.
        assert_eq!(part(&mic, 90, 100), 0.0);
        assert!(part(&reference, 90, 100) > 0.05);
    }
}
