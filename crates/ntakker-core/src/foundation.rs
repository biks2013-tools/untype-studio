//! Foundation and Swift standard-library behaviour the ported code relies on.
//!
//! The Swift sources lean on `Foundation` for things whose exact result is
//! not obvious: which characters `CharacterSet.whitespaces` holds, how
//! `ISO8601DateFormatter` rounds, what `URL(string:)` accepts, the text of a
//! `CocoaError`, how `Double("…")` parses and how a `Double` is printed.
//! Everything of that kind is gathered here, and wherever possible it calls
//! the same Foundation class through `objc2`, so the port cannot drift from
//! the original. Each function names the Swift expression it stands for.

use std::ffi::{CStr, CString, c_char, c_void};
use std::fmt;
use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSCalendar, NSCalendarIdentifierISO8601, NSCharacterSet, NSCocoaErrorDomain, NSData,
    NSDate, NSDateFormatter, NSDictionary, NSError, NSFileManager, NSFilePathErrorKey,
    NSISO8601DateFormatOptions, NSISO8601DateFormatter, NSString, NSStringEncoding, NSTimeZone,
    NSURL,
};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// `NSUTF8StringEncoding`.
const NS_UTF8_STRING_ENCODING: NSStringEncoding = 4;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// A Swift `any Error` as the callers see it: the text of
/// `error.localizedDescription`.
pub type AnyError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// An `NSError` (or a Swift error bridged to one) raised by Foundation.
/// `Display` gives `localizedDescription`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundationError {
    pub domain: String,
    pub code: i64,
    pub localized_description: String,
}

impl FoundationError {
    /// From an `NSError` returned by a Foundation call.
    pub fn from_ns_error(error: &NSError) -> Self {
        FoundationError {
            domain: error.domain().to_string(),
            code: error.code() as i64,
            localized_description: error.localizedDescription().to_string(),
        }
    }

    /// A `CocoaError` with this code, as swift-foundation builds it for a
    /// file operation: `NSFilePath` in the user info when `path` is given.
    pub fn cocoa(code: i64, path: Option<&str>) -> Self {
        FoundationError {
            domain: "NSCocoaErrorDomain".to_string(),
            code,
            localized_description: cocoa_error_description(code, path),
        }
    }
}

impl fmt::Display for FoundationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.localized_description)
    }
}

impl std::error::Error for FoundationError {}

/// `localizedDescription` of `NSError(domain: NSCocoaErrorDomain, code:,
/// userInfo: [NSFilePathErrorKey: path])`.
pub fn cocoa_error_description(code: i64, path: Option<&str>) -> String {
    // SAFETY: the user-info dictionary holds an NSString under an
    // NSErrorUserInfoKey, which is what NSError expects for NSFilePathErrorKey.
    unsafe {
        let error = match path {
            Some(path) => {
                let value = NSString::from_str(path);
                let value: &AnyObject = &value;
                let info: Retained<NSDictionary<NSString, AnyObject>> =
                    NSDictionary::from_slices(&[NSFilePathErrorKey], &[value]);
                NSError::errorWithDomain_code_userInfo(NSCocoaErrorDomain, code as isize, Some(&info))
            }
            None => NSError::errorWithDomain_code_userInfo(NSCocoaErrorDomain, code as isize, None),
        };
        error.localizedDescription().to_string()
    }
}

/// swift-foundation's `CocoaError.Code(fileErrno:reading:)`.
fn cocoa_code_for_errno(errno: i32, reading: bool) -> i64 {
    const EPERM: i32 = 1;
    const ENOENT: i32 = 2;
    const EACCES: i32 = 13;
    const EEXIST: i32 = 17;
    const EFBIG: i32 = 27;
    const ENOSPC: i32 = 28;
    const EROFS: i32 = 30;
    const ENAMETOOLONG: i32 = 63;
    const EDQUOT: i32 = 69;
    if reading {
        match errno {
            EFBIG => 263,          // fileReadTooLarge
            ENOENT => 260,         // fileReadNoSuchFile
            EPERM | EACCES => 257, // fileReadNoPermission
            ENAMETOOLONG => 258,   // fileReadInvalidFileName
            _ => 256,              // fileReadUnknown
        }
    } else {
        match errno {
            ENOENT => 4,            // fileNoSuchFile
            EPERM | EACCES => 513,  // fileWriteNoPermission
            ENAMETOOLONG => 514,    // fileWriteInvalidFileName
            EDQUOT | ENOSPC => 640, // fileWriteOutOfSpace
            EROFS => 642,           // fileWriteVolumeReadOnly
            EEXIST => 516,          // fileWriteFileExists
            _ => 512,               // fileWriteUnknown
        }
    }
}

