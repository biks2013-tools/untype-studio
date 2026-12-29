//! The line `SoftwareAECProcessor.init` logs: same text, level and logger
//! name as Swift. The expected texts are what the Swift implementation
//! wrote (`swiftref aec`, standard error) for the same configurations.

use std::sync::Mutex;

use log::{Level, Log, Metadata, Record};
use ntakker_aec::{Configuration, ConfigurationParameters, SoftwareAECProcessor};

struct Capture(Mutex<Vec<(Level, String, String)>>);

impl Log for Capture {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }

    fn log(&self, record: &Record) {
        self.0.lock().unwrap().push((
            record.level(),
            record.target().to_string(),
            record.args().to_string(),
        ));
    }

    fn flush(&self) {}
}

static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));

#[test]
fn initialisation_line_is_swifts() {
    log::set_logger(&CAPTURE).unwrap();
    log::set_max_level(log::LevelFilter::Trace);

    // `Configuration()`.
    SoftwareAECProcessor::new(Configuration::default());
    // `playbackConfiguration(sampleRate: 16000)`.
    SoftwareAECProcessor::new(SoftwareAECProcessor::playback_configuration(16_000.0));
    // `EchoProcessor.makeCanceller(sampleRate: 44100, adaptation: .stable)`.
    SoftwareAECProcessor::new(Configuration::new(ConfigurationParameters {
        filter_length: 4096,
        step_size: 0.05,
        channels: 1,
        sample_rate: 44_100.0,
        step_max: 0.05,
        leakage: 1e-6,
        ..Default::default()
    }));

    let lines = CAPTURE.0.lock().unwrap();
    let expected = [
        "SoftwareAECProcessor v5 (plan-014: PTS-aligned NLMS + ref-activity gate + double-talk detector + divergence reset + soft limiter) initialised: filterLength=4096 (~85 ms) μ=0.01 reg=0.01 stepMax=0.001 leak=1e-05 refActivityRMS=0.003 doubleTalkRatio=4.0 divergenceHold=50 ms envelopeTC=20 ms limiterKnee=0.7 limiterCeiling=0.95 channels=2 sampleRate=48000.0 ringCapacity=16384",
        "SoftwareAECProcessor v5 (plan-014: PTS-aligned NLMS + ref-activity gate + double-talk detector + divergence reset + soft limiter) initialised: filterLength=4096 (~256 ms) μ=0.3 reg=0.01 stepMax=1.0 leak=1e-06 refActivityRMS=0.003 doubleTalkRatio=4.0 divergenceHold=50 ms envelopeTC=20 ms limiterKnee=0.7 limiterCeiling=0.95 channels=1 sampleRate=16000.0 ringCapacity=16384",
        "SoftwareAECProcessor v5 (plan-014: PTS-aligned NLMS + ref-activity gate + double-talk detector + divergence reset + soft limiter) initialised: filterLength=4096 (~92 ms) μ=0.05 reg=0.01 stepMax=0.05 leak=1e-06 refActivityRMS=0.003 doubleTalkRatio=4.0 divergenceHold=50 ms envelopeTC=20 ms limiterKnee=0.7 limiterCeiling=0.95 channels=1 sampleRate=44100.0 ringCapacity=16384",
    ];
    assert_eq!(lines.len(), expected.len());
    for ((level, target, text), want) in lines.iter().zip(expected) {
        assert_eq!(*level, Level::Info);
        assert_eq!(target, "ntakker-cli.aec");
        assert_eq!(text, want);
    }
}
