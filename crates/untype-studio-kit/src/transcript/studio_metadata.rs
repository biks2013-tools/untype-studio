//! Port of `Sources/UntypeStudioKit/Transcript/StudioMetadata.swift`.
//!
//! `<stem>.studio.json`: what the studio knows about a recording beyond
//! ntakker's own files. Written only when the user changes something
//! (or by the studio's own exports), so browsing never adds files.
//!
//! The file is read as Swift's `JSONDecoder` reads it and written as
//! `JSONEncoder` writes it with `[.prettyPrinted, .sortedKeys]` — byte for
//! byte (checked against Swift: `tests/fixtures/metadata.json`). That
//! includes the decoder's habits: values of members the studio does not
//! read are only skimmed (a malformed number there is not an error), a
//! comma may trail the last member, the first of two members with the same
//! name counts, UTF-16/32 input is accepted, and unknown members are
//! dropped on the next save.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, FoundationError, date as nfdate};
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSData, NSDataWritingOptions, NSURL};

use crate::calendar::calendar_event::CalendarEvent;
use crate::foundation_ext as fx;

/// Which `DecodingError` Swift's decoder throws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodingErrorKind {
    TypeMismatch,
    ValueNotFound,
    KeyNotFound,
    DataCorrupted,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StudioMetadataError {
    /// The file is not a `studio.json` (`DecodingError`).
    Decoding(DecodingErrorKind),
    /// The file could not be read or written (a Cocoa error).
    File(FoundationError),
    /// A number that JSON cannot hold (`EncodingError.invalidValue`).
    InvalidValue,
}

impl fmt::Display for StudioMetadataError {
    /// `error.localizedDescription`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decoding(DecodingErrorKind::TypeMismatch | DecodingErrorKind::DataCorrupted) => {
                write!(f, "The data couldn’t be read because it isn’t in the correct format.")
            }
            Self::Decoding(DecodingErrorKind::ValueNotFound | DecodingErrorKind::KeyNotFound) => {
                write!(f, "The data couldn’t be read because it is missing.")
            }
            Self::File(e) => write!(f, "{e}"),
            Self::InvalidValue => write!(f, "The data couldn’t be written because it isn’t in the correct format."),
        }
    }
}

impl std::error::Error for StudioMetadataError {}

#[derive(Debug, Clone, PartialEq)]
pub struct StudioMetadata {
    pub version: i64,
    /// When the audio's first sample was recorded. `nil` means "use the
    /// audio file's creation date".
    pub audio_start: Option<Timestamp>,
    /// Display names keyed by the raw speaker id in the transcript
    /// (e.g. Soniox `"1"` or `"spk:1"`).
    pub speaker_names: BTreeMap<String, String>,
    /// Seconds added to every live-transcript offset to line it up with
    /// the audio. Positive moves lines later.
    pub sync_offset_sec: f64,
    /// Transcript filenames whose timestamps are exact audio positions
    /// (written by the studio), so no live-timing correction applies.
    pub exact_timing_transcripts: Vec<String>,
    /// The echo filter's delay set by hand (ms), instead of the measured
    /// one. `nil` = measured automatically.
    pub echo_delay_ms: Option<f64>,
    /// The calendar meeting the user linked this recording to.
    pub meeting: Option<LinkedMeeting>,
}

impl Default for StudioMetadata {
    /// `StudioMetadata()`.
    fn default() -> Self {
        StudioMetadata {
            version: Self::CURRENT_VERSION,
            audio_start: None,
            speaker_names: BTreeMap::new(),
            sync_offset_sec: 0.0,
            exact_timing_transcripts: Vec::new(),
            echo_delay_ms: None,
            meeting: None,
        }
    }
}

/// A calendar meeting saved with a recording (`studio.json` → `meeting`).
#[derive(Debug, Clone, PartialEq)]
pub struct LinkedMeeting {
    pub id: String,
    pub subject: String,
    pub start: Timestamp,
    pub end: Timestamp,
    pub organizer: Option<String>,
    pub attendees: Vec<String>,
    pub location: Option<String>,
    pub web_link: Option<String>,
}