/// The `CocoaError` swift-foundation raises for a failed file read.
pub fn cocoa_read_error(error: &std::io::Error, path: &Path) -> FoundationError {
    let code = cocoa_code_for_errno(error.raw_os_error().unwrap_or(0), true);
    FoundationError::cocoa(code, Some(&path_string(path)))
}

// ---------------------------------------------------------------------------
// Paths and files
// ---------------------------------------------------------------------------

/// `url.path` of a file URL kept as a `PathBuf`.
pub fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `FileManager.default.homeDirectoryForCurrentUser` (the account's home
/// from the user database; `$HOME` is not consulted).
pub fn home_directory_for_current_user() -> PathBuf {
    let url = NSFileManager::defaultManager().homeDirectoryForCurrentUser();
    PathBuf::from(url.path().map(|p| p.to_string()).unwrap_or_default())
}

/// `FileManager.default.currentDirectoryPath`.
pub fn current_directory_path() -> String {
    NSFileManager::defaultManager().currentDirectoryPath().to_string()
}

/// `URL(fileURLWithPath: path).path`: a relative path is resolved against
/// the current directory and a trailing slash is dropped.
pub fn file_url_with_path(path: &str) -> PathBuf {
    let cwd = current_directory_path();
    PathBuf::from(file_url_path_in(path, &cwd))
}

/// `URL(fileURLWithPath:).path` with the current directory given. Swift's
/// URL leaves an absolute path as written (only trailing slashes go). A
/// relative one is resolved against the current directory the way a
/// relative URL reference is: `.` and `..` segments are removed (never
/// climbing above the root), empty segments (`a//b`) stay.
fn file_url_path_in(path: &str, cwd: &str) -> String {
    let joined;
    let full: &str = if path.starts_with('/') {
        path
    } else {
        let mut segments: Vec<&str> = cwd.trim_end_matches('/').split('/').skip(1).collect();
        if cwd.trim_end_matches('/').is_empty() {
            segments.clear();
        }
        for segment in path.split('/') {
            match segment {
                "." => {}
                ".." => {
                    segments.pop();
                }
                other => segments.push(other),
            }
        }
        joined = format!("/{}", segments.join("/"));
        &joined
    };
    let trimmed = full.trim_end_matches('/');
    if trimmed.is_empty() { "/".to_string() } else { trimmed.to_string() }
}

/// `url.deletingLastPathComponent().path` for the path of a file URL
/// (absolute, as `file_url_with_path` gives it): everything before the
/// last component, without trailing slashes; the root stays the root.
pub fn deleting_last_path_component(path: &Path) -> PathBuf {
    let text = path_string(path);
    let text = text.trim_end_matches('/');
    match text.rfind('/') {
        Some(slash) => {
            let parent = text[..slash].trim_end_matches('/');
            PathBuf::from(if parent.is_empty() { "/" } else { parent })
        }
        None if text.is_empty() => PathBuf::from("/"),
        None => PathBuf::from("."),
    }
}

/// `FileManager.default.fileExists(atPath:)`.
pub fn file_exists(path: &Path) -> bool {
    NSFileManager::defaultManager().fileExistsAtPath(&NSString::from_str(&path_string(path)))
}

/// `try String(contentsOf: url, encoding: .utf8)`: a leading byte-order
/// mark is dropped; bytes that are not UTF-8 are `CocoaError` 259 without a
/// path.
pub fn string_with_contents_of_file(path: &Path) -> Result<String, FoundationError> {
    let bytes = std::fs::read(path).map_err(|e| cocoa_read_error(&e, path))?;
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    match std::str::from_utf8(body) {
        Ok(text) => Ok(text.to_string()),
        Err(_) => Err(FoundationError::cocoa(259, None)),
    }
}

/// `try text.write(to: url, atomically: true, encoding: .utf8)`.
pub fn write_string_atomically(text: &str, path: &Path) -> Result<(), FoundationError> {
    let ns = NSString::from_str(text);
    let target = NSString::from_str(&path_string(path));
    ns.writeToFile_atomically_encoding_error(&target, true, NS_UTF8_STRING_ENCODING)
        .map_err(|e| FoundationError::from_ns_error(&e))
}

/// `FileManager.default.setAttributes([.posixPermissions: mode], ofItemAtPath:)`.
pub fn set_posix_permissions(path: &Path, mode: u16) -> Result<(), FoundationError> {
    let attributes = posix_permissions_attributes(mode);
    // SAFETY: the dictionary maps NSFilePosixPermissions to an NSNumber.
    unsafe {
        NSFileManager::defaultManager()
            .setAttributes_ofItemAtPath_error(&attributes, &NSString::from_str(&path_string(path)))
            .map_err(|e| FoundationError::from_ns_error(&e))
    }
}

fn posix_permissions_attributes(mode: u16) -> Retained<NSDictionary<NSString, AnyObject>> {
    let number = objc2_foundation::NSNumber::new_u16(mode);
    let value: &AnyObject = &number;
    // SAFETY: reading an immutable Foundation constant.
    let key = unsafe { objc2_foundation::NSFilePosixPermissions };
    NSDictionary::from_slices(&[key], &[value])
}

/// `FileManager.default.createDirectory(at:withIntermediateDirectories: true,
/// attributes: [.posixPermissions: mode])`.
pub fn create_directory_with_intermediates(path: &Path, mode: u16) -> Result<(), FoundationError> {
    let attributes = posix_permissions_attributes(mode);
    // SAFETY: the dictionary maps NSFilePosixPermissions to an NSNumber.
    unsafe {
        NSFileManager::defaultManager()
            .createDirectoryAtPath_withIntermediateDirectories_attributes_error(
                &NSString::from_str(&path_string(path)),
                true,
                Some(&attributes),
            )
            .map_err(|e| FoundationError::from_ns_error(&e))
    }
}

/// `FileManager.default.createFile(atPath:contents:attributes:)`; `mode`
/// `None` passes no attributes. Returns Foundation's success flag. An
/// existing file is replaced.
pub fn create_file(path: &Path, contents: Option<&[u8]>, mode: Option<u16>) -> bool {
    let data = contents.map(NSData::with_bytes);
    let attributes = mode.map(posix_permissions_attributes);
    // SAFETY: the dictionary, when given, maps NSFilePosixPermissions to an NSNumber.
    unsafe {
        NSFileManager::defaultManager().createFileAtPath_contents_attributes(
            &NSString::from_str(&path_string(path)),
            data.as_deref(),
            attributes.as_deref(),
        )
    }
}

// ---------------------------------------------------------------------------
// Character sets and strings
// ---------------------------------------------------------------------------

/// `CharacterSet.whitespaces.contains(scalar)`: Unicode category Zs, the
/// tab and (in Foundation's set) U+200B.
pub fn is_whitespace(c: char) -> bool {
    matches!(
        c as u32,
        0x09 | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200B | 0x202F | 0x205F | 0x3000
    )
}

/// `CharacterSet.whitespacesAndNewlines.contains(scalar)`.
pub fn is_whitespace_or_newline(c: char) -> bool {
    is_whitespace(c) || matches!(c as u32, 0x0A..=0x0D | 0x85 | 0x2028 | 0x2029)
}

thread_local! {
    static PUNCTUATION: Retained<NSCharacterSet> = NSCharacterSet::punctuationCharacterSet();
    static LETTERS: Retained<NSCharacterSet> = NSCharacterSet::letterCharacterSet();
    static DECIMAL_DIGITS: Retained<NSCharacterSet> = NSCharacterSet::decimalDigitCharacterSet();
}

/// `CharacterSet.punctuationCharacters.contains(scalar)`.
pub fn is_punctuation(c: char) -> bool {
    PUNCTUATION.with(|set| set.longCharacterIsMember(c as u32))
}

/// `CharacterSet.letters.contains(scalar)`.
pub fn is_letter(c: char) -> bool {
    LETTERS.with(|set| set.longCharacterIsMember(c as u32))
}

/// `CharacterSet.decimalDigits.contains(scalar)`.
pub fn is_decimal_digit(c: char) -> bool {
    DECIMAL_DIGITS.with(|set| set.longCharacterIsMember(c as u32))
}

/// `s.trimmingCharacters(in: .whitespaces)`.
pub fn trimming_whitespaces(s: &str) -> &str {
    s.trim_matches(is_whitespace)
}

/// `s.trimmingCharacters(in: .whitespacesAndNewlines)`.
pub fn trimming_whitespaces_and_newlines(s: &str) -> &str {
    s.trim_matches(is_whitespace_or_newline)
}

/// `s.replacingOccurrences(of: target, with: replacement)` (Foundation's
/// search, which does not match inside a composed character sequence).
pub fn replacing_occurrences(s: &str, target: &str, replacement: &str) -> String {
    if !s.contains(target) {
        return s.to_string();
    }
    NSString::from_str(s)
        .stringByReplacingOccurrencesOfString_withString(
            &NSString::from_str(target),
            &NSString::from_str(replacement),
        )
        .to_string()
}

/// The `Character`s of a Swift string (extended grapheme clusters).
pub fn characters(s: &str) -> Vec<&str> {
    s.graphemes(true).collect()
}

/// `s.split(separator: separator, omittingEmptySubsequences:)` where the
/// separator is one `Character`: a separator that is part of a longer
/// grapheme cluster (`"\r\n"` for `"\n"`, `",\u{301}"` for `","`) does
/// not split.
pub fn split_character<'a>(s: &'a str, separator: &str, omitting_empty: bool) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut offset = 0usize;
    for grapheme in s.graphemes(true) {
        if grapheme == separator {
            if !(omitting_empty && start == offset) {
                parts.push(&s[start..offset]);
            }
            start = offset + grapheme.len();
        }
        offset += grapheme.len();
    }
    if !(omitting_empty && start == s.len()) {
        parts.push(&s[start..]);
    }
    parts
}

