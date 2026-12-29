//! Port of `Sources/NtakkerCore/Devices/AudioDeviceEnumerator.swift`.
//!
//! Lists input audio devices via the Core Audio HAL (NOT via
//! `AVCaptureDevice`: AVCapture only sees devices authorized for AV
//! capture, while the HAL sees every input device on the system
//! regardless of auth state).
//!
//! HAL property addresses used:
//!   - kAudioHardwarePropertyDevices                  → all device IDs
//!   - kAudioDevicePropertyStreamConfiguration        → input channel count
//!   - kAudioDevicePropertyDeviceNameCFString         → human-readable name
//!   - kAudioDevicePropertyDeviceUID                  → stable UID
//!   - kAudioDevicePropertyAvailableNominalSampleRates→ sample-rate range

use std::ffi::c_void;
use std::ops::RangeInclusive;

use objc2::rc::Retained;
use objc2_foundation::NSString;

use crate::devices::audio_input_device::AudioInputDevice;
use crate::errors::ntakker_error::NtakkerError;
use crate::foundation;

type AudioObjectID = u32;
type OSStatus = i32;

#[repr(C)]
struct AudioObjectPropertyAddress {
    m_selector: u32,
    m_scope: u32,
    m_element: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AudioValueRange {
    m_minimum: f64,
    m_maximum: f64,
}

/// `AudioBuffer` (CoreAudioTypes): 4 + 4 bytes, then a pointer.
#[repr(C)]
struct AudioBuffer {
    m_number_channels: u32,
    m_data_byte_size: u32,
    m_data: *mut c_void,
}

const fn fourcc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

const K_AUDIO_OBJECT_SYSTEM_OBJECT: AudioObjectID = 1;
const K_AUDIO_HARDWARE_PROPERTY_DEVICES: u32 = fourcc(b"dev#");
const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = fourcc(b"glob");
const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;
const K_AUDIO_DEVICE_PROPERTY_STREAM_CONFIGURATION: u32 = fourcc(b"slay");
const K_AUDIO_DEVICE_PROPERTY_SCOPE_INPUT: u32 = fourcc(b"inpt");
const K_AUDIO_DEVICE_PROPERTY_DEVICE_NAME_CF_STRING: u32 = fourcc(b"lnam");
const K_AUDIO_DEVICE_PROPERTY_DEVICE_UID: u32 = fourcc(b"uid ");
const K_AUDIO_DEVICE_PROPERTY_AVAILABLE_NOMINAL_SAMPLE_RATES: u32 = fourcc(b"nsr#");
const K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE: u32 = fourcc(b"nsrt");

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object_id: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_data_size: u32,
        qualifier_data: *const c_void,
        out_data_size: *mut u32,
    ) -> OSStatus;

    fn AudioObjectGetPropertyData(
        object_id: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_data_size: u32,
        qualifier_data: *const c_void,
        io_data_size: *mut u32,
        out_data: *mut c_void,
    ) -> OSStatus;
}

pub struct AudioDeviceEnumerator;

impl AudioDeviceEnumerator {
    /// Lists every input-capable audio device the HAL knows about. Devices
    /// with zero input channels (output-only devices, e.g. a pair of plain
    /// stereo speakers) are skipped.
    ///
    /// The result is sorted by ascending `AudioObjectID` so output is
    /// deterministic across calls.
    pub fn list_inputs() -> Result<Vec<AudioInputDevice>, NtakkerError> {
        let ids = fetch_all_device_ids()?;
        let mut inputs: Vec<(AudioObjectID, AudioInputDevice)> = Vec::new();
        for id in ids {
            let channel_count = input_channel_count(id)?;
            if channel_count <= 0 {
                continue;
            }
            let name = device_name(id)?;
            let uid = device_uid(id)?;
            let range = available_sample_rate_range(id)?;
            inputs.push((id, AudioInputDevice::new(name, uid, range, channel_count)));
        }
        // Sort by AudioObjectID for deterministic ordering.
        inputs.sort_by_key(|(id, _)| *id);
        Ok(inputs.into_iter().map(|(_, device)| device).collect())
    }

    /// Resolves a `--mic-device` argument. Algorithm (FR-3, OQ-8 default):
    ///   1. UID match (exact, case-sensitive). UID always wins.
    ///   2. Name match (case-insensitive). On multiple matches, log a
    ///      warning naming all matches (`logger` is the label to log
    ///      under, when given), and pick the first device by ascending
    ///      `AudioObjectID`.
    ///   3. None → `None` (caller decides whether that's an error).
    pub fn find(by_name_or_uid: &str, logger: Option<&crate::logging::logger_factory::Logger>) -> Result<Option<AudioInputDevice>, NtakkerError> {
        let query = by_name_or_uid;
        let ids = fetch_all_device_ids()?;
        let mut name_matches: Vec<(AudioObjectID, AudioInputDevice)> = Vec::new();

        for id in ids {
            let channel_count = input_channel_count(id)?;
            if channel_count <= 0 {
                continue;
            }
            let name = device_name(id)?;
            let uid = device_uid(id)?;

            // UID match short-circuits.
            if foundation::string_equal(&uid, query) {
                let range = available_sample_rate_range(id)?;
                return Ok(Some(AudioInputDevice::new(name, uid, range, channel_count)));
            }

            if foundation::case_insensitive_equal(&name, query) {
                let range = available_sample_rate_range(id)?;
                name_matches.push((id, AudioInputDevice::new(name, uid, range, channel_count)));
            }
        }

        if name_matches.is_empty() {
            return Ok(None);
        }

        if name_matches.len() > 1
            && let Some(logger) = logger
        {
            {
                let all_uids = name_matches.iter().map(|(_, d)| d.uid.as_str()).collect::<Vec<_>>().join(", ");
                log::warn!(
                    target: logger.label(),
                    query = query,
                    matchCount = name_matches.len(),
                    uids = all_uids.as_str();
                    "multiple input devices match name; picking lowest AudioObjectID"
                );
            }
        }

        name_matches.sort_by_key(|(id, _)| *id);
        Ok(name_matches.into_iter().next().map(|(_, device)| device))
    }
}

