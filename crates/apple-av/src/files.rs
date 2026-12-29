//! The `FileManager` / `URL` calls of the Swift code whose behaviour
//! `std::fs` does not reproduce: creation dates, the Trash, atomic
//! replacement, the system's item-replacement folder, directory
//! listings that skip hidden files, and the moves and copies whose
//! `NSError` text the app shows to the user.
//!
//! All of them go through `FileManager.default`, which is safe to use
//! from any thread.

use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSArray, NSDate, NSDictionary, NSDirectoryEnumerationOptions, NSFileCreationDate,
    NSFileManager, NSFileManagerItemReplacementOptions, NSFileModificationDate,
    NSSearchPathDirectory, NSSearchPathDomainMask, NSString, NSURLCreationDateKey,
    NSURLFileSizeKey, NSURLIsDirectoryKey, NSURL,
};

use crate::audio_file::file_url;
use crate::error::{guarded, Result};

/// Seconds between 1970-01-01 and 2001-01-01 (`Date.timeIntervalBetween1970AndReferenceDate`).
pub const SECONDS_FROM_1970_TO_REFERENCE_DATE: f64 = 978_307_200.0;

/// A Swift `Date`: seconds since 2001-01-01 00:00:00 UTC as a `Double`
/// (`timeIntervalSinceReferenceDate`), which is exactly what `Date`
/// stores. Kept as the same `f64` so that a date read from one file and
/// set on another goes through unchanged.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct FileDate {
    /// `date.timeIntervalSinceReferenceDate`.
    pub since_reference_date: f64,
}

impl FileDate {
    /// `Date(timeIntervalSinceReferenceDate: t)`.
    pub fn from_reference_date(t: f64) -> Self {
        FileDate { since_reference_date: t }
    }

    /// `Date(timeIntervalSince1970: t)`.
    pub fn from_unix_seconds(t: f64) -> Self {
        FileDate { since_reference_date: t - SECONDS_FROM_1970_TO_REFERENCE_DATE }
    }

    /// From whole seconds since 1970 and nanoseconds (a
    /// `jiff::Timestamp`'s `as_second()` and `subsec_nanosecond()`).
    /// The whole seconds are moved to the reference date exactly before
    /// the fraction is added, so nothing is lost to the size of the
    /// 1970-based number.
    pub fn from_unix_seconds_nanos(seconds: i64, nanos: i32) -> Self {
        FileDate {
            since_reference_date: (seconds - 978_307_200) as f64 + f64::from(nanos) / 1e9,
        }
    }

    /// `date.timeIntervalSince1970`.
    pub fn unix_seconds(self) -> f64 {
        self.since_reference_date + SECONDS_FROM_1970_TO_REFERENCE_DATE
    }

    fn to_nsdate(self) -> Retained<NSDate> {
        NSDate::dateWithTimeIntervalSinceReferenceDate(self.since_reference_date)
    }

    fn from_object(value: Retained<AnyObject>) -> Option<Self> {
        let date = value.downcast::<NSDate>().ok()?;
        Some(FileDate { since_reference_date: date.timeIntervalSinceReferenceDate() })
    }
}

fn ns_path(path: &Path) -> Retained<NSString> {
    NSString::from_str(
        path.to_str().unwrap_or_else(|| panic!("path is not valid UTF-8: {}", path.display())),
    )
}

fn url_path(url: &NSURL) -> PathBuf {
    url.to_file_path().expect("a file URL from FileManager has a file path")
}

/// `try? url.resourceValues(forKeys: [.creationDateKey]).creationDate`
/// (`RecordingLibraryScanner.creationDate`): `None` when the file cannot
/// be read or has no creation date.
pub fn creation_date(path: impl AsRef<Path>) -> Option<FileDate> {
    let url = file_url(path.as_ref());
    guarded(|| {
        let mut value: Option<Retained<AnyObject>> = None;
        // SAFETY: `NSURLCreationDateKey` is a valid resource key and
        // `value` a valid out-pointer; the value of this key is an
        // `NSDate` (checked by the downcast).
        unsafe { url.getResourceValue_forKey_error(&mut value, NSURLCreationDateKey) }?;
        Ok(value.and_then(FileDate::from_object))
    })
    .ok()
    .flatten()
}