/// `s.count`.
pub fn character_count(s: &str) -> usize {
    s.graphemes(true).count()
}

/// Swift `String ==`: canonical equivalence.
pub fn string_equal(a: &str, b: &str) -> bool {
    a == b || a.nfd().eq(b.nfd())
}

/// A key under which canonically equivalent strings meet (what a Swift
/// `Dictionary<String, _>` or `Set<String>` hashes on).
pub fn canonical_key(s: &str) -> String {
    if s.is_ascii() { s.to_string() } else { s.nfd().collect() }
}

/// `a.caseInsensitiveCompare(b) == .orderedSame`.
pub fn case_insensitive_equal(a: &str, b: &str) -> bool {
    NSString::from_str(a).caseInsensitiveCompare(&NSString::from_str(b))
        == objc2_foundation::NSComparisonResult::Same
}

// ---------------------------------------------------------------------------
// Numbers
// ---------------------------------------------------------------------------

unsafe extern "C" {
    fn strtod_l(s: *const c_char, endp: *mut *mut c_char, locale: *mut c_void) -> f64;
    fn strtof_l(s: *const c_char, endp: *mut *mut c_char, locale: *mut c_void) -> f32;
}

/// The C string Swift hands to `strtod`: the text up to its first NUL.
/// `None` for what Swift rejects before parsing (empty, leading whitespace).
fn c_number_text(s: &str) -> Option<CString> {
    let bytes = s.as_bytes();
    let bytes = match bytes.iter().position(|&b| b == 0) {
        Some(nul) => &bytes[..nul],
        None => bytes,
    };
    match bytes.first() {
        None | Some(9..=13) | Some(32) => None,
        Some(_) => CString::new(bytes).ok(),
    }
}

