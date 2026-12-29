//! `NSError` and Objective-C exceptions as Rust errors.

use std::fmt;
use std::panic::AssertUnwindSafe;

use objc2::rc::Retained;
use objc2_foundation::NSError;

pub type Result<T> = std::result::Result<T, Error>;

/// `NSCocoaErrorDomain`.
pub const NS_COCOA_ERROR_DOMAIN: &str = "NSCocoaErrorDomain";
/// `NSFileNoSuchFileError`.
pub const NS_FILE_NO_SUCH_FILE_ERROR: isize = 4;
/// `NSFileReadNoPermissionError`.
pub const NS_FILE_READ_NO_PERMISSION_ERROR: isize = 257;
/// `NSFileReadNoSuchFileError`.
pub const NS_FILE_READ_NO_SUCH_FILE_ERROR: isize = 260;
/// `NSFileWriteNoPermissionError`.
pub const NS_FILE_WRITE_NO_PERMISSION_ERROR: isize = 513;
/// `NSFileWriteFileExistsError`.
pub const NS_FILE_WRITE_FILE_EXISTS_ERROR: isize = 516;
/// The domain of the errors of opening and writing an `AVAudioFile`
/// and of `AVAudioEngine`; the code is the `OSStatus` (2003334207 =
/// `'wht?'` for a file that cannot be opened, -50 for a buffer of the
/// wrong format).
pub const AVF_AUDIO_ERROR_DOMAIN: &str = "com.apple.coreaudio.avfaudio";
/// `NSOSStatusErrorDomain`: the domain of the error of reading an
/// `AVAudioFile` at or past its end, with code [`EOF_ERR`].
pub const NS_OS_STATUS_ERROR_DOMAIN: &str = "NSOSStatusErrorDomain";
/// `eofErr`.
pub const EOF_ERR: isize = -39;

/// What Swift sees as `error as NSError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NsError {
    /// `NSError.domain`.
    pub domain: String,
    /// `NSError.code`.
    pub code: isize,
    /// `error.localizedDescription`, in the process's language.
    pub localized_description: String,
    /// `String(describing: error)` is not reproduced; this is
    /// `NSError.description` (`Error Domain=… Code=… "…" UserInfo={…}`),
    /// for logs.
    pub description: String,
}

impl NsError {
    pub(crate) fn from_objc(error: &NSError) -> Self {
        objc2::rc::autoreleasepool(|_| NsError {
            domain: error.domain().to_string(),
            code: error.code(),
            localized_description: error.localizedDescription().to_string(),
            description: format!("{error:?}"),
        })
    }
}

impl fmt::Display for NsError {
    /// Exactly `error.localizedDescription`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.localized_description)
    }
}

impl std::error::Error for NsError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The framework call failed the way Swift's `throws` reports it.
    Ns(NsError),
    /// The framework raised an Objective-C exception. The Swift app
    /// would have crashed here; `description` is the exception's name
    /// and reason.
    Exception { description: String },
}

impl Error {
    /// `error.localizedDescription`. For an exception (which Swift never
    /// gets to show) the exception's text.
    pub fn localized_description(&self) -> &str {
        match self {
            Error::Ns(e) => &e.localized_description,
            Error::Exception { description } => description,
        }
    }

    /// The `NSError`, unless this is an exception.
    pub fn ns_error(&self) -> Option<&NsError> {
        match self {
            Error::Ns(e) => Some(e),
            Error::Exception { .. } => None,
        }
    }

    /// `(error as NSError).domain`; `None` for an exception.
    pub fn domain(&self) -> Option<&str> {
        self.ns_error().map(|e| e.domain.as_str())
    }

    /// `(error as NSError).code`; `None` for an exception.
    pub fn code(&self) -> Option<isize> {
        self.ns_error().map(|e| e.code)
    }

    /// Whether this is the given `NSError` domain and code.
    pub fn is(&self, domain: &str, code: isize) -> bool {
        matches!(self, Error::Ns(e) if e.domain == domain && e.code == code)
    }
}

impl fmt::Display for Error {
    /// Exactly `error.localizedDescription` for an `NSError`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.localized_description())
    }
}

impl std::error::Error for Error {}

impl From<NsError> for Error {
    fn from(e: NsError) -> Self {
        Error::Ns(e)
    }
}

impl From<Retained<NSError>> for Error {
    fn from(e: Retained<NSError>) -> Self {
        Error::Ns(NsError::from_objc(&e))
    }
}

/// Run `f`, turning an Objective-C exception into `Error::Exception`.
pub(crate) fn catch_exception<R>(f: impl FnOnce() -> R) -> Result<R> {
    objc2::exception::catch(AssertUnwindSafe(f)).map_err(|exception| Error::Exception {
        description: match exception {
            Some(e) => format!("{e:?}"),
            None => "exception (nil)".to_owned(),
        },
    })
}

/// Run `f` in an autorelease pool, catching exceptions; an `NSError`
/// from `f` and an exception both end up in the `Result`.
pub(crate) fn guarded<R>(
    f: impl FnOnce() -> std::result::Result<R, Retained<NSError>>,
) -> Result<R> {
    objc2::rc::autoreleasepool(|_| match catch_exception(f) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(Error::from(error)),
        Err(exception) => Err(exception),
    })
}

/// For calls that cannot fail in Swift (getters, setters): an exception
/// is a programming error there and crashes the Swift app; here it
/// panics with the exception's text.
pub(crate) fn infallible<R>(what: &str, f: impl FnOnce() -> R) -> R {
    objc2::rc::autoreleasepool(|_| match catch_exception(f) {
        Ok(value) => value,
        Err(e) => panic!("{what}: {e}"),
    })
}