// MARK: - HAL helpers

fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { m_selector: selector, m_scope: scope, m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN }
}

fn data_size(object: AudioObjectID, address: &AudioObjectPropertyAddress, label: &str) -> Result<u32, NtakkerError> {
    let mut size: u32 = 0;
    // SAFETY: `address` and `size` are valid for the call; no qualifier.
    let status = unsafe { AudioObjectGetPropertyDataSize(object, address, 0, std::ptr::null(), &mut size) };
    check(status, label)?;
    Ok(size)
}

/// Returns every `AudioObjectID` advertised by `kAudioHardwarePropertyDevices`.
fn fetch_all_device_ids() -> Result<Vec<AudioObjectID>, NtakkerError> {
    let address = address(K_AUDIO_HARDWARE_PROPERTY_DEVICES, K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL);
    let mut size = data_size(K_AUDIO_OBJECT_SYSTEM_OBJECT, &address, "kAudioHardwarePropertyDevices size")?;

    let count = size as usize / size_of::<AudioObjectID>();
    if count == 0 {
        return Ok(Vec::new());
    }

    let mut ids: Vec<AudioObjectID> = vec![0; count];
    // SAFETY: `ids` holds `count` ids, the `size` bytes the HAL reported.
    let status = unsafe {
        AudioObjectGetPropertyData(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            &address,
            0,
            std::ptr::null(),
            &mut size,
            ids.as_mut_ptr().cast(),
        )
    };
    check(status, "kAudioHardwarePropertyDevices data")?;
    Ok(ids)
}

/// Sums the input-scope channel counts from
/// `kAudioDevicePropertyStreamConfiguration` so we can decide whether the
/// device is input-capable. Returns 0 for output-only devices.
fn input_channel_count(device: AudioObjectID) -> Result<i64, NtakkerError> {
    let address = address(K_AUDIO_DEVICE_PROPERTY_STREAM_CONFIGURATION, K_AUDIO_DEVICE_PROPERTY_SCOPE_INPUT);
    let mut size = data_size(device, &address, "kAudioDevicePropertyStreamConfiguration size")?;
    if size == 0 {
        return Ok(0);
    }

    // The buffer list is read through 8-byte-aligned storage: its buffers
    // hold pointers.
    let mut storage: Vec<u64> = vec![0; (size as usize).div_ceil(8)];
    // SAFETY: `storage` is at least `size` bytes.
    let status = unsafe {
        AudioObjectGetPropertyData(device, &address, 0, std::ptr::null(), &mut size, storage.as_mut_ptr().cast())
    };
    check(status, "kAudioDevicePropertyStreamConfiguration data")?;

    // AudioBufferList: UInt32 mNumberBuffers, (padding), AudioBuffer mBuffers[].
    let base = storage.as_ptr().cast::<u8>();
    // SAFETY: the HAL wrote an AudioBufferList of `mNumberBuffers` buffers
    // into `storage`; the first buffer starts at offset 8 on 64-bit.
    let total = unsafe {
        let number_buffers = *base.cast::<u32>() as usize;
        let buffers = base.add(8).cast::<AudioBuffer>();
        let available = (storage.len() * 8).saturating_sub(8) / size_of::<AudioBuffer>();
        let mut total: i64 = 0;
        for i in 0..number_buffers.min(available) {
            total += (*buffers.add(i)).m_number_channels as i64;
        }
        total
    };
    Ok(total)
}

/// Reads `kAudioDevicePropertyDeviceNameCFString` as a string.
fn device_name(device: AudioObjectID) -> Result<String, NtakkerError> {
    fetch_cf_string_property(
        device,
        K_AUDIO_DEVICE_PROPERTY_DEVICE_NAME_CF_STRING,
        "kAudioDevicePropertyDeviceNameCFString",
    )
}

/// Reads `kAudioDevicePropertyDeviceUID` as a string.
fn device_uid(device: AudioObjectID) -> Result<String, NtakkerError> {
    fetch_cf_string_property(device, K_AUDIO_DEVICE_PROPERTY_DEVICE_UID, "kAudioDevicePropertyDeviceUID")
}