/// Swift `Double(text)`: C-locale `strtod` over the whole string, so
/// `inf`, `nan` and hexadecimal floats parse; leading whitespace and
/// trailing characters do not.
pub fn parse_double(s: &str) -> Option<f64> {
    let text = c_number_text(s)?;
    let mut end: *mut c_char = std::ptr::null_mut();
    // SAFETY: `text` is NUL-terminated; a null locale is the C locale.
    let value = unsafe { strtod_l(text.as_ptr(), &mut end, std::ptr::null_mut()) };
    // SAFETY: strtod leaves `end` inside `text`, at most on its terminator.
    let consumed_all = !end.is_null() && end.cast_const() != text.as_ptr() && unsafe { *end } == 0;
    consumed_all.then_some(value)
}

/// Swift `Float(text)`.
pub fn parse_float(s: &str) -> Option<f32> {
    let text = c_number_text(s)?;
    let mut end: *mut c_char = std::ptr::null_mut();
    // SAFETY: as in `parse_double`.
    let value = unsafe { strtof_l(text.as_ptr(), &mut end, std::ptr::null_mut()) };
    // SAFETY: as in `parse_double`.
    let consumed_all = !end.is_null() && end.cast_const() != text.as_ptr() && unsafe { *end } == 0;
    consumed_all.then_some(value)
}

