//! Port of `Sources/UntypeStudioKit/Cutting/CutPlan.swift`.
//!
//! The time ranges to remove from a recording, and the mapping from the
//! original timeline to the cut one. Pure value type.

use std::hash::{Hash, Hasher};

use jiff::Timestamp;
use ntakker_core::TranscriptSegment;
use ntakker_core::foundation::{date as nfdate, double_description};

use crate::transcript::transcript_document::TranscriptEntry;

/// Swift's `min(a, b)` for `Double` (`b < a ? b : a`).
#[inline]
pub(crate) fn swift_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// Swift's `max(a, b)` for `Double` (`b >= a ? b : a`).
#[inline]
pub(crate) fn swift_max(a: f64, b: f64) -> f64 {
    if b >= a { b } else { a }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CutRange {
    pub start: f64,
    pub end: f64,
}

impl Eq for CutRange {}

impl Hash for CutRange {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // As Swift hashes a `Double`: 0.0 and -0.0 are equal.
        for v in [self.start, self.end] {
            (if v == 0.0 { 0.0f64 } else { v }).to_bits().hash(state);
        }
    }
}

impl CutRange {
    pub fn new(start: f64, end: f64) -> Self {
        CutRange { start: swift_min(start, end), end: swift_max(start, end) }
    }

    /// `"\(start)-\(end)"`.
    pub fn id(&self) -> String {
        format!("{}-{}", double_description(self.start), double_description(self.end))
    }

    pub fn duration(&self) -> f64 {
        self.end - self.start
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CutPlan {
    /// Sorted, non-overlapping, clamped to `[0, duration]`, no empty ranges.
    ranges: Vec<CutRange>,
    /// Length of the original audio, in seconds.
    duration: f64,
}

impl CutPlan {
    pub fn new(ranges: &[CutRange], duration: f64) -> Self {
        let mut clamped: Vec<CutRange> = ranges
            .iter()
            .map(|r| {
                CutRange::new(
                    swift_max(0.0, swift_min(r.start, duration)),
                    swift_max(0.0, swift_min(r.end, duration)),
                )
            })
            .filter(|r| r.duration() > 0.0)
            .collect();
        // Stable, as Swift's sort is.
        clamped.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        let mut merged: Vec<CutRange> = Vec::new();
        for r in clamped {
            if let Some(last) = merged.last().copied()
                && r.start <= last.end
            {
                let n = merged.len();
                merged[n - 1] = CutRange::new(last.start, swift_max(last.end, r.end));
            } else {
                merged.push(r);
            }
        }
        CutPlan { ranges: merged, duration: swift_max(0.0, duration) }
    }

    pub fn ranges(&self) -> &[CutRange] {
        &self.ranges
    }

    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn removed_duration(&self) -> f64 {
        self.ranges.iter().fold(0.0, |acc, r| acc + r.duration())
    }

    pub fn result_duration(&self) -> f64 {
        self.duration - self.removed_duration()
    }

    /// The ranges that are kept, in order.
    pub fn kept_ranges(&self) -> Vec<CutRange> {
        let mut out = Vec::new();
        let mut cursor = 0.0;
        for r in &self.ranges {
            if r.start > cursor {
                out.push(CutRange::new(cursor, r.start));
            }
            cursor = r.end;
        }
        if self.duration > cursor {
            out.push(CutRange::new(cursor, self.duration));
        }
        out
    }

    /// Whether `t` falls inside a removed range (ends excluded).
    pub fn is_removed(&self, t: f64) -> bool {
        self.ranges.iter().any(|r| t > r.start && t < r.end)
    }

    /// Position of original time `t` on the cut timeline. A time inside
    /// a removed range maps to where that range was.
    pub fn map(&self, t: f64) -> f64 {
        let mut removed = 0.0;
        for r in &self.ranges {
            if t >= r.end {
                removed += r.duration();
            } else if t > r.start {
                return r.start - removed;
            } else {
                break;
            }
        }
        t - removed
    }
}

/// Re-times transcript lines onto a cut timeline.
pub struct TranscriptRetimer;

impl TranscriptRetimer {
    /// The minimum share of a line that must survive the cut for the
    /// line to be kept.
    pub const MINIMUM_KEPT_FRACTION: f64 = 0.5;

    /// Map each entry onto the cut timeline. A line is dropped when
    /// less than `minimumKeptFraction` of it survives (a zero-length
    /// line is dropped when its start is removed). The kept lines get
    /// exact timestamps: `audioStart + new offset`.
    pub fn retime(entries: &[TranscriptEntry], plan: &CutPlan, audio_start: Timestamp) -> Vec<TranscriptSegment> {
        entries
            .iter()
            .filter_map(|entry| {
                let length = entry.end - entry.start;
                if length <= 0.0 {
                    if plan.is_removed(entry.start) {
                        return None;
                    }
                } else {
                    let removed = plan.ranges.iter().fold(0.0, |acc, r| {
                        acc + swift_max(0.0, swift_min(entry.end, r.end) - swift_max(entry.start, r.start))
                    });
                    if (length - removed) / length < Self::MINIMUM_KEPT_FRACTION {
                        return None;
                    }
                }
                let new_start = plan.map(entry.start);
                let new_end = plan.map(entry.end);
                let s = &entry.segment;
                let timestamp = nfdate::adding_time_interval(audio_start, new_start);
                Some(TranscriptSegment {
                    id: s.id,
                    timestamp,
                    last_updated: timestamp,
                    text: s.text.clone(),
                    source: s.source,
                    confidence: s.confidence,
                    model: s.model.clone(),
                    duration_sec: s.duration_sec.map(|_| swift_max(0.0, new_end - new_start)),
                    language: s.language.clone(),
                    speaker: s.speaker.clone(),
                })
            })
            .collect()
    }
}