/// `(try? fm.attributesOfItem(atPath: path))?[.modificationDate] as? Date`
/// (`RecordingFileOps.ensureNotRecording`).
pub fn modification_date(path: impl AsRef<Path>) -> Option<FileDate> {
    let path = ns_path(path.as_ref());
    guarded(|| {
        let attributes = NSFileManager::defaultManager().attributesOfItemAtPath_error(&path)?;
        // SAFETY: reading an extern constant of Foundation.
        let key = unsafe { NSFileModificationDate };
        Ok(attributes.objectForKey(key).and_then(FileDate::from_object))
    })
    .ok()
    .flatten()
}

/// `try fm.setAttributes([.creationDate: date], ofItemAtPath: path)`.
/// (The Swift call sites use `try?`: ignore the result the same way.)
pub fn set_creation_date(path: impl AsRef<Path>, date: FileDate) -> Result<()> {
    let path = ns_path(path.as_ref());
    guarded(|| {
        let value: Retained<AnyObject> = Retained::into_super(Retained::into_super(date.to_nsdate()));
        // SAFETY: reading an extern constant of Foundation.
        let key = unsafe { NSFileCreationDate };
        let attributes: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&[key], &[&*value]);
        // SAFETY: the dictionary maps a file attribute key to the type
        // that key takes (`NSFileCreationDate` → `NSDate`).
        unsafe { NSFileManager::defaultManager().setAttributes_ofItemAtPath_error(&attributes, &path) }
    })
}

/// `try fm.trashItem(at: url, resultingItemURL: &out)`: moves the item
/// to the Trash and gives where it went (`out`, which may be `nil` —
/// the Swift code then uses the original URL).
pub fn trash_item(path: impl AsRef<Path>) -> Result<Option<PathBuf>> {
    let url = file_url(path.as_ref());
    guarded(|| {
        let mut out: Option<Retained<NSURL>> = None;
        NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, Some(&mut out))?;
        Ok(out.map(|u| url_path(&u)))
    })
}

fn url_for_directory(
    directory: NSSearchPathDirectory,
    appropriate_for: &Path,
    create: bool,
) -> Result<PathBuf> {
    let url = file_url(appropriate_for);
    guarded(|| {
        NSFileManager::defaultManager()
            .URLForDirectory_inDomain_appropriateForURL_create_error(
                directory,
                NSSearchPathDomainMask::UserDomainMask,
                Some(&url),
                create,
            )
            .map(|u| url_path(&u))
    })
}

/// `try fm.url(for: .trashDirectory, in: .userDomainMask,
/// appropriateFor: url, create: create)`: the Trash folder that belongs
/// to the volume of `appropriate_for`.
pub fn trash_directory(appropriate_for: impl AsRef<Path>, create: bool) -> Result<PathBuf> {
    url_for_directory(NSSearchPathDirectory::TrashDirectory, appropriate_for.as_ref(), create)
}

/// `try fm.url(for: .itemReplacementDirectory, in: .userDomainMask,
/// appropriateFor: url, create: true)`: a new, empty temporary folder
/// on the volume of `appropriate_for` (each call makes another one; the
/// caller removes it).
pub fn item_replacement_directory(appropriate_for: impl AsRef<Path>, create: bool) -> Result<PathBuf> {
    url_for_directory(NSSearchPathDirectory::ItemReplacementDirectory, appropriate_for.as_ref(), create)
}

/// `try fm.replaceItemAt(original, withItemAt: newItem)` (no backup
/// name, no options): `newItem` takes the place of `original`
/// atomically and is gone from where it was. Returns the resulting URL
/// (Swift's return value).
pub fn replace_item_at(original: impl AsRef<Path>, with_item: impl AsRef<Path>) -> Result<Option<PathBuf>> {
    let original = file_url(original.as_ref());
    let new_item = file_url(with_item.as_ref());
    guarded(|| {
        let mut out: Option<Retained<NSURL>> = None;
        NSFileManager::defaultManager()
            .replaceItemAtURL_withItemAtURL_backupItemName_options_resultingItemURL_error(
                &original,
                &new_item,
                None,
                NSFileManagerItemReplacementOptions(0),
                Some(&mut out),
            )?;
        Ok(out.map(|u| url_path(&u)))
    })
}

/// `try fm.moveItem(at: from, to: to)`. Fails when `to` exists.
pub fn move_item(from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
    let (from, to) = (file_url(from.as_ref()), file_url(to.as_ref()));
    guarded(|| NSFileManager::defaultManager().moveItemAtURL_toURL_error(&from, &to))
}

/// `try fm.copyItem(at: from, to: to)`. Fails when `to` exists.
pub fn copy_item(from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
    let (from, to) = (file_url(from.as_ref()), file_url(to.as_ref()));
    guarded(|| NSFileManager::defaultManager().copyItemAtURL_toURL_error(&from, &to))
}

