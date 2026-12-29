//! `AVAudioConverter`, with the pull model the Swift code uses:
//! `converter.convert(to:error:withInputFrom:)`.

use std::any::Any;
use std::cell::RefCell;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::ptr::NonNull;

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_avf_audio::{
    AVAudioBuffer, AVAudioConverter, AVAudioConverterInputStatus, AVAudioConverterOutputStatus,
};
use objc2_foundation::NSError;

use crate::error::{catch_exception, infallible, Error, NsError};
use crate::format::AudioFormat;
use crate::pcm_buffer::PcmBuffer;
use crate::FrameCount;

/// `AVAudioConverterInputStatus`: what the input block reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConverterInputStatus {
    /// `.haveData`: the input buffer holds data (Swift: `return inBuffer`).
    HaveData,
    /// `.noDataNow`: nothing now, more may come (Swift: `return nil`).
    NoDataNow,
    /// `.endOfStream`: the input is finished (Swift: `return nil`).
    EndOfStream,
}

/// `AVAudioConverterOutputStatus`: what `convert` returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConverterOutputStatus {
    /// `.haveData`
    HaveData,
    /// `.inputRanDry`
    InputRanDry,
    /// `.endOfStream`
    EndOfStream,
    /// `.error`
    Error,
}

/// The result of one `convert` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertOutcome {
    /// The returned `AVAudioConverterOutputStatus`.
    pub status: ConverterOutputStatus,
    /// The `NSError` written through the `error:` pointer (Swift's
    /// `convError`), when there is one. An Objective-C exception during
    /// the conversion gives `status == Error` and the exception here.
    pub error: Option<Error>,
}

/// An `AVAudioConverter`.
pub struct AudioConverter {
    obj: Retained<AVAudioConverter>,
}

// SAFETY: AVAudioConverter has no thread affinity; it is not safe for
// concurrent use, which `&mut self` on `convert` and the setters rules
// out, and the type is not `Sync`.
unsafe impl Send for AudioConverter {}

impl AudioConverter {
    /// `AVAudioConverter(from: from, to: to)`. `None` where Swift's
    /// initializer returns `nil` (the conversion is not possible).
    pub fn new(from: &AudioFormat, to: &AudioFormat) -> Option<Self> {
        objc2::rc::autoreleasepool(|_| {
            catch_exception(|| {
                // SAFETY: initializer call on a fresh allocation with
                // valid format objects.
                unsafe {
                    AVAudioConverter::initFromFormat_toFormat(
                        AVAudioConverter::alloc(),
                        &from.obj,
                        &to.obj,
                    )
                }
            })
            .ok()
            .flatten()
            .map(|obj| AudioConverter { obj })
        })
    }

    /// `converter.inputFormat`.
    pub fn input_format(&self) -> AudioFormat {
        // SAFETY: property read on a valid object.
        infallible("AVAudioConverter.inputFormat", || {
            AudioFormat::from_retained(unsafe { self.obj.inputFormat() })
        })
    }

    /// `converter.outputFormat`.
    pub fn output_format(&self) -> AudioFormat {
        // SAFETY: property read on a valid object.
        infallible("AVAudioConverter.outputFormat", || {
            AudioFormat::from_retained(unsafe { self.obj.outputFormat() })
        })
    }

