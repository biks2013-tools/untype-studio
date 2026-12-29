//! Port of `Sources/UntypeStudioKit/Calendar/MeetingLookup.swift`.
//!
//! Map many recordings to meetings with as few calendar-command runs as
//! possible: the days the recordings span are grouped into ranges of at
//! most `maxRangeDays` days (a new range starts at the first recording day
//! past the limit, so long stretches without recordings are not fetched),
//! the command runs once per range, and every recording is matched against
//! all the events fetched.
//!
//! Order of the events. Swift collects the events in a dictionary by id
//! and matches against its values, whose order changes from run to run;
//! here they are kept in the order their ids first appear. The ranking of
//! matches that tie (see `meeting_matcher`) can depend on that order.

use std::collections::{BTreeSet, HashSet};

use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, AnyError, date as nfdate};

use crate::calendar::calendar_command::CalendarCommand;
use crate::calendar::calendar_event::CalendarEvent;
use crate::calendar::meeting_matcher::{MeetingMatchResult, MeetingMatcher, RecordingTiming};
use crate::foundation_ext::Calendar;
use crate::library::recording::Recording;

#[derive(Debug, Clone, PartialEq)]
pub struct RecordingMeeting {
    pub recording: Recording,
    pub start: Timestamp,
    pub duration: f64,
    pub result: MeetingMatchResult,
}

impl RecordingMeeting {
    pub fn end(&self) -> Timestamp {
        nfdate::adding_time_interval(self.start, self.duration)
    }
}

pub struct MeetingLookup;

impl MeetingLookup {
    /// Longest range of days asked of the calendar command in one run.
    pub const MAX_RANGE_DAYS: i64 = 31;

    /// Match `recordings` against the calendar `command` prints;
    /// `ignoring` are the user's words that do not identify a meeting.
    pub fn r#match(
        recordings: &[Recording],
        command: &CalendarCommand,
        ignoring: &HashSet<String>,
        calendar: &Calendar,
    ) -> Result<Vec<RecordingMeeting>, AnyError> {
        let timed: Vec<(&Recording, Timestamp, f64)> =
            recordings.iter().map(|r| (r, RecordingTiming::start(r), RecordingTiming::duration(r))).collect();
        let mut events: Vec<CalendarEvent> = Vec::new();
        let spans: Vec<(Timestamp, Timestamp)> =
            timed.iter().map(|t| (t.1, nfdate::adding_time_interval(t.1, t.2))).collect();
        for (from, to) in Self::day_ranges(&spans, calendar) {
            for e in command.events(from, to, calendar)? {
                match events.iter_mut().find(|known| nf::string_equal(&known.id, &e.id)) {
                    Some(known) => *known = e,
                    None => events.push(e),
                }
            }
        }
        Ok(timed
            .into_iter()
            .map(|(recording, start, duration)| RecordingMeeting {
                recording: recording.clone(),
                start,
                duration,
                result: MeetingMatcher::r#match(
                    start,
                    duration,
                    Some(&format!("{} {}", recording.display_name(), recording.stem)),
                    ignoring,
                    &events,
                ),
            })
            .collect())
    }

    /// The days covered by `spans`, grouped into ranges of at most
    /// `maxRangeDays` days (first and last day included).
    pub(crate) fn day_ranges(spans: &[(Timestamp, Timestamp)], calendar: &Calendar) -> Vec<(Timestamp, Timestamp)> {
        let mut days: BTreeSet<Timestamp> = BTreeSet::new();
        for (start, end) in spans {
            let mut d = calendar.start_of_day(*start);
            let last = calendar.start_of_day(if end >= start { *end } else { *start });
            while d <= last {
                days.insert(d);
                let Some(next) = calendar.adding_days(1, d) else { break };
                d = next;
            }
        }
        let mut ranges: Vec<(Timestamp, Timestamp)> = Vec::new();
        for day in days {
            if let Some(current) = ranges.last().copied()
                && let Some(limit) = calendar.adding_days(Self::MAX_RANGE_DAYS - 1, current.0)
                && day <= limit
            {
                let n = ranges.len();
                ranges[n - 1].1 = day;
            } else {
                ranges.push((day, day));
            }
        }
        ranges
    }
}
