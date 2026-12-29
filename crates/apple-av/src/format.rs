//! `AVAudioFormat`, `AVAudioCommonFormat` and the settings dictionary
//! (`[String: Any]`) that `AVAudioFile(forWriting:settings:…)` takes.

use std::fmt;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_avf_audio::{AVAudioCommonFormat, AVAudioFormat};
use objc2_foundation::{NSDictionary, NSNumber, NSString};

use crate::error::infallible;

/// `AVAudioCommonFormat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommonFormat {
    /// `.otherFormat`
    Other,
    /// `.pcmFormatFloat32`
    Float32,
    /// `.pcmFormatFloat64`
    Float64,
    /// `.pcmFormatInt16`
    Int16,
    /// `.pcmFormatInt32`
    Int32,
}

impl CommonFormat {
    pub(crate) fn to_objc(self) -> AVAudioCommonFormat {
        match self {
            CommonFormat::Other => AVAudioCommonFormat::OtherFormat,
            CommonFormat::Float32 => AVAudioCommonFormat::PCMFormatFloat32,
            CommonFormat::Float64 => AVAudioCommonFormat::PCMFormatFloat64,
            CommonFormat::Int16 => AVAudioCommonFormat::PCMFormatInt16,
            CommonFormat::Int32 => AVAudioCommonFormat::PCMFormatInt32,
        }
    }

    pub(crate) fn from_objc(f: AVAudioCommonFormat) -> Self {
        match f {
            AVAudioCommonFormat::PCMFormatFloat32 => CommonFormat::Float32,
            AVAudioCommonFormat::PCMFormatFloat64 => CommonFormat::Float64,
            AVAudioCommonFormat::PCMFormatInt16 => CommonFormat::Int16,
            AVAudioCommonFormat::PCMFormatInt32 => CommonFormat::Int32,
            _ => CommonFormat::Other,
        }
    }
}

/// An `AVAudioFormat`. Immutable; cloning retains the same object.
#[derive(Clone)]
pub struct AudioFormat {
    pub(crate) obj: Retained<AVAudioFormat>,
}

// SAFETY: AVAudioFormat is immutable after creation (this wrapper does
// not expose `magicCookie`'s setter), and Objective-C reference counting
// is atomic, so it can be shared and sent between threads.
unsafe impl Send for AudioFormat {}
// SAFETY: as above; every method only reads.
unsafe impl Sync for AudioFormat {}

impl AudioFormat {
    pub(crate) fn from_retained(obj: Retained<AVAudioFormat>) -> Self {
        AudioFormat { obj }
    }

    /// `AVAudioFormat(standardFormatWithSampleRate:channels:)`: Float32,
    /// deinterleaved. `None` where Swift's initializer returns `nil`.
    pub fn standard(sample_rate: f64, channels: u32) -> Option<Self> {
        infallible("AVAudioFormat(standardFormatWithSampleRate:channels:)", || {
            // SAFETY: plain initializer call on a fresh allocation.
            unsafe {
                AVAudioFormat::initStandardFormatWithSampleRate_channels(
                    AVAudioFormat::alloc(),
                    sample_rate,
                    channels,
                )
            }
        })
        .map(Self::from_retained)
    }

    /// `AVAudioFormat(commonFormat:sampleRate:channels:interleaved:)`.
    pub fn with_common_format(
        common_format: CommonFormat,
        sample_rate: f64,
        channels: u32,
        interleaved: bool,
    ) -> Option<Self> {
        infallible("AVAudioFormat(commonFormat:sampleRate:channels:interleaved:)", || {
            // SAFETY: plain initializer call on a fresh allocation.
            unsafe {
                AVAudioFormat::initWithCommonFormat_sampleRate_channels_interleaved(
                    AVAudioFormat::alloc(),
                    common_format.to_objc(),
                    sample_rate,
                    channels,
                    interleaved,
                )
            }
        })
        .map(Self::from_retained)
    }

    /// `AVAudioFormat(settings:)`.
    pub fn from_settings(settings: &AudioSettings) -> Option<Self> {
        infallible("AVAudioFormat(settings:)", || {
            // SAFETY: the dictionary is a valid settings dictionary object.
            unsafe { AVAudioFormat::initWithSettings(AVAudioFormat::alloc(), &settings.dict) }
        })
        .map(Self::from_retained)
    }

    /// `format.sampleRate`.
    pub fn sample_rate(&self) -> f64 {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.sampleRate() }
    }

    /// `format.channelCount`.
    pub fn channel_count(&self) -> u32 {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.channelCount() }
    }

    /// `format.commonFormat`.
    pub fn common_format(&self) -> CommonFormat {
        // SAFETY: property read on a valid object.
        CommonFormat::from_objc(unsafe { self.obj.commonFormat() })
    }

    /// `format.isInterleaved`.
    pub fn is_interleaved(&self) -> bool {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.isInterleaved() }
    }

    /// `format.isStandard`.
    pub fn is_standard(&self) -> bool {
        // SAFETY: property read on a valid object.
        unsafe { self.obj.isStandard() }
    }

    /// `format.settings`: the dictionary itself, to hand to
    /// [`crate::AudioFile::for_writing`] unchanged ("in the source's own
    /// settings; AAC stays AAC").
    pub fn settings(&self) -> AudioSettings {
        infallible("AVAudioFormat.settings", || AudioSettings {
            // SAFETY: property read on a valid object.
            dict: unsafe { self.obj.settings() },
        })
    }

    /// What Swift's `"\(format)"` gives, e.g.
    /// `<AVAudioFormat 0x600000c0a3f0:  2 ch,  48000 Hz, Float32, deinterleaved>`
    /// (the address differs from run to run, in Swift too).
    pub fn description(&self) -> String {
        objc2::rc::autoreleasepool(|_| format!("{:?}", *self.obj))
    }
}

