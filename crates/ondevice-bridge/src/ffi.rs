//! The C ABI of `libUntypeOnDevice.dylib` (see
//! `bridge/ondevice-bridge/include/untype_ondevice.h`) and its loader.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Environment variable naming the dylib to load (development and tests).
pub const DYLIB_ENV: &str = "UNTYPE_ONDEVICE_DYLIB";

/// File name of the dylib.
pub const DYLIB_FILE_NAME: &str = "libUntypeOnDevice.dylib";

/// The major version of the bridge this crate speaks.
pub const BRIDGE_MAJOR_VERSION: &str = "1";

/// `untype_ondevice_provider_t`.
pub type ProviderHandle = *mut c_void;

/// The functions of `untype_ondevice.h`, resolved from the loaded dylib.
pub struct Api {
    /// `char *untype_ondevice_version(void)`
    pub version: unsafe extern "C" fn() -> *mut c_char,
    /// `void untype_ondevice_string_free(char *)`
    pub string_free: unsafe extern "C" fn(*mut c_char),
    /// `char *untype_ondevice_defaults(void)`
    pub defaults: unsafe extern "C" fn() -> *mut c_char,
    /// `untype_ondevice_provider_t untype_ondevice_provider_create(const char *kind, const char *config_json, char **error_json_out)`
    pub provider_create:
        unsafe extern "C" fn(*const c_char, *const c_char, *mut *mut c_char) -> ProviderHandle,
    /// `char *untype_ondevice_provider_properties(untype_ondevice_provider_t)`
    pub provider_properties: unsafe extern "C" fn(ProviderHandle) -> *mut c_char,
    /// `char *untype_ondevice_provider_prepare(untype_ondevice_provider_t)`
    pub provider_prepare: unsafe extern "C" fn(ProviderHandle) -> *mut c_char,
    /// `char *untype_ondevice_provider_transcribe(untype_ondevice_provider_t, const float *samples, ptrdiff_t sample_count, const char *request_json)`
    pub provider_transcribe:
        unsafe extern "C" fn(ProviderHandle, *const f32, isize, *const c_char) -> *mut c_char,
    /// `char *untype_ondevice_provider_open_streaming_session(untype_ondevice_provider_t, const char *request_json)`
    pub provider_open_streaming_session:
        unsafe extern "C" fn(ProviderHandle, *const c_char) -> *mut c_char,
    /// `void untype_ondevice_provider_cancel(untype_ondevice_provider_t)`
    pub provider_cancel: unsafe extern "C" fn(ProviderHandle),
    /// `void untype_ondevice_provider_release(untype_ondevice_provider_t)`
    pub provider_release: unsafe extern "C" fn(ProviderHandle),
}

/// Why the dylib is not available.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LoadError {
    /// No file at any of the places searched.
    #[error("{DYLIB_FILE_NAME} not found (tried: {})", display_paths(.tried))]
    NotFound { tried: Vec<PathBuf> },
    /// A file was found but could not be used.
    #[error("{} could not be loaded: {reason}", .path.display())]
    LoadFailed { path: PathBuf, reason: String },
}

fn display_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Where the dylib is looked for, in order: the path in
/// `UNTYPE_ONDEVICE_DYLIB` when set, then
/// `<executable dir>/../Frameworks/libUntypeOnDevice.dylib` (app bundle),
/// then `<executable dir>/libUntypeOnDevice.dylib`.
pub fn candidate_paths(
    env_value: Option<&std::ffi::OsStr>,
    executable: Option<&Path>,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(value) = env_value {
        paths.push(PathBuf::from(value));
    }
    if let Some(dir) = executable.and_then(Path::parent) {
        paths.push(dir.join("..").join("Frameworks").join(DYLIB_FILE_NAME));
        paths.push(dir.join(DYLIB_FILE_NAME));
    }
    paths
}

/// The loaded dylib. It is never unloaded (a Swift image cannot be).
pub struct Library {
    path: PathBuf,
    api: Api,
}

