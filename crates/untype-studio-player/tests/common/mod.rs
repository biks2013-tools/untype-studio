//! Synthetic audio for the tests: WAV files written byte by byte (no
//! framework involved), so the same call always gives the same file.

#![allow(dead_code)]

use std::path::Path;

fn header(tag: u16, rate: u32, channels: u16, bits: u16, data_bytes: u32) -> Vec<u8> {
    let block_align = channels * bits / 8;
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    h.extend_from_slice(b"WAVE");
    h.extend_from_slice(b"fmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&tag.to_le_bytes());
    h.extend_from_slice(&channels.to_le_bytes());
    h.extend_from_slice(&rate.to_le_bytes());
    h.extend_from_slice(&(rate * u32::from(block_align)).to_le_bytes());
    h.extend_from_slice(&block_align.to_le_bytes());
    h.extend_from_slice(&bits.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data_bytes.to_le_bytes());
    h
}

/// A 16-bit PCM WAV; `sample(frame, channel)`.
pub fn write_wav_i16(path: &Path, rate: u32, channels: u16, frames: usize, sample: impl Fn(usize, usize) -> i16) {
    let mut bytes = header(1, rate, channels, 16, (frames * channels as usize * 2) as u32);
    for i in 0..frames {
        for c in 0..channels as usize {
            bytes.extend_from_slice(&sample(i, c).to_le_bytes());
        }
    }
    std::fs::write(path, bytes).expect("WAV written");
}

/// A 32-bit float WAV; `sample(frame, channel)`.
pub fn write_wav_f32(path: &Path, rate: u32, channels: u16, frames: usize, sample: impl Fn(usize, usize) -> f32) {
    let mut bytes = header(3, rate, channels, 32, (frames * channels as usize * 4) as u32);
    for i in 0..frames {
        for c in 0..channels as usize {
            bytes.extend_from_slice(&sample(i, c).to_le_bytes());
        }
    }
    std::fs::write(path, bytes).expect("WAV written");
}

/// Noise in `-amplitude…amplitude`, a pure function of `(seed, i)`
/// (integer arithmetic only).
pub fn noise(seed: u32, i: usize, amplitude: i32) -> i32 {
    let mut x = (i as u32).wrapping_mul(0x9E37_79B9) ^ seed.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    (x % (2 * amplitude as u32 + 1)) as i32 - amplitude
}

/// The "system" side: noise that comes and goes (bursts of 0.3 s every
/// 0.5 s at 16 kHz), so the canceller sees both echo and near-end alone.
pub fn system_sample(i: usize) -> i16 {
    let burst = (i / 4_800) % 5 < 3;
    if burst { noise(11, i, 6_000) as i16 } else { noise(12, i, 40) as i16 }
}

/// The "microphone" side: its own noise plus the system side `delay`
/// frames earlier at half level (the echo).
pub fn microphone_sample(i: usize, delay: usize) -> i16 {
    let echo = if i >= delay { i32::from(system_sample(i - delay)) / 2 } else { 0 };
    (noise(23, i, 2_500) + echo) as i16
}