/// Swift `Int(text)`: an optional sign and ASCII digits, nothing else.
pub fn parse_int(s: &str) -> Option<i64> {
    s.parse::<i64>().ok()
}

/// Swift `"\(double)"` / `double.description`: the shortest digits that
/// read back to the same value, as a decimal between 1e-4 and 2^53 and in
/// exponent form (`1e-05`, `1.5e+17`) outside.
pub fn double_description(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf".to_string() } else { "inf".to_string() };
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    let magnitude = value.abs();
    if magnitude == 0.0 {
        return format!("{sign}0.0");
    }
    // Rust's `{:e}` prints the shortest round-trip digits: `d[.ddd]e<exp>`.
    let scientific = format!("{magnitude:e}");
    let (mantissa, exponent) = scientific.split_once('e').expect("exponent");
    let exponent: i32 = exponent.parse().expect("exponent digits");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();

    if exponent < -4 || magnitude > 9_007_199_254_740_992.0 {
        let (head, tail) = digits.split_at(1);
        let fraction = if tail.is_empty() { String::new() } else { format!(".{tail}") };
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        return format!("{sign}{head}{fraction}e{exponent_sign}{:02}", exponent.abs());
    }
    if exponent < 0 {
        let zeros = "0".repeat((-exponent - 1) as usize);
        return format!("{sign}0.{zeros}{digits}");
    }
    let integer_len = exponent as usize + 1;
    if digits.len() <= integer_len {
        let zeros = "0".repeat(integer_len - digits.len());
        format!("{sign}{digits}{zeros}.0")
    } else {
        let (integer, fraction) = digits.split_at(integer_len);
        format!("{sign}{integer}.{fraction}")
    }
}

// ---------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------

/// Swift `Date` arithmetic and formatting over `jiff::Timestamp`.
///
/// A Swift `Date` is a `Double`: seconds since 2001-01-01T00:00:00Z. The
/// port keeps dates as `jiff::Timestamp` (project convention), so every
/// operation Swift does in floating point goes through this module, which
/// converts to the `Double`, does what Swift does, and converts back. The
/// conversion is lossless for any date within a few centuries of today (a
/// `Double` there is coarser than a nanosecond).
pub mod date {
    use super::*;
    use jiff::Timestamp;

    /// `Date.timeIntervalBetween1970AndReferenceDate`.
    pub const TIME_INTERVAL_BETWEEN_1970_AND_REFERENCE_DATE: f64 = 978_307_200.0;
    const REFERENCE_UNIX_SECONDS: i64 = 978_307_200;

