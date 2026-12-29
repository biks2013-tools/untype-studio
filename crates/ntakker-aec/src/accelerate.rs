//! The Accelerate (vDSP) functions `SoftwareAECProcessor.swift` calls on
//! the sample-aligned path, declared as in `<vecLib/vDSP.h>`.

use std::ffi::{c_long, c_ulong};

/// `vDSP_Stride`.
#[allow(non_camel_case_types)]
pub(crate) type vDSP_Stride = c_long;
/// `vDSP_Length`.
#[allow(non_camel_case_types)]
pub(crate) type vDSP_Length = c_ulong;

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    /// `C = sum(A[n]²)`.
    pub(crate) fn vDSP_svesq(a: *const f32, ia: vDSP_Stride, c: *mut f32, n: vDSP_Length);

    /// `C = sum(A[n] · B[n])`.
    pub(crate) fn vDSP_dotpr(
        a: *const f32,
        ia: vDSP_Stride,
        b: *const f32,
        ib: vDSP_Stride,
        c: *mut f32,
        n: vDSP_Length,
    );

    /// `C[n] = 0`.
    pub(crate) fn vDSP_vclr(c: *mut f32, ic: vDSP_Stride, n: vDSP_Length);

    /// `E[n] = A[n] · B + C[n] · D`.
    pub(crate) fn vDSP_vsmsma(
        a: *const f32,
        ia: vDSP_Stride,
        b: *const f32,
        c: *const f32,
        ic: vDSP_Stride,
        d: *const f32,
        e: *mut f32,
        ie: vDSP_Stride,
        n: vDSP_Length,
    );
}

unsafe extern "C" {
    /// The C library's `exp`, which Swift's `exp(_: Double)` calls.
    pub(crate) fn exp(x: f64) -> f64;
}
