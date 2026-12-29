//! Accelerate's vDSP, the functions the Swift code calls, on slices.
//!
//! Every function here calls the vDSP routine of the same name with
//! stride 1 and the slice length as `N`, so the results are the bits
//! Swift gets. Lengths that Swift passes separately become slice
//! lengths: slice the operands the way the Swift call offsets its
//! pointers (`mp.baseAddress! + lag` with `n - lag` → `&m[lag..n]`).

use std::ffi::{c_float, c_int, c_long, c_ulong, c_void};
use std::ptr::NonNull;
use std::sync::Mutex;

#[allow(non_camel_case_types)]
type vDSP_Stride = c_long;
#[allow(non_camel_case_types)]
type vDSP_Length = c_ulong;

// SAFETY: the declarations match the prototypes in <vDSP.h> (arm64 and
// x86_64: vDSP_Stride = long, vDSP_Length = unsigned long).
#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vDSP_maxmgv(a: *const c_float, ia: vDSP_Stride, c: *mut c_float, n: vDSP_Length);
    fn vDSP_rmsqv(a: *const c_float, ia: vDSP_Stride, c: *mut c_float, n: vDSP_Length);
    fn vDSP_dotpr(
        a: *const c_float,
        ia: vDSP_Stride,
        b: *const c_float,
        ib: vDSP_Stride,
        c: *mut c_float,
        n: vDSP_Length,
    );
    fn vDSP_vmul(
        a: *const c_float,
        ia: vDSP_Stride,
        b: *const c_float,
        ib: vDSP_Stride,
        c: *mut c_float,
        ic: vDSP_Stride,
        n: vDSP_Length,
    );
    fn vDSP_vadd(
        a: *const c_float,
        ia: vDSP_Stride,
        b: *const c_float,
        ib: vDSP_Stride,
        c: *mut c_float,
        ic: vDSP_Stride,
        n: vDSP_Length,
    );
    fn vDSP_vsmul(
        a: *const c_float,
        ia: vDSP_Stride,
        b: *const c_float,
        c: *mut c_float,
        ic: vDSP_Stride,
        n: vDSP_Length,
    );
    fn vDSP_DFT_zop_CreateSetup(previous: *mut c_void, length: vDSP_Length, direction: c_int) -> *mut c_void;
    fn vDSP_DFT_Execute(
        setup: *const c_void,
        ir: *const c_float,
        ii: *const c_float,
        or: *mut c_float,
        oi: *mut c_float,
    );
    fn vDSP_DFT_DestroySetup(setup: *mut c_void);
}

/// `vDSP_maxmgv(a, 1, &result, a.count)`: the largest magnitude in `a`
/// (0 for an empty slice, as vDSP defines it).
pub fn maxmgv(a: &[f32]) -> f32 {
    let mut c: f32 = 0.0;
    // SAFETY: `a` is valid for `a.len()` reads; `c` is a valid output.
    unsafe { vDSP_maxmgv(a.as_ptr(), 1, &mut c, a.len() as vDSP_Length) };
    c
}

/// `vDSP_rmsqv(a, 1, &result, a.count)`: the root mean square of `a`.
pub fn rmsqv(a: &[f32]) -> f32 {
    let mut c: f32 = 0.0;
    // SAFETY: `a` is valid for `a.len()` reads; `c` is a valid output.
    unsafe { vDSP_rmsqv(a.as_ptr(), 1, &mut c, a.len() as vDSP_Length) };
    c
}

/// `vDSP_dotpr(a, 1, b, 1, &result, n)` with `n = a.len() = b.len()`.
/// Panics when the lengths differ.
pub fn dotpr(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len(), "vDSP_dotpr: operands of different lengths");
    let mut c: f32 = 0.0;
    // SAFETY: both slices are valid for `a.len()` reads; `c` is a valid
    // output.
    unsafe { vDSP_dotpr(a.as_ptr(), 1, b.as_ptr(), 1, &mut c, a.len() as vDSP_Length) };
    c
}

/// `vDSP_vmul(a, 1, b, 1, &out, 1, n)`: `out[i] = a[i] * b[i]`.
/// Panics when the lengths differ.
pub fn vmul(a: &[f32], b: &[f32], out: &mut [f32]) {
    assert!(a.len() == b.len() && a.len() == out.len(), "vDSP_vmul: operands of different lengths");
    // SAFETY: the inputs are valid for `n` reads and `out` for `n`
    // writes; `out` is a distinct `&mut` slice.
    unsafe { vDSP_vmul(a.as_ptr(), 1, b.as_ptr(), 1, out.as_mut_ptr(), 1, a.len() as vDSP_Length) };
}