    /// `date.timeIntervalSinceReferenceDate`.
    pub fn time_interval_since_reference_date(date: Timestamp) -> f64 {
        let seconds = date.as_second() - REFERENCE_UNIX_SECONDS;
        let nanos = date.subsec_nanosecond();
        // jiff keeps the sign on both parts; move to a floor/non-negative pair.
        let (seconds, nanos) = if nanos < 0 { (seconds - 1, nanos + 1_000_000_000) } else { (seconds, nanos) };
        seconds as f64 + nanos as f64 / 1e9
    }

    /// `Date(timeIntervalSinceReferenceDate: seconds)`.
    pub fn from_time_interval_since_reference_date(seconds: f64) -> Timestamp {
        let whole = seconds.floor();
        let mut nanos = ((seconds - whole) * 1e9).round() as i64;
        let mut whole = whole as i64;
        if nanos >= 1_000_000_000 {
            nanos -= 1_000_000_000;
            whole += 1;
        }
        // A `Timestamp` ends at 9999-12-30T22:00:00Z (and starts at
        // -009999-01-02); a Swift `Date` beyond that is kept as the
        // nearest `Timestamp`.
        match Timestamp::new(whole.saturating_add(REFERENCE_UNIX_SECONDS), nanos as i32) {
            Ok(timestamp) => timestamp,
            Err(_) if seconds < 0.0 => Timestamp::MIN,
            Err(_) => Timestamp::MAX,
        }
    }

    /// `date.timeIntervalSince1970`.
    pub fn time_interval_since_1970(date: Timestamp) -> f64 {
        time_interval_since_reference_date(date) + TIME_INTERVAL_BETWEEN_1970_AND_REFERENCE_DATE
    }

    /// `Date(timeIntervalSince1970: seconds)`.
    pub fn from_time_interval_since_1970(seconds: f64) -> Timestamp {
        from_time_interval_since_reference_date(seconds - TIME_INTERVAL_BETWEEN_1970_AND_REFERENCE_DATE)
    }

    /// `date.addingTimeInterval(seconds)` / `date + seconds`.
    pub fn adding_time_interval(date: Timestamp, seconds: f64) -> Timestamp {
        from_time_interval_since_reference_date(time_interval_since_reference_date(date) + seconds)
    }

    /// `a.timeIntervalSince(b)`.
    pub fn time_interval_since(a: Timestamp, b: Timestamp) -> f64 {
        time_interval_since_reference_date(a) - time_interval_since_reference_date(b)
    }

    /// `Date()`: the current time, at the precision of a Swift `Date`.
    pub fn now() -> Timestamp {
        from_time_interval_since_reference_date(NSDate::timeIntervalSinceReferenceDate_class())
    }

    fn ns_date(date: Timestamp) -> Retained<NSDate> {
        NSDate::dateWithTimeIntervalSinceReferenceDate(time_interval_since_reference_date(date))
    }

    fn timestamp(date: &NSDate) -> Timestamp {
        from_time_interval_since_reference_date(date.timeIntervalSinceReferenceDate())
    }

    fn iso_formatter(options: NSISO8601DateFormatOptions) -> Retained<NSISO8601DateFormatter> {
        let formatter = NSISO8601DateFormatter::new();
        formatter.setFormatOptions(options);
        formatter
    }

    thread_local! {
        /// `ISO8601DateFormatter()` with `[.withInternetDateTime, .withFractionalSeconds]`.
        static ISO_FRACTIONAL: Retained<NSISO8601DateFormatter> = iso_formatter(
            NSISO8601DateFormatOptions::WithInternetDateTime
                | NSISO8601DateFormatOptions::WithFractionalSeconds,
        );
        /// `ISO8601DateFormatter()` (`.withInternetDateTime`).
        static ISO_PLAIN: Retained<NSISO8601DateFormatter> =
            iso_formatter(NSISO8601DateFormatOptions::WithInternetDateTime);
    }

    /// `formatter.string(from: date)` with
    /// `[.withInternetDateTime, .withFractionalSeconds]`: `2027-01-15T08:00:00.000Z`.
    pub fn iso8601_fractional_string(date: Timestamp) -> String {
        ISO_FRACTIONAL.with(|f| f.stringFromDate(&ns_date(date)).to_string())
    }

