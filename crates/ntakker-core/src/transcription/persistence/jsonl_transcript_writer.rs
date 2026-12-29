//! Port of `Sources/NtakkerCore/Transcription/Persistence/JSONLTranscriptWriter.swift`.
//!
//! JSON-Lines transcript writer: one JSON object per line, terminated by a
//! single `\n`. The output is line-streamable (`tail -f`-friendly) and the
//! file is always syntactically valid after every `append_segment` call.
//!
//! Wire shape (design §LT-3.4):
//!
//! ```text
//! {"id":"<UUID>","timestamp":"<ISO-8601>","source":"<system|microphone>",
//!  "text":"<utterance>","model":"<id>","durationSec":<Double>,"language":"<bcp47>"}
//! ```
//!
//! `lastUpdated` is NOT written. `model`, `durationSec`, `language` and
//! `speaker` are emitted only when present.
//!
//! Key order: Swift's `JSONEncoder` writes the members in the iteration
//! order of a Swift dictionary, which changes from one process to the next
//! (three runs of the reference program gave three orders). There is no
//! order to reproduce; this port writes the members in the declaration
//! order of the Swift `Wire` struct. Everything else in the line — string
//! escaping, number formatting, no whitespace — is `JSONEncoder`'s.

use std::path::Path;

use crate::foundation::{self, AnyError, FoundationError, date};
use crate::transcription::persistence::rewritable_segment_file::RewritableSegmentFile;
use crate::transcription::persistence::transcript_format_writer::TranscriptFormatWriter;
use crate::transcription::transcript_segment::TranscriptSegment;

/// JSONL sidecar writer. An update rewrites the segment's own line in place
/// when it still fits (padded with spaces before the newline — still valid
/// JSON), or tombstones that line and appends the new one when it grew.
/// `JSONLTranscriptReader` skips tombstones and keeps the last line per id.
pub struct JSONLTranscriptWriter {
    file: RewritableSegmentFile,
}

impl JSONLTranscriptWriter {
    /// Create (or truncate) the JSONL file at `url`.
    pub fn new(url: &Path) -> Result<Self, AnyError> {
        Ok(JSONLTranscriptWriter { file: RewritableSegmentFile::new(url)? })
    }

    /// The JSON text of one segment's line, without the newline: what
    /// `JSONEncoder().encode(wire)` gives (members in declaration order).
    ///
    /// Fails, like `JSONEncoder`, when `duration_sec` is NaN or infinite.
    pub fn encode(segment: &TranscriptSegment) -> Result<String, AnyError> {
        let mut out = String::with_capacity(160 + segment.text.len());
        out.push_str("{\"id\":");
        push_json_string(&mut out, &segment.id.uuid_string());
        out.push_str(",\"timestamp\":");
        push_json_string(&mut out, &date::iso8601_fractional_string(segment.timestamp));
        out.push_str(",\"source\":");
        push_json_string(&mut out, crate::config::recording_options::RawRepresentable::raw_value(&segment.source));
        out.push_str(",\"text\":");
        push_json_string(&mut out, &segment.text);
        if let Some(model) = &segment.model {
            out.push_str(",\"model\":");
            push_json_string(&mut out, model);
        }
        if let Some(duration) = segment.duration_sec {
            out.push_str(",\"durationSec\":");
            out.push_str(&json_double(duration)?);
        }
        if let Some(language) = &segment.language {
            out.push_str(",\"language\":");
            push_json_string(&mut out, language);
        }
        if let Some(speaker) = &segment.speaker {
            out.push_str(",\"speaker\":");
            push_json_string(&mut out, speaker);
        }
        out.push('}');
        Ok(out)
    }
}

impl TranscriptFormatWriter for JSONLTranscriptWriter {
    fn url(&self) -> &Path {
        self.file.url()
    }

    fn append_segment(&mut self, segment: &TranscriptSegment) -> Result<(), AnyError> {
        let line = Self::encode(segment)? + "\n";
        self.file.append(line.as_bytes(), segment.id)
    }

