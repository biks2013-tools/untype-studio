//! Foundation and Swift standard-library behaviour UntypeStudioKit relies on
//! that `ntakker_core::foundation` does not already offer.
//!
//! Not a port of one Swift file: the kit's sources call `Foundation` for
//! things whose exact result is not obvious (string folding, ICU regular
//! expressions, `JSONSerialization`, `DateFormatter`, `Calendar`, path
//! extensions, `Character`-wise prefixes). Wherever possible the same
//! Foundation class is called through `objc2`, so the port cannot drift.
//! Each function names the Swift expression it stands for.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, date as nfdate};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSArray, NSCalendar, NSCalendarUnit, NSData, NSDate, NSDateFormatter, NSDictionary, NSJSONReadingOptions,
    NSJSONSerialization, NSLocale, NSNull, NSNumber, NSRange, NSRegularExpression, NSRegularExpressionOptions,
    NSMatchingOptions, NSString, NSStringCompareOptions, NSTimeZone, NSURL, NSURLComponents,
};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

// ---------------------------------------------------------------------------
// Strings
// ---------------------------------------------------------------------------

/// `s.folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive], locale: nil)`.
pub fn folding_case_diacritic_width(s: &str) -> String {
    let options = NSStringCompareOptions::CaseInsensitiveSearch
        | NSStringCompareOptions::DiacriticInsensitiveSearch
        | NSStringCompareOptions::WidthInsensitiveSearch;
    autoreleasepool(|_| ns(s).stringByFoldingWithOptions_locale(options, None).to_string())
}

/// `hay.contains(needle)` for two Swift strings with Foundation imported:
/// `range(of:) != nil`. Swift searches its own strings `Character` by
/// `Character` (canonical equivalence): the needle's `Character`s must be
/// a run of the hay's, so a match never splits a `\r\n`, an emoji joined
/// with U+200D, a flag or a letter with its marks; an empty needle is
/// never found. (Measured with Swift, also on the strings `folding`
/// returns; `NSString`'s own search, which a `String` wrapping a non-ASCII
/// `NSString` gets, would find a part of some of these.)
pub fn contains(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    if hay.is_ascii() && needle.is_ascii() && !hay.contains('\r') && !needle.contains('\r') {
        return hay.contains(needle);
    }
    let (h, n) = (canonical_characters(hay), canonical_characters(needle));
    n.len() <= h.len() && h.windows(n.len()).any(|w| w == n.as_slice())
}

/// `s.lowercased()`: Swift maps scalar by scalar, without looking at what
/// is around it (a capital sigma at the end of a word becomes `σ`, not `ς`).
pub fn lowercased(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

/// The `Character`s of `s` in canonical form, for `Character ==`.
fn canonical_characters(s: &str) -> Vec<String> {
    s.graphemes(true).map(|g| g.nfc().collect::<String>()).collect()
}

/// `s.hasPrefix(prefix)` (Swift's own: `Character` by `Character`, canonical equivalence).
pub fn has_prefix(s: &str, prefix: &str) -> bool {
    if s.is_ascii() && prefix.is_ascii() {
        return ascii_characters_prefix(s.as_bytes(), prefix.as_bytes());
    }
    let (a, b) = (canonical_characters(s), canonical_characters(prefix));
    b.len() <= a.len() && a[..b.len()] == b[..]
}

/// `s.hasSuffix(suffix)`.
pub fn has_suffix(s: &str, suffix: &str) -> bool {
    let (a, b) = (canonical_characters(s), canonical_characters(suffix));
    b.len() <= a.len() && a[a.len() - b.len()..] == b[..]
}

/// ASCII fast path of `has_prefix`: `\r\n` is one `Character`.
fn ascii_characters_prefix(s: &[u8], prefix: &[u8]) -> bool {
    if !s.starts_with(prefix) {
        return false;
    }
    // A prefix ending in "\r" does not match where the string goes on with "\n".
    !(prefix.last() == Some(&b'\r') && s.get(prefix.len()) == Some(&b'\n'))
}

/// `String(s.dropFirst(n))` (`n` `Character`s).
pub fn drop_first(s: &str, n: usize) -> &str {
    match s.grapheme_indices(true).nth(n) {
        Some((i, _)) => &s[i..],
        None => "",
    }
}

/// `String(s.dropLast(n))` (`n` `Character`s).
pub fn drop_last(s: &str, n: usize) -> &str {
    if n == 0 {
        return s;
    }
    match s.grapheme_indices(true).rev().nth(n - 1) {
        Some((i, _)) => &s[..i],
        None => "",
    }
}

/// `a < b` for two Swift strings: by the scalars of their canonical (NFC) forms.
pub fn string_less(a: &str, b: &str) -> bool {
    string_compare(a, b) == Ordering::Less
}

/// The order behind Swift's `String` `<`.
pub fn string_compare(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        return a.as_bytes().cmp(b.as_bytes());
    }
    a.nfc().cmp(b.nfc())
}