    /// `formatter.date(from: text)` with
    /// `[.withInternetDateTime, .withFractionalSeconds]`.
    pub fn iso8601_fractional_date(text: &str) -> Option<Timestamp> {
        ISO_FRACTIONAL.with(|f| f.dateFromString(&NSString::from_str(text)).map(|d| timestamp(&d)))
    }

    /// `ISO8601DateFormatter().string(from: date)`: `2027-01-15T08:00:00Z`.
    pub fn iso8601_string(date: Timestamp) -> String {
        ISO_PLAIN.with(|f| f.stringFromDate(&ns_date(date)).to_string())
    }

    /// `ISO8601DateFormatter().date(from: text)`.
    pub fn iso8601_date(text: &str) -> Option<Timestamp> {
        ISO_PLAIN.with(|f| f.dateFromString(&NSString::from_str(text)).map(|d| timestamp(&d)))
    }

    /// A `DateFormatter` with the ISO-8601 calendar, GMT and the format
    /// `yyyy-MM-dd`, asked for `date(from: text)`.
    pub fn date_only_utc(text: &str) -> Option<Timestamp> {
        let formatter = NSDateFormatter::new();
        // SAFETY: reading an immutable Foundation constant.
        let identifier = unsafe { NSCalendarIdentifierISO8601 };
        let calendar = NSCalendar::calendarWithIdentifier(identifier);
        formatter.setCalendar(calendar.as_deref());
        formatter.setTimeZone(Some(&NSTimeZone::timeZoneForSecondsFromGMT(0)));
        formatter.setDateFormat(Some(&NSString::from_str("yyyy-MM-dd")));
        formatter.dateFromString(&NSString::from_str(text)).map(|d| timestamp(&d))
    }
}

// ---------------------------------------------------------------------------
// URL
// ---------------------------------------------------------------------------

/// A Swift `URL` made with `URL(string:)`, kept as its `absoluteString`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Url {
    absolute_string: String,
    scheme: Option<String>,
}

impl Url {
    /// `URL(string: text)`: `None` where Foundation refuses the text;
    /// characters a URL cannot hold are percent-encoded, as Foundation does.
    pub fn from_string(text: &str) -> Option<Url> {
        // Swift's `URL(string:)` refuses the empty string; `NSURL` does not.
        if text.is_empty() {
            return None;
        }
        // Swift's parser also refuses a first `:` (one that comes before
        // any `/`, `?` or `#`) preceded by something that is not a scheme
        // name; `NSURL` lets that through as a path.
        if let Some(index) = text.find([':', '/', '?', '#'])
            && text[index..].starts_with(':')
            && index > 0
        {
            let scheme = &text[..index];
            let valid = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
            if !valid {
                return None;
            }
        }
        let url = NSURL::URLWithString_encodingInvalidCharacters(&NSString::from_str(text), true)?;
        Some(Url {
            absolute_string: url.absoluteString()?.to_string(),
            scheme: url.scheme().map(|s| s.to_string()),
        })
    }

    /// `url.absoluteString`.
    pub fn absolute_string(&self) -> &str {
        &self.absolute_string
    }

    /// `url.scheme`.
    pub fn scheme(&self) -> Option<&str> {
        self.scheme.as_deref()
    }
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.absolute_string)
    }
}

// ---------------------------------------------------------------------------
// UUID
// ---------------------------------------------------------------------------

unsafe extern "C" {
    fn uuid_generate_random(out: *mut u8);
}

/// A Swift `UUID`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Uuid([u8; 16]);