impl LinkedMeeting {
    /// `LinkedMeeting(id:subject:start:end:)` with the other members at
    /// their defaults.
    pub fn new(id: impl Into<String>, subject: impl Into<String>, start: Timestamp, end: Timestamp) -> Self {
        LinkedMeeting {
            id: id.into(),
            subject: subject.into(),
            start,
            end,
            organizer: None,
            attendees: Vec::new(),
            location: None,
            web_link: None,
        }
    }

    /// `LinkedMeeting(_ e: CalendarEvent)`.
    pub fn from_event(e: &CalendarEvent) -> Self {
        LinkedMeeting {
            id: e.id.clone(),
            subject: e.subject.clone(),
            start: e.start,
            end: e.end,
            organizer: e.organizer.as_ref().map(|p| p.display()),
            attendees: e.attendees.iter().map(|p| p.display()).collect(),
            location: e.location.clone(),
            web_link: e.web_link.clone(),
        }
    }
}

impl StudioMetadata {
    pub const CURRENT_VERSION: i64 = 1;

    /// Display name for a raw speaker id: the user's name, else `S1`-style.
    pub fn speaker_name(&self, raw: Option<&str>) -> Option<String> {
        let raw = raw?;
        if raw.is_empty() {
            return None;
        }
        let name = self.speaker_names.get(raw).or_else(|| {
            // Swift dictionary keys are equal when canonically equivalent.
            self.speaker_names.iter().find(|(k, _)| nf::string_equal(k, raw)).map(|(_, v)| v)
        });
        if let Some(name) = name
            && !name.is_empty()
        {
            return Some(name.clone());
        }
        if fx::has_prefix(raw, "spk:") {
            return Some(format!("Speaker {}", fx::drop_first(raw, 4)));
        }
        Some(format!("Speaker {raw}"))
    }

    // MARK: - Persistence

    /// Read `url`. A missing file is an empty metadata; a corrupt one
    /// throws, so the user's names are never silently replaced.
    pub fn load(url: &Path) -> Result<StudioMetadata, StudioMetadataError> {
        if !nf::file_exists(url) {
            return Ok(StudioMetadata::default());
        }
        let data = std::fs::read(url).map_err(|e| StudioMetadataError::File(nf::cocoa_read_error(&e, url)))?;
        Self::decode(&data)
    }

    /// `JSONDecoder().decode(StudioMetadata.self, from: data)`.
    pub fn decode(data: &[u8]) -> Result<StudioMetadata, StudioMetadataError> {
        decode::metadata(data).map_err(StudioMetadataError::Decoding)
    }

    /// The bytes `save` writes.
    pub fn encode(&self) -> Result<Vec<u8>, StudioMetadataError> {
        let mut w = encode::Writer::default();
        w.open('{');
        if let Some(d) = self.audio_start {
            w.key("audioStart");
            w.string(&nfdate::iso8601_fractional_string(d));
        }
        if let Some(ms) = self.echo_delay_ms {
            w.key("echoDelayMs");
            w.double(ms)?;
        }
        w.key("exactTimingTranscripts");
        w.strings(&self.exact_timing_transcripts);
        if let Some(m) = &self.meeting {
            w.key("meeting");
            w.open('{');
            w.key("attendees");
            w.strings(&m.attendees);
            w.key("end");
            w.string(&nfdate::iso8601_fractional_string(m.end));
            w.key("id");
            w.string(&m.id);
            if let Some(v) = &m.location {
                w.key("location");
                w.string(v);
            }
            if let Some(v) = &m.organizer {
                w.key("organizer");
                w.string(v);
            }
            w.key("start");
            w.string(&nfdate::iso8601_fractional_string(m.start));
            w.key("subject");
            w.string(&m.subject);
            if let Some(v) = &m.web_link {
                w.key("webLink");
                w.string(v);
            }
            w.close('}');
        }
        w.key("speakerNames");
        w.open('{');
        let mut names: Vec<(&String, &String)> = self.speaker_names.iter().collect();
        names.sort_by(|a, b| fx::string_compare(a.0, b.0));
        for (k, v) in names {
            w.key(k);
            w.string(v);
        }
        w.close('}');
        w.key("syncOffsetSec");
        w.double(self.sync_offset_sec)?;
        w.key("version");
        w.raw(&self.version.to_string());
        w.close('}');
        Ok(w.finish().into_bytes())
    }