/// `Character.isWhitespace` for the `Character` `g`.
pub fn character_is_whitespace(g: &str) -> bool {
    if g == "\r\n" {
        return true;
    }
    let mut scalars = g.chars();
    match (scalars.next(), scalars.next()) {
        (Some(c), None) => c.is_whitespace(),
        _ => false,
    }
}

/// `Character.isNewline` for the `Character` `g`.
pub fn character_is_newline(g: &str) -> bool {
    matches!(g, "\n" | "\r" | "\r\n" | "\u{0B}" | "\u{0C}" | "\u{85}" | "\u{2028}" | "\u{2029}")
}

/// `Character.isLetter` for the `Character` `g` (its first scalar is alphabetic).
pub fn character_is_letter(g: &str) -> bool {
    g.chars().next().is_some_and(char::is_alphabetic)
}

/// `Character.isNumber` for the `Character` `g`: its first scalar has a
/// numeric type (`Unicode.Scalar.Properties.numericType != nil`) — a
/// decimal digit, a digit like `²` or any other number, `½` and `二`
/// included, whatever its general category.
pub fn character_is_number(g: &str) -> bool {
    #[link(name = "icucore")]
    unsafe extern "C" {
        fn u_getIntPropertyValue(c: i32, which: i32) -> i32;
    }
    /// `UCHAR_NUMERIC_TYPE`; its value 0 is `U_NT_NONE`.
    const UCHAR_NUMERIC_TYPE: i32 = 0x1009;
    // SAFETY: a pure lookup in ICU's tables for a valid scalar value.
    g.chars().next().is_some_and(|c| unsafe { u_getIntPropertyValue(c as i32, UCHAR_NUMERIC_TYPE) } != 0)
}