    fn update_segment(&mut self, segment: &TranscriptSegment) -> Result<(), AnyError> {
        let line = Self::encode(segment)? + "\n";
        let id = segment.id;
        let rewritten = self.file.rewrite(line.as_bytes(), id, b"\n", |length| {
            RewritableSegmentFile::pad(
                format!("{{\"_tombstone\":true,\"id\":\"{}\"}}", id.uuid_string()).as_bytes(),
                length,
                b"\n",
            )
        })?;
        if !rewritten {
            self.append_segment(segment)?;
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), AnyError> {
        self.file.close()
    }
}

/// A string as `JSONEncoder` writes it: `"`, `\` and `/` escaped with a
/// backslash; `\b \f \n \r \t`; other characters below U+0020 as `\u00xx`
/// (lowercase hex); everything else, U+007F and non-ASCII included, as is.
pub(crate) fn push_json_string(out: &mut String, text: &str) {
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

/// A `Double` as `JSONEncoder` writes it: Swift's `description` without a
/// trailing `.0`. NaN and the infinities are an `EncodingError`.
pub(crate) fn json_double(value: f64) -> Result<String, AnyError> {
    if !value.is_finite() {
        // `EncodingError.invalidValue`, whose `localizedDescription` is
        // CocoaError 4866's.
        return Err(Box::new(FoundationError::cocoa(4866, None)));
    }
    let description = foundation::double_description(value);
    Ok(match description.strip_suffix(".0") {
        Some(integer) => integer.to_string(),
        None => description,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::foundation::Uuid;
    use crate::transcription::persistence::jsonl_transcript_reader::JSONLTranscriptReader;
    use crate::transcription::source_tag::SourceTag;

    fn segment(id: &str, text: &str) -> TranscriptSegment {
        TranscriptSegment {
            id: Uuid::from_uuid_string(id).unwrap(),
            ..TranscriptSegment::new(date::from_time_interval_since_1970(1_800_000_000.25), text, SourceTag::Microphone)
        }
    }

    const A: &str = "11111111-2222-3333-4444-555555555555";
    const B: &str = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE";

    #[test]
    fn line_shape() {
        let mut s = segment(A, "say \"hi\" a/b\\c\n\ttab \u{1}\u{1f}\u{7f} é");
        assert_eq!(
            JSONLTranscriptWriter::encode(&s).unwrap(),
            "{\"id\":\"11111111-2222-3333-4444-555555555555\",\"timestamp\":\"2027-01-15T08:00:00.250Z\",\"source\":\"microphone\",\"text\":\"say \\\"hi\\\" a\\/b\\\\c\\n\\ttab \\u0001\\u001f\u{7f} é\"}"
        );
        s.text = "t".into();
        s.model = Some("m".into());
        s.duration_sec = Some(2.5);
        s.language = Some("el-GR".into());
        s.speaker = Some("spk:1".into());
        s.source = SourceTag::System;
        assert_eq!(
            JSONLTranscriptWriter::encode(&s).unwrap(),
            "{\"id\":\"11111111-2222-3333-4444-555555555555\",\"timestamp\":\"2027-01-15T08:00:00.250Z\",\"source\":\"system\",\"text\":\"t\",\"model\":\"m\",\"durationSec\":2.5,\"language\":\"el-GR\",\"speaker\":\"spk:1\"}"
        );
    }

    #[test]
    fn doubles() {
        for (value, text) in [
            (0.0, "0"),
            (-0.0, "-0"),
            (1.0, "1"),
            (1.5, "1.5"),
            (0.1, "0.1"),
            (1e15, "1000000000000000"),
            (1e16, "1e+16"),
            (9007199254740992.0, "9007199254740992"),
            (9007199254740994.0, "9.007199254740994e+15"),
            (1.2345678901234568e17, "1.2345678901234568e+17"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (0.0000125, "1.25e-05"),
            (9.999e-5, "9.999e-05"),
            (1e100, "1e+100"),
            (5e-324, "5e-324"),
            (f64::MAX, "1.7976931348623157e+308"),
        ] {
            assert_eq!(json_double(value).unwrap(), text);
        }
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                json_double(value).unwrap_err().to_string(),
                "The data couldn’t be written because it isn’t in the correct format."
            );
        }
    }

    #[test]
    fn update_in_place_pads_and_a_longer_update_leaves_a_tombstone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let mut writer = JSONLTranscriptWriter::new(&path).unwrap();
        assert_eq!(writer.url(), path);
        let first = segment(A, "hello there");
        let second = segment(B, "second");
        writer.append_segment(&first).unwrap();
        writer.append_segment(&second).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let first_line_len = before.lines().next().unwrap().len();

        // Shorter text: same line, padded with spaces before the newline.
        let shorter = TranscriptSegment { text: "hi".into(), ..first.clone() };
        writer.update_segment(&shorter).unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(after.len(), before.len());
        let line = after.lines().next().unwrap();
        assert_eq!(line.len(), first_line_len);
        assert_eq!(line.trim_end_matches(' '), JSONLTranscriptWriter::encode(&shorter).unwrap());
        assert!(line.ends_with("\"}         "));

        // Longer text: tombstone of the old length, new line at the end.
        let longer = TranscriptSegment { text: "hello there, and then some more".into(), ..first.clone() };
        writer.update_segment(&longer).unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = after.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].len(), first_line_len);
        assert_eq!(lines[0].trim_end_matches(' '), format!("{{\"_tombstone\":true,\"id\":\"{A}\"}}"));
        assert_eq!(lines[2], JSONLTranscriptWriter::encode(&longer).unwrap());

        // An id this writer never wrote is appended.
        let third = segment("00000000-0000-0000-0000-000000000001", "third");
        writer.update_segment(&third).unwrap();
        writer.close().unwrap();

        // Round trip: tombstones skipped, order of first appearance.
        let read = JSONLTranscriptReader::read(&path);
        assert_eq!(read.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), [
            "second",
            "hello there, and then some more",
            "third"
        ]);
        assert_eq!(read[1].id, first.id);
        assert_eq!(read[0].timestamp, second.timestamp);
        assert_eq!(read[0].last_updated, second.timestamp);
    }
}
