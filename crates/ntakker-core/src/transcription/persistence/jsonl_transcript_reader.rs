//! Port of `Sources/NtakkerCore/Transcription/Persistence/JSONLTranscriptReader.swift`.
//!
//! Reads a JSONL transcript sidecar written by `JSONLTranscriptWriter` back
//! into `TranscriptSegment` values.
//!
//! Wire shape (per `JSONLTranscriptWriter`):
//!
//! ```text
//! {"id":"<UUID>","timestamp":"<ISO-8601>","source":"<system|microphone>",
//!  "text":"<utterance>","model":"<id>","durationSec":<Double>,"language":"<bcp47>"}
//! ```
//!
//! Fields `model`, `durationSec`, `language` are optional. Malformed lines
//! are skipped silently — the reader is tolerant so a partial / corrupted
//! sidecar still yields the valid prefix. `lastUpdated` is not persisted on
//! disk; on read it equals `timestamp`.
//!
//! Swift decodes each line with `JSONDecoder`. Which lines that decoder
//! takes and which it refuses is reproduced here by a decoder written to
//! behave like swift-foundation's (see [`decode_wire_line`]); every rule in
//! it was observed on the Swift reader (tests/fixtures/jsonl_reader_cases.tsv).

use std::collections::HashMap;
use std::path::Path;

use crate::config::recording_options::RawRepresentable;
use crate::foundation::{self, Uuid, date};
use crate::transcription::source_tag::SourceTag;
use crate::transcription::transcript_segment::TranscriptSegment;

pub struct JSONLTranscriptReader;

impl JSONLTranscriptReader {
    /// Reads every well-formed line in the JSONL file at `url`, in file
    /// order. Returns `[]` when the file does not exist or is unreadable.
    ///
    /// Tombstone lines are skipped, and a segment that appears on several
    /// lines (an update that outgrew its line) is returned once — its last
    /// line, at the position of its first.
    pub fn read(url: &Path) -> Vec<TranscriptSegment> {
        if !foundation::file_exists(url) {
            return Vec::new();
        }
        let Ok(data) = std::fs::read(url) else { return Vec::new() };
        let Ok(text) = std::str::from_utf8(&data) else { return Vec::new() };
        Self::read_text(text)
    }

    /// The body of `read` once the file's bytes are known to be UTF-8.
    pub fn read_text(text: &str) -> Vec<TranscriptSegment> {
        // `String(data:encoding: .utf8)` drops a byte-order mark at the
        // start of the file. (The line decoder then accepts one more.)
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut by_id: HashMap<Uuid, TranscriptSegment> = HashMap::new();
        let mut order: Vec<Uuid> = Vec::new();

        for line in enumerate_lines(text) {
            let Some(segment) = Self::segment(line) else { continue };
            if !by_id.contains_key(&segment.id) {
                order.push(segment.id);
            }
            by_id.insert(segment.id, segment);
        }
        order.into_iter().filter_map(|id| by_id.remove(&id)).collect()
    }

    /// The segment one line holds; `None` for a line the reader skips.
    fn segment(line: &str) -> Option<TranscriptSegment> {
        let wire = decode_wire_line(line.as_bytes())?;
        if wire.tombstone == Some(true) {
            return None;
        }
        let id = Uuid::from_uuid_string(&wire.id?)?;
        let timestamp = date::iso8601_fractional_date(&wire.timestamp?)?;
        let source = SourceTag::from_raw_value(&wire.source?)?;
        let text = wire.text?;
        Some(TranscriptSegment {
            id,
            timestamp,
            last_updated: timestamp,
            text,
            source,
            confidence: None,
            model: wire.model,
            duration_sec: wire.duration_sec,
            language: wire.language,
            speaker: wire.speaker,
        })
    }
}

/// `String.enumerateLines`: lines end at `\n`, `\r`, `\r\n`, U+0085,
/// U+2028 or U+2029. (Vertical tab and form feed do not end a line.)
fn enumerate_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut chars = text.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        let mut end = index + c.len_utf8();
        match c {
            '\r' => {
                if let Some(&(next_index, '\n')) = chars.peek() {
                    chars.next();
                    end = next_index + 1;
                }
            }
            '\n' | '\u{85}' | '\u{2028}' | '\u{2029}' => {}
            _ => continue,
        }
        lines.push(&text[start..index]);
        start = end;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