/// `s.split(whereSeparator: pred)` over `Character`s, empty pieces omitted.
pub fn split_where<'a>(s: &'a str, pred: impl Fn(&str) -> bool) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, g) in s.grapheme_indices(true) {
        if pred(g) {
            if let Some(b) = start.take() {
                out.push(&s[b..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(b) = start {
        out.push(&s[b..]);
    }
    out
}

/// `s.trimmingCharacters(in: CharacterSet(charactersIn: "*"))` and the like,
/// for a set of ASCII characters.
pub fn trimming_ascii<'a>(s: &'a str, set: &[char]) -> &'a str {
    s.trim_matches(|c| set.contains(&c))
}

// ---------------------------------------------------------------------------
// Sorting
// ---------------------------------------------------------------------------

/// `array.sorted(by: less)` as the Swift standard library does it for
/// fewer than 64 elements (insertion sort, one swap at a time), and a
/// stable merge sort above that. Needed where `less` is not a strict weak
/// order: the result then depends on the algorithm.
pub fn swift_sorted_by<T>(mut v: Vec<T>, less: impl Fn(&T, &T) -> bool) -> Vec<T> {
    if v.len() < 64 {
        for sorted_end in 1..v.len() {
            let mut i = sorted_end;
            while i > 0 && less(&v[i], &v[i - 1]) {
                v.swap(i, i - 1);
                i -= 1;
            }
        }
        v
    } else {
        v.sort_by(|a, b| {
            if less(a, b) {
                Ordering::Less
            } else if less(b, a) {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        });
        v
    }
}

// ---------------------------------------------------------------------------
// Paths (the parts of `URL` the kit uses on file URLs)
// ---------------------------------------------------------------------------

/// `url.lastPathComponent`.
pub fn last_path_component(path: &Path) -> String {
    autoreleasepool(|_| ns(&nf::path_string(path)).lastPathComponent().to_string())
}

/// Where the extension of a file name starts (the byte index of its dot):
/// the last dot, unless nothing but dots comes before it or nothing after.
fn extension_dot(name: &str) -> Option<usize> {
    let dot = name.rfind('.')?;
    if dot + 1 == name.len() || name[..dot].bytes().all(|b| b == b'.') {
        return None;
    }
    Some(dot)
}

/// `url.pathExtension`: what follows the last dot, when it can be an
/// extension (one with a space or a direction mark in it is none).
pub fn path_extension(path: &Path) -> String {
    let name = last_path_component(path);
    if extension_dot(&name).is_none() {
        return String::new();
    }
    autoreleasepool(|_| ns(&name).pathExtension().to_string())
}

/// `url.deletingPathExtension().lastPathComponent`. What follows the last
/// dot goes, also when `pathExtension` does not take it for an extension
/// (`v1.2 final` → `v1`), as Swift's `URL` does it.
pub fn last_path_component_deleting_extension(path: &Path) -> String {
    let name = last_path_component(path);
    match extension_dot(&name) {
        Some(dot) => name[..dot].to_string(),
        None => name,
    }
}

/// How Swift's file URLs spell a path: decomposed as the file system's
/// representation is (`NSString.fileSystemRepresentation`: canonical
/// decomposition except for U+2000–2FFF, U+F900–FAFF and U+2F800–2FAFF).
/// `URL(fileURLWithPath:)`, `appendingPathComponent` and
/// `appendingPathExtension` all give paths in this form, so the names the
/// kit makes are written to disk in it.
pub fn file_system_representation(path: &str) -> String {
    if path.is_ascii() || path.contains('\0') {
        return path.to_string();
    }
    autoreleasepool(|_| {
        let text = ns(path);
        // SAFETY: a NUL-terminated C string that lives as long as the pool.
        let bytes = unsafe { std::ffi::CStr::from_ptr(text.fileSystemRepresentation().as_ptr()) };
        bytes.to_str().map(str::to_string).unwrap_or_else(|_| path.to_string())
    })
}

/// `url.appendingPathComponent(name)` for a file URL kept as a path.
pub fn appending_path_component(path: &Path, name: &str) -> PathBuf {
    autoreleasepool(|_| {
        let joined = ns(&nf::path_string(path)).stringByAppendingPathComponent(&ns(name)).to_string();
        PathBuf::from(file_system_representation(&joined))
    })
}

/// `url.appendingPathExtension(ext)` for a file URL kept as a path.
pub fn appending_path_extension(path: &Path, ext: &str) -> PathBuf {
    PathBuf::from(file_system_representation(&format!("{}.{ext}", nf::path_string(path))))
}

/// What `url.resourceValues(forKeys:)` gives for the item itself (a link
/// is not followed).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResourceValues {
    pub is_directory: bool,
    pub is_symbolic_link: bool,
    /// `.fileSizeKey` (`nil` for a folder).
    pub file_size: Option<i64>,
    /// `.contentModificationDateKey`.
    pub content_modification_date: Timestamp,
}

/// `try? url.resourceValues(forKeys: …)`; `None` when the item cannot be read.
pub fn resource_values(path: &Path) -> Option<ResourceValues> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).ok()?;
    let seconds = (meta.mtime() - 978_307_200) as f64 + meta.mtime_nsec() as f64 * 1.0e-9;
    Some(ResourceValues {
        is_directory: meta.is_dir(),
        is_symbolic_link: meta.file_type().is_symlink(),
        file_size: if meta.is_dir() { None } else { Some(meta.len() as i64) },
        content_modification_date: nfdate::from_time_interval_since_reference_date(seconds),
    })
}

// ---------------------------------------------------------------------------
// Regular expressions (NSRegularExpression: ICU)
// ---------------------------------------------------------------------------

/// A compiled `NSRegularExpression`.
pub struct Regex {
    inner: Retained<NSRegularExpression>,
}

// SAFETY: NSRegularExpression is documented as immutable and thread-safe.
unsafe impl Send for Regex {}
// SAFETY: as above.
unsafe impl Sync for Regex {}

/// One match: the byte ranges of the whole match and of each group
/// (`None` for a group that took no part).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegexMatch {
    pub groups: Vec<Option<(usize, usize)>>,
}

