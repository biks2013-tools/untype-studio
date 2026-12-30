//! Port of `Sources/UntypeStudioKit/Calendar/MeetingMatcher.swift`.
//!
//! Which calendar meeting a recording is. A recording covers
//! [start, start + duration]; every candidate event (not all-day, not
//! declined) that overlaps it is a match.
//!
//! Ranking. Raw overlap favours long meetings (a 45-minute recording
//! inside a 90-minute block "overlaps" it fully), so matches are ranked by
//! how well the two spans fit each other — overlap ÷ the span they cover
//! together (1 = same start and end) — plus a bonus when a word of the
//! recording's name appears in the meeting's subject (users name
//! recordings after the meeting: "northwind-recording-…"). Ties go to
//! meetings the user accepted or organised, then to the closest start.
//!
//! Several meetings. A recording left running across back-to-back
//! meetings mostly records more than one of them; those (≥ 80 % of the
//! meeting recorded, clashing meetings counted once) are listed in time
//! order in `covered`, and the result says so instead of pretending one
//! meeting is the answer.
//!
//! Confidence of the best match:
//!   strong — fit ≥ 0.5 (or the name matches and fit ≥ 0.25), and no other
//!            match scores nearly as well;
//!   likely — fit ≥ 0.2, or the name matches;
//!   weak   — it only touches the recording.
//!
//! The ranking's comparison is not a strict order (scores within 0.02 are
//! "equal"), so the result depends on the sorting algorithm; Swift's is
//! reproduced (`foundation_ext::swift_sorted_by`).

use std::collections::HashSet;

use apple_av::AudioFile;
use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, date as nfdate};
use unicode_segmentation::UnicodeSegmentation;

use crate::calendar::calendar_event::CalendarEvent;
use crate::cutting::cut_plan::{swift_max, swift_min};
use crate::foundation_ext as fx;
use crate::library::recording::Recording;
use crate::transcript::studio_metadata::StudioMetadata;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Confidence {
    Strong,
    Likely,
    Weak,
}