/// `vDSP_vmul(a, 1, b, 1, &a, 1, n)`: `a[i] = a[i] * b[i]`, in place
/// (Swift: `vDSP_vmul(tr, 1, window, 1, &tr, 1, n)`).
pub fn vmul_in_place(a: &mut [f32], b: &[f32]) {
    assert_eq!(a.len(), b.len(), "vDSP_vmul: operands of different lengths");
    let p = a.as_mut_ptr();
    // SAFETY: vDSP allows the output to be the first input exactly
    // (same address, same stride); both are valid for `n` elements.
    unsafe { vDSP_vmul(p, 1, b.as_ptr(), 1, p, 1, a.len() as vDSP_Length) };
}

/// `vDSP_vadd(a, 1, b, 1, &out, 1, n)`: `out[i] = a[i] + b[i]`.
/// Panics when the lengths differ.
pub fn vadd(a: &[f32], b: &[f32], out: &mut [f32]) {
    assert!(a.len() == b.len() && a.len() == out.len(), "vDSP_vadd: operands of different lengths");
    // SAFETY: as in `vmul`.
    unsafe { vDSP_vadd(a.as_ptr(), 1, b.as_ptr(), 1, out.as_mut_ptr(), 1, a.len() as vDSP_Length) };
}

/// `vDSP_vadd(a, 1, b, 1, &a, 1, n)`: `a[i] = a[i] + b[i]`, in place
/// (Swift: `vDSP_vadd(accum, 1, tr, 1, &accum, 1, n)`).
pub fn vadd_in_place(a: &mut [f32], b: &[f32]) {
    assert_eq!(a.len(), b.len(), "vDSP_vadd: operands of different lengths");
    let p = a.as_mut_ptr();
    // SAFETY: as in `vmul_in_place`.
    unsafe { vDSP_vadd(p, 1, b.as_ptr(), 1, p, 1, a.len() as vDSP_Length) };
}

/// `vDSP_vsmul(a, 1, &scalar, &out, 1, n)`: `out[i] = a[i] * scalar`.
/// Panics when the lengths differ.
pub fn vsmul(a: &[f32], scalar: f32, out: &mut [f32]) {
    assert_eq!(a.len(), out.len(), "vDSP_vsmul: operands of different lengths");
    // SAFETY: `a` is valid for `n` reads, `out` for `n` writes, and the
    // scalar is read through a valid pointer.
    unsafe { vDSP_vsmul(a.as_ptr(), 1, &scalar, out.as_mut_ptr(), 1, a.len() as vDSP_Length) };
}

/// `vDSP_vsmul(a, 1, &scalar, &a, 1, n)`: `a[i] = a[i] * scalar`, in
/// place (Swift: `vDSP_vsmul(tr, 1, &scale, &tr, 1, n)`).
pub fn vsmul_in_place(a: &mut [f32], scalar: f32) {
    let p = a.as_mut_ptr();
    // SAFETY: as in `vmul_in_place`.
    unsafe { vDSP_vsmul(p, 1, &scalar, p, 1, a.len() as vDSP_Length) };
}

/// `vDSP_DFT_Direction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DftDirection {
    /// `.FORWARD`
    Forward,
    /// `.INVERSE`
    Inverse,
}

/// `n` floats placed where Swift places the elements of a `[Float]`:
/// 32 bytes past a 64-byte boundary (the array's header is 32 bytes and
/// malloc aligns blocks of this size to 64 — measured: 4000 of 4000
/// arrays of 512 floats).
struct SwiftArrayLayout {
    storage: Vec<f32>,
    offset: usize,
    len: usize,
}

impl SwiftArrayLayout {
    fn new(len: usize) -> Self {
        // 16 spare floats (64 bytes) leave room to slide to any residue.
        let storage = vec![0f32; len + 16];
        let address = storage.as_ptr() as usize;
        let offset = ((32 + 64 - address % 64) % 64) / 4;
        SwiftArrayLayout { storage, offset, len }
    }

    fn slice(&self) -> &[f32] {
        &self.storage[self.offset..self.offset + self.len]
    }

    fn slice_mut(&mut self) -> &mut [f32] {
        &mut self.storage[self.offset..self.offset + self.len]
    }
}

struct DftScratch {
    in_real: SwiftArrayLayout,
    in_imag: SwiftArrayLayout,
    out_real: SwiftArrayLayout,
    out_imag: SwiftArrayLayout,
}

