//! Port of `Sources/UntypeStudioKit/Library/RecordingNaming.swift`.
//!
//! Names for a recording taken from what it is about: the subject of the
//! calendar meeting it is linked to, or the title of its minutes
//! (user request).
//!
//! ntakker names a recording `<label>-recording-YYYY-MM-DD-HH-MM`, and the
//! studio's copies add their own suffix after that (`…-cut-…`, `…-clean-…`,
//! `.part01`). The new title replaces the label only: it goes in front of
//! `recording-<date>-<time>` and everything after it stays, so the name
//! still says when the recording was made and which copy it is.
//!
//!   northwind-recording-2026-11-13-17-02-clean-2026-11-21-23-40-10
//!   → Partner sync-recording-2026-11-13-17-02-clean-2026-11-21-23-40-10
//!
//! Older names carry the date without the word (`northwind-2026-06-19-15-01`);
//! the date part is kept as it is. A name with no date at all gets
//! `recording-<date>-<time>` from the time the recording started.

use jiff::Timestamp;
use ntakker_core::foundation::{self as nf};
use unicode_segmentation::UnicodeSegmentation;

use crate::foundation_ext::{self as fx, TimeZone};

pub struct RecordingNaming;

impl RecordingNaming {
    /// Longest title kept, in characters (a file name holds 255 bytes,
    /// and the date part and the longest file suffix need their share).
    pub const MAX_TITLE_LENGTH: usize = 80;

    /// The part of `name` that starts at `recording-<date>-<time>` (or at
    /// the date, when the word is missing), up to the end. `nil` when
    /// `name` holds no date and time.
    ///
    /// Swift looks for `(recording-)?\d{4}-\d{2}-\d{2}-\d{2}-\d{2}` with
    /// `range(of:options: .regularExpression)` in a native `String` (the
    /// names come from file URLs), which its own regular expressions
    /// search: `Character` by `Character`, `\d` a `Character` whose first
    /// scalar is a number of any kind.
    pub fn timestamp_tail_of(name: &str) -> Option<String> {
        let graphemes: Vec<(usize, &str)> = name.grapheme_indices(true).collect();
        let at = |i: usize| graphemes.get(i).map(|g| g.1);
        // `\d{4}-\d{2}-\d{2}-\d{2}-\d{2}` from the `Character` at `i`.
        let date_at = |mut i: usize| -> bool {
            for (group, count) in [4, 2, 2, 2, 2].into_iter().enumerate() {
                if group > 0 {
                    if at(i) != Some("-") {
                        return false;
                    }
                    i += 1;
                }
                for _ in 0..count {
                    if !at(i).is_some_and(fx::character_is_number) {
                        return false;
                    }
                    i += 1;
                }
            }
            true
        };
        const WORD: &str = "recording-";
        let word_at = |i: usize| WORD.char_indices().all(|(k, _)| at(i + k) == Some(&WORD[k..k + 1]));
        let start = (0..graphemes.len()).find(|&i| (word_at(i) && date_at(i + WORD.len())) || date_at(i))?;
        Some(name[graphemes[start].0..].to_string())
    }

    /// `recording-YYYY-MM-DD-HH-MM` for a recording that started at `date`.
    pub fn timestamp_tail_for(date: Timestamp, time_zone: &TimeZone) -> String {
        format!("recording-{}", fx::posix_date_string(date, "yyyy-MM-dd-HH-mm", time_zone))
    }

    /// `title` as the front of a file name: no "/" or ":", no line
    /// breaks, no leading dot, single spaces, at most `maxTitleLength`
    /// characters. Empty when nothing usable is left.
    pub fn sanitized(title: &str) -> String {
        let s = nf::replacing_occurrences(&nf::replacing_occurrences(title, "/", "-"), ":", " -");
        // components(separatedBy: .whitespacesAndNewlines), empty pieces dropped, joined by a space.
        let s = s.split(nf::is_whitespace_or_newline).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
        // drop { $0 == "." || $0 == " " }
        let mut graphemes: Vec<&str> = s.graphemes(true).skip_while(|g| *g == "." || *g == " ").collect();
        let mut s: String;
        if graphemes.len() > Self::MAX_TITLE_LENGTH {
            graphemes.truncate(Self::MAX_TITLE_LENGTH);
            s = nf::trimming_whitespaces(&graphemes.concat()).to_string();
        } else {
            s = graphemes.concat();
        }
        loop {
            let last = s.graphemes(true).next_back();
            match last {
                Some(g) if g == "-" || g == " " || g == "." => {
                    let cut = s.len() - g.len();
                    s.truncate(cut);
                }
                _ => break,
            }
        }
        s
    }

    /// The name of a recording now called `currentName` once it is named
    /// after `title`. `nil` when `title` leaves nothing to name it with.
    pub fn name(title: &str, current_name: &str, start: Timestamp, time_zone: &TimeZone) -> Option<String> {
        let front = Self::sanitized(title);
        if front.is_empty() {
            return None;
        }
        let tail = Self::timestamp_tail_of(current_name).unwrap_or_else(|| Self::timestamp_tail_for(start, time_zone));
        Some(format!("{front}-{tail}"))
    }

    /// The title of minutes written by the studio: their first
    /// `# heading`, without Markdown emphasis marks.
    pub fn minutes_title(markdown: &str) -> Option<String> {
        for line in components_separated_by_newlines(markdown) {
            let t = nf::trimming_whitespaces(line);
            if t.is_empty() {
                continue;
            }
            if !fx::has_prefix(t, "# ") {
                return None;
            }
            let title = nf::replacing_occurrences(&nf::replacing_occurrences(fx::drop_first(t, 2), "**", ""), "`", "");
            let title = nf::trimming_whitespaces(&title);
            return if title.is_empty() { None } else { Some(title.to_string()) };
        }
        None
    }
}

/// `s.components(separatedBy: .newlines)`: split at every scalar of
/// `CharacterSet.newlines` (U+000A–U+000D, U+0085, U+2028, U+2029).
pub(crate) fn components_separated_by_newlines(s: &str) -> Vec<&str> {
    s.split(|c: char| matches!(c, '\u{0A}'..='\u{0D}' | '\u{85}' | '\u{2028}' | '\u{2029}')).collect()
}