    /// `try data.write(to: url, options: .atomic)`.
    pub fn save(&self, url: &Path) -> Result<(), StudioMetadataError> {
        let bytes = self.encode()?;
        autoreleasepool(|_| {
            let data = NSData::with_bytes(&bytes);
            let ns_url = NSURL::fileURLWithPath(&fx::ns(&nf::path_string(url)));
            data.writeToURL_options_error(&ns_url, NSDataWritingOptions::Atomic)
                .map_err(|e| StudioMetadataError::File(FoundationError::from_ns_error(&e)))
        })
    }
}

mod encode {
    use super::StudioMetadataError;
    use ntakker_core::foundation::double_description;

    /// `JSONEncoder` output with `[.prettyPrinted, .sortedKeys]`.
    #[derive(Default)]
    pub(super) struct Writer {
        out: String,
        /// For each open container: whether it has a member yet.
        stack: Vec<bool>,
        after_key: bool,
    }

    impl Writer {
        fn indent(&mut self) {
            for _ in 0..self.stack.len() {
                self.out.push_str("  ");
            }
        }

        /// Before a value: the comma, line break and indentation of an array element.
        fn element(&mut self) {
            if self.after_key {
                self.after_key = false;
                return;
            }
            if let Some(has) = self.stack.last_mut() {
                let first = !*has;
                *has = true;
                self.out.push_str(if first { "\n" } else { ",\n" });
                self.indent();
            }
        }

        pub(super) fn open(&mut self, bracket: char) {
            self.element();
            self.out.push(bracket);
            self.stack.push(false);
        }

        pub(super) fn close(&mut self, bracket: char) {
            let has = self.stack.pop().unwrap_or(false);
            self.out.push_str(if has { "\n" } else { "\n\n" });
            self.indent();
            self.out.push(bracket);
        }

        pub(super) fn key(&mut self, key: &str) {
            self.element();
            self.push_string(key);
            self.out.push_str(" : ");
            self.after_key = true;
        }

        pub(super) fn string(&mut self, s: &str) {
            self.element();
            self.push_string(s);
        }

        pub(super) fn strings(&mut self, items: &[String]) {
            self.open('[');
            for s in items {
                self.string(s);
            }
            self.close(']');
        }

        pub(super) fn raw(&mut self, text: &str) {
            self.element();
            self.out.push_str(text);
        }

        /// A `Double`: its `description` without a trailing `.0`.
        pub(super) fn double(&mut self, value: f64) -> Result<(), StudioMetadataError> {
            if !value.is_finite() {
                return Err(StudioMetadataError::InvalidValue);
            }
            let text = double_description(value);
            self.raw(text.strip_suffix(".0").unwrap_or(&text));
            Ok(())
        }

        fn push_string(&mut self, s: &str) {
            self.out.push('"');
            for c in s.chars() {
                match c {
                    '"' => self.out.push_str("\\\""),
                    '\\' => self.out.push_str("\\\\"),
                    '/' => self.out.push_str("\\/"),
                    '\u{08}' => self.out.push_str("\\b"),
                    '\u{0C}' => self.out.push_str("\\f"),
                    '\n' => self.out.push_str("\\n"),
                    '\r' => self.out.push_str("\\r"),
                    '\t' => self.out.push_str("\\t"),
                    c if (c as u32) < 0x20 => self.out.push_str(&format!("\\u{:04x}", c as u32)),
                    c => self.out.push(c),
                }
            }
            self.out.push('"');
        }