/// A `vDSP_DFT_Setup` for complex-to-complex, out-of-place transforms
/// (`vDSP_DFT_zop_CreateSetup`). Destroyed on drop.
///
/// `vDSP_DFT_Execute` does not give the same bits for the same input
/// everywhere: when both output buffers start on a 64-byte boundary it
/// takes another code path, whose results differ in the last bit of
/// many values. A Swift `[Float]` never starts on such a boundary (see
/// `SwiftArrayLayout`), so the Swift app always gets the other path. A
/// Rust `Vec<f32>` may or may not. [`execute`](DftSetup::execute)
/// therefore runs the transform in buffers of its own, laid out like
/// Swift arrays, and copies the result: the same bits as Swift, whatever
/// the caller's slices are.
pub struct DftSetup {
    setup: NonNull<c_void>,
    length: usize,
    direction: DftDirection,
    scratch: Mutex<DftScratch>,
}

// SAFETY: a vDSP DFT setup is immutable after creation; Apple documents
// that one setup may be used from several threads at once. The scratch
// buffers are behind a mutex.
unsafe impl Send for DftSetup {}
// SAFETY: as above.
unsafe impl Sync for DftSetup {}

impl DftSetup {
    /// `vDSP_DFT_zop_CreateSetup(nil, length, direction)`. `None` where
    /// Swift gets `nil`: the length is not `f · 2ⁿ` with `f` in
    /// {1, 3, 5, 15} and `n` at least 3.
    pub fn new(length: usize, direction: DftDirection) -> Option<Self> {
        let dir: c_int = match direction {
            DftDirection::Forward => 1,
            DftDirection::Inverse => -1,
        };
        // SAFETY: a null previous setup is allowed; the function returns
        // null for an unsupported length.
        let setup = unsafe { vDSP_DFT_zop_CreateSetup(std::ptr::null_mut(), length as vDSP_Length, dir) };
        NonNull::new(setup).map(|setup| DftSetup {
            setup,
            length,
            direction,
            scratch: Mutex::new(DftScratch {
                in_real: SwiftArrayLayout::new(length),
                in_imag: SwiftArrayLayout::new(length),
                out_real: SwiftArrayLayout::new(length),
                out_imag: SwiftArrayLayout::new(length),
            }),
        })
    }

    /// The transform length.
    pub fn length(&self) -> usize {
        self.length
    }

    /// The transform direction.
    pub fn direction(&self) -> DftDirection {
        self.direction
    }

    /// `vDSP_DFT_Execute(setup, inReal, inImag, &outReal, &outImag)`,
    /// with the bits Swift gets on `[Float]` arrays (see the type's
    /// documentation). The inverse transform is not scaled (the Swift
    /// code multiplies by `1 / n` itself). Panics unless all four slices
    /// have the setup's length.
    pub fn execute(&self, in_real: &[f32], in_imag: &[f32], out_real: &mut [f32], out_imag: &mut [f32]) {
        let n = self.length;
        assert!(
            in_real.len() == n && in_imag.len() == n && out_real.len() == n && out_imag.len() == n,
            "vDSP_DFT_Execute: every buffer must have the setup's length ({n})"
        );
        let mut guard = self.scratch.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let scratch = &mut *guard;
        scratch.in_real.slice_mut().copy_from_slice(in_real);
        scratch.in_imag.slice_mut().copy_from_slice(in_imag);
        // SAFETY: the setup is valid; each scratch buffer is valid for
        // `n` elements, and the four are separate allocations.
        unsafe {
            vDSP_DFT_Execute(
                self.setup.as_ptr(),
                scratch.in_real.slice().as_ptr(),
                scratch.in_imag.slice().as_ptr(),
                scratch.out_real.slice_mut().as_mut_ptr(),
                scratch.out_imag.slice_mut().as_mut_ptr(),
            )
        };
        out_real.copy_from_slice(scratch.out_real.slice());
        out_imag.copy_from_slice(scratch.out_imag.slice());
    }
}

impl Drop for DftSetup {
    fn drop(&mut self) {
        // SAFETY: the setup came from `vDSP_DFT_zop_CreateSetup` and is
        // destroyed once.
        unsafe { vDSP_DFT_DestroySetup(self.setup.as_ptr()) };
    }
}