    /// `converter.downmix`.
    pub fn downmix(&self) -> bool {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.downmix() }
    }

    /// `converter.downmix = value`: mix the channels down rather than
    /// dropping the extra ones.
    pub fn set_downmix(&mut self, downmix: bool) {
        // SAFETY: property write on a valid object.
        infallible("AVAudioConverter.downmix", || unsafe { self.obj.setDownmix(downmix) })
    }

    /// `converter.reset()`.
    pub fn reset(&mut self) {
        // SAFETY: plain method call on a valid object.
        infallible("AVAudioConverter.reset", || unsafe { self.obj.reset() })
    }

    /// `converter.convert(to: output, error: &error) { packetCount,
    /// inputStatus in … }`.
    ///
    /// The Swift input block of both call sites fills one reused input
    /// buffer and returns it, or returns `nil` with a status. Here that
    /// is `fill(input, packet_count) -> ConverterInputStatus`: fill
    /// `input` and return `HaveData` (the converter is then given
    /// `input`), or return `EndOfStream` / `NoDataNow` (the converter is
    /// given `nil`). `fill` is called zero or more times, on the calling
    /// thread, before `convert` returns.
    ///
    /// On return `output.frame_length()` is the number of frames
    /// produced (it can be non-zero together with `EndOfStream` and
    /// `InputRanDry`). Note that the Swift code of `Retranscriber` sets
    /// `outBuf.frameLength = 0` before each call.
    pub fn convert<F>(&mut self, output: &mut PcmBuffer, input: &mut PcmBuffer, fill: F) -> ConvertOutcome
    where
        F: FnMut(&mut PcmBuffer, FrameCount) -> ConverterInputStatus,
    {
        struct State<'a, F> {
            input: &'a mut PcmBuffer,
            fill: F,
            panic: Option<Box<dyn Any + Send>>,
        }
        let state = RefCell::new(State { input, fill, panic: None });

        let block = RcBlock::new(
            |packet_count: u32, status: NonNull<AVAudioConverterInputStatus>| -> *mut AVAudioBuffer {
                let mut guard = state.borrow_mut();
                let st = &mut *guard;
                let answer = if st.panic.is_some() {
                    // A previous call panicked: end the stream.
                    ConverterInputStatus::EndOfStream
                } else {
                    match catch_unwind(AssertUnwindSafe(|| (st.fill)(st.input, packet_count))) {
                        Ok(s) => s,
                        Err(payload) => {
                            // Unwinding through Objective-C frames is
                            // undefined; carry the panic out instead.
                            st.panic = Some(payload);
                            ConverterInputStatus::EndOfStream
                        }
                    }
                };
                let (code, buffer): (_, *mut AVAudioBuffer) = match answer {
                    ConverterInputStatus::HaveData => (
                        AVAudioConverterInputStatus::HaveData,
                        Retained::as_ptr(&st.input.obj).cast::<AVAudioBuffer>().cast_mut(),
                    ),
                    ConverterInputStatus::NoDataNow => {
                        (AVAudioConverterInputStatus::NoDataNow, std::ptr::null_mut())
                    }
                    ConverterInputStatus::EndOfStream => {
                        (AVAudioConverterInputStatus::EndOfStream, std::ptr::null_mut())
                    }
                };
                // SAFETY: the converter passes a valid pointer to the
                // status it wants written.
                unsafe { status.as_ptr().write(code) };
                buffer
            },
        );
        // SAFETY (lifetime): the generated signature wants a block of
        // `'static` closure type. The converter calls the block only
        // during `convertToBuffer:error:withInputFromBlock:` and does
        // not keep it, and `block` (with what it borrows) outlives that
        // call, so erasing the lifetime is sound. `DynBlock` pointers
        // are thin, so the cast changes the type parameter only.
        let block_ptr = RcBlock::as_ptr(&block).cast::<DynBlock<
            dyn Fn(u32, NonNull<AVAudioConverterInputStatus>) -> *mut AVAudioBuffer,
        >>();

        let mut ns_error: Option<Retained<NSError>> = None;
        let result = objc2::rc::autoreleasepool(|_| {
            catch_exception(|| {
                // SAFETY: valid converter and output buffer; the error
                // out-pointer and the block are valid for the call; the
                // block returns either nil or the input buffer, which
                // stays alive (borrowed by `state`) until the call ends.
                unsafe {
                    self.obj.convertToBuffer_error_withInputFromBlock(
                        &output.obj,
                        Some(&mut ns_error),
                        block_ptr,
                    )
                }
            })
        });
        drop(block);
        if let Some(payload) = state.into_inner().panic {
            resume_unwind(payload);
        }
        match result {
            Ok(status) => ConvertOutcome {
                status: match status {
                    AVAudioConverterOutputStatus::HaveData => ConverterOutputStatus::HaveData,
                    AVAudioConverterOutputStatus::InputRanDry => ConverterOutputStatus::InputRanDry,
                    AVAudioConverterOutputStatus::EndOfStream => ConverterOutputStatus::EndOfStream,
                    _ => ConverterOutputStatus::Error,
                },
                error: ns_error.map(|e| Error::Ns(NsError::from_objc(&e))),
            },
            Err(exception) => {
                ConvertOutcome { status: ConverterOutputStatus::Error, error: Some(exception) }
            }
        }
    }
}

impl std::fmt::Debug for AudioConverter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioConverter")
            .field("input_format", &self.input_format())
            .field("output_format", &self.output_format())
            .finish()
    }
}