impl PartialEq for AudioFormat {
    /// Swift's `==` on `AVAudioFormat` (`isEqual:`): same sample rate,
    /// channel count, sample format and interleaving, and equivalent
    /// channel layouts.
    fn eq(&self, other: &Self) -> bool {
        // SAFETY: `isEqual:` with a valid object argument.
        unsafe { self.obj.isEqual(&other.obj) }
    }
}

impl fmt::Debug for AudioFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.description())
    }
}

/// `AVFormatIDKey`
pub const AV_FORMAT_ID_KEY: &str = "AVFormatIDKey";
/// `AVSampleRateKey`
pub const AV_SAMPLE_RATE_KEY: &str = "AVSampleRateKey";
/// `AVNumberOfChannelsKey`
pub const AV_NUMBER_OF_CHANNELS_KEY: &str = "AVNumberOfChannelsKey";
/// `AVLinearPCMBitDepthKey`
pub const AV_LINEAR_PCM_BIT_DEPTH_KEY: &str = "AVLinearPCMBitDepthKey";
/// `AVLinearPCMIsBigEndianKey`
pub const AV_LINEAR_PCM_IS_BIG_ENDIAN_KEY: &str = "AVLinearPCMIsBigEndianKey";
/// `AVLinearPCMIsFloatKey`
pub const AV_LINEAR_PCM_IS_FLOAT_KEY: &str = "AVLinearPCMIsFloatKey";
/// `AVLinearPCMIsNonInterleaved`
pub const AV_LINEAR_PCM_IS_NON_INTERLEAVED: &str = "AVLinearPCMIsNonInterleaved";
/// `AVEncoderBitRateKey`
pub const AV_ENCODER_BIT_RATE_KEY: &str = "AVEncoderBitRateKey";
/// `AVEncoderAudioQualityKey`
pub const AV_ENCODER_AUDIO_QUALITY_KEY: &str = "AVEncoderAudioQualityKey";
/// `kAudioFormatLinearPCM` (`'lpcm'`)
pub const AUDIO_FORMAT_LINEAR_PCM: i64 = 0x6c70_636d;
/// `kAudioFormatMPEG4AAC` (`'aac '`)
pub const AUDIO_FORMAT_MPEG4_AAC: i64 = 0x6161_6320;

/// A value in a settings dictionary this crate builds (`NSNumber`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SettingValue {
    /// `NSNumber(value: Int)`
    Int(i64),
    /// `NSNumber(value: Double)`
    Float(f64),
    /// `NSNumber(value: Bool)`
    Bool(bool),
}

/// An audio settings dictionary (`[String: Any]`), kept as the
/// `NSDictionary` AVFoundation produced so that passing a file format's
/// settings on to a writer loses nothing (channel layout data included).
#[derive(Clone)]
pub struct AudioSettings {
    pub(crate) dict: Retained<NSDictionary<NSString, AnyObject>>,
}

// SAFETY: the dictionary is immutable (an `NSDictionary` handed out by
// AVFoundation as a copy, or built here and never mutated) and holds
// immutable values (`NSNumber`, `NSData`, `NSString`); reference
// counting is atomic.
unsafe impl Send for AudioSettings {}
// SAFETY: as above; every method only reads.
unsafe impl Sync for AudioSettings {}

impl AudioSettings {
    /// A dictionary with the given keys (the `AV…Key` constants of this
    /// module) and numbers, as Swift's `[AVFormatIDKey: kAudioFormat…, …]`.
    pub fn from_pairs(pairs: &[(&str, SettingValue)]) -> Self {
        objc2::rc::autoreleasepool(|_| {
            let keys: Vec<Retained<NSString>> =
                pairs.iter().map(|(k, _)| NSString::from_str(k)).collect();
            let values: Vec<Retained<AnyObject>> = pairs
                .iter()
                .map(|(_, v)| {
                    let n = match *v {
                        SettingValue::Int(i) => NSNumber::new_i64(i),
                        SettingValue::Float(f) => NSNumber::new_f64(f),
                        SettingValue::Bool(b) => NSNumber::new_bool(b),
                    };
                    Retained::into_super(Retained::into_super(Retained::into_super(n)))
                })
                .collect();
            let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
            let value_refs: Vec<&AnyObject> = values.iter().map(|v| &**v).collect();
            AudioSettings { dict: NSDictionary::from_slices(&key_refs, &value_refs) }
        })
    }

    /// The keys, sorted.
    pub fn keys(&self) -> Vec<String> {
        objc2::rc::autoreleasepool(|_| {
            let mut keys: Vec<String> =
                self.dict.allKeys().iter().map(|k| k.to_string()).collect();
            keys.sort();
            keys
        })
    }

    fn number(&self, key: &str) -> Option<Retained<NSNumber>> {
        let value = self.dict.objectForKey(&NSString::from_str(key))?;
        value.downcast::<NSNumber>().ok()
    }

    /// `settings[key] as? Double` (any number, as a double).
    pub fn get_f64(&self, key: &str) -> Option<f64> {
        objc2::rc::autoreleasepool(|_| self.number(key).map(|n| n.as_f64()))
    }

    /// `settings[key] as? Int` (any number, as an integer).
    pub fn get_i64(&self, key: &str) -> Option<i64> {
        objc2::rc::autoreleasepool(|_| self.number(key).map(|n| n.as_i64()))
    }

    /// `NSDictionary.description`, for logs.
    pub fn description(&self) -> String {
        objc2::rc::autoreleasepool(|_| format!("{:?}", *self.dict))
    }
}

impl fmt::Debug for AudioSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.description())
    }
}
