//! Foundation behaviour the app target relies on, called through the real
//! Foundation classes so the results are the Swift app's: `JSONSerialization`
//! output, `DateFormatter` / `ISO8601DateFormatter` / `ByteCountFormatter`
//! strings, `localizedCaseInsensitiveContains`, tilde expansion, the
//! registration defaults and the main bundle.
//!
//! (New Foundation-like helpers of this crate; neither `ntakker-core`'s
//! `foundation` nor the kit's `foundation_ext` has them.)

use std::path::PathBuf;

use jiff::Timestamp;
use ntakker_core::foundation::date as nfdate;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::msg_send;
use objc2_foundation::{
    NSBundle, NSByteCountFormatter, NSByteCountFormatterCountStyle, NSCalendar, NSData, NSDate, NSDateFormatter,
    NSISO8601DateFormatOptions, NSISO8601DateFormatter, NSJSONSerialization, NSJSONWritingOptions, NSMutableArray,
    NSMutableDictionary, NSNumber, NSString, NSTimeZone, NSUserDefaults,
};

fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

fn ns_date(date: Timestamp) -> Retained<NSDate> {
    NSDate::dateWithTimeIntervalSinceReferenceDate(nfdate::time_interval_since_reference_date(date))
}

fn timestamp(date: &NSDate) -> Timestamp {
    nfdate::from_time_interval_since_reference_date(date.timeIntervalSinceReferenceDate())
}

/// `(path as NSString).expandingTildeInPath`.
pub fn expanding_tilde_in_path(path: &str) -> String {
    autoreleasepool(|_| ns(path).stringByExpandingTildeInPath().to_string())
}

/// `hay.localizedCaseInsensitiveContains(needle)`.
pub fn localized_case_insensitive_contains(hay: &str, needle: &str) -> bool {
    autoreleasepool(|_| ns(hay).localizedCaseInsensitiveContainsString(&ns(needle)))
}

/// `MatchMeetingsCommand.parse`'s `day(_:)`: a `DateFormatter` with the
/// Gregorian calendar, the current time zone and `dateFormat = "yyyy-MM-dd"`
/// (the locale is the user's, as in Swift).
pub fn day_from_string(text: &str) -> Option<Timestamp> {
    autoreleasepool(|_| {
        let f = NSDateFormatter::new();
        f.setCalendar(NSCalendar::calendarWithIdentifier(&ns("gregorian")).as_deref());
        f.setTimeZone(Some(&NSTimeZone::systemTimeZone()));
        f.setDateFormat(Some(&ns("yyyy-MM-dd")));
        f.dateFromString(&ns(text)).map(|d| timestamp(&d))
    })
}

/// `DateFormatter()` with `dateFormat = format`: the user's locale,
/// calendar and time zone (the sidebar's month headers, `LLLL yyyy`).
pub fn date_string(date: Timestamp, format: &str) -> String {
    autoreleasepool(|_| {
        let f = NSDateFormatter::new();
        f.setDateFormat(Some(&ns(format)));
        f.stringFromDate(&ns_date(date)).to_string()
    })
}

/// `date.formatted(.dateTime.day().month(.abbreviated).hour().minute())`:
/// the user's locale puts day, abbreviated month, hour and minute in its
/// own order ("Dec 21 at 10:00 AM", "21 Δεκ στις 10:00"). `Date.FormatStyle`
/// asks ICU for the best pattern of the skeleton `dMMMjmm`; so does
/// `setLocalizedDateFormatFromTemplate`. (Compared with Swift in
/// `tests/formatting.rs`.)
pub fn day_month_hour_minute(date: Timestamp) -> String {
    autoreleasepool(|_| {
        let f = NSDateFormatter::new();
        f.setLocalizedDateFormatFromTemplate(&ns("dMMMjmm"));
        f.stringFromDate(&ns_date(date)).to_string()
    })
}

/// `ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)`.
pub fn byte_count_file(bytes: i64) -> String {
    autoreleasepool(|_| {
        NSByteCountFormatter::stringFromByteCount_countStyle(bytes, NSByteCountFormatterCountStyle::File).to_string()
    })
}

/// An `ISO8601DateFormatter` with `timeZone = .current` and
/// `formatOptions = [.withInternetDateTime]`.
pub struct InternetDateTimeFormatter {
    inner: Retained<NSISO8601DateFormatter>,
}

impl InternetDateTimeFormatter {
    pub fn new() -> Self {
        let inner = NSISO8601DateFormatter::new();
        inner.setTimeZone(Some(&NSTimeZone::systemTimeZone()));
        inner.setFormatOptions(NSISO8601DateFormatOptions::WithInternetDateTime);
        InternetDateTimeFormatter { inner }
    }

