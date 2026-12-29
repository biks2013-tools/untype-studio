//! Port of `Sources/NtakkerCore/Transcription/PCMConvert.swift`.
//!
//! The ONE place Float32 ↔ Int16 PCM conversion happens in the
//! transcription subsystem. vDSP-backed (vectorised) and pins ONE
//! documented convention:
//!
//!   * Float → Int16: clamp to [-1, 1], scale by 32 767 (symmetric), round
//!     to nearest. +1.0 → 32 767, -1.0 → -32 767.
//!   * Int16 → Float: divide by 32 768 — the exact inverse Apple's own
//!     converters use; Int16.min → -1.0, Int16.max → +0.99997.
//!
//! Layout: little-endian, the native byte order on every supported
//! platform (arm64 / x86_64).
//!
//! The same Accelerate functions as the Swift code are called, so results
//! are bit-identical.

type VDSPLength = usize;
type VDSPStride = isize;

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vDSP_vclip(a: *const f32, ia: VDSPStride, b: *const f32, c: *const f32, d: *mut f32, id: VDSPStride, n: VDSPLength);
    fn vDSP_vsmul(a: *const f32, ia: VDSPStride, b: *const f32, c: *mut f32, ic: VDSPStride, n: VDSPLength);
    fn vDSP_vfixr16(a: *const f32, ia: VDSPStride, c: *mut i16, ic: VDSPStride, n: VDSPLength);
    fn vDSP_vflt16(a: *const i16, ia: VDSPStride, c: *mut f32, ic: VDSPStride, n: VDSPLength);
}

/// vDSP-backed Float32 ↔ Int16 PCM conversion. Stateless.
pub struct PCMConvert;

impl PCMConvert {
    /// Float32 `[-1, 1]` mono samples → little-endian Int16 bytes. Clamps,
    /// scales by 32 767, rounds to nearest.
    pub fn float_to_int16_le(samples: &[f32]) -> Vec<u8> {
        let ints = Self::float_to_int16(samples);
        let mut out = Vec::with_capacity(ints.len() * 2);
        for value in ints {
            out.extend_from_slice(&value.to_ne_bytes());
        }
        out
    }

    /// Little-endian Int16 bytes → Float32 `[-1, 1)` mono samples. Scales
    /// by 1/32 768. A trailing odd byte (malformed input) is ignored.
    pub fn int16_le_to_float(data: &[u8]) -> Vec<f32> {
        let count = data.len() / size_of::<i16>();
        if count == 0 {
            return Vec::new();
        }
        let ints: Vec<i16> = data.as_chunks::<2>().0.iter().map(|pair| i16::from_ne_bytes(*pair)).collect();
        let mut floats = vec![0f32; count];
        let scale: f32 = 1.0 / 32_768.0;
        // SAFETY: `ints` and `floats` both hold `count` elements; vDSP_vsmul
        // may work in place.
        unsafe {
            vDSP_vflt16(ints.as_ptr(), 1, floats.as_mut_ptr(), 1, count);
            let p = floats.as_mut_ptr();
            vDSP_vsmul(p, 1, &scale, p, 1, count);
        }
        floats
    }

    /// Float32 `[-1, 1]` mono samples → Int16 values (same convention as
    /// `float_to_int16_le`, without the byte wrapper).
    pub fn float_to_int16(samples: &[f32]) -> Vec<i16> {
        if samples.is_empty() {
            return Vec::new();
        }
        let n = samples.len();

        // Clamp to [-1, 1] then scale to the symmetric Int16 range.
        let mut clamped = vec![0f32; n];
        let lo: f32 = -1.0;
        let hi: f32 = 1.0;
        let scale: f32 = 32_767.0;
        let mut ints = vec![0i16; n];
        // SAFETY: every buffer holds `n` elements; vDSP_vsmul may work in place.
        unsafe {
            vDSP_vclip(samples.as_ptr(), 1, &lo, &hi, clamped.as_mut_ptr(), 1, n);
            let p = clamped.as_mut_ptr();
            vDSP_vsmul(p, 1, &scale, p, 1, n);
            vDSP_vfixr16(clamped.as_ptr(), 1, ints.as_mut_ptr(), 1, n);
        }
        ints
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_scales_and_rounds() {
        let ints = PCMConvert::float_to_int16(&[0.0, 1.0, -1.0, 2.0, -2.0, 0.5, -0.5, 1.0 / 32_767.0]);
        assert_eq!(ints, [0, 32_767, -32_767, 32_767, -32_767, 16_384, -16_384, 1]);
        assert!(PCMConvert::float_to_int16(&[]).is_empty());
        assert!(PCMConvert::float_to_int16_le(&[]).is_empty());
    }

    #[test]
    fn bytes_are_little_endian() {
        assert_eq!(PCMConvert::float_to_int16_le(&[1.0, -1.0]), [0xFF, 0x7F, 0x01, 0x80]);
    }

    #[test]
    fn int16_to_float_divides_by_32768_and_ignores_an_odd_byte() {
        let floats = PCMConvert::int16_le_to_float(&[0x00, 0x80, 0xFF, 0x7F, 0x00, 0x40, 0x01]);
        assert_eq!(floats, [-1.0, 32_767.0 / 32_768.0, 0.5]);
        assert!(PCMConvert::int16_le_to_float(&[0x01]).is_empty());
    }
}
