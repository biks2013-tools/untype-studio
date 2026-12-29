//! Port of `Sources/NtakkerCore/Asking/SSELineParser.swift`.
//!
//! Tiny streaming helper that splits the response's byte stream into
//! newline-delimited `String` lines. Every concrete `AskClient` parses SSE
//! payloads (`data: …`) so this helper is shared.
//!
//! Also here: [`sse_data_payload`], the `data:` extraction the three
//! clients each spell out in Swift.

use ntakker_core::AnyError;
use ntakker_core::foundation;
use unicode_segmentation::UnicodeSegmentation;

/// The bytes of a response body, as they arrive (`URLSession.AsyncBytes`).
pub trait ByteSource {
    /// Blocks until some bytes are there; `Ok(0)` at the end of the body.
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, AnyError>;
}

/// Line iterator over the bytes of a response. Handles `\n` and `\r\n`
/// terminators uniformly. Yields the line text WITHOUT the trailing
/// newline.
pub struct AsyncLineIterator<B: ByteSource> {
    pub bytes: B,
}

impl<B: ByteSource> AsyncLineIterator<B> {
    pub fn new(bytes: B) -> Self {
        AsyncLineIterator { bytes }
    }

    /// Yields each line in order. The iteration ends when the underlying
    /// byte stream is exhausted; an error of the byte stream ends it too,
    /// after the lines completed before it.
    pub fn lines(self) -> Lines<B> {
        Lines { bytes: self.bytes, buffer: Vec::with_capacity(1024), pending: Vec::new(), pending_pos: 0, done: false }
    }
}

pub struct Lines<B: ByteSource> {
    bytes: B,
    /// The line being collected.
    buffer: Vec<u8>,
    /// Bytes read from the source and not yet looked at.
    pending: Vec<u8>,
    pending_pos: usize,
    done: bool,
}

impl<B: ByteSource> Iterator for Lines<B> {
    type Item = Result<String, AnyError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        loop {
            while self.pending_pos < self.pending.len() {
                let byte = self.pending[self.pending_pos];
                self.pending_pos += 1;
                if byte == 0x0A {
                    // Drop trailing \r if CRLF.
                    if self.buffer.last() == Some(&0x0D) {
                        self.buffer.pop();
                    }
                    // `String(decoding: buffer, as: UTF8.self)`.
                    let line = String::from_utf8_lossy(&self.buffer).into_owned();
                    self.buffer.clear();
                    return Some(Ok(line));
                }
                self.buffer.push(byte);
            }
            self.pending.resize(8192, 0);
            self.pending_pos = 0;
            match self.bytes.read(&mut self.pending) {
                Ok(0) => {
                    self.pending.clear();
                    self.done = true;
                    if self.buffer.is_empty() {
                        return None;
                    }
                    return Some(Ok(String::from_utf8_lossy(&self.buffer).into_owned()));
                }
                Ok(n) => self.pending.truncate(n),
                Err(error) => {
                    self.pending.clear();
                    self.done = true;
                    return Some(Err(error));
                }
            }
        }
    }
}

