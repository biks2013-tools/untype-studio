//! Port of `Tests/UntypeStudioTests/StudioTestSupport.swift` (`StudioFixtures`).
//!
//! Compiled for this crate's tests and, for other crates' tests, with the
//! `test-support` feature.

use std::path::{Path, PathBuf};

use apple_av::format::{
    AUDIO_FORMAT_LINEAR_PCM, AV_FORMAT_ID_KEY, AV_LINEAR_PCM_BIT_DEPTH_KEY, AV_LINEAR_PCM_IS_BIG_ENDIAN_KEY,
    AV_LINEAR_PCM_IS_FLOAT_KEY, AV_NUMBER_OF_CHANNELS_KEY, AV_SAMPLE_RATE_KEY, AudioSettings, CommonFormat, SettingValue,
};
use apple_av::{AudioFile, PcmBuffer};
use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, Uuid};
use ntakker_core::{SourceTag, TranscriptSegment};

pub struct StudioFixtures;

impl StudioFixtures {
    /// A new folder in the temporary directory (never the user's library).
    pub fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("untype-studio-tests-{name}-{}", Uuid::new().uuid_string()));
        std::fs::create_dir_all(&dir).expect("temporary folder");
        // As Swift's `URL` for it reads: `/var` is a link to `/private/var`.
        dir
    }

    pub fn touch(url: &Path, text: &str) {
        std::fs::create_dir_all(nf::deleting_last_path_component(url)).expect("parent folder");
        std::fs::write(url, text.as_bytes()).expect("file written");
    }

    /// The Swift default of `writeWAV`'s `sample`.
    pub fn default_sample(i: usize) -> f32 {
        (i as f32 * 0.05).sin() * 0.5
    }

    /// A mono 16-bit WAV at `rate`, filled by `sample(i)` in -1…1.
    pub fn write_wav(url: &Path, seconds: f64, rate: f64, channels: u32, sample: impl Fn(usize) -> f32) {
        Self::write_wav_frames(url, (seconds * rate) as usize, rate, channels, sample);
    }

    /// `write_wav` for a number of frames.
    pub fn write_wav_frames(url: &Path, total: usize, rate: f64, channels: u32, sample: impl Fn(usize) -> f32) {
        let settings = AudioSettings::from_pairs(&[
            (AV_FORMAT_ID_KEY, SettingValue::Int(AUDIO_FORMAT_LINEAR_PCM)),
            (AV_SAMPLE_RATE_KEY, SettingValue::Float(rate)),
            (AV_NUMBER_OF_CHANNELS_KEY, SettingValue::Int(i64::from(channels))),
            (AV_LINEAR_PCM_BIT_DEPTH_KEY, SettingValue::Int(16)),
            (AV_LINEAR_PCM_IS_FLOAT_KEY, SettingValue::Bool(false)),
            (AV_LINEAR_PCM_IS_BIG_ENDIAN_KEY, SettingValue::Bool(false)),
        ]);
        let mut file = AudioFile::for_writing(url, &settings, CommonFormat::Float32, false).expect("file for writing");
        let mut buf = PcmBuffer::new(&file.processing_format(), total as u32).expect("buffer");
        buf.set_frame_length(total as u32);
        for c in 0..channels as usize {
            let channel = buf.float_channel_mut(c).expect("float channel");
            for (i, value) in channel.iter_mut().enumerate().take(total) {
                *value = sample(i);
            }
        }
        file.write(&buf).expect("samples written");
    }

    /// `writeWAV(url, seconds:)` with Swift's defaults (16 kHz, mono, a sine).
    pub fn write_wav_default(url: &Path, seconds: f64) {
        Self::write_wav(url, seconds, 16_000.0, 1, Self::default_sample);
    }

    /// `segment(_:at:duration:model:source:speaker:)`.
    pub fn segment(
        text: &str,
        at: Timestamp,
        duration: Option<f64>,
        model: Option<&str>,
        source: SourceTag,
        speaker: Option<&str>,
    ) -> TranscriptSegment {
        let mut segment = TranscriptSegment::new(at, text, source);
        segment.model = model.map(str::to_string);
        segment.duration_sec = duration;
        segment.speaker = speaker.map(str::to_string);
        segment
    }

    /// `segment(text, at: ts)` with Swift's defaults (2 s, "soniox", microphone, no speaker).
    pub fn segment_at(text: &str, at: Timestamp) -> TranscriptSegment {
        Self::segment(text, at, Some(2.0), Some("soniox"), SourceTag::Microphone, None)
    }
}