// MARK: - JSONDecoder for one line

/// The Swift `WireLine`.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct WireLine {
    pub id: Option<String>,
    pub timestamp: Option<String>,
    pub source: Option<String>,
    pub text: Option<String>,
    pub model: Option<String>,
    pub duration_sec: Option<f64>,
    pub language: Option<String>,
    pub speaker: Option<String>,
    pub tombstone: Option<bool>,
}

/// swift-foundation's limit on nested arrays and objects.
const MAX_DEPTH: usize = 512;

/// A value as swift-foundation's scanner leaves it: located, not yet read.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Raw<'a> {
    /// The bytes between the quotes, escapes untouched.
    String(&'a [u8]),
    /// The bytes of the number token.
    Number(&'a [u8]),
    Bool(bool),
    Null,
    Object,
    Array,
}

struct Scanner<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Scanner<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    /// JSON whitespace: space, tab, line feed, carriage return.
    fn skip_whitespace(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.peek() {
            self.position += 1;
        }
    }

    /// The scanner's pass over a string: it looks only for the closing
    /// quote. A backslash takes the next byte with it, `\u` four more
    /// (none of them a quote); nothing else is checked here.
    fn scan_string(&mut self) -> Option<&'a [u8]> {
        debug_assert_eq!(self.peek(), Some(b'"'));
        self.position += 1;
        let start = self.position;
        loop {
            match self.peek()? {
                b'"' => {
                    let body = &self.bytes[start..self.position];
                    self.position += 1;
                    return Some(body);
                }
                b'\\' => {
                    self.position += 1;
                    let escaped = self.peek()?;
                    self.position += 1;
                    if escaped == b'u' {
                        // Four more bytes go with it, whatever they are —
                        // but the string may not end among them.
                        let four = self.bytes.get(self.position..self.position + 4)?;
                        if four.contains(&b'"') {
                            return None;
                        }
                        self.position += 4;
                    }
                }
                _ => self.position += 1,
            }
        }
    }

    /// The scanner's pass over a number: `-` or a digit, then every byte
    /// that can be part of a number. The token is checked when it is read.
    fn scan_number(&mut self) -> &'a [u8] {
        let start = self.position;
        self.position += 1;
        while let Some(b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') = self.peek() {
            self.position += 1;
        }
        &self.bytes[start..self.position]
    }

    fn scan_literal(&mut self, literal: &[u8]) -> Option<()> {
        if self.bytes[self.position..].starts_with(literal) {
            self.position += literal.len();
            Some(())
        } else {
            None
        }
    }

    /// Scans one value. `members`, when given, receives the members of the
    /// value if it is an object (the top-level one).
    fn scan_value(&mut self, depth: usize, members: Option<&mut Vec<(&'a [u8], Raw<'a>)>>) -> Option<Raw<'a>> {
        match self.peek()? {
            b'"' => self.scan_string().map(Raw::String),
            b'-' | b'0'..=b'9' => Some(Raw::Number(self.scan_number())),
            b't' => self.scan_literal(b"true").map(|_| Raw::Bool(true)),
            b'f' => self.scan_literal(b"false").map(|_| Raw::Bool(false)),
            b'n' => self.scan_literal(b"null").map(|_| Raw::Null),
            b'{' => {
                let depth = depth + 1;
                if depth > MAX_DEPTH {
                    return None;
                }
                self.position += 1;
                self.skip_whitespace();
                let mut members = members;
                if self.peek()? == b'}' {
                    self.position += 1;
                    return Some(Raw::Object);
                }
                loop {
                    if self.peek()? != b'"' {
                        return None;
                    }
                    let key = self.scan_string()?;
                    self.skip_whitespace();
                    if self.peek()? != b':' {
                        return None;
                    }
                    self.position += 1;
                    self.skip_whitespace();
                    let value = self.scan_value(depth, None)?;
                    if let Some(members) = members.as_deref_mut() {
                        members.push((key, value));
                    }
                    self.skip_whitespace();
                    match self.peek()? {
                        b',' => {
                            self.position += 1;
                            self.skip_whitespace();
                            // A comma before the closing brace is let through.
                            if self.peek()? == b'}' {
                                self.position += 1;
                                return Some(Raw::Object);
                            }
                        }
                        b'}' => {
                            self.position += 1;
                            return Some(Raw::Object);
                        }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                let depth = depth + 1;
                if depth > MAX_DEPTH {
                    return None;
                }
                self.position += 1;
                self.skip_whitespace();
                if self.peek()? == b']' {
                    self.position += 1;
                    return Some(Raw::Array);
                }
                loop {
                    self.scan_value(depth, None)?;
                    self.skip_whitespace();
                    match self.peek()? {
                        b',' => {
                            self.position += 1;
                            self.skip_whitespace();
                            if self.peek()? == b']' {
                                self.position += 1;
                                return Some(Raw::Array);
                            }
                        }
                        b']' => {
                            self.position += 1;
                            return Some(Raw::Array);
                        }
                        _ => return None,
                    }
                }
            }
            _ => None,
        }
    }
}