/// `try fm.removeItem(at: url)`: a file, or a folder with its contents.
pub fn remove_item(path: impl AsRef<Path>) -> Result<()> {
    let url = file_url(path.as_ref());
    guarded(|| NSFileManager::defaultManager().removeItemAtURL_error(&url))
}

/// `try fm.createDirectory(at: url, withIntermediateDirectories: intermediates)`.
pub fn create_directory(path: impl AsRef<Path>, with_intermediate_directories: bool) -> Result<()> {
    let url = file_url(path.as_ref());
    guarded(|| {
        // SAFETY: nil attributes are allowed.
        unsafe {
            NSFileManager::defaultManager()
                .createDirectoryAtURL_withIntermediateDirectories_attributes_error(
                    &url,
                    with_intermediate_directories,
                    None,
                )
        }
    })
}

/// `fm.fileExists(atPath: path)` (follows symbolic links).
pub fn file_exists(path: impl AsRef<Path>) -> bool {
    let path = ns_path(path.as_ref());
    objc2::rc::autoreleasepool(|_| NSFileManager::defaultManager().fileExistsAtPath(&path))
}

/// `try fm.contentsOfDirectory(atPath: path)`: the names in the folder,
/// in the order the system gives them, hidden ones included.
pub fn contents_of_directory_names(path: impl AsRef<Path>) -> Result<Vec<String>> {
    let path = ns_path(path.as_ref());
    guarded(|| {
        let names = NSFileManager::defaultManager().contentsOfDirectoryAtPath_error(&path)?;
        Ok(names.iter().map(|n| n.to_string()).collect())
    })
}

/// `try fm.contentsOfDirectory(at: dir, includingPropertiesForKeys:
/// [.isDirectoryKey, .creationDateKey, .fileSizeKey], options: …)` with
/// `.skipsHiddenFiles` and/or `.skipsPackageDescendants`
/// (`RecordingLibraryScanner`). "Hidden" is the system's notion: a
/// leading dot or the hidden flag. The entries come in the order the
/// system gives them.
pub fn contents_of_directory(
    dir: impl AsRef<Path>,
    skips_hidden_files: bool,
    skips_package_descendants: bool,
) -> Result<Vec<PathBuf>> {
    let url = file_url(dir.as_ref());
    guarded(|| {
        let mut options = NSDirectoryEnumerationOptions(0);
        if skips_hidden_files {
            options |= NSDirectoryEnumerationOptions::SkipsHiddenFiles;
        }
        if skips_package_descendants {
            options |= NSDirectoryEnumerationOptions::SkipsPackageDescendants;
        }
        // SAFETY: reading extern constants of Foundation.
        let keys: Retained<NSArray<NSString>> = unsafe {
            NSArray::from_slice(&[NSURLIsDirectoryKey, NSURLCreationDateKey, NSURLFileSizeKey])
        };
        let entries = NSFileManager::defaultManager()
            .contentsOfDirectoryAtURL_includingPropertiesForKeys_options_error(&url, Some(&keys), options)?;
        Ok(entries.iter().map(|u| url_path(&u)).collect())
    })
}

/// `url.resolvingSymlinksInPath().path`, through `NSURL`
/// (`URLByResolvingSymlinksInPath`): symbolic links resolved, `.` and
/// `..` removed, and a leading `/private` dropped where the shorter
/// path names the same item (`/private/tmp/x` → `/tmp/x`). A path that
/// does not exist is resolved as far as it does.
pub fn resolving_symlinks_in_path(path: impl AsRef<Path>) -> PathBuf {
    let url = file_url(path.as_ref());
    objc2::rc::autoreleasepool(|_| match url.URLByResolvingSymlinksInPath() {
        Some(resolved) => url_path(&resolved),
        None => path.as_ref().to_path_buf(),
    })
}

/// `url.standardizedFileURL.path`, through `NSURL`
/// (`URLByStandardizingPath`): `.` and `..` removed without touching
/// the disk more than needed, and a leading `/private` dropped as in
/// [`resolving_symlinks_in_path`].
pub fn standardized_file_url(path: impl AsRef<Path>) -> PathBuf {
    let url = file_url(path.as_ref());
    objc2::rc::autoreleasepool(|_| match url.URLByStandardizingPath() {
        Some(standard) => url_path(&standard),
        None => path.as_ref().to_path_buf(),
    })
}
