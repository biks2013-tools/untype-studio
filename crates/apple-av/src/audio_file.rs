//! `AVAudioFile`.

use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_avf_audio::AVAudioFile;
use objc2_foundation::NSURL;

use crate::error::{guarded, infallible, Result};
use crate::format::{AudioFormat, AudioSettings, CommonFormat};
use crate::pcm_buffer::PcmBuffer;
use crate::{FrameCount, FramePosition};

/// `URL(fileURLWithPath:)`.
pub(crate) fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::from_file_path(path)
        .unwrap_or_else(|| panic!("not a path that can be a file URL: {}", path.display()))
}

/// An `AVAudioFile`, open for reading or for writing.
///
/// Dropping it releases the object, which closes the file: for a
/// compressed format that is when the last packets and the header are
/// written (as when the Swift variable goes out of scope). Read the
/// result, or set its creation date, only after the drop. Every call
/// runs in its own autorelease pool, so no deferred reference keeps the
/// file open past the drop.
pub struct AudioFile {
    obj: Retained<AVAudioFile>,
}

// SAFETY: AVAudioFile has no thread affinity (the Swift app opens files
// on one thread and reads them on a dispatch queue); it is not safe for
// concurrent use, which `&mut self` on every operation that moves the
// frame position rules out, and the type is not `Sync`.
unsafe impl Send for AudioFile {}

impl AudioFile {
    /// `AVAudioFile(forReading: url)`. The processing format is the
    /// standard one: Float32, deinterleaved, the file's sample rate and
    /// channel count.
    pub fn for_reading(path: impl AsRef<Path>) -> Result<Self> {
        let url = file_url(path.as_ref());
        // SAFETY: initializer call on a fresh allocation with a valid URL.
        guarded(|| unsafe { AVAudioFile::initForReading_error(AVAudioFile::alloc(), &url) })
            .map(|obj| AudioFile { obj })
    }

    /// `AVAudioFile(forReading: url, commonFormat: format, interleaved: interleaved)`.
    pub fn for_reading_with_format(
        path: impl AsRef<Path>,
        common_format: CommonFormat,
        interleaved: bool,
    ) -> Result<Self> {
        let url = file_url(path.as_ref());
        // SAFETY: initializer call on a fresh allocation with a valid URL.
        guarded(|| unsafe {
            AVAudioFile::initForReading_commonFormat_interleaved_error(
                AVAudioFile::alloc(),
                &url,
                common_format.to_objc(),
                interleaved,
            )
        })
        .map(|obj| AudioFile { obj })
    }

    /// `AVAudioFile(forWriting: url, settings: settings, commonFormat:
    /// format, interleaved: interleaved)`. The file type follows the
    /// path's extension; an existing file is overwritten.
    ///
    /// The Swift code passes `source.fileFormat.settings` with the
    /// source's `processingFormat.commonFormat` / `.isInterleaved`:
    /// `AudioFile::for_writing(dest, &src.file_format().settings(),
    /// p.common_format(), p.is_interleaved())`.
    pub fn for_writing(
        path: impl AsRef<Path>,
        settings: &AudioSettings,
        common_format: CommonFormat,
        interleaved: bool,
    ) -> Result<Self> {
        let url = file_url(path.as_ref());
        // SAFETY: initializer call on a fresh allocation with a valid URL
        // and settings dictionary.
        guarded(|| unsafe {
            AVAudioFile::initForWriting_settings_commonFormat_interleaved_error(
                AVAudioFile::alloc(),
                &url,
                &settings.dict,
                common_format.to_objc(),
                interleaved,
            )
        })
        .map(|obj| AudioFile { obj })
    }

    /// `file.url`, as a path.
    pub fn path(&self) -> Option<PathBuf> {
        // SAFETY: property read on a valid object.
        infallible("AVAudioFile.url", || unsafe { self.obj.url() }.to_file_path())
    }

    /// `file.fileFormat`: the format of the file on disk.
    pub fn file_format(&self) -> AudioFormat {
        // SAFETY: property read on a valid object.
        infallible("AVAudioFile.fileFormat", || AudioFormat::from_retained(unsafe { self.obj.fileFormat() }))
    }

    /// `file.processingFormat`: the format of the buffers read and written.
    pub fn processing_format(&self) -> AudioFormat {
        // SAFETY: property read on a valid object.
        infallible("AVAudioFile.processingFormat", || {
            AudioFormat::from_retained(unsafe { self.obj.processingFormat() })
        })
    }

    /// `file.length`: frames in the file. For a file being written:
    /// the frames that have reached the file so far, which can be up to
    /// 4095 fewer than the frames handed to `write` (observed with
    /// Int16 files: writes of 8192, 100 and 5000 frames give lengths
    /// 8192, 8292 and 12388; Swift reports the same numbers). The rest
    /// is written when the file is closed (dropped).
    pub fn length(&self) -> FramePosition {
        // SAFETY: property read on a valid object.
        infallible("AVAudioFile.length", || unsafe { self.obj.length() })
    }

    /// `file.framePosition`: where the next read or write happens.
    pub fn frame_position(&self) -> FramePosition {
        // SAFETY: property read on a valid object.
        infallible("AVAudioFile.framePosition", || unsafe { self.obj.framePosition() })
    }

    /// `file.framePosition = position`.
    pub fn set_frame_position(&mut self, position: FramePosition) {
        // SAFETY: property write on a valid object.
        infallible("AVAudioFile.framePosition", || unsafe { self.obj.setFramePosition(position) })
    }

    /// `try file.read(into: buffer)`: up to the buffer's capacity, from
    /// the frame position, which advances by the frames read;
    /// `buffer.frame_length()` is the number read. Reading at the end of
    /// the file is an error (`NSOSStatusErrorDomain`, `-39` = `eofErr`), not
    /// an empty buffer. The buffer must be of the processing format.
    pub fn read(&mut self, into: &mut PcmBuffer) -> Result<()> {
        // SAFETY: both objects are valid; `&mut` on both rules out
        // concurrent use.
        guarded(|| unsafe { self.obj.readIntoBuffer_error(&into.obj) })
    }

    /// `try file.read(into: buffer, frameCount: frames)`: as [`read`],
    /// at most `frames` frames. Fewer are read when the file ends first
    /// — and sometimes in the middle of a file too (observed: 19399 of
    /// 20000 frames from a Float32 WAV, 49152 of 50000 from an Int16
    /// one; Swift gets the same counts). The Swift code copes with
    /// that where it loops on `frameLength`, and pads with silence where
    /// it does not (`EchoCleaner.read`, the player's `read`).
    ///
    /// [`read`]: AudioFile::read
    pub fn read_frames(&mut self, into: &mut PcmBuffer, frames: FrameCount) -> Result<()> {
        // SAFETY: as in `read`.
        guarded(|| unsafe { self.obj.readIntoBuffer_frameCount_error(&into.obj, frames) })
    }

    /// `try file.write(from: buffer)`: appends `buffer.frame_length()`
    /// frames. The buffer must be of the processing format.
    pub fn write(&mut self, from: &PcmBuffer) -> Result<()> {
        // SAFETY: both objects are valid; `&mut self` rules out
        // concurrent use of the file.
        guarded(|| unsafe { self.obj.writeFromBuffer_error(&from.obj) })
    }
}

impl std::fmt::Debug for AudioFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioFile")
            .field("path", &self.path())
            .field("file_format", &self.file_format())
            .field("processing_format", &self.processing_format())
            .field("length", &self.length())
            .finish()
    }
}
