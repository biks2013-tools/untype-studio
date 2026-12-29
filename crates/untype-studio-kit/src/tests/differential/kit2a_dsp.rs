//! `swiftref kit2a-dsp`: `EchoProcessor` (every combination of suppression,
//! adaptation and strength, with resets, updates and stretches without
//! output, at 48 kHz and 16 kHz, in blocks of 8192 and of odd sizes),
//! `ResidualEchoSuppressor` alone, `EchoDelayEstimator.estimate(mic:system:)`
//! and `WaveformPeaks.combined` — on signals the cases describe, which both
//! sides compute to the same bits. Outputs are compared by the SHA-256 of
//! their samples' bits, and about 64 samples each (to show where they part).

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Diff, Work, arr, bits, bits32, fixtures, reference, s};
use crate::audio::echo_cleaner::EchoCleaner;
use crate::audio::echo_delay_estimator::EchoDelayEstimator;
use crate::audio::echo_processor::{Adaptation, EchoFilterSettings, EchoProcessor, Suppression};
use crate::audio::residual_echo_suppressor::ResidualEchoSuppressor;
use crate::audio::waveform_peaks::WaveformPeaks;

// The C library's functions, which Swift's `sinf` / `tanhf` are.
unsafe extern "C" {
    safe fn sinf(x: f32) -> f32;
    safe fn tanhf(x: f32) -> f32;
}

fn int(v: &Value) -> usize {
    v.as_u64().unwrap_or_else(|| panic!("expected a whole number: {v}")) as usize
}

fn float(v: &Value) -> f32 {
    v.as_f64().unwrap_or_else(|| panic!("expected a number: {v}")) as f32
}

/// The samples a signal description stands for (`Kit2a.signal` of swiftref).
pub(super) fn signal(v: &Value) -> Vec<f32> {
    match s(&v["kind"]) {
        "noise" => {
            let mut state = v["seed"].as_u64().expect("seed");
            let amp = float(&v["amp"]);
            (0..int(&v["n"]))
                .map(|_| {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    let unit = (state >> 40) as f32 / (1u32 << 24) as f32;
                    (unit * 2.0 - 1.0) * amp
                })
                .collect()
        }
        "zeros" => vec![0.0; int(&v["n"])],
        "tone" => {
            let (step, amp) = (float(&v["step"]), float(&v["amp"]));
            (0..int(&v["n"])).map(|i| sinf(i as f32 * step) * amp).collect()
        }
        "delayed" => {
            let x = signal(&v["of"]);
            let (delay, gain) = (int(&v["delay"]), float(&v["gain"]));
            (0..x.len()).map(|i| if i >= delay { gain * x[i - delay] } else { 0.0 }).collect()
        }
        "sum" => {
            let (a, b) = (signal(&v["a"]), signal(&v["b"]));
            a.iter().zip(&b).map(|(x, y)| x + y).collect()
        }
        "gated" => {
            let x = signal(&v["of"]);
            let (period, on) = (int(&v["period"]), int(&v["on"]));
            (0..x.len()).map(|i| if i % period < on { x[i] } else { 0.0 }).collect()
        }
        "tanh" => {
            let x = signal(&v["of"]);
            let (drive, gain) = (float(&v["drive"]), float(&v["gain"]));
            x.iter().map(|v| gain * tanhf(drive * v)).collect()
        }
        other => panic!("unknown kind of signal: {other}"),
    }
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// `Kit2a.summary` of swiftref.
pub(super) fn summary(x: &[f32]) -> Value {
    let bytes: Vec<u8> = x.iter().flat_map(|v| v.to_bits().to_le_bytes()).collect();
    let step = (x.len() / 64).max(1);
    let probe: Vec<String> = x.iter().step_by(step).map(|v| bits32(*v)).collect();
    json!({"count": x.len(), "sha256": sha256_hex(&bytes), "probe": probe})
}

pub(super) fn echo_settings(v: &Value) -> EchoFilterSettings {
    EchoFilterSettings::new(
        v["strength"].as_f64().expect("strength"),
        Suppression::from_raw_value(s(&v["suppression"])).expect("suppression"),
        Adaptation::from_raw_value(s(&v["adaptation"])).expect("adaptation"),
    )
}

/// `BlockPlan.forEachBlock` of swiftref: blocks of up to `block` frames, cut short at each of `cuts`.
fn blocks(total: usize, block: usize, cuts: &[usize]) -> Vec<(usize, usize)> {
    let mut cuts: Vec<usize> = cuts.iter().copied().filter(|c| *c < total).collect();
    cuts.sort();
    cuts.dedup();
    let mut out = Vec::new();
    let (mut position, mut next_cut) = (0, 0);
    while position < total {
        while next_cut < cuts.len() && cuts[next_cut] <= position {
            next_cut += 1;
        }
        let mut end = (position + block).min(total);
        if next_cut < cuts.len() {
            end = end.min(cuts[next_cut]);
        }
        out.push((position, end));
        position = end;
    }
    out
}

/// `slice` of swiftref: the part of `samples` in `start..end`, clipped to what exists.
fn slice(samples: &[f32], start: usize, end: usize) -> &[f32] {
    &samples[start.min(samples.len())..end.min(samples.len())]
}

fn by_name<'a>(results: &'a Value, name: &str) -> &'a Value {
    arr(results).iter().find(|r| s(&r["name"]) == name).unwrap_or_else(|| panic!("no Swift result named {name}"))
}

