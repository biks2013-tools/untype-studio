//! JSON as the Asking clients' `JSONDecoder` and `JSONEncoder` see it.
//!
//! Reading: the clients decode each SSE payload into small `Decodable`
//! structs and drop the payload when decoding fails. What matters is
//! therefore exactly which payloads decode, and to what. Swift's decoder
//! works in two steps, and so does this module (the rules were recorded
//! from the Swift clients, `tests/fixtures/stream.swift.jsonl`, scenario
//! `openai-json-edge-cases`):
//!
//! 1. [`parse`] checks the STRUCTURE only: brackets, commas, colons, the
//!    literals, where strings and numbers begin and end. A comma may
//!    follow the last element of an array or object. Strings and numbers
//!    are not looked into: `"\q"`, `01`, `1.2.3` and `-` all pass.
//! 2. A string is checked when it is DECODED — the keys of an object that
//!    is decoded as a struct, and the string values the struct has members
//!    for ([`JsonValue::container`], [`Container::optional_string`]): then
//!    an unknown escape, an unpaired surrogate escape or a raw control
//!    character is an error. Members the struct does not name are never
//!    looked at. Of a key that occurs twice the FIRST occurrence counts.
//!
//! Writing: [`push_json_string`] writes a string the way `JSONEncoder`
//! does, so a request body has the bytes (and so the `Content-Length`)
//! the Swift client sends, up to the order of the members, which Swift
//! does not keep stable between runs.

/// A JSON string as it stands between its quotes, not yet decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawString(String);

impl RawString {
    /// The string's value; `None` where `JSONDecoder` throws: an unknown
    /// escape, an unpaired surrogate, a raw character below U+0020.
    pub fn decode(&self) -> Option<String> {
        let mut out = String::with_capacity(self.0.len());
        let mut chars = self.0.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    let decoded = match chars.next()? {
                        '"' => '"',
                        '\\' => '\\',
                        '/' => '/',
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        'u' => {
                            let unit = hex4(&mut chars)?;
                            let scalar = match unit {
                                0xD800..=0xDBFF => {
                                    if chars.next()? != '\\' || chars.next()? != 'u' {
                                        return None;
                                    }
                                    let low = hex4(&mut chars)?;
                                    if !(0xDC00..=0xDFFF).contains(&low) {
                                        return None;
                                    }
                                    0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00)
                                }
                                0xDC00..=0xDFFF => return None,
                                other => other,
                            };
                            char::from_u32(scalar)?
                        }
                        _ => return None,
                    };
                    out.push(decoded);
                }
                c if (c as u32) < 0x20 => return None,
                c => out.push(c),
            }
        }
        Some(out)
    }
}

fn hex4(chars: &mut std::str::Chars<'_>) -> Option<u32> {
    let mut value = 0u32;
    for _ in 0..4 {
        value = value * 16 + chars.next()?.to_digit(16)?;
    }
    Some(value)
}

/// A JSON value whose structure has been checked. A number's value is
/// never read by the clients, so it is not kept.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number,
    String(RawString),
    Array(Vec<JsonValue>),
    /// Members in document order, duplicates included, keys not yet decoded.
    Object(Vec<(RawString, JsonValue)>),
}

/// An object decoded as a struct (Swift's keyed decoding container): its
/// keys are decoded, and of a repeated key the first occurrence counts.
#[derive(Debug)]
pub struct Container<'a> {
    members: Vec<(String, &'a JsonValue)>,
}

impl JsonValue {
    /// `decoder.container(keyedBy:)`: `None` when the value is not an
    /// object or one of its keys does not decode.
    pub fn container(&self) -> Option<Container<'_>> {
        let JsonValue::Object(raw) = self else { return None };
        let mut members = Vec::with_capacity(raw.len());
        for (key, value) in raw {
            members.push((key.decode()?, value));
        }
        Some(Container { members })
    }
}

