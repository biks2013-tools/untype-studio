//! Port of `Sources/UntypeStudioKit/Calendar/CalendarEvent.swift`.
//!
//! A calendar item as the studio needs it to map recordings to meetings,
//! decoded from the JSON a configured calendar command prints
//! (`UNTYPE_STUDIO_CALENDAR_COMMAND`). Accepted documents:
//!
//!   { "events": [ {…}, … ], … }      — e.g. `fixer calendar export`
//!   [ {…}, … ]                       — a bare list
//!
//! Each event needs `subject`, `start` and `end` (ISO 8601 with an offset,
//! e.g. `2026-10-02T13:00:00+03:00`; all-day events may give a bare day,
//! `2026-06-02`). Optional: `id`, `allDay`,
//! `location`, `organizer {name, address}`, `attendees [{name, address}]`,
//! `myResponse`, `showAs`, `webLink`, `onlineMeeting.joinUrl`. Unknown
//! fields are ignored, so other calendar tools can be used as long as they
//! print this shape.
//!
//! The document is read by Foundation's `JSONSerialization` itself (through
//! `objc2`), and the dates by `ISO8601DateFormatter` / `DateFormatter`.

use std::fmt;
use std::sync::OnceLock;

use jiff::Timestamp;
use ntakker_core::foundation::date as nfdate;

use crate::foundation_ext::{self as fx, JsonObject, JsonValue, TimeZone};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct CalendarPerson {
    pub name: Option<String>,
    pub address: Option<String>,
}

impl CalendarPerson {
    pub fn new(name: Option<String>, address: Option<String>) -> Self {
        CalendarPerson { name, address }
    }