    /// `iso.string(from: date)`.
    pub fn string(&self, date: Timestamp) -> String {
        autoreleasepool(|_| self.inner.stringFromDate(&ns_date(date)).to_string())
    }
}

impl Default for InternetDateTimeFormatter {
    fn default() -> Self {
        Self::new()
    }
}

/// A value of a Swift `[String: Any]` handed to `JSONSerialization`.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonAny {
    String(String),
    /// A Swift `Int`.
    Int(i64),
    /// A Swift `Double`.
    Double(f64),
    Bool(bool),
    Array(Vec<JsonAny>),
    /// A dictionary; `JSONSerialization` sorts the keys when asked to, so
    /// the order here does not matter.
    Object(Vec<(String, JsonAny)>),
}

impl JsonAny {
    pub fn string(text: impl Into<String>) -> JsonAny {
        JsonAny::String(text.into())
    }

    fn object(&self) -> Retained<AnyObject> {
        // SAFETY (all casts): every class here is an Objective-C object.
        unsafe {
            match self {
                JsonAny::String(s) => Retained::cast_unchecked(ns(s)),
                // `NSNumber(value: Int)`, `NSNumber(value: Double)`, `NSNumber(value: Bool)`:
                // what Swift's bridging makes of `Int`, `Double` and `Bool` in an `Any`.
                JsonAny::Int(i) => Retained::cast_unchecked(NSNumber::new_isize(*i as isize)),
                JsonAny::Double(d) => Retained::cast_unchecked(NSNumber::new_f64(*d)),
                JsonAny::Bool(b) => Retained::cast_unchecked(NSNumber::new_bool(*b)),
                JsonAny::Array(items) => {
                    let array = NSMutableArray::<AnyObject>::new();
                    for item in items {
                        array.addObject(&item.object());
                    }
                    Retained::cast_unchecked(array)
                }
                JsonAny::Object(members) => {
                    let dictionary = NSMutableDictionary::<NSString, AnyObject>::new();
                    for (key, value) in members {
                        let _: () = msg_send![&*dictionary, setObject: &*value.object(), forKey: &*ns(key)];
                    }
                    Retained::cast_unchecked(dictionary)
                }
            }
        }
    }

    /// `JSONSerialization.data(withJSONObject: self, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])`.
    pub fn pretty_sorted_data(&self) -> Result<Vec<u8>, String> {
        autoreleasepool(|_| {
            let options = NSJSONWritingOptions::PrettyPrinted
                | NSJSONWritingOptions::SortedKeys
                | NSJSONWritingOptions::WithoutEscapingSlashes;
            // SAFETY: the object is made of NSString, NSNumber, NSArray and NSDictionary only.
            let data: Result<Retained<NSData>, _> =
                unsafe { NSJSONSerialization::dataWithJSONObject_options_error(&self.object(), options) };
            match data {
                Ok(data) => Ok(data.to_vec()),
                Err(error) => Err(error.localizedDescription().to_string()),
            }
        })
    }
}

/// `UserDefaults.standard.register(defaults: ["NSTreatUnknownArgumentsAsOpen": "NO"])`.
/// The registration domain is kept in memory only; nothing is written.
pub fn register_unknown_arguments_are_not_documents() {
    autoreleasepool(|_| {
        let defaults = NSMutableDictionary::<NSString, AnyObject>::new();
        // SAFETY: an NSString value under an NSString key.
        unsafe {
            let _: () = msg_send![&*defaults, setObject: &*ns("NO"), forKey: &*ns("NSTreatUnknownArgumentsAsOpen")];
            let _: () = msg_send![&*NSUserDefaults::standardUserDefaults(), registerDefaults: &*defaults];
        }
    })
}

/// `Bundle.main.bundleURL` as a path.
pub fn main_bundle_url() -> PathBuf {
    autoreleasepool(|_| {
        let url = NSBundle::mainBundle().bundleURL();
        PathBuf::from(url.path().map(|p| p.to_string()).unwrap_or_default())
    })
}

/// A text of the main bundle's Info.plist.
pub fn bundle_info(key: &str) -> Option<String> {
    autoreleasepool(|_| {
        let value = NSBundle::mainBundle().objectForInfoDictionaryKey(&ns(key))?;
        Some(value.downcast::<NSString>().ok()?.to_string())
    })
}

/// `Bundle.main.bundleIdentifier`.
pub fn main_bundle_identifier() -> Option<String> {
    autoreleasepool(|_| NSBundle::mainBundle().bundleIdentifier().map(|s| s.to_string()))
}