        pub(super) fn finish(self) -> String {
            self.out
        }
    }
}

mod decode {
    //! `JSONDecoder` as swift-foundation implements it (`JSONScanner`,
    //! `JSONDecoder`), for the shape of `StudioMetadata`.

    use std::collections::BTreeMap;

    use jiff::Timestamp;
    use ntakker_core::foundation::{self as nf, date as nfdate};

    use super::{DecodingErrorKind as Kind, LinkedMeeting, StudioMetadata};

    #[derive(Debug, Clone)]
    enum Node<'a> {
        Null,
        Bool,
        Number(&'a [u8]),
        /// The bytes between the quotes, escapes not yet read.
        Str(&'a [u8]),
        Array(Vec<Node<'a>>),
        Object(Vec<(&'a [u8], Node<'a>)>),
    }

    type R<T> = Result<T, Kind>;

    struct Scanner<'a> {
        bytes: &'a [u8],
        at: usize,
        depth: usize,
    }

    fn is_space(b: u8) -> bool {
        matches!(b, b' ' | b'\t' | b'\r' | b'\n')
    }

    impl<'a> Scanner<'a> {
        fn peek(&self) -> Option<u8> {
            self.bytes.get(self.at).copied()
        }

        /// `consumeWhitespace()`: the next byte that is not whitespace; end of input is an error.
        fn next_token(&mut self) -> R<u8> {
            while let Some(b) = self.peek() {
                if is_space(b) {
                    self.at += 1;
                } else {
                    return Ok(b);
                }
            }
            Err(Kind::DataCorrupted)
        }

        fn value(&mut self) -> R<Node<'a>> {
            match self.next_token()? {
                b'"' => Ok(Node::Str(self.string()?)),
                b'{' => self.object(),
                b'[' => self.array(),
                b'f' => self.literal(b"false").map(|_| Node::Bool),
                b't' => self.literal(b"true").map(|_| Node::Bool),
                b'n' => self.literal(b"null").map(|_| Node::Null),
                b'-' | b'0'..=b'9' => Ok(Node::Number(self.number())),
                _ => Err(Kind::DataCorrupted),
            }
        }

        fn literal(&mut self, word: &[u8]) -> R<()> {
            if self.bytes[self.at..].starts_with(word) {
                self.at += word.len();
                Ok(())
            } else {
                Err(Kind::DataCorrupted)
            }
        }

        /// `skipNumber`: digits and `. + - e E`, whatever their order.
        fn number(&mut self) -> &'a [u8] {
            let start = self.at;
            self.at += 1;
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-' | b'e' | b'E') {
                    self.at += 1;
                } else {
                    break;
                }
            }
            &self.bytes[start..self.at]
        }

        /// `skipUTF8StringTillNextUnescapedQuote`: to the closing quote;
        /// only the shape of `\u` escapes is looked at.
        fn string(&mut self) -> R<&'a [u8]> {
            if self.peek() != Some(b'"') {
                return Err(Kind::DataCorrupted);
            }
            self.at += 1;
            let start = self.at;
            loop {
                match self.peek() {
                    None => return Err(Kind::DataCorrupted),
                    Some(b'"') => {
                        let body = &self.bytes[start..self.at];
                        self.at += 1;
                        return Ok(body);
                    }
                    Some(b'\\') => {
                        self.at += 1;
                        let Some(escaped) = self.peek() else { return Err(Kind::DataCorrupted) };
                        self.at += 1;
                        if escaped == b'u' {
                            let Some(four) = self.bytes.get(self.at..self.at + 4) else {
                                return Err(Kind::DataCorrupted);
                            };
                            if four.contains(&b'"') {
                                return Err(Kind::DataCorrupted);
                            }
                            self.at += 4;
                        }
                    }
                    Some(_) => self.at += 1,
                }
            }
        }

        fn array(&mut self) -> R<Node<'a>> {
            self.at += 1;
            if self.depth >= 512 {
                return Err(Kind::DataCorrupted);
            }
            self.depth += 1;
            let mut items = Vec::new();
            if self.next_token()? == b']' {
                self.at += 1;
                self.depth -= 1;
                return Ok(Node::Array(items));
            }
            loop {
                items.push(self.value()?);
                match self.next_token()? {
                    b']' => {
                        self.at += 1;
                        break;
                    }
                    b',' => {
                        self.at += 1;
                        // A trailing comma is accepted.
                        if self.next_token()? == b']' {
                            self.at += 1;
                            break;
                        }
                    }
                    _ => return Err(Kind::DataCorrupted),
                }
            }
            self.depth -= 1;
            Ok(Node::Array(items))
        }

        fn object(&mut self) -> R<Node<'a>> {
            self.at += 1;
            if self.depth >= 512 {
                return Err(Kind::DataCorrupted);
            }
            self.depth += 1;
            let mut members = Vec::new();
            if self.next_token()? == b'}' {
                self.at += 1;
                self.depth -= 1;
                return Ok(Node::Object(members));
            }
            loop {
                let key = self.string()?;
                if self.next_token()? != b':' {
                    return Err(Kind::DataCorrupted);
                }
                self.at += 1;
                members.push((key, self.value()?));
                match self.next_token()? {
                    b',' => {
                        self.at += 1;
                        if self.next_token()? == b'}' {
                            self.at += 1;
                            break;
                        }
                    }
                    b'}' => {
                        self.at += 1;
                        break;
                    }
                    _ => return Err(Kind::DataCorrupted),
                }
            }
            self.depth -= 1;
            Ok(Node::Object(members))
        }
    }

    /// `withUTF8Representation(of:)`: the encodings of RFC 4627 §3, with or without a BOM.
    fn utf8_representation(data: &[u8]) -> R<std::borrow::Cow<'_, [u8]>> {
        use std::borrow::Cow;
        #[derive(PartialEq)]
        enum Enc {
            Utf8,
            Utf16(bool),
            Utf32(bool),
        }
        let b = |i: usize| data.get(i).copied();
        let nz = |x: Option<u8>| x.is_some_and(|v| v != 0);
        let z = |x: Option<u8>| x == Some(0);
        let (enc, bom) = match (b(0), b(1), b(2), b(3)) {
            (Some(0), Some(0), Some(0xFE), Some(0xFF)) => (Enc::Utf32(true), 4),
            (Some(0xFE), Some(0xFF), Some(0), Some(0)) => (Enc::Utf32(false), 4),
            (Some(0xFE), Some(0xFF), _, _) => (Enc::Utf16(true), 2),
            (Some(0xFF), Some(0xFE), _, _) => (Enc::Utf16(false), 2),
            (Some(0xEF), Some(0xBB), Some(0xBF), _) => (Enc::Utf8, 3),
            (b0, b1, b2, b3) if z(b0) && z(b1) && z(b2) && nz(b3) => (Enc::Utf32(true), 0),
            (b0, b1, b2, b3) if z(b0) && nz(b1) && z(b2) && nz(b3) => (Enc::Utf16(true), 0),
            (b0, b1, b2, b3) if nz(b0) && z(b1) && z(b2) && z(b3) => (Enc::Utf32(false), 0),
            (b0, b1, b2, b3) if nz(b0) && z(b1) && nz(b2) && z(b3) => (Enc::Utf16(false), 0),
            (b0, b1, None, None) if z(b0) && nz(b1) => (Enc::Utf16(true), 0),
            (b0, b1, None, None) if nz(b0) && z(b1) => (Enc::Utf16(false), 0),
            _ => (Enc::Utf8, 0),
        };
        let rest = &data[bom..];
        match enc {
            Enc::Utf8 => Ok(Cow::Borrowed(rest)),
            Enc::Utf16(big) => {
                if rest.len() % 2 != 0 {
                    return Err(Kind::DataCorrupted);
                }
                let units = rest.chunks_exact(2).map(|c| {
                    if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }
                });
                let s: String = char::decode_utf16(units).collect::<Result<_, _>>().map_err(|_| Kind::DataCorrupted)?;
                Ok(Cow::Owned(s.into_bytes()))
            }
            Enc::Utf32(big) => {
                if rest.len() % 4 != 0 {
                    return Err(Kind::DataCorrupted);
                }
                let mut s = String::new();
                for c in rest.chunks_exact(4) {
                    let v = if big {
                        u32::from_be_bytes([c[0], c[1], c[2], c[3]])
                    } else {
                        u32::from_le_bytes([c[0], c[1], c[2], c[3]])
                    };
                    s.push(char::from_u32(v).ok_or(Kind::DataCorrupted)?);
                }
                Ok(Cow::Owned(s.into_bytes()))
            }
        }
    }

    // --- values, read when asked for ---

    fn hex4(d: &[u8]) -> R<u16> {
        let mut v: u16 = 0;
        for &b in d {
            let digit = (b as char).to_digit(16).ok_or(Kind::DataCorrupted)? as u16;
            v = v * 16 + digit;
        }
        Ok(v)
    }

    /// `JSONScanner.stringValue(from:)`.
    fn string_value(body: &[u8]) -> R<String> {
        let mut out = String::new();
        let mut chunk = 0;
        let mut i = 0;
        let flush = |out: &mut String, from: usize, to: usize| -> R<()> {
            out.push_str(std::str::from_utf8(&body[from..to]).map_err(|_| Kind::DataCorrupted)?);
            Ok(())
        };
        while i < body.len() {
            let b = body[i];
            if b == b'\\' {
                flush(&mut out, chunk, i)?;
                i += 1;
                let e = *body.get(i).ok_or(Kind::DataCorrupted)?;
                i += 1;
                match e {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{08}'),
                    b'f' => out.push('\u{0C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let first = hex4(body.get(i..i + 4).ok_or(Kind::DataCorrupted)?)?;
                        i += 4;
                        if (0xD800..0xDC00).contains(&first) {
                            if body.get(i..i + 2) != Some(b"\\u") {
                                return Err(Kind::DataCorrupted);
                            }
                            let second = hex4(body.get(i + 2..i + 6).ok_or(Kind::DataCorrupted)?)?;
                            if !(0xDC00..0xE000).contains(&second) {
                                return Err(Kind::DataCorrupted);
                            }
                            i += 6;
                            let c = char::decode_utf16([first, second]).next().and_then(Result::ok);
                            out.push(c.ok_or(Kind::DataCorrupted)?);
                        } else {
                            out.push(char::from_u32(u32::from(first)).ok_or(Kind::DataCorrupted)?);
                        }
                    }
                    _ => return Err(Kind::DataCorrupted),
                }
                chunk = i;
            } else if b < 0x20 {
                // A control character must be escaped.
                return Err(Kind::DataCorrupted);
            } else {
                i += 1;
            }
        }
        flush(&mut out, chunk, body.len())?;
        Ok(out)
    }

    /// The JSON number grammar (`prevalidateJSONNumber` and what `strtod`
    /// then takes whole): the mantissa digits, fraction digits and exponent.
    fn number_parts(text: &[u8]) -> R<(bool, &[u8], &[u8], i64)> {
        let s = text;
        let mut i = 0;
        let negative = s.first() == Some(&b'-');
        if negative {
            i += 1;
        }
        let int_start = i;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        let int = &s[int_start..i];
        if int.is_empty() || (int.len() > 1 && int[0] == b'0') {
            return Err(Kind::DataCorrupted);
        }
        let mut frac: &[u8] = &[];
        if i < s.len() && s[i] == b'.' {
            i += 1;
            let start = i;
            while i < s.len() && s[i].is_ascii_digit() {
                i += 1;
            }
            frac = &s[start..i];
            if frac.is_empty() {
                return Err(Kind::DataCorrupted);
            }
        }
        let mut exponent: i64 = 0;
        if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
            i += 1;
            let mut sign = 1;
            if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
                if s[i] == b'-' {
                    sign = -1;
                }
                i += 1;
            }
            let start = i;
            while i < s.len() && s[i].is_ascii_digit() {
                i += 1;
            }
            if start == i {
                return Err(Kind::DataCorrupted);
            }
            let digits = std::str::from_utf8(&s[start..i]).map_err(|_| Kind::DataCorrupted)?;
            exponent = sign * digits.parse::<i64>().unwrap_or(i64::MAX / 4);
        }
        if i != s.len() {
            return Err(Kind::DataCorrupted);
        }
        Ok((negative, int, frac, exponent))
    }

    /// `unwrapFloatingPoint(… as: Double.self …)`.
    fn double(node: &Node) -> R<f64> {
        match node {
            Node::Null => Err(Kind::ValueNotFound),
            Node::Number(text) => {
                let (_, int, frac, _) = number_parts(text)?;
                let s = std::str::from_utf8(text).map_err(|_| Kind::DataCorrupted)?;
                let v: f64 = s.parse().map_err(|_| Kind::DataCorrupted)?;
                if !v.is_finite() {
                    return Err(Kind::DataCorrupted);
                }
                // Rounded down to zero from something that is not zero.
                if v == 0.0 && int.iter().chain(frac.iter()).any(|d| *d != b'0') {
                    return Err(Kind::DataCorrupted);
                }
                Ok(v)
            }
            _ => Err(Kind::TypeMismatch),
        }
    }

    /// `unwrapFixedWidthInteger(… as: Int.self …)`.
    fn int(node: &Node) -> R<i64> {
        match node {
            Node::Null => Err(Kind::ValueNotFound),
            Node::Number(text) => {
                let (negative, int, frac, exponent) = number_parts(text)?;
                // The exact value: the digits, the point moved by the exponent.
                let mut digits: Vec<u8> = int.iter().chain(frac.iter()).copied().collect();
                let mut scale = exponent - frac.len() as i64;
                while scale < 0 {
                    match digits.pop() {
                        Some(b'0') => scale += 1,
                        Some(_) => return Err(Kind::DataCorrupted),
                        None => break,
                    }
                }
                if digits.iter().all(|d| *d == b'0') {
                    return Ok(0);
                }
                if scale > 40 {
                    return Err(Kind::DataCorrupted);
                }
                let mut value: i128 = 0;
                for d in digits.iter().chain(std::iter::repeat_n(&b'0', scale.max(0) as usize)) {
                    value = value.checked_mul(10).and_then(|v| v.checked_add(i128::from(d - b'0'))).ok_or(Kind::DataCorrupted)?;
                    if value > i128::from(u64::MAX) {
                        return Err(Kind::DataCorrupted);
                    }
                }
                let value = if negative { -value } else { value };
                i64::try_from(value).map_err(|_| Kind::DataCorrupted)
            }
            _ => Err(Kind::TypeMismatch),
        }
    }

    fn string(node: &Node) -> R<String> {
        match node {
            Node::Null => Err(Kind::ValueNotFound),
            Node::Str(body) => string_value(body),
            _ => Err(Kind::TypeMismatch),
        }
    }

    fn date(node: &Node) -> R<Timestamp> {
        let s = string(node)?;
        nfdate::iso8601_fractional_date(&s).ok_or(Kind::DataCorrupted)
    }

    fn strings(node: &Node) -> R<Vec<String>> {
        match node {
            Node::Null => Err(Kind::ValueNotFound),
            Node::Array(items) => items.iter().map(string).collect(),
            _ => Err(Kind::TypeMismatch),
        }
    }

    fn string_dictionary(node: &Node) -> R<BTreeMap<String, String>> {
        match node {
            Node::Null => Err(Kind::ValueNotFound),
            Node::Object(members) => {
                let mut out: BTreeMap<String, String> = BTreeMap::new();
                let mut seen: Vec<String> = Vec::new();
                for (key, value) in members {
                    let key = string_value(key)?;
                    let value = string(value)?;
                    let canonical = nf::canonical_key(&key);
                    if !seen.contains(&canonical) {
                        seen.push(canonical);
                        out.insert(key, value);
                    }
                }
                Ok(out)
            }
            _ => Err(Kind::TypeMismatch),
        }
    }

    /// A keyed container: the members by name, the first of a name counting.
    struct Keyed<'n, 'a> {
        members: Vec<(String, &'n Node<'a>)>,
    }

    impl<'n, 'a> Keyed<'n, 'a> {
        fn new(node: &'n Node<'a>) -> R<Self> {
            match node {
                Node::Null => Err(Kind::ValueNotFound),
                Node::Object(raw) => {
                    let mut members: Vec<(String, &Node)> = Vec::new();
                    for (key, value) in raw {
                        let key = nf::canonical_key(&string_value(key)?);
                        if !members.iter().any(|m| m.0 == key) {
                            members.push((key, value));
                        }
                    }
                    Ok(Keyed { members })
                }
                _ => Err(Kind::TypeMismatch),
            }
        }

        /// The value for `decodeIfPresent`: absent and `null` are both nothing.
        fn present(&self, key: &str) -> Option<&'n Node<'a>> {
            self.members.iter().find(|m| m.0 == key).map(|m| m.1).filter(|n| !matches!(n, Node::Null))
        }

        /// The value for `decode`: an absent key is `keyNotFound`.
        fn required(&self, key: &str) -> R<&'n Node<'a>> {
            self.members.iter().find(|m| m.0 == key).map(|m| m.1).ok_or(Kind::KeyNotFound)
        }
    }

    fn meeting(node: &Node) -> R<LinkedMeeting> {
        let c = Keyed::new(node)?;
        Ok(LinkedMeeting {
            id: string(c.required("id")?)?,
            subject: string(c.required("subject")?)?,
            start: date(c.required("start")?)?,
            end: date(c.required("end")?)?,
            organizer: c.present("organizer").map(string).transpose()?,
            attendees: strings(c.required("attendees")?)?,
            location: c.present("location").map(string).transpose()?,
            web_link: c.present("webLink").map(string).transpose()?,
        })
    }

    pub(super) fn metadata(data: &[u8]) -> R<StudioMetadata> {
        let utf8 = utf8_representation(data)?;
        let mut scanner = Scanner { bytes: &utf8, at: 0, depth: 0 };
        let root = scanner.value()?;
        if scanner.bytes[scanner.at..].iter().any(|b| !is_space(*b)) {
            return Err(Kind::DataCorrupted);
        }
        let c = Keyed::new(&root)?;
        Ok(StudioMetadata {
            version: c.present("version").map(int).transpose()?.unwrap_or(StudioMetadata::CURRENT_VERSION),
            audio_start: c.present("audioStart").map(date).transpose()?,
            speaker_names: c.present("speakerNames").map(string_dictionary).transpose()?.unwrap_or_default(),
            sync_offset_sec: c.present("syncOffsetSec").map(double).transpose()?.unwrap_or(0.0),
            exact_timing_transcripts: c.present("exactTimingTranscripts").map(strings).transpose()?.unwrap_or_default(),
            echo_delay_ms: c.present("echoDelayMs").map(double).transpose()?,
            meeting: c.present("meeting").map(meeting).transpose()?,
        })
    }
}
