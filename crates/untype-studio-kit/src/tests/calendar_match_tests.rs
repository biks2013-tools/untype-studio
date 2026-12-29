//! Port of `Tests/UntypeStudioTests/CalendarMatchTests.swift`.
//!
//! Calendar JSON, the calendar command and recording → meeting matching
//! (2026-10-18).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use jiff::Timestamp;
use ntakker_core::foundation::date as nfdate;

use crate::calendar::calendar_command::{CalendarCommand, CalendarCommandError};
use crate::calendar::calendar_event::{CalendarDocument, CalendarDocumentError, CalendarEvent, CalendarPerson};
use crate::calendar::meeting_lookup::MeetingLookup;
use crate::calendar::meeting_matcher::{Confidence, MeetingMatcher};
use crate::foundation_ext::{Calendar, TimeZone};
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::{LinkedMeeting, StudioMetadata};

fn athens() -> Calendar {
    Calendar::gregorian(TimeZone::new("Europe/Athens").unwrap())
}

fn t(s: &str) -> Timestamp {
    CalendarDocument::parse_date(s).unwrap()
}

fn event_with(subject: &str, start: &str, end: &str, response: &str, all_day: bool) -> CalendarEvent {
    CalendarEvent {
        all_day,
        my_response: Some(response.to_string()),
        ..CalendarEvent::new(subject, subject, t(start), t(end))
    }
}

fn event(subject: &str, start: &str, end: &str) -> CalendarEvent {
    event_with(subject, start, end, "accepted", false)
}

fn none() -> HashSet<String> {
    HashSet::new()
}

fn words(list: &[&str]) -> HashSet<String> {
    list.iter().map(|w| w.to_string()).collect()
}

// MARK: - JSON

/// reads fixer's export document and a bare list
#[test]
fn reads_documents() {
    let export = r#"{"calendar":"Calendar","count":2,"events":[
  {"id":"a","subject":"ACME | NORTHWIND","start":"2026-10-02T15:30:00+03:00","end":"2026-10-02T16:15:00+03:00",
   "allDay":false,"myResponse":"accepted","organizer":{"name":"Anna","address":"anna@x.com"},
   "attendees":[{"name":"Bob","address":"bob@x.com","response":"accepted","type":"required"}],
   "onlineMeeting":{"joinUrl":"https://teams/x","provider":"teamsForBusiness"}},
  {"id":"b","subject":"Holiday","start":"2026-06-02","end":"2026-06-03","allDay":true}
]}"#;
    let events = CalendarDocument::events(export.as_bytes()).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].subject, "ACME | NORTHWIND");
    assert_eq!(events[0].duration(), 45.0 * 60.0);
    assert_eq!(events[0].organizer.as_ref().map(CalendarPerson::display).as_deref(), Some("Anna"));
    assert_eq!(events[0].attendees.iter().map(CalendarPerson::display).collect::<Vec<_>>(), ["Bob"]);
    assert_eq!(events[0].web_link.as_deref(), Some("https://teams/x"));
    assert!(events[1].all_day && !events[1].is_candidate());

    let bare = r#"[{"subject":"S","start":"2026-10-02T13:00:00.000Z","end":"2026-10-02T14:00:00Z"}]"#;
    let one = CalendarDocument::events(bare.as_bytes()).unwrap();
    assert!(one.len() == 1 && one[0].duration() == 3600.0);
}