impl Uuid {
    /// `UUID()`: a random (version 4) identifier.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Uuid {
        let mut bytes = [0u8; 16];
        // SAFETY: `uuid_generate_random` fills exactly 16 bytes.
        unsafe { uuid_generate_random(bytes.as_mut_ptr()) };
        Uuid(bytes)
    }

    pub const fn from_bytes(bytes: [u8; 16]) -> Uuid {
        Uuid(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    /// `UUID(uuidString: text)`: 36 characters, `8-4-4-4-12` hexadecimal
    /// digits in either case. (Like Swift, which parses a C string, text
    /// after a NUL is not looked at.)
    pub fn from_uuid_string(text: &str) -> Option<Uuid> {
        let bytes = text.as_bytes();
        let bytes = match bytes.iter().position(|&b| b == 0) {
            Some(nul) => &bytes[..nul],
            None => bytes,
        };
        if bytes.len() != 36 {
            return None;
        }
        let mut out = [0u8; 16];
        let mut nibbles = 0usize;
        for (i, &b) in bytes.iter().enumerate() {
            if matches!(i, 8 | 13 | 18 | 23) {
                if b != b'-' {
                    return None;
                }
                continue;
            }
            let value = (b as char).to_digit(16)? as u8;
            if nibbles.is_multiple_of(2) {
                out[nibbles / 2] = value << 4;
            } else {
                out[nibbles / 2] |= value;
            }
            nibbles += 1;
        }
        Some(Uuid(out))
    }

    /// `uuid.uuidString`: upper-case hexadecimal.
    pub fn uuid_string(&self) -> String {
        let b = &self.0;
        format!(
            "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
        )
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.uuid_string())
    }
}

impl fmt::Debug for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.uuid_string())
    }
}

// ---------------------------------------------------------------------------
// Environment
// ---------------------------------------------------------------------------

unsafe extern "C" {
    fn setenv(name: *const c_char, value: *const c_char, overwrite: i32) -> i32;
    fn unsetenv(name: *const c_char) -> i32;
}

fn c_string_lossy(s: &str) -> CString {
    // Swift passes a C string, which ends at the first NUL.
    let bytes = s.as_bytes();
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    CString::new(&bytes[..end]).expect("no interior NUL")
}

/// `setenv(key, value, 1)`.
pub fn set_environment_variable(key: &str, value: &str) {
    let (key, value) = (c_string_lossy(key), c_string_lossy(value));
    // SAFETY: both arguments are NUL-terminated strings; like the Swift app,
    // the callers change the environment from the main thread at startup or
    // on a settings change.
    unsafe { setenv(key.as_ptr(), value.as_ptr(), 1) };
}

/// `unsetenv(key)`.
pub fn unset_environment_variable(key: &str) {
    let key = c_string_lossy(key);
    // SAFETY: as in `set_environment_variable`.
    unsafe { unsetenv(key.as_ptr()) };
}

/// `ProcessInfo.processInfo.environment`.
pub fn process_environment() -> std::collections::HashMap<String, String> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

#[allow(dead_code)]
fn c_str_to_string(ptr: *const c_char) -> String {
    // SAFETY: callers pass a valid NUL-terminated string.
    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_url_path_resolution() {
        assert_eq!(file_url_path_in("/abs/p/", "/cwd"), "/abs/p");
        assert_eq!(file_url_path_in("/a/../b", "/cwd"), "/a/../b");
        assert_eq!(file_url_path_in("rel/p", "/cwd"), "/cwd/rel/p");
        assert_eq!(file_url_path_in("./a/../b", "/cwd/x"), "/cwd/x/b");
        assert_eq!(file_url_path_in("", "/cwd/x"), "/cwd/x");
        assert_eq!(file_url_path_in("/", "/cwd"), "/");
    }

    #[test]
    fn uuid_round_trip() {
        let id = Uuid::new();
        assert_eq!(Uuid::from_uuid_string(&id.uuid_string()), Some(id));
        assert_eq!(id.uuid_string().len(), 36);
        assert_eq!(id.as_bytes()[6] >> 4, 4, "version 4");
    }

    #[test]
    fn date_double_round_trip() {
        for seconds in [820454399.1229999_f64, 0.0, -0.25, 1e9 + 0.000_000_3, 821_000_000.999_999_9] {
            let t = date::from_time_interval_since_reference_date(seconds);
            assert_eq!(date::time_interval_since_reference_date(t).to_bits(), seconds.to_bits());
        }
    }
}