/// `try? JSONDecoder().decode(WireLine.self, from: line)`.
///
/// What swift-foundation does, in the two steps it does it in:
///
/// 1. The scanner walks the whole text and records where each value is.
///    A UTF-8 byte-order mark may come first. Whitespace is space, tab,
///    LF and CR. A comma may precede a closing `}` or `]`. Strings and
///    numbers are only delimited (see `scan_string`, `scan_number`).
///    Nesting deeper than 512 is refused, as is anything after the value.
/// 2. The decoder reads what `WireLine` asks for. Every key of the object
///    is read as a string, strictly; of two equal keys the first counts.
///    Each property is then read strictly: a string with valid escapes and
///    no raw control characters, a number in JSON's grammar that a
///    `Double` can hold, `true`/`false`; `null` or no member is `nil`.
///    A member of another type fails the line. Members `WireLine` does
///    not name are never read, so there the scanner's leniency stands.
pub(crate) fn decode_wire_line(line: &[u8]) -> Option<WireLine> {
    let bytes = line.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(line);
    let mut scanner = Scanner { bytes, position: 0 };
    scanner.skip_whitespace();
    let mut members: Vec<(&[u8], Raw<'_>)> = Vec::new();
    let top = scanner.scan_value(0, Some(&mut members))?;
    scanner.skip_whitespace();
    if scanner.position != bytes.len() {
        return None;
    }
    if top != Raw::Object {
        return None;
    }

    let mut by_key: HashMap<String, Raw<'_>> = HashMap::with_capacity(members.len());
    for (key, value) in members {
        let key = parse_string(key)?;
        by_key.entry(key).or_insert(value);
    }

    let string = |key: &str| -> Option<Option<String>> {
        match by_key.get(key) {
            None | Some(Raw::Null) => Some(None),
            Some(Raw::String(body)) => parse_string(body).map(Some),
            Some(_) => None,
        }
    };
    let id = string("id")?;
    let timestamp = string("timestamp")?;
    let source = string("source")?;
    let text = string("text")?;
    let model = string("model")?;
    let duration_sec = match by_key.get("durationSec") {
        None | Some(Raw::Null) => None,
        Some(Raw::Number(token)) => Some(parse_double(token)?),
        Some(_) => return None,
    };
    let language = string("language")?;
    let speaker = string("speaker")?;
    let tombstone = match by_key.get("_tombstone") {
        None | Some(Raw::Null) => None,
        Some(Raw::Bool(value)) => Some(*value),
        Some(_) => return None,
    };
    Some(WireLine { id, timestamp, source, text, model, duration_sec, language, speaker, tombstone })
}

/// Reads the body of a JSON string strictly: no raw byte below 0x20;
/// escapes `\" \\ \/ \b \f \n \r \t \uXXXX` (hex digits of either case); a
/// `\u` high surrogate must be followed by a `\u` low surrogate, and a low
/// one cannot stand alone.
fn parse_string(body: &[u8]) -> Option<String> {
    let mut out: Vec<u8> = Vec::with_capacity(body.len());
    let mut i = 0usize;
    while i < body.len() {
        let byte = body[i];
        if byte < 0x20 {
            return None;
        }
        if byte != b'\\' {
            out.push(byte);
            i += 1;
            continue;
        }
        let escaped = *body.get(i + 1)?;
        i += 2;
        match escaped {
            b'"' => out.push(b'"'),
            b'\\' => out.push(b'\\'),
            b'/' => out.push(b'/'),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0C),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'u' => {
                let unit = parse_hex4(body.get(i..i + 4)?)?;
                i += 4;
                let scalar = match unit {
                    0xD800..=0xDBFF => {
                        if body.get(i) != Some(&b'\\') || body.get(i + 1) != Some(&b'u') {
                            return None;
                        }
                        let low = parse_hex4(body.get(i + 2..i + 6)?)?;
                        if !(0xDC00..=0xDFFF).contains(&low) {
                            return None;
                        }
                        i += 6;
                        0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00)
                    }
                    0xDC00..=0xDFFF => return None,
                    unit => unit,
                };
                let c = char::from_u32(scalar)?;
                out.extend_from_slice(c.encode_utf8(&mut [0u8; 4]).as_bytes());
            }
            _ => return None,
        }
    }
    // The line came out of a `String`, so the bytes between escapes are UTF-8.
    String::from_utf8(out).ok()
}

