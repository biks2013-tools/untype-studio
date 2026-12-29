//! Shared by the integration tests: the deterministic test signal (the
//! same integer arithmetic as `reference/av_reference.swift`), the
//! settings dictionaries, and checksums.

#![allow(dead_code)]

use std::path::Path;

use apple_av::format::{
    AUDIO_FORMAT_LINEAR_PCM, AUDIO_FORMAT_MPEG4_AAC, AV_ENCODER_BIT_RATE_KEY, AV_FORMAT_ID_KEY,
    AV_LINEAR_PCM_BIT_DEPTH_KEY, AV_LINEAR_PCM_IS_BIG_ENDIAN_KEY, AV_LINEAR_PCM_IS_FLOAT_KEY,
    AV_LINEAR_PCM_IS_NON_INTERLEAVED, AV_NUMBER_OF_CHANNELS_KEY, AV_SAMPLE_RATE_KEY,
};
use apple_av::{AudioFile, AudioSettings, CommonFormat, PcmBuffer, SettingValue};
use sha2::{Digest, Sha256};

/// `count` samples of channel `channel` from sample `start`.
pub fn synth(start: usize, count: usize, channel: usize) -> Vec<f32> {
    let period = 100 + 37 * channel;
    let half = period / 2;
    (0..count)
        .map(|k| {
            let i = start + k;
            let mut x = (i as u32)
                .wrapping_mul(2_654_435_761)
                .wrapping_add((channel as u32).wrapping_mul(40_503))
                .wrapping_add(12_345);
            x ^= x >> 15;
            x = x.wrapping_mul(2_246_822_519);
            x ^= x >> 13;
            let noise = ((x % 2001) as i32 - 1000) as f32 / 8000.0;
            let ph = i % period;
            let tri = (if ph < half { ph } else { period - ph }) as f32 / half as f32 - 0.5;
            tri * 0.8 + noise
        })
        .collect()
}

pub fn pcm_settings(rate: f64, channels: i64, bits: i64, float: bool) -> AudioSettings {
    AudioSettings::from_pairs(&[
        (AV_FORMAT_ID_KEY, SettingValue::Int(AUDIO_FORMAT_LINEAR_PCM)),
        (AV_SAMPLE_RATE_KEY, SettingValue::Float(rate)),
        (AV_NUMBER_OF_CHANNELS_KEY, SettingValue::Int(channels)),
        (AV_LINEAR_PCM_BIT_DEPTH_KEY, SettingValue::Int(bits)),
        (AV_LINEAR_PCM_IS_FLOAT_KEY, SettingValue::Bool(float)),
        (AV_LINEAR_PCM_IS_BIG_ENDIAN_KEY, SettingValue::Bool(false)),
        (AV_LINEAR_PCM_IS_NON_INTERLEAVED, SettingValue::Bool(false)),
    ])
}

pub fn aac_settings(rate: f64, channels: i64) -> AudioSettings {
    AudioSettings::from_pairs(&[
        (AV_FORMAT_ID_KEY, SettingValue::Int(AUDIO_FORMAT_MPEG4_AAC)),
        (AV_SAMPLE_RATE_KEY, SettingValue::Float(rate)),
        (AV_NUMBER_OF_CHANNELS_KEY, SettingValue::Int(channels)),
        (AV_ENCODER_BIT_RATE_KEY, SettingValue::Int(64_000 * channels)),
    ])
}

/// Write `frames` frames of the test signal, 65536 at a time.
pub fn write_synth(path: &Path, settings: &AudioSettings, channels: usize, frames: usize) -> apple_av::Result<()> {
    let mut file = AudioFile::for_writing(path, settings, CommonFormat::Float32, false)?;
    let mut buffer = PcmBuffer::new(&file.processing_format(), 65_536).expect("buffer");
    let mut at = 0;
    while at < frames {
        let n = (frames - at).min(65_536);
        buffer.set_frame_length(n as u32);
        for c in 0..channels {
            buffer.float_channel_mut(c).expect("float data").copy_from_slice(&synth(at, n, c));
        }
        file.write(&buffer)?;
        at += n;
    }
    Ok(())
}

/// Raw little-endian Float32 samples: their SHA-256 and the bytes.
#[derive(Default)]
pub struct SampleHasher(Vec<u8>);

impl SampleHasher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, samples: &[f32]) {
        self.0.reserve(samples.len() * 4);
        for s in samples {
            self.0.extend_from_slice(&s.to_le_bytes());
        }
    }

    /// Every channel of the buffer, one after the other.
    pub fn add_buffer(&mut self, buffer: &PcmBuffer) {
        for c in 0..buffer.format().channel_count() as usize {
            self.add(buffer.float_channel(c).expect("float data"));
        }
    }

    pub fn done(&self) -> String {
        hex(&Sha256::digest(&self.0))
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn file_sha(path: &Path) -> String {
    match std::fs::read(path) {
        Ok(data) => hex(&Sha256::digest(&data)),
        Err(_) => "unreadable".to_owned(),
    }
}

/// Every sample of every channel of a file, read in one go.
pub fn read_all_channels(path: &Path) -> Vec<Vec<f32>> {
    let mut file = AudioFile::for_reading(path).expect("open");
    let format = file.processing_format();
    let channels = format.channel_count() as usize;
    let mut out = vec![Vec::new(); channels];
    let mut buffer = PcmBuffer::new(&format, 32_768).expect("buffer");
    while file.frame_position() < file.length() {
        file.read(&mut buffer).expect("read");
        if buffer.frame_length() == 0 {
            break;
        }
        for (c, samples) in out.iter_mut().enumerate() {
            samples.extend_from_slice(buffer.float_channel(c).expect("float data"));
        }
    }
    out
}