impl<'a> Container<'a> {
    fn member(&self, key: &str) -> Option<&'a JsonValue> {
        self.members.iter().find(|(k, _)| k == key).map(|(_, v)| *v)
    }

    /// `decodeIfPresent(String.self, forKey:)`: `Ok(None)` when the key is
    /// absent or null, `Err(())` when the value is not a (valid) string.
    pub fn optional_string(&self, key: &str) -> Result<Option<String>, ()> {
        match self.member(key) {
            None | Some(JsonValue::Null) => Ok(None),
            Some(JsonValue::String(raw)) => raw.decode().map(Some).ok_or(()),
            Some(_) => Err(()),
        }
    }

    /// `decode(String.self, forKey:)`.
    pub fn required_string(&self, key: &str) -> Result<String, ()> {
        self.optional_string(key)?.ok_or(())
    }

    /// `decodeIfPresent(T.self, forKey:)` for a nested struct: `Ok(None)`
    /// when absent or null, `Err(())` when not an object.
    pub fn optional_container(&self, key: &str) -> Result<Option<Container<'a>>, ()> {
        match self.member(key) {
            None | Some(JsonValue::Null) => Ok(None),
            Some(value) => value.container().map(Some).ok_or(()),
        }
    }

    /// `decode(T.self, forKey:)` for a nested struct.
    pub fn required_container(&self, key: &str) -> Result<Container<'a>, ()> {
        self.optional_container(key)?.ok_or(())
    }

    /// `decodeIfPresent([T].self, forKey:)`.
    pub fn optional_array(&self, key: &str) -> Result<Option<&'a [JsonValue]>, ()> {
        match self.member(key) {
            None | Some(JsonValue::Null) => Ok(None),
            Some(JsonValue::Array(items)) => Ok(Some(items)),
            Some(_) => Err(()),
        }
    }

    /// `decode([T].self, forKey:)`.
    pub fn required_array(&self, key: &str) -> Result<&'a [JsonValue], ()> {
        self.optional_array(key)?.ok_or(())
    }
}

/// Nesting `JSONDecoder` accepts before it reports the input as too deep.
const MAX_DEPTH: usize = 512;

/// Check the structure of `text` as `JSONDecoder` does for
/// `Data(text.utf8)` (see the module comment): a leading byte-order mark
/// skipped, nothing but white space after the value. `None` where the
/// decoder throws at this step.
pub fn parse(text: &str) -> Option<JsonValue> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut parser = Parser { text, bytes: text.as_bytes(), pos: 0 };
    parser.skip_whitespace();
    let value = parser.value(1)?;
    parser.skip_whitespace();
    (parser.pos == parser.bytes.len()).then_some(value)
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn literal(&mut self, word: &str, value: JsonValue) -> Option<JsonValue> {
        if self.bytes[self.pos..].starts_with(word.as_bytes()) {
            self.pos += word.len();
            Some(value)
        } else {
            None
        }
    }

    fn value(&mut self, depth: usize) -> Option<JsonValue> {
        match self.peek()? {
            b'{' => self.object(depth),
            b'[' => self.array(depth),
            b'"' => self.string().map(JsonValue::String),
            b't' => self.literal("true", JsonValue::Bool(true)),
            b'f' => self.literal("false", JsonValue::Bool(false)),
            b'n' => self.literal("null", JsonValue::Null),
            b'-' | b'0'..=b'9' => {
                // Everything a number could be made of; not checked further.
                while matches!(self.peek(), Some(b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')) {
                    self.pos += 1;
                }
                Some(JsonValue::Number)
            }
            _ => None,
        }
    }

    fn object(&mut self, depth: usize) -> Option<JsonValue> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.pos += 1; // {
        let mut members = Vec::new();
        self.skip_whitespace();
        if self.peek()? == b'}' {
            self.pos += 1;
            return Some(JsonValue::Object(members));
        }
        loop {
            if self.peek()? != b'"' {
                return None;
            }
            let key = self.string()?;
            self.skip_whitespace();
            if self.peek()? != b':' {
                return None;
            }
            self.pos += 1;
            self.skip_whitespace();
            let value = self.value(depth + 1)?;
            members.push((key, value));
            self.skip_whitespace();
            match self.peek()? {
                b',' => {
                    self.pos += 1;
                    self.skip_whitespace();
                    // A trailing comma is accepted.
                    if self.peek()? == b'}' {
                        self.pos += 1;
                        return Some(JsonValue::Object(members));
                    }
                }
                b'}' => {
                    self.pos += 1;
                    return Some(JsonValue::Object(members));
                }
                _ => return None,
            }
        }
    }

    fn array(&mut self, depth: usize) -> Option<JsonValue> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.pos += 1; // [
        let mut items = Vec::new();
        self.skip_whitespace();
        if self.peek()? == b']' {
            self.pos += 1;
            return Some(JsonValue::Array(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.skip_whitespace();
            match self.peek()? {
                b',' => {
                    self.pos += 1;
                    self.skip_whitespace();
                    // A trailing comma is accepted.
                    if self.peek()? == b']' {
                        self.pos += 1;
                        return Some(JsonValue::Array(items));
                    }
                }
                b']' => {
                    self.pos += 1;
                    return Some(JsonValue::Array(items));
                }
                _ => return None,
            }
        }
    }

    /// From the opening quote to the next quote not preceded by a
    /// backslash escape; the contents are kept as they are.
    fn string(&mut self) -> Option<RawString> {
        self.pos += 1; // opening quote
        let start = self.pos;
        loop {
            match self.peek()? {
                b'"' => break,
                b'\\' => {
                    self.pos += 1;
                    self.peek()?;
                    self.pos += 1;
                }
                _ => self.pos += 1,
            }
        }
        // `"` and `\` are ASCII, so both ends are character boundaries
        // unless a backslash stood before a multi-byte character.
        let raw = self.text.get(start..self.pos)?.to_string();
        self.pos += 1; // closing quote
        Some(RawString(raw))
    }
}