impl RegexMatch {
    pub fn range(&self) -> (usize, usize) {
        self.groups[0].expect("a match has a range")
    }
}

impl Regex {
    /// `try! NSRegularExpression(pattern: pattern)`.
    pub fn new(pattern: &str) -> Regex {
        let inner = NSRegularExpression::regularExpressionWithPattern_options_error(
            &ns(pattern),
            NSRegularExpressionOptions(0),
        )
        .unwrap_or_else(|e| panic!("regular expression {pattern:?}: {}", e.localizedDescription()));
        Regex { inner }
    }

    /// `regex.matches(in: s, range: NSRange(location: 0, length: ns.length))`.
    pub fn matches(&self, s: &str) -> Vec<RegexMatch> {
        autoreleasepool(|_| {
            let text = ns(s);
            let offsets = Utf16Offsets::new(s);
            let found = self.inner.matchesInString_options_range(
                &text,
                NSMatchingOptions(0),
                NSRange { location: 0, length: text.length() },
            );
            found
                .iter()
                .map(|m| RegexMatch {
                    groups: (0..m.numberOfRanges())
                        .map(|i| {
                            let r = m.rangeAtIndex(i);
                            if r.location == objc2_foundation::NSNotFound as usize {
                                None
                            } else {
                                Some((offsets.byte(r.location), offsets.byte(r.location + r.length)))
                            }
                        })
                        .collect(),
                })
                .collect()
        })
    }

    /// `s.range(of: pattern, options: .regularExpression)`: the first match.
    pub fn first_match(&self, s: &str) -> Option<(usize, usize)> {
        self.matches(s).first().map(RegexMatch::range)
    }
}

/// UTF-16 offset → byte offset in a `str`. An offset inside a surrogate
/// pair maps to the start of that scalar.
struct Utf16Offsets {
    /// (utf16 offset, byte offset) of every scalar, and the end.
    table: Vec<(usize, usize)>,
}

impl Utf16Offsets {
    fn new(s: &str) -> Self {
        let mut table = Vec::with_capacity(s.len() + 1);
        let mut u = 0;
        for (b, c) in s.char_indices() {
            table.push((u, b));
            u += c.len_utf16();
        }
        table.push((u, s.len()));
        Utf16Offsets { table }
    }

    fn byte(&self, utf16: usize) -> usize {
        match self.table.binary_search_by_key(&utf16, |e| e.0) {
            Ok(i) => self.table[i].1,
            Err(i) => self.table[i.saturating_sub(1)].1,
        }
    }
}

// ---------------------------------------------------------------------------
// JSONSerialization
// ---------------------------------------------------------------------------

/// What `JSONSerialization.jsonObject(with:)` gives, as far as the kit
/// casts it (`as? String`, `as? Bool`, `as? [Any]`, `as? [String: Any]`).
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    /// An `NSNumber`: whether it is a JSON `true`/`false`, and its value.
    Number { is_boolean: bool, value: f64 },
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    /// `try JSONSerialization.jsonObject(with: data)`; the error's
    /// `localizedDescription` when Foundation refuses the data.
    pub fn parse(data: &[u8]) -> Result<JsonValue, String> {
        autoreleasepool(|_| {
            let data = NSData::with_bytes(data);
            // SAFETY: the data object is valid; the result is an object graph of
            // NSString / NSNumber / NSNull / NSArray / NSDictionary, checked below.
            let root = NSJSONSerialization::JSONObjectWithData_options_error(&data, NSJSONReadingOptions(0))
                .map_err(|e| e.localizedDescription().to_string())?;
            Ok(convert(&root))
        })
    }

    /// `value as? String`.
    pub fn as_string(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s),
            _ => None,
        }
    }

    /// `value as? Bool`: a JSON boolean, or a number that is exactly 0 or 1.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Number { value, .. } if *value == 0.0 => Some(false),
            JsonValue::Number { value, .. } if *value == 1.0 => Some(true),
            _ => None,
        }
    }

    /// `value as? [Any]`.
    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(a) => Some(a),
            _ => None,
        }
    }

    /// `value as? [String: Any]`.
    pub fn as_object(&self) -> Option<JsonObject<'_>> {
        match self {
            JsonValue::Object(members) => Some(JsonObject { members }),
            _ => None,
        }
    }
}