fn cases() -> Value {
    let path = fixtures().join("kit2a-dsp.cases.json");
    serde_json::from_slice(&std::fs::read(&path).expect("the cases")).expect("JSON")
}

#[test]
fn kit2a_echo_processor() {
    let swift = reference("kit2a-dsp", "kit2a-dsp", "kit2a-dsp", Work::None, &[]);
    let cases = cases();
    let mut diff = Diff::default();
    for case in arr(&cases["processor"]) {
        let name = s(&case["name"]);
        let (mic, reference) = (signal(&case["mic"]), signal(&case["ref"]));
        let events = arr(&case["events"]);
        let silent: Vec<(usize, usize)> = arr(&case["no_output"]).iter().map(|p| (int(&p[0]), int(&p[1]))).collect();
        let mut cuts: Vec<usize> = events.iter().map(|e| int(&e["at"])).collect();
        cuts.extend(silent.iter().flat_map(|r| [r.0, r.1]));
        let mut processor = EchoProcessor::new(case["rate"].as_f64().expect("rate"), echo_settings(&case["settings"]));
        let mut out: Vec<f32> = Vec::with_capacity(mic.len());
        for (start, end) in blocks(mic.len(), int(&case["block"]), &cuts) {
            for event in events.iter().filter(|e| int(&e["at"]) == start) {
                match s(&event["do"]) {
                    "update" => processor.update(echo_settings(&event["settings"])),
                    "reset" => processor.reset_timeline(),
                    "clear" => processor.reset_echo_path(),
                    other => panic!("unknown event: {other}"),
                }
            }
            let produce = !silent.iter().any(|r| start >= r.0 && start < r.1);
            out.extend(processor.process(slice(&mic, start, end), slice(&reference, start, end), produce));
        }
        let expected = by_name(&swift["processor"], name);
        diff.eq(|| format!("{name}: latency"), json!(processor.latency()), expected["latency"].clone());
        diff.eq_json(|| format!("{name}: output"), summary(&out), expected["out"].clone());
    }
    diff.finish(2 * 83);
}

#[test]
fn kit2a_residual_echo_suppressor() {
    let swift = reference("kit2a-dsp", "kit2a-dsp", "kit2a-dsp", Work::None, &[]);
    let cases = cases();
    let mut diff = Diff::default();
    for case in arr(&cases["suppressor"]) {
        let name = s(&case["name"]);
        let (output, echo) = (signal(&case["output"]), signal(&case["echo"]));
        let resets: Vec<usize> = arr(&case["reset_at"]).iter().map(int).collect();
        let mut suppressor = ResidualEchoSuppressor::new(float(&case["over"]), float(&case["floor"]));
        let mut out: Vec<f32> = Vec::new();
        for (start, end) in blocks(output.len(), int(&case["block"]), &resets) {
            if resets.contains(&start) {
                suppressor.reset();
            }
            out.extend(suppressor.process(slice(&output, start, end), slice(&echo, start, end)));
        }
        let expected = by_name(&swift["suppressor"], name);
        diff.eq(|| format!("{name}: latency"), json!(suppressor.latency()), expected["latency"].clone());
        diff.eq_json(|| format!("{name}: output"), summary(&out), expected["out"].clone());
    }
    diff.finish(2 * 10);
}

#[test]
fn kit2a_echo_delay_estimate_and_combined_peaks() {
    let swift = reference("kit2a-dsp", "kit2a-dsp", "kit2a-dsp", Work::None, &[]);
    let cases = cases();
    let mut diff = Diff::default();
    for case in arr(&cases["delay"]) {
        let name = s(&case["name"]);
        let lag = EchoDelayEstimator::estimate(&signal(&case["mic"]), &signal(&case["system"]));
        diff.eq(
            || format!("{name}: lag"),
            lag.map(|l| json!(bits(l))).unwrap_or(Value::Null),
            by_name(&swift["delay"], name)["lag"].clone(),
        );
    }
    for case in arr(&cases["combined"]) {
        let name = s(&case["name"]);
        let parts: Vec<WaveformPeaks> = arr(&case["parts"])
            .iter()
            .map(|p| WaveformPeaks::new(arr(&p["peaks"]).iter().map(float).collect(), p["duration"].as_f64().expect("duration")))
            .collect();
        let c = WaveformPeaks::combined(&parts);
        let expected = by_name(&swift["combined"], name);
        diff.eq(
            || format!("{name}: peaks"),
            json!(c.peaks.iter().map(|p| bits32(*p)).collect::<Vec<_>>()),
            expected["peaks"].clone(),
        );
        diff.eq(|| format!("{name}: duration"), json!(bits(c.duration)), expected["duration"].clone());
    }
    let constants = &swift["constants"];
    diff.eq(|| "maxLagMs".into(), json!(EchoDelayEstimator::MAX_LAG_MS), constants["maxLagMs"].clone());
    diff.eq(|| "referenceMargin".into(), json!(bits(EchoDelayEstimator::REFERENCE_MARGIN)), constants["referenceMargin"].clone());
    diff.eq(|| "warmUpSeconds".into(), json!(bits(EchoCleaner::WARM_UP_SECONDS)), constants["warmUpSeconds"].clone());
    diff.eq(|| "frameSize".into(), json!(ResidualEchoSuppressor::FRAME_SIZE), constants["frameSize"].clone());
    diff.eq(|| "hop".into(), json!(ResidualEchoSuppressor::HOP), constants["hop"].clone());
    diff.finish(16 + 10 + 5);
}