/// `NSDate` for AppKit calls that take one.
pub fn date_object(date: Timestamp) -> Retained<NSDate> {
    ns_date(date)
}

/// `NSWorkspace.shared.activateFileViewerSelecting(urls)`.
pub fn activate_file_viewer_selecting(paths: &[PathBuf]) {
    autoreleasepool(|_| {
        let urls = NSMutableArray::<AnyObject>::new();
        for path in paths {
            let url = objc2_foundation::NSURL::fileURLWithPath(&ns(&path.to_string_lossy()));
            // SAFETY: NSURL is an Objective-C object.
            urls.addObject(unsafe { &*(&*url as *const objc2_foundation::NSURL as *const AnyObject) });
        }
        // SAFETY: `sharedWorkspace` gives the workspace; the selector takes an NSArray of NSURL.
        unsafe {
            let workspace: Retained<AnyObject> = msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
            let _: () = msg_send![&*workspace, activateFileViewerSelectingURLs: &*urls];
        }
    })
}

/// `NSWorkspace.shared.open(url)` for a web address.
pub fn open_url(absolute_string: &str) -> bool {
    autoreleasepool(|_| {
        let Some(url) = objc2_foundation::NSURL::URLWithString(&ns(absolute_string)) else { return false };
        // SAFETY: as above.
        unsafe {
            let workspace: Retained<AnyObject> = msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
            msg_send![&*workspace, openURL: &*url]
        }
    })
}

/// A run of an `AttributedString(markdown:)`: text with one set of
/// attributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineRun {
    pub text: String,
    /// `inlinePresentationIntent` (`InlinePresentationIntent.rawValue`):
    /// 1 emphasized, 2 strongly emphasized, 4 code, 32 strikethrough,
    /// 64 soft break, 128 line break, 256 inline HTML, 512 block HTML.
    pub intent: u64,
    /// `link` (`absoluteString`).
    pub link: Option<String>,
}

impl InlineRun {
    pub const EMPHASIZED: u64 = 1;
    pub const STRONGLY_EMPHASIZED: u64 = 2;
    pub const CODE: u64 = 4;
    pub const STRIKETHROUGH: u64 = 32;
}

/// `try? AttributedString(markdown: text, options: .init(interpretedSyntax:
/// .inlineOnlyPreservingWhitespace))` as its runs; `None` where the parser
/// throws. Foundation's own parser is called (`NSAttributedString`'s
/// Markdown initialiser, which `AttributedString(markdown:)` wraps).
pub fn inline_markdown(text: &str) -> Option<Vec<InlineRun>> {
    use objc2::AnyThread;
    use objc2_foundation::{
        NSAttributedString, NSAttributedStringMarkdownInterpretedSyntax, NSAttributedStringMarkdownParsingOptions,
        NSRange, NSURL,
    };
    // `AttributedString(markdown: "")` is an empty string without runs;
    // the Objective-C initialiser refuses an empty string.
    if text.is_empty() {
        return Some(Vec::new());
    }
    autoreleasepool(|_| {
        let options = NSAttributedStringMarkdownParsingOptions::new();
        options.setInterpretedSyntax(NSAttributedStringMarkdownInterpretedSyntax::InlineOnlyPreservingWhitespace);
        let attributed = NSAttributedString::initWithMarkdownString_options_baseURL_error(
            NSAttributedString::alloc(),
            &ns(text),
            Some(&options),
            None,
        )
        .ok()?;
        let string = attributed.string();
        let length = attributed.length();
        let mut runs: Vec<InlineRun> = Vec::new();
        let mut location = 0usize;
        while location < length {
            let mut range = NSRange { location: 0, length: 0 };
            // SAFETY: `location` is inside the string; `range` is a valid out-pointer.
            let attributes = unsafe { attributed.attributesAtIndex_effectiveRange(location, &mut range) };
            if range.length == 0 {
                break;
            }
            let intent = attributes
                .objectForKey(&ns("NSInlinePresentationIntent"))
                .and_then(|v| v.downcast::<NSNumber>().ok())
                .map(|n| n.unsignedLongLongValue())
                .unwrap_or(0);
            let link = attributes.objectForKey(&ns("NSLink")).and_then(|v| match v.downcast::<NSURL>() {
                Ok(url) => url.absoluteString().map(|s| s.to_string()),
                Err(other) => other.downcast::<NSString>().ok().map(|s| s.to_string()),
            });
            let piece = string.substringWithRange(range).to_string();
            match runs.last_mut() {
                Some(last) if last.intent == intent && last.link == link => last.text.push_str(&piece),
                _ => runs.push(InlineRun { text: piece, intent, link }),
            }
            location = range.location + range.length;
        }
        Some(runs)
    })
}
