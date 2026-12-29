//! The safe wrapper around one Swift provider object.

use std::ffi::{CString, c_char};

use crate::ffi::{Library, LoadError, ProviderHandle};
use crate::types::{
    CallRequest, ChunkPolicy, Defaults, Envelope, ProviderConfig, ProviderKind, ProviderProperties,
    SourceTag, SwiftError, TranscribeValue, TranscriptionMode, TranscriptionOptions,
};

/// What can go wrong when using the bridge.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    /// `libUntypeOnDevice.dylib` was not found or could not be loaded; the
    /// on-device providers are unavailable in this process.
    #[error(transparent)]
    Unavailable(#[from] LoadError),
    /// The Swift call threw. `cancelled` is `Task.isCancelled` of the Swift
    /// task when it ended.
    #[error("{error}")]
    Swift {
        error: Box<SwiftError>,
        cancelled: bool,
    },
    /// The bridge answered with something this crate does not understand
    /// (a version mismatch or a bug).
    #[error("on-device bridge protocol error: {0}")]
    Protocol(String),
}

/// The result of a blocking Swift call that returned normally.
#[derive(Debug, Clone, PartialEq)]
pub struct Completed<T> {
    /// What the Swift method returned.
    pub value: T,
    /// `Task.isCancelled` of the Swift task when the call ended: `cancel()`
    /// reached it, but the Swift code still returned a value.
    pub cancelled: bool,
}

/// The bridge's version (`untype_ondevice_version`).
pub fn version() -> Result<String, Error> {
    let library = Library::get()?;
    // SAFETY: takes no arguments; returns an owned string.
    unsafe { library.take_string((library.api().version)()) }
        .ok_or_else(|| Error::Protocol("untype_ondevice_version returned NULL".into()))
}

/// Constants of the Swift sources (`untype_ondevice_defaults`).
pub fn defaults() -> Result<Defaults, Error> {
    let library = Library::get()?;
    // SAFETY: takes no arguments; returns an owned string.
    let json = unsafe { library.take_string((library.api().defaults)()) }
        .ok_or_else(|| Error::Protocol("untype_ondevice_defaults returned NULL".into()))?;
    parse(&json, "defaults")
}

/// One Swift `WhisperKitTranscriptionProvider` or
/// `ParakeetTranscriptionProvider`, built by the Swift
/// `TranscriptionProviderFactory`.
///
/// The blocking methods run the Swift `async` method and wait for it; call
/// them off the main thread. Several calls may run at once (the Swift
/// providers are actors and serialise inference themselves), and `cancel`
/// may be called from any thread while they run.
pub struct OnDeviceProvider {
    library: &'static Library,
    handle: ProviderHandle,
    properties: ProviderProperties,
}

// SAFETY: the handle is a retained Swift object whose state is guarded by a
// lock, wrapping a `Sendable` provider actor; every bridge function may be
// called from any thread and concurrently (see `untype_ondevice.h`).
unsafe impl Send for OnDeviceProvider {}
unsafe impl Sync for OnDeviceProvider {}

impl OnDeviceProvider {
    /// Build the provider from the factory inputs in `config_json`
    /// (the JSON form of [`ProviderConfig`]). Loads no model.
    pub fn create(kind: ProviderKind, config_json: &str) -> Result<Self, Error> {
        let library = Library::get()?;
        let api = library.api();
        let kind_c = c_string(kind.as_str())?;
        let config_c = c_string(config_json)?;
        let mut error_json: *mut c_char = std::ptr::null_mut();
        // SAFETY: both strings are valid C strings for the duration of the
        // call; `error_json` is a valid out-pointer.
        let handle =
            unsafe { (api.provider_create)(kind_c.as_ptr(), config_c.as_ptr(), &mut error_json) };
        // SAFETY: NULL or an owned string written by the call above.
        let error_json = unsafe { library.take_string(error_json) };
        if handle.is_null() {
            let json = error_json.ok_or_else(|| {
                Error::Protocol("provider_create returned NULL without an error".into())
            })?;
            return Err(Error::Swift {
                error: Box::new(parse(&json, "create error")?),
                cancelled: false,
            });
        }
        // From here the handle is owned by `provider` (released on drop).
        let mut provider = OnDeviceProvider {
            library,
            handle,
            properties: ProviderProperties {
                kind: String::new(),
                id: String::new(),
                display_name: String::new(),
                supported_modes: Vec::new(),
                chunk_policy: ChunkPolicy::DrainAll,
                model_name: None,
                minimum_samples: 0,
            },
        };
        // SAFETY: the handle is live; the call returns an owned string.
        let json = unsafe { library.take_string((api.provider_properties)(handle)) }
            .ok_or_else(|| Error::Protocol("provider_properties returned NULL".into()))?;
        provider.properties = parse(&json, "properties")?;
        Ok(provider)
    }

    /// [`create`](Self::create) from a typed configuration.
    pub fn create_with_config(kind: ProviderKind, config: &ProviderConfig) -> Result<Self, Error> {
        let json = serde_json::to_string(config).map_err(|e| Error::Protocol(e.to_string()))?;
        Self::create(kind, &json)
    }

    /// Everything the Swift provider exposes without loading a model, read
    /// once when the provider was created (all are constants of the Swift
    /// object).
    pub fn properties(&self) -> &ProviderProperties {
        &self.properties
    }

    /// Swift `provider.id`.
    pub fn id(&self) -> &str {
        &self.properties.id
    }

