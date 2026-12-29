//! Port of `Sources/UntypeStudioKit/Audio/ResidualEchoSuppressor.swift` — 2026-10-17.
//!
//! Second stage of the echo filter. The NLMS canceller removes the part of
//! the echo it can model as a linear filter of the system audio; what is
//! left (room reverb past the filter's reach, loudspeaker distortion)
//! still follows the echo the canceller estimated. This stage turns each
//! frequency down in proportion to how much of it is that estimated echo:
//!
//!   gain(f) = max(floor, 1 − overSubtraction · S_echo(f) / S_out(f))
//!
//! on 512-sample frames (10.7 ms at 48 kHz), hop 256, √Hann windows for
//! analysis and synthesis (perfect reconstruction at 50 % overlap). Powers
//! and gains are smoothed over time so the gain does not flutter ("musical
//! noise"). Latency: `frameSize` samples; the output of `process` is the
//! input delayed by that much.
//!
//! The transforms and vector operations are Accelerate's, through
//! `apple_av::vdsp` (whose `DftSetup` runs `vDSP_DFT_Execute` in buffers
//! placed like Swift arrays), so the output has the bits Swift's has.

use apple_av::vdsp::{self, DftDirection, DftSetup};

// The C library's functions, which Swift's `cosf` / `sqrtf` are.
unsafe extern "C" {
    safe fn cosf(x: f32) -> f32;
    safe fn sqrtf(x: f32) -> f32;
}

/// Swift's `Float.pi`: the largest `Float` not above π (0x1.921fb4p1), one
/// step below the nearest one, which is Rust's `f32::consts::PI`.
pub(crate) const SWIFT_FLOAT_PI: f32 = f32::from_bits(0x4049_0FDA);

/// Swift's `max(a, b)` for `Float` (`b >= a ? b : a`).
#[inline]
fn swift_max(a: f32, b: f32) -> f32 {
    if b >= a { b } else { a }
}