/// A `[String: Any]` from JSON.
#[derive(Debug, Clone, Copy)]
pub struct JsonObject<'a> {
    members: &'a [(String, JsonValue)],
}

impl<'a> JsonObject<'a> {
    /// `object[key]`.
    pub fn get(&self, key: &str) -> Option<&'a JsonValue> {
        self.members.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

fn convert(object: &AnyObject) -> JsonValue {
    if let Some(s) = object.downcast_ref::<NSString>() {
        JsonValue::String(s.to_string())
    } else if let Some(n) = object.downcast_ref::<NSNumber>() {
        // A JSON true/false is the CFBoolean singleton, whose type encoding is `c`.
        let is_boolean = n.encoding() == objc2::encode::Encoding::Char || n.encoding() == objc2::encode::Encoding::Bool;
        JsonValue::Number { is_boolean, value: n.doubleValue() }
    } else if let Some(a) = object.downcast_ref::<NSArray>() {
        JsonValue::Array(a.iter().map(|item| convert(&item)).collect())
    } else if let Some(d) = object.downcast_ref::<NSDictionary>() {
        let mut members = Vec::new();
        for key in d.allKeys().iter() {
            if let (Some(k), Some(v)) = (key.downcast_ref::<NSString>(), d.objectForKey(&key)) {
                members.push((k.to_string(), convert(&v)));
            }
        }
        JsonValue::Object(members)
    } else {
        debug_assert!(object.downcast_ref::<NSNull>().is_some());
        JsonValue::Null
    }
}

// ---------------------------------------------------------------------------
// TimeZone, Calendar, DateFormatter
// ---------------------------------------------------------------------------

/// A Swift `TimeZone`, kept as its identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TimeZone {
    identifier: String,
}

impl TimeZone {
    /// `TimeZone(identifier:)`; `None` when Foundation knows no such zone.
    pub fn new(identifier: &str) -> Option<TimeZone> {
        autoreleasepool(|_| {
            NSTimeZone::timeZoneWithName(&ns(identifier)).map(|z| TimeZone { identifier: z.name().to_string() })
        })
    }

    /// `TimeZone.current`.
    pub fn current() -> TimeZone {
        autoreleasepool(|_| TimeZone { identifier: NSTimeZone::systemTimeZone().name().to_string() })
    }

    /// `zone.identifier`.
    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    pub(crate) fn ns(&self) -> Retained<NSTimeZone> {
        NSTimeZone::timeZoneWithName(&ns(&self.identifier)).expect("a TimeZone holds an identifier Foundation gave")
    }
}

/// A Swift `Calendar`: its identifier (`gregorian`, `buddhist`, …, as
/// `NSCalendar.Identifier` spells them) and its time zone.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Calendar {
    identifier: String,
    time_zone: TimeZone,
}

impl Calendar {
    /// `Calendar(identifier:)` with `timeZone` set; `None` for an
    /// identifier Foundation does not know.
    pub fn new(identifier: &str, time_zone: TimeZone) -> Option<Calendar> {
        autoreleasepool(|_| NSCalendar::calendarWithIdentifier(&ns(identifier)))
            .map(|_| Calendar { identifier: identifier.to_string(), time_zone })
    }

    /// `Calendar(identifier: .gregorian)` in `time_zone`.
    pub fn gregorian(time_zone: TimeZone) -> Calendar {
        Calendar { identifier: "gregorian".to_string(), time_zone }
    }

    /// `Calendar.current`: the user's calendar in the current time zone.
    pub fn current() -> Calendar {
        autoreleasepool(|_| Calendar {
            identifier: NSCalendar::currentCalendar().calendarIdentifier().to_string(),
            time_zone: TimeZone::current(),
        })
    }

    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    /// `calendar.timeZone`.
    pub fn time_zone(&self) -> &TimeZone {
        &self.time_zone
    }

    fn ns(&self) -> Retained<NSCalendar> {
        let calendar = NSCalendar::calendarWithIdentifier(&ns(&self.identifier))
            .expect("a Calendar holds an identifier Foundation knows");
        calendar.setTimeZone(&self.time_zone.ns());
        calendar
    }