fn fetch_cf_string_property(device: AudioObjectID, selector: u32, label: &str) -> Result<String, NtakkerError> {
    let address = address(selector, K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL);
    let mut cf_string: *mut NSString = std::ptr::null_mut();
    let mut size = size_of::<*mut NSString>() as u32;
    // SAFETY: the HAL writes one retained CFStringRef (toll-free bridged
    // with NSString) into `cf_string`.
    let status = unsafe {
        AudioObjectGetPropertyData(device, &address, 0, std::ptr::null(), &mut size, (&raw mut cf_string).cast())
    };
    check(status, label)?;
    // SAFETY: on success the pointer is a +1 retained CFString, or null.
    // (Swift starts from an empty string and keeps it when nothing is written.)
    match unsafe { Retained::from_raw(cf_string) } {
        Some(string) => Ok(string.to_string()),
        None => Ok(String::new()),
    }
}

/// Reads `kAudioDevicePropertyAvailableNominalSampleRates` and returns the
/// (lowest, highest) pair as a closed range. If only a single rate is
/// reported, the range collapses to `rate...rate`.
fn available_sample_rate_range(device: AudioObjectID) -> Result<RangeInclusive<f64>, NtakkerError> {
    let address = address(K_AUDIO_DEVICE_PROPERTY_AVAILABLE_NOMINAL_SAMPLE_RATES, K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL);
    let mut size = data_size(device, &address, "kAudioDevicePropertyAvailableNominalSampleRates size")?;
    let count = size as usize / size_of::<AudioValueRange>();
    if count == 0 {
        // Fallback: query the current nominal sample rate only.
        return current_nominal_sample_rate_as_range(device);
    }

    let mut ranges = vec![AudioValueRange { m_minimum: 0.0, m_maximum: 0.0 }; count];
    // SAFETY: `ranges` holds `count` ranges, the `size` bytes the HAL reported.
    let status = unsafe {
        AudioObjectGetPropertyData(device, &address, 0, std::ptr::null(), &mut size, ranges.as_mut_ptr().cast())
    };
    check(status, "kAudioDevicePropertyAvailableNominalSampleRates data")?;

    let mut min_rate = f64::MAX;
    let mut max_rate = -f64::MAX;
    for range in &ranges {
        if range.m_minimum < min_rate {
            min_rate = range.m_minimum;
        }
        if range.m_maximum > max_rate {
            max_rate = range.m_maximum;
        }
    }
    if min_rate == f64::MAX || max_rate == -f64::MAX {
        return current_nominal_sample_rate_as_range(device);
    }
    // Guard against a malformed HAL response where min > max.
    if min_rate > max_rate {
        return Ok(max_rate..=min_rate);
    }
    Ok(min_rate..=max_rate)
}

fn current_nominal_sample_rate_as_range(device: AudioObjectID) -> Result<RangeInclusive<f64>, NtakkerError> {
    let address = address(K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE, K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL);
    let mut rate: f64 = 0.0;
    let mut size = size_of::<f64>() as u32;
    // SAFETY: the HAL writes one Float64 into `rate`.
    let status = unsafe {
        AudioObjectGetPropertyData(device, &address, 0, std::ptr::null(), &mut size, (&raw mut rate).cast())
    };
    check(status, "kAudioDevicePropertyNominalSampleRate data")?;
    Ok(rate..=rate)
}

/// Wraps an `OSStatus` HAL call. Non-zero status gives a structured
/// `NtakkerError::IoError` carrying the call site label and the raw status.
fn check(status: OSStatus, label: &str) -> Result<(), NtakkerError> {
    if status != 0 {
        return Err(NtakkerError::IoError(format!("CoreAudio HAL: {label} failed (OSStatus {status})")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors() {
        assert_eq!(K_AUDIO_HARDWARE_PROPERTY_DEVICES, 0x6465_7623);
        assert_eq!(K_AUDIO_DEVICE_PROPERTY_SCOPE_INPUT, 0x696E_7074);
        assert_eq!(size_of::<AudioBuffer>(), 16);
        assert_eq!(size_of::<AudioValueRange>(), 16);
    }

    #[test]
    fn check_message() {
        assert_eq!(
            check(560947818, "kAudioHardwarePropertyDevices size").unwrap_err().to_string(),
            "I/O error: CoreAudio HAL: kAudioHardwarePropertyDevices size failed (OSStatus 560947818)"
        );
    }

    #[test]
    fn list_inputs_is_sorted_and_only_inputs() {
        // The devices of the machine the test runs on (possibly none).
        let devices = AudioDeviceEnumerator::list_inputs().unwrap();
        for device in &devices {
            assert!(device.channel_count > 0);
            assert!(device.sample_rate_range.start() <= device.sample_rate_range.end());
        }
        assert_eq!(AudioDeviceEnumerator::list_inputs().unwrap(), devices);
        if let Some(first) = devices.first() {
            let found = AudioDeviceEnumerator::find(&first.uid, None).unwrap();
            assert_eq!(found.as_ref(), Some(first));
        }
        assert_eq!(AudioDeviceEnumerator::find("no such device \u{1F600}", None).unwrap(), None);
    }
}