/// The payload of a `data: …` SSE line; `None` for any other line
/// (comments, `event:` lines, blank):
///
/// ```swift
/// let trimmed = line.trimmingCharacters(in: .whitespaces)
/// guard trimmed.hasPrefix("data:") else { return nil }
/// return String(trimmed.dropFirst("data:".count)).trimmingCharacters(in: .whitespaces)
/// ```
pub fn sse_data_payload(line: &str) -> Option<&str> {
    let trimmed = foundation::trimming_whitespaces(line);
    let rest = trimmed.strip_prefix("data:")?;
    // Swift compares `Character`s: a `:` with a combining mark attached is
    // another character, so such a line has no `data:` prefix.
    if !rest.is_empty() && !trimmed.is_ascii() {
        let first = trimmed.grapheme_indices(true).nth(5).map(|(index, _)| index);
        if first != Some(5) {
            return None;
        }
    }
    Some(foundation::trimming_whitespaces(rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives the script's chunks one `read` at a time, then the end or an error.
    struct Script {
        chunks: Vec<Vec<u8>>,
        fail_at_end: bool,
    }

    impl ByteSource for Script {
        fn read(&mut self, buffer: &mut [u8]) -> Result<usize, AnyError> {
            if self.chunks.is_empty() {
                return if self.fail_at_end { Err("lost".into()) } else { Ok(0) };
            }
            let chunk = self.chunks.remove(0);
            buffer[..chunk.len()].copy_from_slice(&chunk);
            Ok(chunk.len())
        }
    }

    fn lines_of(chunks: &[&[u8]]) -> Vec<String> {
        let script = Script { chunks: chunks.iter().map(|c| c.to_vec()).collect(), fail_at_end: false };
        AsyncLineIterator::new(script).lines().map(|l| l.unwrap()).collect()
    }

    #[test]
    fn splits_on_lf_and_crlf_and_keeps_empty_lines() {
        assert_eq!(lines_of(&[b"a\nb\r\n\r\n\nc\n"]), ["a", "b", "", "", "c"]);
    }

    #[test]
    fn a_last_line_without_newline_is_yielded_unless_empty() {
        assert_eq!(lines_of(&[b"a\nlast"]), ["a", "last"]);
        assert_eq!(lines_of(&[b"a\n"]), ["a"]);
        assert_eq!(lines_of(&[b""]), Vec::<String>::new());
        // No newline follows, so the carriage return stays.
        assert_eq!(lines_of(&[b"a\r"]), ["a\r"]);
    }

    #[test]
    fn only_one_carriage_return_is_dropped_and_only_before_the_newline() {
        assert_eq!(lines_of(&[b"a\r\r\nb\rc\n"]), ["a\r", "b\rc"]);
    }

    #[test]
    fn lines_and_characters_may_be_cut_anywhere() {
        let text = "data: γειά\r\ndata: 😀 x\n\nend";
        let bytes = text.as_bytes();
        for size in 1..bytes.len() {
            let chunks: Vec<&[u8]> = bytes.chunks(size).collect();
            assert_eq!(lines_of(&chunks), ["data: γειά", "data: 😀 x", "", "end"], "chunk size {size}");
        }
    }

    #[test]
    fn invalid_utf8_is_repaired_per_line() {
        assert_eq!(lines_of(&[b"a\xffb\n\xe2\x82\n"]), ["a\u{fffd}b", "\u{fffd}"]);
    }

    #[test]
    fn an_error_comes_after_the_complete_lines_and_drops_the_partial_one() {
        let script = Script { chunks: vec![b"one\ntwo\npart".to_vec()], fail_at_end: true };
        let mut lines = AsyncLineIterator::new(script).lines();
        assert_eq!(lines.next().unwrap().unwrap(), "one");
        assert_eq!(lines.next().unwrap().unwrap(), "two");
        assert_eq!(lines.next().unwrap().unwrap_err().to_string(), "lost");
        assert!(lines.next().is_none());
    }

    #[test]
    fn data_payloads() {
        assert_eq!(sse_data_payload("data: {\"a\":1}"), Some("{\"a\":1}"));
        assert_eq!(sse_data_payload("data:[DONE]"), Some("[DONE]"));
        assert_eq!(sse_data_payload(" \tdata: \t x \u{a0}"), Some("x"));
        assert_eq!(sse_data_payload("data:"), Some(""));
        assert_eq!(sse_data_payload("data"), None);
        assert_eq!(sse_data_payload(": comment"), None);
        assert_eq!(sse_data_payload("event: data:"), None);
        assert_eq!(sse_data_payload("DATA: x"), None);
        assert_eq!(sse_data_payload(""), None);
        // A carriage return is not in `.whitespaces`.
        assert_eq!(sse_data_payload("data: [DONE]\r"), Some("[DONE]\r"));
        assert_eq!(sse_data_payload("\rdata: x"), None);
        assert_eq!(sse_data_payload("data: é"), Some("é"));
        assert_eq!(sse_data_payload("data:\u{301}x"), None);
    }
}