    /// The name, else the address.
    pub fn display(&self) -> String {
        match &self.name {
            Some(n) if !n.is_empty() => n.clone(),
            _ => self.address.clone().unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CalendarEvent {
    pub id: String,
    pub subject: String,
    pub start: Timestamp,
    pub end: Timestamp,
    pub all_day: bool,
    pub location: Option<String>,
    pub organizer: Option<CalendarPerson>,
    pub attendees: Vec<CalendarPerson>,
    /// e.g. accepted, tentativelyAccepted, organizer, declined, notResponded.
    pub my_response: Option<String>,
    /// e.g. busy, tentative, free, oof.
    pub show_as: Option<String>,
    pub web_link: Option<String>,
}

impl CalendarEvent {
    /// `CalendarEvent(id:subject:start:end:)` with the other members at
    /// their defaults.
    pub fn new(id: impl Into<String>, subject: impl Into<String>, start: Timestamp, end: Timestamp) -> Self {
        CalendarEvent {
            id: id.into(),
            subject: subject.into(),
            start,
            end,
            all_day: false,
            location: None,
            organizer: None,
            attendees: Vec::new(),
            my_response: None,
            show_as: None,
            web_link: None,
        }
    }

    pub fn duration(&self) -> f64 {
        nfdate::time_interval_since(self.end, self.start)
    }

    /// Whether the event can be a meeting the user recorded: not all-day,
    /// not declined, and with a positive length.
    pub fn is_candidate(&self) -> bool {
        !self.all_day
            && self.duration() > 0.0
            && self.my_response.as_deref().map(fx::lowercased).as_deref() != Some("declined")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarDocumentError {
    NotJSON(String),
    NoEventList,
    BadEvent { index: usize, reason: String },
}

impl fmt::Display for CalendarDocumentError {
    /// `errorDescription`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotJSON(detail) => write!(f, "The calendar command did not print JSON: {detail}"),
            Self::NoEventList => {
                write!(f, "The calendar JSON has no event list: expected {{ \"events\": [ … ] }} or [ … ].")
            }
            Self::BadEvent { index, reason } => write!(f, "Calendar event #{} is unusable: {reason}", index + 1),
        }
    }
}

impl std::error::Error for CalendarDocumentError {}

pub struct CalendarDocument;

impl CalendarDocument {
    /// Decode the events in `data`. Throws when the document is not JSON,
    /// has no event list, or an event lacks `subject` / `start` / `end`.
    pub fn events(data: &[u8]) -> Result<Vec<CalendarEvent>, CalendarDocumentError> {
        Self::events_in(data, Self::local_zone())
    }

    /// `events(from:)` with bare days read in `zone` (Swift reads them in the
    /// process's time zone; this is for callers and tests that name one).
    pub fn events_in(data: &[u8], zone: &TimeZone) -> Result<Vec<CalendarEvent>, CalendarDocumentError> {
        let root = match JsonValue::parse(data) {
            Ok(root) => root,
            Err(_) => {
                // String(decoding: data.prefix(120), as: UTF8.self)
                let head = String::from_utf8_lossy(&data[..data.len().min(120)]).into_owned();
                return Err(CalendarDocumentError::NotJSON(if head.is_empty() { "empty output".to_string() } else { head }));
            }
        };
        let list: &[JsonValue] = if let Some(array) = root.as_array() {
            array
        } else if let Some(array) = root.as_object().and_then(|o| o.get("events")).and_then(JsonValue::as_array) {
            array
        } else {
            return Err(CalendarDocumentError::NoEventList);
        };
        list.iter()
            .enumerate()
            .map(|(index, item)| {
                let Some(e) = item.as_object() else {
                    return Err(CalendarDocumentError::BadEvent { index, reason: "not an object".to_string() });
                };
                Self::event(e, index, zone)
            })
            .collect()
    }

    fn event(e: JsonObject<'_>, index: usize, zone: &TimeZone) -> Result<CalendarEvent, CalendarDocumentError> {
        let string = |k: &str| -> Option<String> {
            e.get(k).and_then(JsonValue::as_string).filter(|v| !v.is_empty()).map(str::to_string)
        };
        let date = |k: &str| -> Result<Timestamp, CalendarDocumentError> {
            let Some(s) = string(k) else {
                return Err(CalendarDocumentError::BadEvent { index, reason: format!("no \"{k}\"") });
            };
            Self::parse_date_in(&s, zone).ok_or_else(|| CalendarDocumentError::BadEvent {
                index,
                reason: format!("\"{k}\" is not an ISO 8601 date (with an offset) or a day: {s}"),
            })
        };
        let person = |v: Option<&JsonValue>| -> Option<CalendarPerson> {
            let p = v?.as_object()?;
            let person = CalendarPerson {
                name: p.get("name").and_then(JsonValue::as_string).map(str::to_string),
                address: p.get("address").and_then(JsonValue::as_string).map(str::to_string),
            };
            if person.display().is_empty() { None } else { Some(person) }
        };
        let Some(subject) = string("subject") else {
            return Err(CalendarDocumentError::BadEvent { index, reason: "no \"subject\"".to_string() });
        };
        let start = date("start")?;
        let end = date("end")?;
        let online = e
            .get("onlineMeeting")
            .and_then(JsonValue::as_object)
            .and_then(|o| o.get("joinUrl"))
            .and_then(JsonValue::as_string)
            .map(str::to_string);
        Ok(CalendarEvent {
            id: string("id").or_else(|| string("iCalUId")).unwrap_or_else(|| {
                // Int(start.timeIntervalSince1970): toward zero.
                format!("{subject}@{}", nfdate::time_interval_since_1970(start) as i64)
            }),
            subject,
            start,
            end,
            all_day: e.get("allDay").and_then(JsonValue::as_bool).unwrap_or(false),
            location: string("location"),
            organizer: person(e.get("organizer")),
            attendees: e
                .get("attendees")
                .and_then(JsonValue::as_array)
                .unwrap_or(&[])
                .iter()
                .filter_map(|p| person(Some(p)))
                .collect(),
            my_response: string("myResponse"),
            show_as: string("showAs"),
            web_link: string("webLink").or(online),
        })
    }

    /// ISO 8601 with an offset, with or without fractional seconds; or a
    /// bare day (`2026-06-02`, as all-day events give it), read as the
    /// start of that day in the local time zone.
    ///
    /// The local time zone is the one in effect at the first call, as in
    /// Swift (the formatter is made once).
    pub fn parse_date(s: &str) -> Option<Timestamp> {
        Self::parse_date_in(s, Self::local_zone())
    }

    fn local_zone() -> &'static TimeZone {
        static ZONE: OnceLock<TimeZone> = OnceLock::new();
        ZONE.get_or_init(TimeZone::current)
    }

    /// `parseDate` with the bare day read in `zone`.
    pub fn parse_date_in(s: &str, zone: &TimeZone) -> Option<Timestamp> {
        if let Some(d) = nfdate::iso8601_date(s) {
            return Some(d);
        }
        if let Some(d) = nfdate::iso8601_fractional_date(s) {
            return Some(d);
        }
        fx::posix_strict_date(s, "yyyy-MM-dd", zone)
    }
}