impl Library {
    /// The process-wide library, loading it on first use. A failed attempt
    /// is not remembered: the next call searches again.
    pub fn get() -> Result<&'static Library, LoadError> {
        static LIBRARY: OnceLock<Library> = OnceLock::new();
        if let Some(library) = LIBRARY.get() {
            return Ok(library);
        }
        let env_value = std::env::var_os(DYLIB_ENV);
        let executable = std::env::current_exe().ok();
        let tried = candidate_paths(env_value.as_deref(), executable.as_deref());
        let Some(path) = tried.iter().find(|p| p.is_file()) else {
            return Err(LoadError::NotFound { tried });
        };
        let library = Library::open(path)?;
        Ok(LIBRARY.get_or_init(|| library))
    }

    /// The file the library was loaded from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn api(&self) -> &Api {
        &self.api
    }

    fn open(path: &Path) -> Result<Library, LoadError> {
        let failed = |reason: String| LoadError::LoadFailed {
            path: path.to_path_buf(),
            reason,
        };
        let c_path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| failed("the path contains a NUL byte".to_string()))?;
        // SAFETY: `c_path` is a valid C string; dlopen has no other
        // preconditions.
        let handle = unsafe { dlopen(c_path.as_ptr(), RTLD_NOW | RTLD_LOCAL) };
        if handle.is_null() {
            return Err(failed(last_dl_error()));
        }
        // SAFETY (all `symbol` calls): each name is a function of
        // `untype_ondevice.h` with exactly the signature of its `Api` field.
        let api = unsafe {
            Api {
                version: symbol(handle, c"untype_ondevice_version").map_err(&failed)?,
                string_free: symbol(handle, c"untype_ondevice_string_free").map_err(&failed)?,
                defaults: symbol(handle, c"untype_ondevice_defaults").map_err(&failed)?,
                provider_create: symbol(handle, c"untype_ondevice_provider_create")
                    .map_err(&failed)?,
                provider_properties: symbol(handle, c"untype_ondevice_provider_properties")
                    .map_err(&failed)?,
                provider_prepare: symbol(handle, c"untype_ondevice_provider_prepare")
                    .map_err(&failed)?,
                provider_transcribe: symbol(handle, c"untype_ondevice_provider_transcribe")
                    .map_err(&failed)?,
                provider_open_streaming_session: symbol(
                    handle,
                    c"untype_ondevice_provider_open_streaming_session",
                )
                .map_err(&failed)?,
                provider_cancel: symbol(handle, c"untype_ondevice_provider_cancel")
                    .map_err(&failed)?,
                provider_release: symbol(handle, c"untype_ondevice_provider_release")
                    .map_err(&failed)?,
            }
        };
        let library = Library {
            path: path.to_path_buf(),
            api,
        };
        // SAFETY: `version` takes no arguments and returns an owned string.
        let version = unsafe { library.take_string((library.api.version)()) }
            .ok_or_else(|| failed("untype_ondevice_version returned NULL".to_string()))?;
        if version.split('.').next() != Some(BRIDGE_MAJOR_VERSION) {
            return Err(failed(format!(
                "bridge version {version} is not supported (this build needs {BRIDGE_MAJOR_VERSION}.x)"
            )));
        }
        Ok(library)
    }

    /// Copy a string returned by the library and free the original. `None`
    /// for NULL.
    ///
    /// # Safety
    /// `pointer` must be NULL or a string this library returned that has
    /// not been freed yet; it must not be used afterwards.
    pub unsafe fn take_string(&self, pointer: *mut c_char) -> Option<String> {
        if pointer.is_null() {
            return None;
        }
        // SAFETY: the library returns malloc'ed NUL-terminated strings and
        // hands ownership to the caller; it is freed exactly once, here.
        unsafe {
            let text = CStr::from_ptr(pointer).to_string_lossy().into_owned();
            (self.api.string_free)(pointer);
            Some(text)
        }
    }
}

/// Resolve `name` as a function pointer of type `F`.
///
/// # Safety
/// `F` must be the `extern "C" fn` type of the symbol.
unsafe fn symbol<F: Copy>(handle: *mut c_void, name: &CStr) -> Result<F, String> {
    assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
    // SAFETY: `handle` comes from dlopen and `name` is a C string.
    let pointer = unsafe { dlsym(handle, name.as_ptr()) };
    if pointer.is_null() {
        return Err(format!("symbol {} is missing", name.to_string_lossy()));
    }
    // SAFETY: a non-null code pointer of the type the caller vouches for.
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, F>(&pointer) })
}

fn last_dl_error() -> String {
    // SAFETY: dlerror returns NULL or a C string valid until the next dl call
    // on this thread.
    unsafe {
        let message = dlerror();
        if message.is_null() {
            "dlopen failed".to_string()
        } else {
            CStr::from_ptr(message).to_string_lossy().into_owned()
        }
    }
}

const RTLD_NOW: c_int = 0x2;
const RTLD_LOCAL: c_int = 0x4;

// libSystem (always linked on macOS).
unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlerror() -> *mut c_char;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn candidate_paths_are_env_then_frameworks_then_executable_dir() {
        let paths = candidate_paths(
            Some(OsStr::new("/dev/build/libUntypeOnDevice.dylib")),
            Some(Path::new(
                "/Applications/untype studio.app/Contents/MacOS/untype-studio",
            )),
        );
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/dev/build/libUntypeOnDevice.dylib"),
                PathBuf::from(
                    "/Applications/untype studio.app/Contents/MacOS/../Frameworks/libUntypeOnDevice.dylib"
                ),
                PathBuf::from(
                    "/Applications/untype studio.app/Contents/MacOS/libUntypeOnDevice.dylib"
                ),
            ]
        );
    }

    #[test]
    fn candidate_paths_without_env() {
        let paths = candidate_paths(None, Some(Path::new("/x/bin/app")));
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/x/bin/../Frameworks/libUntypeOnDevice.dylib"),
                PathBuf::from("/x/bin/libUntypeOnDevice.dylib"),
            ]
        );
    }

    #[test]
    fn not_found_names_the_paths_tried() {
        let error = LoadError::NotFound {
            tried: vec![
                PathBuf::from("/a/libUntypeOnDevice.dylib"),
                PathBuf::from("/b/libUntypeOnDevice.dylib"),
            ],
        };
        assert_eq!(
            error.to_string(),
            "libUntypeOnDevice.dylib not found (tried: /a/libUntypeOnDevice.dylib, /b/libUntypeOnDevice.dylib)"
        );
    }
}