/// bad documents say what is wrong
#[test]
fn bad_documents() {
    assert!(CalendarDocument::events(b"not json").is_err());
    assert_eq!(CalendarDocument::events(br#"{"items":[]}"#), Err(CalendarDocumentError::NoEventList));
    assert!(
        CalendarDocument::events(br#"[{"subject":"S","start":"tomorrow","end":"2026-10-02T14:00:00Z"}]"#).is_err()
    );
    assert!(
        CalendarDocument::events(br#"[{"start":"2026-10-02T13:00:00Z","end":"2026-10-02T14:00:00Z"}]"#).is_err()
    );
}

// MARK: - Matching

/// a recording inside a long block goes to the meeting that fits it (real case, 2 Oct)
#[test]
fn fit_beats_raw_overlap() {
    let events = [
        event("Weekly group call #7", "2026-10-02T15:00:00+03:00", "2026-10-02T16:30:00+03:00"),
        event("Partner sync", "2026-10-02T15:30:00+03:00", "2026-10-02T16:15:00+03:00"),
    ];
    // 15:44–16:29, without a name hint.
    let r = MeetingMatcher::r#match(t("2026-10-02T15:44:00+03:00"), 45.0 * 60.0, None, &none(), &events);
    assert_eq!(r.best().map(|m| m.event.subject.as_str()), Some("Partner sync"));
    assert_eq!(r.matches.len(), 2);
}

/// a word of the recording's name in the subject decides
#[test]
fn name_hint() {
    let events = [
        event("Weekly group call #7", "2026-10-02T15:00:00+03:00", "2026-10-02T16:30:00+03:00"),
        event("ACME | NORTHWIND", "2026-10-02T15:30:00+03:00", "2026-10-02T16:15:00+03:00"),
    ];
    let r = MeetingMatcher::r#match(
        t("2026-10-02T15:44:00+03:00"),
        45.0 * 60.0,
        Some("northwind-recording-2026-10-02-16-29"),
        &none(),
        &events,
    );
    assert_eq!(r.best().map(|m| m.event.subject.as_str()), Some("ACME | NORTHWIND"));
    assert_eq!(r.best().map(|m| m.name_matches), Some(true));
    assert_eq!(r.confidence, Some(Confidence::Strong));
    assert_eq!(MeetingMatcher::name_words("northwind-recording-2026-10-02-16-29", &none()), ["northwind"]);
    assert!(MeetingMatcher::subject_matches("Strategic plan - Catch-up", &["strategy".to_string()]));
    assert!(MeetingMatcher::subject_matches("Ops review & QBR", &["qbr".to_string()]));
}

/// the user's words to ignore (FR-STU-33) are read from the setting and leave the name hint
#[test]
fn user_ignored_words() {
    assert_eq!(MeetingMatcher::ignored_words(Some("Acme, bank;prep  test")), words(&["acme", "bank", "prep", "test"]));
    assert!(MeetingMatcher::ignored_words(None).is_empty());
    assert!(MeetingMatcher::ignored_words(Some(" ")).is_empty());
    assert_eq!(MeetingMatcher::name_words("acme-northwind-recording-2026-10-02", &none()), ["acme", "northwind"]);
    assert_eq!(MeetingMatcher::name_words("acme-northwind-recording-2026-10-02", &words(&["acme"])), ["northwind"]);
    // "acme" is in both subjects: ignored, it no longer counts towards either meeting.
    let events = [
        event("ACME | Weekly group call", "2026-10-02T15:00:00+03:00", "2026-10-02T16:30:00+03:00"),
        event("ACME | NORTHWIND", "2026-10-02T15:30:00+03:00", "2026-10-02T16:15:00+03:00"),
    ];
    let name = Some("acme-recording-2026-10-02-16-29");
    let hinted = MeetingMatcher::r#match(t("2026-10-02T15:44:00+03:00"), 45.0 * 60.0, name, &none(), &events);
    assert!(hinted.matches.iter().all(|m| m.name_matches));
    let r = MeetingMatcher::r#match(t("2026-10-02T15:44:00+03:00"), 45.0 * 60.0, name, &words(&["acme"]), &events);
    assert!(r.matches.iter().all(|m| !m.name_matches));
}

/// a recording left running over back-to-back meetings lists them; a clash counts once
#[test]
fn several_meetings() {
    let events = [
        event("Catch-up", "2026-10-02T13:00:00+03:00", "2026-10-02T13:45:00+03:00"),
        event_with(
            "Clash at the same time",
            "2026-10-02T13:00:00+03:00",
            "2026-10-02T13:30:00+03:00",
            "notResponded",
            false,
        ),
        event("Scope 2027", "2026-10-02T14:00:00+03:00", "2026-10-02T14:30:00+03:00"),
        event("Programme", "2026-10-02T14:30:00+03:00", "2026-10-02T15:15:00+03:00"),
    ];
    let r = MeetingMatcher::r#match(t("2026-10-02T13:02:00+03:00"), 161.0 * 60.0, None, &none(), &events);
    assert!(r.spans_several_meetings());
    assert_eq!(
        r.covered.iter().map(|m| m.event.subject.as_str()).collect::<Vec<_>>(),
        ["Catch-up", "Scope 2027", "Programme"]
    );
}

/// declined and all-day events are never matches; nothing overlapping means no match
#[test]
fn candidates() {
    let events = [
        event_with("Declined", "2026-10-02T10:00:00+03:00", "2026-10-02T11:00:00+03:00", "declined", false),
        event_with("Out of office", "2026-10-02T00:00:00+03:00", "2026-10-03T00:00:00+03:00", "accepted", true),
        event("Later", "2026-10-02T12:00:00+03:00", "2026-10-02T13:00:00+03:00"),
    ];
    let r = MeetingMatcher::r#match(t("2026-10-02T10:05:00+03:00"), 50.0 * 60.0, None, &none(), &events);
    assert!(r.matches.is_empty() && r.confidence.is_none());
}

/// a few seconds that touch a meeting are weak
#[test]
fn weak() {
    let events = [event("Long meeting", "2026-10-02T10:00:00+03:00", "2026-10-02T11:00:00+03:00")];
    let r = MeetingMatcher::r#match(t("2026-10-02T10:30:00+03:00"), 12.0, None, &none(), &events);
    assert_eq!(r.confidence, Some(Confidence::Weak));
}

/// a linked meeting is saved in studio.json and read back; older files without one still load
#[test]
fn linked_meeting_round_trip() {
    let url = StudioFixtures::temp_dir("meta").join("r.studio.json");
    let mut e = event("ACME | NORTHWIND", "2026-10-02T15:30:00+03:00", "2026-10-02T16:15:00+03:00");
    e.organizer = Some(CalendarPerson::new(Some("Anna".into()), Some("anna@x.com".into())));
    e.attendees = vec![CalendarPerson::new(None, Some("bob@x.com".into()))];
    let meta = StudioMetadata {
        speaker_names: BTreeMap::from([("1".to_string(), "Anna".to_string())]),
        meeting: Some(LinkedMeeting::from_event(&e)),
        ..StudioMetadata::default()
    };
    meta.save(&url).unwrap();
    let back = StudioMetadata::load(&url).unwrap();
    assert_eq!(back, meta);
    let meeting = back.meeting.unwrap();
    assert!(meeting.organizer.as_deref() == Some("Anna") && meeting.attendees == ["bob@x.com"]);

    std::fs::write(&url, r#"{"version":1,"speakerNames":{},"syncOffsetSec":0,"exactTimingTranscripts":[]}"#).unwrap();
    assert_eq!(StudioMetadata::load(&url).unwrap().meeting, None);
}

// MARK: - Command

/// the template needs {from} and {to}; days are substituted
#[test]
fn template() {
    assert_eq!(CalendarCommand::new("  "), Err(CalendarCommandError::NotConfigured));
    assert_eq!(CalendarCommand::new("cal --from {from}"), Err(CalendarCommandError::MissingPlaceholders));
    assert_eq!(CalendarCommand::configured(&HashMap::new()), Err(CalendarCommandError::NotConfigured));
    let c = CalendarCommand::new("cal export --from {from} --to {to}").unwrap();
    let line = c.command_line(t("2026-10-01T00:30:00+03:00"), t("2026-10-17T23:00:00+03:00"), &athens());
    assert_eq!(line, "cal export --from 2026-10-01 --to 2026-10-17");
}

/// runs the command and reads its JSON; a failing command reports its error
#[test]
fn runs() {
    let ok = CalendarCommand::new(
        r#"printf '%s' '[{"subject":"{from}..{to}","start":"2026-10-02T13:00:00Z","end":"2026-10-02T14:00:00Z"}]'"#,
    )
    .unwrap();
    let events = ok.events(t("2026-10-02T12:00:00+03:00"), t("2026-10-03T12:00:00+03:00"), &athens()).unwrap();
    assert_eq!(events.iter().map(|e| e.subject.as_str()).collect::<Vec<_>>(), ["2026-10-02..2026-10-03"]);

    let bad = CalendarCommand::new("echo 'Not signed in' >&2; exit 3 # {from} {to}").unwrap();
    let error = bad.events(nfdate::now(), nfdate::now(), &Calendar::current()).unwrap_err();
    assert_eq!(
        error.downcast_ref::<CalendarCommandError>(),
        Some(&CalendarCommandError::Failed { status: 3, stderr: "Not signed in\n".to_string() })
    );
}

/// a command that does not finish is stopped and reported (the Swift tests do not wait 120 s for this)
#[test]
fn times_out() {
    let started = std::time::Instant::now();
    let out = CalendarCommand::run_with_timeout("sleep 30", 120, Duration::from_millis(300));
    assert_eq!(out, Err(CalendarCommandError::TimedOut { seconds: 120 }));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(
        CalendarCommandError::TimedOut { seconds: 120 }.to_string(),
        "The calendar command did not finish within 120 s."
    );
}

/// days are fetched in ranges of at most 31 days, skipping long gaps
#[test]
fn ranges() {
    let cal = athens();
    let spans = [
        (t("2026-05-14T16:00:00+03:00"), t("2026-05-14T17:00:00+03:00")),
        (t("2026-05-20T23:50:00+03:00"), t("2026-05-21T00:20:00+03:00")), // over midnight
        (t("2026-06-20T10:00:00+03:00"), t("2026-06-20T11:00:00+03:00")),
        (t("2026-10-01T10:00:00+03:00"), t("2026-10-01T11:00:00+03:00")),
    ];
    let r = MeetingLookup::day_ranges(&spans, &cal);
    let day = |d: Timestamp| CalendarCommand::day(d, &cal);
    assert_eq!(
        r.iter().map(|(from, to)| format!("{}…{}", day(*from), day(*to))).collect::<Vec<_>>(),
        ["2026-05-14…2026-05-21", "2026-06-20…2026-06-20", "2026-10-01…2026-10-01"]
    );
}
