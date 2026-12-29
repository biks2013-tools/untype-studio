//! Port of `Sources/NtakkerCore/Transcription/AudioWAVEncoder.swift`.

use crate::transcription::pcm_convert::PCMConvert;

pub struct AudioWAVEncoder;

impl AudioWAVEncoder {
    /// `encode(samples:)` at the Swift default sample rate, 16 kHz.
    pub fn encode(samples: &[f32]) -> Vec<u8> {
        Self::encode_with_sample_rate(samples, 16_000)
    }

    /// A 16-bit mono PCM WAV file holding `samples`. (Like the Swift
    /// integer conversions, a sample rate or length that does not fit the
    /// header's 32-bit fields stops the program.)
    pub fn encode_with_sample_rate(samples: &[f32], sample_rate: i64) -> Vec<u8> {
        let bits_per_sample: u16 = 16;
        let channels: u16 = 1;
        let sample_rate = u32::try_from(sample_rate).expect("sample rate fits UInt32");
        let byte_rate = sample_rate
            .checked_mul(channels as u32)
            .and_then(|v| v.checked_mul((bits_per_sample / 8) as u32))
            .expect("byte rate fits UInt32");
        let block_align = channels * (bits_per_sample / 8);
        let data_size = u32::try_from(samples.len() * 2).expect("data size fits UInt32");
        let chunk_size = 36u32.checked_add(data_size).expect("chunk size fits UInt32");

        let mut out: Vec<u8> = Vec::with_capacity(44 + data_size as usize);

        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&chunk_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");

        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&bits_per_sample.to_le_bytes());

        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_size.to_le_bytes());

        // One vDSP-vectorised conversion + one bulk append.
        out.extend_from_slice(&PCMConvert::float_to_int16_le(samples));

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_and_samples() {
        let wav = AudioWAVEncoder::encode(&[0.0, 1.0, -1.0]);
        assert_eq!(wav.len(), 44 + 6);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 36 + 6);
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(wav[16..20].try_into().unwrap()), 16);
        assert_eq!(u16::from_le_bytes(wav[20..22].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 32_000);
        assert_eq!(u16::from_le_bytes(wav[32..34].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 6);
        assert_eq!(&wav[44..], [0, 0, 0xFF, 0x7F, 0x01, 0x80]);
    }

    #[test]
    fn empty_input_is_a_bare_header() {
        let wav = AudioWAVEncoder::encode_with_sample_rate(&[], 48_000);
        assert_eq!(wav.len(), 44);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 48_000);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 96_000);
    }
}