/// Swift's `min(a, b)` for `Float` (`b < a ? b : a`).
#[inline]
fn swift_min(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

pub struct ResidualEchoSuppressor {
    over_subtraction: f32,
    floor: f32,

    n: usize,
    window: Vec<f32>,
    forward: DftSetup,
    inverse: DftSetup,

    // Sliding analysis buffers (last `n` samples) and their fill.
    out_buf: Vec<f32>,
    echo_buf: Vec<f32>,
    pending: usize,
    // Overlap-add accumulator and the samples ready to hand out.
    accum: Vec<f32>,
    ready: Vec<f32>,
    // Smoothed per-bin powers and gains.
    s_out: Vec<f32>,
    s_echo: Vec<f32>,
    gain: Vec<f32>,
}

impl ResidualEchoSuppressor {
    pub const FRAME_SIZE: usize = 512;
    pub const HOP: usize = 256;

    pub fn latency(&self) -> usize {
        Self::FRAME_SIZE
    }

    pub fn over_subtraction(&self) -> f32 {
        self.over_subtraction
    }

    pub fn floor(&self) -> f32 {
        self.floor
    }

    /// - `over_subtraction`: how hard the estimated echo is subtracted.
    /// - `floor`: the lowest gain a frequency is turned down to.
    pub fn new(over_subtraction: f32, floor: f32) -> Self {
        let size = Self::FRAME_SIZE;
        let n = size;
        let window = (0..size)
            .map(|i| sqrtf(0.5 - 0.5 * cosf(2.0 * SWIFT_FLOAT_PI * i as f32 / size as f32)))
            .collect();
        // Swift force-unwraps both: 512 is a length vDSP supports.
        let forward = DftSetup::new(n, DftDirection::Forward).expect("vDSP_DFT_zop_CreateSetup(512, FORWARD)");
        let inverse = DftSetup::new(n, DftDirection::Inverse).expect("vDSP_DFT_zop_CreateSetup(512, INVERSE)");
        ResidualEchoSuppressor {
            over_subtraction,
            floor,
            n,
            window,
            forward,
            inverse,
            out_buf: vec![0.0; n],
            echo_buf: vec![0.0; n],
            pending: 0,
            accum: vec![0.0; n],
            ready: vec![0.0; n - Self::HOP],
            s_out: vec![0.0; n],
            s_echo: vec![0.0; n],
            gain: vec![1.0; n],
        }
    }

    /// Clear all state (after a seek).
    pub fn reset(&mut self) {
        for i in 0..self.n {
            self.out_buf[i] = 0.0;
            self.echo_buf[i] = 0.0;
            self.accum[i] = 0.0;
            self.s_out[i] = 0.0;
            self.s_echo[i] = 0.0;
            self.gain[i] = 1.0;
        }
        self.pending = 0;
        self.ready = vec![0.0; self.n - Self::HOP];
    }

    /// Suppress the residual echo in `output` (the canceller's output),
    /// given `echo` (the echo it estimated, mic − output). Returns the
    /// same number of samples, delayed by `latency`.
    pub fn process(&mut self, output: &[f32], echo: &[f32]) -> Vec<f32> {
        let n = self.n;
        let count = output.len().min(echo.len());
        let mut i = 0;
        while i < count {
            let take = (Self::HOP - self.pending).min(count - i);
            // Shift in `take` new samples.
            self.out_buf.copy_within(take.., 0);
            self.echo_buf.copy_within(take.., 0);
            for k in 0..take {
                self.out_buf[n - take + k] = output[i + k];
                self.echo_buf[n - take + k] = echo[i + k];
            }
            self.pending += take;
            i += take;
            if self.pending == Self::HOP {
                self.run_frame();
                self.pending = 0;
            }
        }
        // Hand out exactly `count` samples.
        let have = count.min(self.ready.len());
        let mut out: Vec<f32> = self.ready.drain(..have).collect();
        out.resize(count, 0.0);
        out
    }

    fn run_frame(&mut self) {
        let n = self.n;
        let (mut re, mut im) = (vec![0f32; n], vec![0f32; n]);
        let (mut er, mut ei) = (vec![0f32; n], vec![0f32; n]);
        let zero = vec![0f32; n];
        let (mut xo, mut xe) = (vec![0f32; n], vec![0f32; n]);
        vdsp::vmul(&self.out_buf, &self.window, &mut xo);
        vdsp::vmul(&self.echo_buf, &self.window, &mut xe);
        self.forward.execute(&xo, &zero, &mut re, &mut im);
        self.forward.execute(&xe, &zero, &mut er, &mut ei);

        let a: f32 = 0.6; // power smoothing
        let release: f32 = 0.5; // gain smoothing
        for k in 0..n {
            let po = re[k] * re[k] + im[k] * im[k];
            let pe = er[k] * er[k] + ei[k] * ei[k];
            self.s_out[k] = a * self.s_out[k] + (1.0 - a) * po;
            self.s_echo[k] = a * self.s_echo[k] + (1.0 - a) * pe;
            let g = swift_max(self.floor, 1.0 - self.over_subtraction * self.s_echo[k] / (self.s_out[k] + 1e-9));
            self.gain[k] = release * self.gain[k] + (1.0 - release) * swift_min(1.0, g);
            re[k] *= self.gain[k];
            im[k] *= self.gain[k];
        }
        let (mut tr, mut ti) = (vec![0f32; n], vec![0f32; n]);
        self.inverse.execute(&re, &im, &mut tr, &mut ti);
        let scale = 1.0 / n as f32;
        vdsp::vsmul_in_place(&mut tr, scale);
        vdsp::vmul_in_place(&mut tr, &self.window);
        vdsp::vadd_in_place(&mut self.accum, &tr);
        // The first hop of the accumulator is complete.
        self.ready.extend_from_slice(&self.accum[..Self::HOP]);
        self.accum.copy_within(Self::HOP.., 0);
        for k in (n - Self::HOP)..n {
            self.accum[k] = 0.0;
        }
    }
}