impl std::fmt::Debug for DftSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DftSetup").field("length", &self.length).field("direction", &self.direction).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let mut x = (i as u32).wrapping_mul(2_654_435_761).wrapping_add(12_345);
                x ^= x >> 15;
                x = x.wrapping_mul(2_246_822_519);
                x ^= x >> 13;
                ((x % 2001) as i32 - 1000) as f32 / 8000.0
            })
            .collect()
    }

    #[test]
    fn scalar_results_do_not_depend_on_where_the_slice_starts() {
        let x = signal(4200);
        let y = signal(4300);
        let n = 4079;
        let expected = (maxmgv(&x[..n]), rmsqv(&x[..n]), dotpr(&x[..n], &y[..n]));
        for offset in 1..40 {
            // The same numbers at another address.
            let mut moved_x = vec![0f32; offset];
            moved_x.extend_from_slice(&x[..n]);
            let mut moved_y = vec![0f32; 2 * offset + 1];
            moved_y.extend_from_slice(&y[..n]);
            let (a, b) = (&moved_x[offset..], &moved_y[2 * offset + 1..]);
            assert_eq!((maxmgv(a).to_bits(), rmsqv(a).to_bits(), dotpr(a, b).to_bits()),
                       (expected.0.to_bits(), expected.1.to_bits(), expected.2.to_bits()), "offset {offset}");
        }
    }

    #[test]
    fn element_wise_operations() {
        let a = [1.0f32, -2.0, 3.5, 0.25];
        let b = [2.0f32, 0.5, -1.0, 4.0];
        let mut out = [0f32; 4];
        vmul(&a, &b, &mut out);
        assert_eq!(out, [2.0, -1.0, -3.5, 1.0]);
        vadd(&a, &b, &mut out);
        assert_eq!(out, [3.0, -1.5, 2.5, 4.25]);
        vsmul(&a, 2.0, &mut out);
        assert_eq!(out, [2.0, -4.0, 7.0, 0.5]);
        let mut c = a;
        vmul_in_place(&mut c, &b);
        assert_eq!(c, [2.0, -1.0, -3.5, 1.0]);
        vadd_in_place(&mut c, &b);
        assert_eq!(c, [4.0, -0.5, -4.5, 5.0]);
        vsmul_in_place(&mut c, 0.5);
        assert_eq!(c, [2.0, -0.25, -2.25, 2.5]);
        assert_eq!(maxmgv(&a), 3.5);
        assert_eq!(maxmgv(&[]), 0.0);
        assert_eq!(dotpr(&a, &b), 2.0 - 1.0 - 3.5 + 1.0);
        assert_eq!(rmsqv(&[3.0, 4.0, 3.0, 4.0]), 12.5f32.sqrt());
    }

    #[test]
    fn dft_gives_the_same_bits_wherever_the_slices_are() {
        let n = 512;
        let forward = DftSetup::new(n, DftDirection::Forward).unwrap();
        let inverse = DftSetup::new(n, DftDirection::Inverse).unwrap();
        assert_eq!((forward.length(), forward.direction()), (n, DftDirection::Forward));
        assert!(DftSetup::new(500, DftDirection::Forward).is_none());
        let x = signal(n);
        let zero = vec![0f32; n];

        let mut reference: Option<Vec<u32>> = None;
        for offset in 0..24 {
            // Output slices at every residue of a 64-byte boundary.
            let mut re = vec![0f32; n + 32];
            let mut im = vec![0f32; n + 32];
            let mut tr = vec![0f32; n + 32];
            let mut ti = vec![0f32; n + 32];
            forward.execute(&x, &zero, &mut re[offset..offset + n], &mut im[offset..offset + n]);
            inverse.execute(&re[offset..offset + n], &im[offset..offset + n], &mut tr[offset..offset + n], &mut ti[offset..offset + n]);
            let bits: Vec<u32> = re[offset..offset + n]
                .iter()
                .chain(&im[offset..offset + n])
                .chain(&tr[offset..offset + n])
                .chain(&ti[offset..offset + n])
                .map(|v| v.to_bits())
                .collect();
            match &reference {
                None => reference = Some(bits),
                Some(first) => assert_eq!(first, &bits, "offset {offset}"),
            }
            // The round trip gives the signal back, scaled by n.
            for (i, v) in tr[offset..offset + n].iter().enumerate() {
                assert!((v / n as f32 - x[i]).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn scratch_buffers_sit_where_swift_arrays_do() {
        for len in [8, 512, 4096] {
            let b = SwiftArrayLayout::new(len);
            assert_eq!(b.slice().as_ptr() as usize % 64, 32);
            assert_eq!(b.slice().len(), len);
        }
    }
}