    /// `calendar.dateComponents([.year, .month, .day], from: date)`.
    pub fn year_month_day(&self, date: Timestamp) -> (i64, i64, i64) {
        autoreleasepool(|_| {
            let c = self.ns().components_fromDate(
                NSCalendarUnit::Year | NSCalendarUnit::Month | NSCalendarUnit::Day,
                &ns_date(date),
            );
            (c.year() as i64, c.month() as i64, c.day() as i64)
        })
    }

    /// `calendar.startOfDay(for: date)`.
    pub fn start_of_day(&self, date: Timestamp) -> Timestamp {
        autoreleasepool(|_| timestamp(&self.ns().startOfDayForDate(&ns_date(date))))
    }

    /// `calendar.date(byAdding: .day, value: days, to: date)`.
    pub fn adding_days(&self, days: i64, date: Timestamp) -> Option<Timestamp> {
        autoreleasepool(|_| {
            self.ns()
                .dateByAddingUnit_value_toDate_options(
                    NSCalendarUnit::Day,
                    days as isize,
                    &ns_date(date),
                    objc2_foundation::NSCalendarOptions(0),
                )
                .map(|d| timestamp(&d))
        })
    }
}

pub(crate) fn ns_date(date: Timestamp) -> Retained<NSDate> {
    NSDate::dateWithTimeIntervalSinceReferenceDate(nfdate::time_interval_since_reference_date(date))
}

pub(crate) fn timestamp(date: &NSDate) -> Timestamp {
    nfdate::from_time_interval_since_reference_date(date.timeIntervalSinceReferenceDate())
}

/// A `DateFormatter` with the locale `en_US_POSIX`, the given format and
/// time zone; `gregorian_strict` also sets the Gregorian calendar and
/// `isLenient = false`.
fn posix_formatter(format: &str, zone: &TimeZone, gregorian_strict: bool) -> Retained<NSDateFormatter> {
    let f = NSDateFormatter::new();
    f.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(&ns("en_US_POSIX"))));
    if gregorian_strict {
        f.setCalendar(NSCalendar::calendarWithIdentifier(&ns("gregorian")).as_deref());
    }
    f.setTimeZone(Some(&zone.ns()));
    f.setDateFormat(Some(&ns(format)));
    if gregorian_strict {
        f.setLenient(false);
    }
    f
}

/// `formatter.string(from: date)` for a `DateFormatter` with locale
/// `en_US_POSIX`, `dateFormat = format` and `timeZone = zone`.
pub fn posix_date_string(date: Timestamp, format: &str, zone: &TimeZone) -> String {
    autoreleasepool(|_| posix_formatter(format, zone, false).stringFromDate(&ns_date(date)).to_string())
}

/// `formatter.date(from: text)` for a `DateFormatter` with locale
/// `en_US_POSIX`, the Gregorian calendar, `timeZone = zone`,
/// `dateFormat = format` and `isLenient = false`.
pub fn posix_strict_date(text: &str, format: &str, zone: &TimeZone) -> Option<Timestamp> {
    autoreleasepool(|_| posix_formatter(format, zone, true).dateFromString(&ns(text)).map(|d| timestamp(&d)))
}

// ---------------------------------------------------------------------------
// URL parts
// ---------------------------------------------------------------------------

/// The parts of a `URL` made with `URL(string:)` that the kit reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlParts {
    pub scheme: Option<String>,
    pub host: Option<String>,
    pub last_path_component: String,
    /// `URLComponents(url:resolvingAgainstBaseURL: false)?.queryItems` as (name, value).
    pub query_items: Option<Vec<(String, Option<String>)>>,
}

/// The parts of `url` (its `absoluteString`).
pub fn url_parts(url: &nf::Url) -> Option<UrlParts> {
    autoreleasepool(|_| {
        let ns_url = NSURL::URLWithString(&ns(url.absolute_string()))?;
        let query_items = NSURLComponents::componentsWithURL_resolvingAgainstBaseURL(&ns_url, false)
            .and_then(|c| c.queryItems())
            .map(|items| items.iter().map(|i| (i.name().to_string(), i.value().map(|v| v.to_string()))).collect());
        Some(UrlParts {
            scheme: ns_url.scheme().map(|s| s.to_string()),
            host: ns_url.host().map(|s| s.to_string()),
            last_path_component: ns_url.lastPathComponent().map(|s| s.to_string()).unwrap_or_default(),
            query_items,
        })
    })
}

