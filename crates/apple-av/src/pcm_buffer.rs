//! `AVAudioPCMBuffer`.

use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_avf_audio::AVAudioPCMBuffer;

use crate::error::{catch_exception, infallible};
use crate::format::AudioFormat;
use crate::FrameCount;

/// An `AVAudioPCMBuffer`, owned by one Rust value.
///
/// Sample access follows Swift's `floatChannelData` / `int16ChannelData`
/// / `int32ChannelData`: `None` when the buffer's format is not of that
/// sample type, else one pointer per channel. The slices handed out are
/// `frame_length` samples long (set the length before writing, as the
/// Swift code does).
pub struct PcmBuffer {
    pub(crate) obj: Retained<AVAudioPCMBuffer>,
}

// SAFETY: the buffer is plain memory owned by the object; nothing ties
// it to the thread that made it. This wrapper is the only owner until
// the buffer is handed to a player node (which consumes the wrapper),
// and mutation needs `&mut self`, so there is no unsynchronised sharing.
unsafe impl Send for PcmBuffer {}

impl PcmBuffer {
    /// `AVAudioPCMBuffer(pcmFormat:frameCapacity:)`. `None` where the
    /// Swift initializer returns `nil` (and where AVFoundation raises,
    /// e.g. for a format that is not PCM).
    pub fn new(format: &AudioFormat, frame_capacity: FrameCount) -> Option<Self> {
        objc2::rc::autoreleasepool(|_| {
            catch_exception(|| {
                // SAFETY: plain initializer call on a fresh allocation
                // with a valid format object.
                unsafe {
                    AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
                        AVAudioPCMBuffer::alloc(),
                        &format.obj,
                        frame_capacity,
                    )
                }
            })
            .ok()
            .flatten()
            .map(|obj| PcmBuffer { obj })
        })
    }

    /// `buffer.format`.
    pub fn format(&self) -> AudioFormat {
        // SAFETY: property read on a valid object.
        infallible("AVAudioPCMBuffer.format", || AudioFormat::from_retained(unsafe { self.obj.format() }))
    }

    /// `buffer.frameCapacity`.
    pub fn frame_capacity(&self) -> FrameCount {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.frameCapacity() }
    }

    /// `buffer.frameLength`.
    pub fn frame_length(&self) -> FrameCount {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.frameLength() }
    }

    /// `buffer.frameLength = n`. Panics when `n` exceeds the capacity
    /// (AVFoundation raises an exception there; the Swift app crashes).
    pub fn set_frame_length(&mut self, frame_length: FrameCount) {
        assert!(
            frame_length <= self.frame_capacity(),
            "AVAudioPCMBuffer.frameLength {frame_length} exceeds frameCapacity {}",
            self.frame_capacity()
        );
        // SAFETY: the length is within the capacity.
        infallible("AVAudioPCMBuffer.frameLength", || unsafe { self.obj.setFrameLength(frame_length) })
    }

    /// `buffer.stride`: 1 for a deinterleaved format, the channel count
    /// for an interleaved one.
    pub fn stride(&self) -> usize {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.stride() }
    }

    fn channel_count(&self) -> usize {
        // SAFETY: property reads on valid objects.
        unsafe { self.obj.format().channelCount() as usize }
    }

    fn is_interleaved(&self) -> bool {
        // SAFETY: property reads on valid objects.
        unsafe { self.obj.format().isInterleaved() }
    }

    /// The pointer for `channel` out of a `…ChannelData` array.
    fn channel_ptr<T>(&self, data: *mut NonNull<T>, channel: usize) -> Option<NonNull<T>> {
        if data.is_null() || channel >= self.channel_count() {
            return None;
        }
        // SAFETY: a non-null `…ChannelData` is an array of `channelCount`
        // pointers, and `channel` is below that count.
        Some(unsafe { *data.add(channel) })
    }

    /// `buffer.floatChannelData?[channel]`, `frame_length` samples.
    pub fn float_channel(&self, channel: usize) -> Option<&[f32]> {
        // SAFETY: property read on a valid object.
        let p = self.channel_ptr(unsafe { self.obj.floatChannelData() }, channel)?;
        // SAFETY: the channel pointer addresses at least `frameCapacity`
        // samples (for an interleaved format: `frameCapacity * stride`
        // samples from channel 0, so `frameLength` from any channel) and
        // `frameLength <= frameCapacity`; the memory lives as long as
        // the buffer, which `&self` borrows.
        Some(unsafe { std::slice::from_raw_parts(p.as_ptr(), self.frame_length() as usize) })
    }

    /// `buffer.floatChannelData?[channel]` for writing, `frame_length`
    /// samples.
    pub fn float_channel_mut(&mut self, channel: usize) -> Option<&mut [f32]> {
        // SAFETY: property read on a valid object.
        let p = self.channel_ptr(unsafe { self.obj.floatChannelData() }, channel)?;
        // SAFETY: as in `float_channel`; `&mut self` makes this the only
        // live slice into the buffer.
        Some(unsafe { std::slice::from_raw_parts_mut(p.as_ptr(), self.frame_length() as usize) })
    }

    /// All channels of a deinterleaved Float32 buffer at once, each
    /// `frame_length` samples. `None` when the format is not Float32 or
    /// is interleaved with more than one channel (the channels would
    /// overlap).
    pub fn float_channels_mut(&mut self) -> Option<Vec<&mut [f32]>> {
        let channels = self.channel_count();
        if self.is_interleaved() && channels > 1 {
            return None;
        }
        // SAFETY: property read on a valid object.
        let data = unsafe { self.obj.floatChannelData() };
        if data.is_null() {
            return None;
        }
        let n = self.frame_length() as usize;
        Some(
            (0..channels)
                .map(|c| {
                    // SAFETY: `data` has `channels` pointers; in a
                    // deinterleaved buffer each channel is its own
                    // allocation region of `frameCapacity` samples, so
                    // the slices do not overlap; `&mut self` keeps other
                    // access out for their lifetime.
                    unsafe { std::slice::from_raw_parts_mut((*data.add(c)).as_ptr(), n) }
                })
                .collect(),
        )
    }

    /// `buffer.int16ChannelData?[channel]`, `frame_length` samples.
    pub fn int16_channel(&self, channel: usize) -> Option<&[i16]> {
        // SAFETY: property read on a valid object.
        let p = self.channel_ptr(unsafe { self.obj.int16ChannelData() }, channel)?;
        // SAFETY: as in `float_channel`.
        Some(unsafe { std::slice::from_raw_parts(p.as_ptr(), self.frame_length() as usize) })
    }

    /// `buffer.int16ChannelData?[channel]` for writing.
    pub fn int16_channel_mut(&mut self, channel: usize) -> Option<&mut [i16]> {
        // SAFETY: property read on a valid object.
        let p = self.channel_ptr(unsafe { self.obj.int16ChannelData() }, channel)?;
        // SAFETY: as in `float_channel_mut`.
        Some(unsafe { std::slice::from_raw_parts_mut(p.as_ptr(), self.frame_length() as usize) })
    }

    /// `buffer.int32ChannelData?[channel]`, `frame_length` samples.
    pub fn int32_channel(&self, channel: usize) -> Option<&[i32]> {
        // SAFETY: property read on a valid object.
        let p = self.channel_ptr(unsafe { self.obj.int32ChannelData() }, channel)?;
        // SAFETY: as in `float_channel`.
        Some(unsafe { std::slice::from_raw_parts(p.as_ptr(), self.frame_length() as usize) })
    }

    /// `buffer.int32ChannelData?[channel]` for writing.
    pub fn int32_channel_mut(&mut self, channel: usize) -> Option<&mut [i32]> {
        // SAFETY: property read on a valid object.
        let p = self.channel_ptr(unsafe { self.obj.int32ChannelData() }, channel)?;
        // SAFETY: as in `float_channel_mut`.
        Some(unsafe { std::slice::from_raw_parts_mut(p.as_ptr(), self.frame_length() as usize) })
    }
}

impl std::fmt::Debug for PcmBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PcmBuffer")
            .field("format", &self.format())
            .field("frame_capacity", &self.frame_capacity())
            .field("frame_length", &self.frame_length())
            .finish()
    }
}