impl Confidence {
    pub fn raw_value(self) -> &'static str {
        match self {
            Confidence::Strong => "strong",
            Confidence::Likely => "likely",
            Confidence::Weak => "weak",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MeetingMatch {
    pub event: CalendarEvent,
    /// Seconds the meeting and the recording overlap.
    pub overlap: f64,
    /// Share of the recording inside the meeting (0…1).
    pub recording_coverage: f64,
    /// Share of the meeting that was recorded (0…1).
    pub meeting_coverage: f64,
    /// Overlap ÷ the span both cover together (0…1).
    pub fit: f64,
    /// Whether a word of the recording's name is in the subject.
    pub name_matches: bool,
    /// Recording start minus meeting start, in seconds (negative = the
    /// recording started first).
    pub start_offset: f64,
}

impl MeetingMatch {
    /// The ranking score.
    pub fn score(&self) -> f64 {
        self.fit + if self.name_matches { MeetingMatcher::NAME_BONUS } else { 0.0 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MeetingMatchResult {
    /// Every overlapping meeting, best first.
    pub matches: Vec<MeetingMatch>,
    /// Meetings the recording mostly covers, in time order.
    pub covered: Vec<MeetingMatch>,
    pub confidence: Option<Confidence>,
}

impl MeetingMatchResult {
    pub fn best(&self) -> Option<&MeetingMatch> {
        self.matches.first()
    }

    /// The recording spans two or more meetings.
    pub fn spans_several_meetings(&self) -> bool {
        self.covered.len() >= 2
    }
}

fn seconds(date: Timestamp) -> f64 {
    nfdate::time_interval_since_reference_date(date)
}

/// `s.lowercased().split { !$0.isLetter }.map(String.init)`.
fn letter_words(s: &str) -> Vec<String> {
    let lower = fx::lowercased(s);
    fx::split_where(&lower, |g| !fx::character_is_letter(g)).into_iter().map(str::to_string).collect()
}

pub struct MeetingMatcher;

impl MeetingMatcher {
    pub(crate) const NAME_BONUS: f64 = 0.5;
    /// A meeting counts as recorded when this share of it was.
    pub(crate) const COVERED_SHARE: f64 = 0.8;

    /// - Parameters:
    ///   - name: the recording's name (stem or display name); its words
    ///     are looked for in the subjects.
    ///   - ignoring: the user's own words that do not identify a meeting
    ///     (Settings ▸ Studio ▸ Calendar), on top of `builtInIgnoredWords`.
    pub fn r#match(
        recording_start: Timestamp,
        duration: f64,
        name: Option<&str>,
        ignoring: &HashSet<String>,
        events: &[CalendarEvent],
    ) -> MeetingMatchResult {
        let rec_start = seconds(recording_start);
        let rec_end = rec_start + swift_max(duration, 0.0);
        let words = name.map(|n| Self::name_words(n, ignoring)).unwrap_or_default();
        let matches: Vec<MeetingMatch> = events
            .iter()
            .filter(|e| e.is_candidate())
            .filter_map(|e| {
                let (e_start, e_end) = (seconds(e.start), seconds(e.end));
                let overlap = swift_min(rec_end, e_end) - swift_max(rec_start, e_start);
                if !(overlap > 0.0) {
                    return None;
                }
                let union = swift_max(rec_end, e_end) - swift_min(rec_start, e_start);
                Some(MeetingMatch {
                    event: e.clone(),
                    overlap,
                    recording_coverage: if duration > 0.0 { swift_min(1.0, overlap / duration) } else { 0.0 },
                    meeting_coverage: swift_min(1.0, overlap / (e_end - e_start)),
                    fit: if union > 0.0 { overlap / union } else { 0.0 },
                    name_matches: Self::subject_matches(&e.subject, &words),
                    start_offset: rec_start - e_start,
                })
            })
            .collect();
        let matches = fx::swift_sorted_by(matches, |a, b| {
            if (a.score() - b.score()).abs() > 0.02 {
                return a.score() > b.score();
            }
            if Self::rank(&a.event) != Self::rank(&b.event) {
                return Self::rank(&a.event) < Self::rank(&b.event);
            }
            a.start_offset.abs() < b.start_offset.abs()
        });
        let covered = Self::covered(&matches);
        let confidence = Self::confidence(&matches);
        MeetingMatchResult { matches, covered, confidence }
    }

    /// The meetings mostly recorded, in time order. Meetings held at the
    /// same time (a clash in the calendar) count once: best first, a
    /// meeting is skipped when it overlaps one already kept by more than
    /// half of the shorter of the two.
    pub(crate) fn covered(matches: &[MeetingMatch]) -> Vec<MeetingMatch> {
        let mut kept: Vec<MeetingMatch> = Vec::new();
        for m in matches.iter().filter(|m| m.meeting_coverage >= Self::COVERED_SHARE) {
            let clashes = kept.iter().any(|k| {
                let overlap = swift_min(seconds(k.event.end), seconds(m.event.end))
                    - swift_max(seconds(k.event.start), seconds(m.event.start));
                overlap > 0.5 * swift_min(k.event.duration(), m.event.duration())
            });
            if !clashes {
                kept.push(m.clone());
            }
        }
        kept.sort_by(|a, b| a.event.start.cmp(&b.event.start));
        kept
    }

    /// Lower is preferred: what the user committed to first.
    pub(crate) fn rank(e: &CalendarEvent) -> i32 {
        match e.my_response.as_deref().map(fx::lowercased).as_deref() {
            Some("organizer") | Some("accepted") => 0,
            Some("tentativelyaccepted") => 1,
            _ => 2,
        }
    }

    pub(crate) fn confidence(matches: &[MeetingMatch]) -> Option<Confidence> {
        let best = matches.first()?;
        let rival = matches.get(1).map(|m| m.score() >= best.score() * 0.8).unwrap_or(false);
        if !rival && (best.fit >= 0.5 || (best.name_matches && best.fit >= 0.25)) {
            return Some(Confidence::Strong);
        }
        if best.fit >= 0.2 || best.name_matches {
            return Some(Confidence::Likely);
        }
        Some(Confidence::Weak)
    }

    // MARK: - Name words

    /// Words that never identify a meeting: the ones untype and the
    /// studio put in file names, and English filler. The user adds their
    /// own in `UNTYPE_STUDIO_CALENDAR_IGNORED_WORDS` (FR-STU-33).
    pub const BUILT_IN_IGNORED_WORDS: [&'static str; 12] = [
        "recording", "record", "meeting", "call", "part", "copy", "clean", "studio", "video", "with", "and", "the",
    ];

    /// The words of the `UNTYPE_STUDIO_CALENDAR_IGNORED_WORDS` setting: split at
    /// commas, spaces and anything else that is not a letter, lowercased
    /// (as the recording names are). An empty or missing setting is no
    /// words.
    pub fn ignored_words(setting: Option<&str>) -> HashSet<String> {
        // A Swift `Set<String>`: canonically equivalent words are one.
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = HashSet::new();
        for word in letter_words(setting.unwrap_or("")) {
            if seen.insert(nf::canonical_key(&word)) {
                out.insert(word);
            }
        }
        out
    }

    /// The distinctive words of a recording name: letters only, at least
    /// three of them (short ones are acronyms: qbr, okr), lowercased,
    /// without generic words, the user's `ignoring` words and dates.
    pub(crate) fn name_words(name: &str, ignoring: &HashSet<String>) -> Vec<String> {
        letter_words(name)
            .into_iter()
            .filter(|w| {
                nf::character_count(w) >= 3
                    && !Self::BUILT_IN_IGNORED_WORDS.iter().any(|b| nf::string_equal(b, w))
                    && !(ignoring.contains(w) || ignoring.iter().any(|i| nf::string_equal(i, w)))
            })
            .collect()
    }

    /// Whether any word of the subject shares a stem with one of `words`
    /// (equal, or the same first five letters: "strategy" ~ "strategic").
    pub(crate) fn subject_matches(subject: &str, words: &[String]) -> bool {
        if words.is_empty() {
            return false;
        }
        let subject_words: Vec<String> =
            letter_words(subject).into_iter().filter(|w| nf::character_count(w) >= 3).collect();
        let prefix5 = |s: &str| -> String { s.graphemes(true).take(5).collect() };
        words.iter().any(|w| {
            subject_words.iter().any(|s| {
                nf::string_equal(s, w)
                    || (nf::character_count(w) >= 5
                        && nf::character_count(s) >= 5
                        && nf::string_equal(&prefix5(s), &prefix5(w)))
            })
        })
    }
}

/// When a recording started and how long it is.
pub struct RecordingTiming;

impl RecordingTiming {
    /// The start: the studio's `audioStart` when set, else the audio
    /// file's creation date.
    pub fn start(recording: &Recording) -> Timestamp {
        let meta = StudioMetadata::load(&recording.metadata_url()).ok();
        meta.and_then(|m| m.audio_start).unwrap_or(recording.created_at)
    }

    /// The longest audio track's length in seconds (0 when none can be
    /// read).
    pub fn duration(recording: &Recording) -> f64 {
        let mut longest: Option<f64> = None;
        for track in &recording.tracks {
            let Ok(f) = AudioFile::for_reading(&track.url) else { continue };
            let rate = f.processing_format().sample_rate();
            if rate > 0.0 {
                let d = f.length() as f64 / rate;
                // Swift's `max()` of a sequence keeps the later of equal elements; equal Doubles are the same.
                longest = Some(match longest {
                    Some(l) if !(d > l) => l,
                    _ => d,
                });
            }
        }
        longest.unwrap_or(0.0)
    }
}