/// A string as `JSONEncoder` writes it: `"`, `\` and `/` escaped with a
/// backslash; `\b \f \n \r \t`; other characters below U+0020 as `\u00xx`
/// (lowercase hex); everything else, U+007F and non-ASCII included, as is.
/// (The same rule as `ntakker_core`'s JSONL writer, where it is checked
/// against Swift output.)
pub fn push_json_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `{"role":…,"content":…}` — `AskChatMessage` as `JSONEncoder` writes it.
pub fn chat_message(role: &str, content: &str) -> String {
    let mut out = String::from("{\"role\":");
    push_json_string(&mut out, role);
    out.push_str(",\"content\":");
    push_json_string(&mut out, content);
    out.push('}');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(text: &str) -> Option<Result<Option<String>, ()>> {
        let parsed = parse(text)?;
        let top = parsed.container()?;
        Some(top.optional_string("content"))
    }

    #[test]
    fn structure_only() {
        // Numbers and strings are not looked into.
        for text in [r#"{"n":01}"#, r#"{"n":1.2.3}"#, r#"{"n":-}"#, r#"{"n":1e+}"#, r#"{"s":"\q"}"#, r#"{"s":"\ud800"}"#] {
            assert!(parse(text).is_some(), "{text}");
        }
        // A comma after the last element is accepted, a lone one is not.
        assert!(parse(r#"{"a":[1,2,],}"#).is_some());
        assert!(parse(r#"{"a":[,]}"#).is_none());
        assert!(parse("{,}").is_none());
        for text in
            ["", "{", r#"{"a":+1}"#, r#"{"a":.5}"#, r#"{"a":NaN}"#, r#"{"a":1} x"#, "{\"a\":1}\u{0}", "\u{c}{}", "{'a':1}"]
        {
            assert!(parse(text).is_none(), "{text:?}");
        }
        assert!(parse("\u{feff} {\"a\" : [ true , false , null ] }\r\n\t").is_some());
    }

    #[test]
    fn depth_limit() {
        let nested = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        assert!(parse(&nested(512)).is_some());
        assert!(parse(&nested(513)).is_none());
    }

    #[test]
    fn strings_are_checked_when_decoded() {
        assert_eq!(
            content(r#"{"content":"a\n\u00e9\ud83d\ude00\/"}"#),
            Some(Ok(Some("a\n\u{e9}\u{1f600}/".to_string())))
        );
        assert_eq!(content(r#"{"content":null}"#), Some(Ok(None)));
        assert_eq!(content(r#"{"other":"\q"}"#), Some(Ok(None)));
        assert_eq!(content(r#"{"content":"\q"}"#), Some(Err(())));
        assert_eq!(content(r#"{"content":"\ud83d"}"#), Some(Err(())));
        assert_eq!(content(r#"{"content":"\ude00"}"#), Some(Err(())));
        assert_eq!(content("{\"content\":\"a\tb\"}"), Some(Err(())));
        assert_eq!(content(r#"{"content":7}"#), Some(Err(())));
        assert_eq!(content("{\"content\":\"\\u0000\u{7f}\"}"), Some(Ok(Some("\u{0}\u{7f}".to_string()))));
        // Every key of a decoded object is decoded.
        assert_eq!(content(r#"{"content":"x","\q":1}"#), None);
        // The first of two equal keys counts, also when written differently.
        assert_eq!(content(r#"{"content":"first","content":"second"}"#), Some(Ok(Some("first".to_string()))));
        assert_eq!(content(r#"{"\u0063ontent":"first","content":"second"}"#), Some(Ok(Some("first".to_string()))));
    }

    #[test]
    fn encoder_strings() {
        let mut out = String::new();
        push_json_string(&mut out, "a/b \"q\" \\ \n\t\u{1} \u{3b3} \u{1f600}");
        assert_eq!(out, r#""a\/b \"q\" \\ \n\t\u0001 γ 😀""#);
    }
}