    /// Swift `provider.displayName`.
    pub fn display_name(&self) -> &str {
        &self.properties.display_name
    }

    /// Swift `provider.supportedModes`.
    pub fn supported_modes(&self) -> &[TranscriptionMode] {
        &self.properties.supported_modes
    }

    /// Swift `provider.chunkPolicy`.
    pub fn chunk_policy(&self) -> ChunkPolicy {
        self.properties.chunk_policy
    }

    /// The model name the Swift factory resolved.
    pub fn model_name(&self) -> Option<&str> {
        self.properties.model_name.as_deref()
    }

    /// Below this many samples `transcribe` returns `""`.
    pub fn minimum_samples(&self) -> usize {
        self.properties.minimum_samples
    }

    /// Swift `provider.prepare()`: load the model now (the first time, this
    /// downloads it). Blocks until the Swift call ends.
    pub fn prepare(&self) -> Result<Completed<()>, Error> {
        // SAFETY: the handle is live for `&self`.
        let json = unsafe { (self.library.api().provider_prepare)(self.handle) };
        let (_, cancelled) = self.envelope(json, "prepare")?;
        Ok(Completed {
            value: (),
            cancelled,
        })
    }

    /// Swift `provider.transcribe(samples:source:options:)`. `samples` is
    /// 16 kHz mono in `[-1, 1]`. Blocks until the Swift call ends.
    pub fn transcribe(
        &self,
        samples: &[f32],
        source: SourceTag,
        options: &TranscriptionOptions,
    ) -> Result<Completed<String>, Error> {
        let request = request_json(source, options)?;
        let count = isize::try_from(samples.len())
            .map_err(|_| Error::Protocol("too many samples".into()))?;
        // SAFETY: `samples` is valid for `count` floats and is copied by the
        // bridge before the call returns; `request` is a valid C string.
        let json = unsafe {
            (self.library.api().provider_transcribe)(
                self.handle,
                samples.as_ptr(),
                count,
                request.as_ptr(),
            )
        };
        let (value, cancelled) = self.envelope(json, "transcribe")?;
        let value: TranscribeValue = serde_json::from_value(value)
            .map_err(|e| Error::Protocol(format!("transcribe value: {e}")))?;
        Ok(Completed {
            value: value.text,
            cancelled,
        })
    }

    /// Swift `provider.openStreamingSession(source:options:)`. Both
    /// on-device providers are batch-only and throw
    /// `transcriptionConfigConflict`, so this always returns `Err`.
    pub fn open_streaming_session(
        &self,
        source: SourceTag,
        options: &TranscriptionOptions,
    ) -> Result<std::convert::Infallible, Error> {
        let request = request_json(source, options)?;
        // SAFETY: live handle, valid C string.
        let json = unsafe {
            (self.library.api().provider_open_streaming_session)(self.handle, request.as_ptr())
        };
        self.envelope(json, "open_streaming_session")?;
        Err(Error::Protocol(
            "open_streaming_session returned success".into(),
        ))
    }

    /// Cancel the Swift task of every call currently running on this
    /// provider (`Task.cancel()`). Cooperative: the calls return when the
    /// Swift code notices. Calls started later are not affected, so the
    /// caller keeps its own cancel flag and checks it between chunks, where
    /// Swift calls `Task.checkCancellation()`.
    pub fn cancel(&self) {
        // SAFETY: the handle is live for `&self`.
        unsafe { (self.library.api().provider_cancel)(self.handle) }
    }

    fn envelope(&self, json: *mut c_char, what: &str) -> Result<(serde_json::Value, bool), Error> {
        // SAFETY: `json` was just returned by the library to this caller.
        let json = unsafe { self.library.take_string(json) }
            .ok_or_else(|| Error::Protocol(format!("{what} returned NULL")))?;
        let envelope: Envelope = parse(&json, what)?;
        match (envelope.ok, envelope.error) {
            (true, _) => Ok((envelope.value, envelope.cancelled)),
            (false, Some(error)) => Err(Error::Swift {
                error: Box::new(error),
                cancelled: envelope.cancelled,
            }),
            (false, None) => Err(Error::Protocol(format!("{what} failed without an error"))),
        }
    }
}

impl Drop for OnDeviceProvider {
    fn drop(&mut self) {
        // No call can be running: they borrow `self`. The loaded model stays
        // in Swift's process-wide `OnDeviceModelCache` until idle for 600 s,
        // as in the Swift app.
        // SAFETY: the handle is live and released exactly once.
        unsafe { (self.library.api().provider_release)(self.handle) }
    }
}

impl std::fmt::Debug for OnDeviceProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OnDeviceProvider")
            .field("properties", &self.properties)
            .finish()
    }
}

fn request_json(source: SourceTag, options: &TranscriptionOptions) -> Result<CString, Error> {
    let json = serde_json::to_string(&CallRequest { source, options })
        .map_err(|e| Error::Protocol(e.to_string()))?;
    c_string(&json)
}

fn c_string(text: &str) -> Result<CString, Error> {
    CString::new(text)
        .map_err(|_| Error::Protocol("a string for the bridge contains a NUL byte".into()))
}

fn parse<T: serde::de::DeserializeOwned>(json: &str, what: &str) -> Result<T, Error> {
    serde_json::from_str(json).map_err(|e| Error::Protocol(format!("{what}: {e} in {json}")))
}