fn parse_hex4(digits: &[u8]) -> Option<u32> {
    let mut value = 0u32;
    for &d in digits {
        value = (value << 4) | (d as char).to_digit(16)?;
    }
    Some(value)
}

/// Reads a number token as a `Double`: JSON's grammar exactly (no leading
/// zeros or `+`, digits on both sides of a `.`, digits in the exponent);
/// a value too large for a `Double`, or a non-zero literal that comes out
/// as zero, is refused.
fn parse_double(token: &[u8]) -> Option<f64> {
    let mut i = 0usize;
    let digits = |i: &mut usize| -> usize {
        let start = *i;
        while token.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - start
    };
    if token.get(i) == Some(&b'-') {
        i += 1;
    }
    let integer_start = i;
    let integer_digits = digits(&mut i);
    if integer_digits == 0 || (integer_digits > 1 && token[integer_start] == b'0') {
        return None;
    }
    if token.get(i) == Some(&b'.') {
        i += 1;
        if digits(&mut i) == 0 {
            return None;
        }
    }
    let mantissa_end = i;
    if let Some(b'e' | b'E') = token.get(i) {
        i += 1;
        if let Some(b'+' | b'-') = token.get(i) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return None;
        }
    }
    if i != token.len() {
        return None;
    }
    let text = std::str::from_utf8(token).ok()?;
    // Correctly rounded, like the `strtod` Swift calls.
    let value: f64 = text.parse().ok()?;
    if value.is_infinite() {
        return None;
    }
    if value == 0.0 && token[..mantissa_end].iter().any(|b| (b'1'..=b'9').contains(b)) {
        return None;
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "11111111-2222-3333-4444-555555555555";

    fn line(extra: &str) -> String {
        format!(
            "{{\"id\":\"{ID}\",\"timestamp\":\"2027-01-15T08:00:00.250Z\",\"source\":\"system\",\"text\":\"t\"{extra}}}"
        )
    }

    fn one(text: &str) -> Option<TranscriptSegment> {
        let mut segments = JSONLTranscriptReader::read_text(text);
        assert!(segments.len() <= 1, "{text}");
        segments.pop()
    }

    #[test]
    fn reads_a_full_line() {
        let s = one(&line(",\"model\":\"m\",\"durationSec\":2.5,\"language\":\"en-US\",\"speaker\":\"spk:1\"")).unwrap();
        assert_eq!(s.id.uuid_string(), ID);
        assert_eq!(date::time_interval_since_1970(s.timestamp), 1_800_000_000.25);
        assert_eq!(s.last_updated, s.timestamp);
        assert_eq!(s.source, SourceTag::System);
        assert_eq!(s.text, "t");
        assert_eq!(s.confidence, None);
        assert_eq!(s.model.as_deref(), Some("m"));
        assert_eq!(s.duration_sec, Some(2.5));
        assert_eq!(s.language.as_deref(), Some("en-US"));
        assert_eq!(s.speaker.as_deref(), Some("spk:1"));
        let s = one(&line("")).unwrap();
        assert_eq!((s.model, s.duration_sec, s.language, s.speaker), (None, None, None, None));
    }

    #[test]
    fn tombstones_are_skipped_last_line_per_id_wins_in_order_of_first_appearance() {
        let a = "AAAAAAAA-0000-0000-0000-000000000000";
        let b = "BBBBBBBB-0000-0000-0000-000000000000";
        let c = "CCCCCCCC-0000-0000-0000-000000000000";
        let l = |id: &str, text: &str| {
            format!("{{\"id\":\"{id}\",\"timestamp\":\"2027-01-15T08:00:00.000Z\",\"source\":\"microphone\",\"text\":\"{text}\"}}")
        };
        let file = [
            l(a, "a1"),
            format!("{{\"_tombstone\":true,\"id\":\"{c}\"}}          "),
            l(b, "b1"),
            "not json".to_string(),
            String::new(),
            l(a, "a2") + "      ",
            l(c, "c1"),
            format!("{{\"_tombstone\":true,\"id\":\"{b}\"}}"),
            l(b, "b2").replace("\"source\"", "\"_tombstone\":false,\"source\""),
            l(c, "c2").replace("\"source\"", "\"_tombstone\":null,\"source\""),
            l(c, "c3").replace("\"source\"", "\"_tombstone\":true,\"source\""),
        ]
        .join("\n");
        let read = JSONLTranscriptReader::read_text(&(file + "\n"));
        assert_eq!(
            read.iter().map(|s| (s.id.uuid_string(), s.text.clone())).collect::<Vec<_>>(),
            [(a.to_string(), "a2".to_string()), (b.to_string(), "b2".to_string()), (c.to_string(), "c2".to_string())]
        );
    }

    #[test]
    fn required_fields_and_their_values() {
        assert!(one(&line("")).is_some());
        assert!(one(&line("").replace("\"text\":\"t\"", "\"text\":null")).is_none());
        assert!(one(&line("").replace(",\"text\":\"t\"", "")).is_none());
        assert!(one(&line("").replace("system", "mic")).is_none());
        assert!(one(&line("").replace("system", "microphone")).is_some());
        assert!(one(&line("").replace(".250Z", "Z")).is_none());
        assert!(one(&line("").replace(ID, "11111111-2222-3333-4444-55555555555")).is_none());
        assert!(one(&line("").replace(ID, &ID.replace('1', "a"))).is_some());
        assert!(one(&line(",\"durationSec\":\"2\"")).is_none());
        assert!(one(&line(",\"model\":1")).is_none());
        assert!(one(&line(",\"_tombstone\":1")).is_none());
        assert!(one(&line(",\"durationSec\":null,\"model\":null")).is_some());
    }

    #[test]
    fn line_separators() {
        let l = line("");
        let other = l.replace("1111", "2222");
        for separator in ["\n", "\r", "\r\n", "\u{85}", "\u{2028}", "\u{2029}"] {
            assert_eq!(JSONLTranscriptReader::read_text(&format!("{l}{separator}{other}")).len(), 2, "{separator:?}");
        }
        for separator in ["\u{b}", "\u{c}"] {
            assert_eq!(JSONLTranscriptReader::read_text(&format!("{l}{separator}{other}")).len(), 0);
        }
        assert_eq!(enumerate_lines("a\n\nb\r\n"), ["a", "", "b"]);
        assert_eq!(enumerate_lines(""), Vec::<&str>::new());
        assert_eq!(enumerate_lines("\n"), [""]);
    }

    #[test]
    fn scanner_leniency_applies_to_members_that_are_not_read() {
        for extra in [
            ",\"x\":01",
            ",\"x\":1e400",
            ",\"x\":-",
            ",\"x\":1.5.5",
            ",\"x\":\"\\x\"",
            ",\"x\":\"\\ud800\"",
            ",\"x\":\"tab\there\"",
            ",\"x\":[1,2,]",
            ",\"x\":{\"a\":1,}",
            ",",
            ",\"x\":[[[]]]",
        ] {
            assert!(one(&line(extra)).is_some(), "{extra}");
        }
        for extra in [
            ",\"x\":+1",
            ",\"x\":.5",
            ",\"x\":0x10",
            ",\"x\":tru",
            ",\"x\":True",
            ",\"x\":NaN",
            ",\"x\":[,]",
            ",\"x\":[1 2]",
            ",\"x\":{,}",
            ",,",
            ",\"x\":\"short \\u12\"",
            ",\"x\"",
            ",x:1",
            ",\"k\\x\":1",
            ",\"k\tk\":1",
            ",\"k\\ud800\":1",
        ] {
            assert!(one(&line(extra)).is_none(), "{extra}");
        }
    }

    #[test]
    fn duplicate_keys_the_first_counts() {
        let s = one(&line(",\"text\":\"second\",\"model\":\"m1\",\"mod\\u0065l\":\"m2\"")).unwrap();
        assert_eq!(s.text, "t");
        assert_eq!(s.model.as_deref(), Some("m1"));
    }

    #[test]
    fn strings_are_read_strictly() {
        let text = |body: &str| one(&line("").replace("\"text\":\"t\"", &format!("\"text\":\"{body}\""))).map(|s| s.text);
        assert_eq!(text("a\\\"b\\\\c\\/d\\b\\f\\n\\r\\t").as_deref(), Some("a\"b\\c/d\u{8}\u{c}\n\r\t"));
        assert_eq!(text("\\u00e9\\u00E9\\ud83d\\ude00\\u0000").as_deref(), Some("éé\u{1F600}\0"));
        assert_eq!(text("\u{7f}é").as_deref(), Some("\u{7f}é"));
        for bad in ["\\x", "\\U0041", "\\ud83d", "\\ud83dx", "\\ude00", "\\ud83d\\u0041", "\\u12", "\\u12G4", "a\u{1}b", "a\tb"] {
            assert_eq!(text(bad), None, "{bad}");
        }
    }

    #[test]
    fn numbers_are_read_strictly() {
        let duration = |token: &str| one(&line(&format!(",\"durationSec\":{token}"))).map(|s| s.duration_sec.unwrap());
        assert_eq!(duration("1E2"), Some(100.0));
        assert_eq!(duration("1e+05"), Some(100000.0));
        assert_eq!(duration("1e05"), Some(100000.0));
        assert_eq!(duration("0"), Some(0.0));
        assert!(duration("-0").unwrap().is_sign_negative());
        assert_eq!(duration("123456789012345678901234567890"), Some(1.2345678901234568e29));
        assert_eq!(duration("2.48e-324"), Some(5e-324));
        assert_eq!(duration("1e-320"), Some(1e-320));
        assert_eq!(duration("0e-400"), Some(0.0));
        assert_eq!(duration("0.000e-999"), Some(0.0));
        for bad in ["01", "1.", ".5", "+1", "1e", "00", "-01", "0.", "--1", "1a", "-", "1.8e308", "2e308", "1e400", "-1e400", "1e-400", "2.4e-324", "-1e-999", "true"] {
            assert_eq!(duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn structure() {
        let l = line("");
        assert!(one(&format!("\u{feff}{l}")).is_some());
        assert!(one(&format!(" \t{l} \t")).is_some());
        assert!(one(&format!("{l}x")).is_none());
        assert!(one(&format!("{l}\0")).is_none());
        assert!(one(&format!("{l}\u{a0}")).is_none());
        assert!(one(&format!("[{l}]")).is_none());
        assert!(one("").is_none());
        assert!(one("{}").is_none());
        let nested = |n: usize| line(&format!(",\"x\":{}{}", "[".repeat(n), "]".repeat(n)));
        assert!(one(&nested(511)).is_some());
        assert!(one(&nested(512)).is_none());
    }

    #[test]
    fn files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(JSONLTranscriptReader::read(&dir.path().join("missing.jsonl")).is_empty());
        assert!(JSONLTranscriptReader::read(dir.path()).is_empty());
        let path = dir.path().join("t.jsonl");
        std::fs::write(&path, "").unwrap();
        assert!(JSONLTranscriptReader::read(&path).is_empty());
        let l = line("");
        std::fs::write(&path, format!("\u{feff}{l}\r\n")).unwrap();
        assert_eq!(JSONLTranscriptReader::read(&path).len(), 1);
        let mut bytes = format!("{l}\n").into_bytes();
        bytes.extend_from_slice(&[0xFF, b'\n']);
        std::fs::write(&path, bytes).unwrap();
        assert!(JSONLTranscriptReader::read(&path).is_empty());
    }
}
