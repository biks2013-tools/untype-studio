//! `swiftref kit-calendar`: calendar documents, `MeetingMatcher.match` (also
//! on generated cases), `MeetingLookup.match` through a command, and what a
//! command's exit status and output become.
//!
//! A bare day in a document is read in the process's time zone on the
//! Swift side; each fixture names the zone it was produced in, and the
//! documents are read here in that zone (`CalendarDocument::events_in`).

use std::collections::HashSet;
use std::path::Path;

use ntakker_core::foundation as nf;
use serde_json::{Value, json};

use super::metadata::contents;
use super::naming::calendar;
use super::{Diff, Work, arr, bits, date_bits, date_from_bits, from_bits, opt_str, reference, s, strings};
use crate::calendar::calendar_command::CalendarCommand;
use crate::calendar::calendar_event::{CalendarDocument, CalendarEvent, CalendarPerson};
use crate::calendar::meeting_lookup::MeetingLookup;
use crate::calendar::meeting_matcher::{MeetingMatch, MeetingMatchResult, MeetingMatcher};
use crate::foundation_ext::{Calendar, TimeZone};
use crate::library::recording::{AudioTrack, AudioTrackRole, Recording};
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::StudioMetadata;

fn dump_person(p: Option<&CalendarPerson>) -> Value {
    match p {
        None => Value::Null,
        Some(p) => json!({"name": p.name, "address": p.address, "display": p.display()}),
    }
}

fn dump_event(e: &CalendarEvent) -> Value {
    json!({
        "id": e.id, "subject": e.subject, "start": date_bits(e.start), "end": date_bits(e.end), "all_day": e.all_day,
        "location": e.location, "organizer": dump_person(e.organizer.as_ref()),
        "attendees": e.attendees.iter().map(|p| dump_person(Some(p))).collect::<Vec<_>>(),
        "my_response": e.my_response, "show_as": e.show_as, "web_link": e.web_link,
        "duration": bits(e.duration()), "is_candidate": e.is_candidate(),
    })
}

fn dump_match(m: &MeetingMatch) -> Value {
    json!({
        "id": m.event.id, "overlap": bits(m.overlap), "recording_coverage": bits(m.recording_coverage),
        "meeting_coverage": bits(m.meeting_coverage), "fit": bits(m.fit), "name_matches": m.name_matches,
        "start_offset": bits(m.start_offset), "score": bits(m.score()),
    })
}

fn dump_result(r: &MeetingMatchResult) -> Value {
    json!({
        "matches": r.matches.iter().map(dump_match).collect::<Vec<_>>(),
        "covered": r.covered.iter().map(|m| m.event.id.clone()).collect::<Vec<_>>(),
        "confidence": r.confidence.map(|c| c.raw_value()), "best": r.best().map(|m| m.event.id.clone()),
        "spans_several_meetings": r.spans_several_meetings(),
    })
}

fn match_case(d: &mut Diff, what: &str, i: usize, c: &Value) {
    let events: Vec<CalendarEvent> = arr(&c["events"])
        .iter()
        .map(|e| {
            let mut event =
                CalendarEvent::new(s(&e["id"]), s(&e["subject"]), date_from_bits(&e["start"]), date_from_bits(&e["end"]));
            event.all_day = e["all_day"].as_bool().unwrap();
            event.my_response = e["my_response"].as_str().map(str::to_string);
            event
        })
        .collect();
    let ignoring: HashSet<String> = strings(&c["ignoring"]).into_iter().collect();
    let result = MeetingMatcher::r#match(
        date_from_bits(&c["recording_start"]),
        from_bits(&c["duration"]),
        c["name"].as_str(),
        &ignoring,
        &events,
    );
    d.eq(|| format!("{what} {i} (name {})", c["name"]), dump_result(&result), c["out"].clone());
}

fn lookup(d: &mut Diff, dir: &Path, i: usize, c: &Value) {
    let folder = dir.join(format!("lookup-{i}"));
    std::fs::create_dir_all(&folder).unwrap();
    let zone = TimeZone::new(s(&c["zone"])).expect("zone");
    let calendar: Calendar = calendar(s(&c["calendar"]), zone);
    std::fs::write(folder.join("events.json"), s(&c["document"])).unwrap();
    let mut recordings = Vec::new();
    for r in arr(&c["recordings"]) {
        let stem = s(&r["stem"]);
        let mut tracks = Vec::new();
        for (w, wav) in arr(&r["wavs"]).iter().enumerate() {
            let url = folder.join(format!("{stem}.{}.wav", if w == 0 { "mic" } else { "system" }));
            // As `Kit1WAV.write` of the Swift side: 16-bit, mono, a constant.
            StudioFixtures::write_wav_frames(&url, wav[0].as_u64().unwrap() as usize, from_bits(&wav[1]), 1, |_| 0.25);
            tracks.push(AudioTrack::new(url, if w == 0 { AudioTrackRole::Microphone } else { AudioTrackRole::System }));
        }
        if r["unreadable_track"].as_bool() == Some(true) {
            let url = folder.join(format!("{stem}.m4a"));
            std::fs::write(&url, "not audio").unwrap();
            tracks.push(AudioTrack::new(url, AudioTrackRole::Mixed));
        }
        if !r["audio_start"].is_null() {
            let metadata =
                StudioMetadata { audio_start: Some(date_from_bits(&r["audio_start"])), ..StudioMetadata::default() };
            metadata.save(&folder.join(format!("{stem}.studio.json"))).unwrap();
        }
        recordings.push(Recording::new(&folder, stem, tracks, vec![], vec![], date_from_bits(&r["created"]), 0));
    }
    let log = folder.join("asked.log");
    let template = format!(
        "printf '%s %s\\n' {{from}} {{to}} >> '{}'; cat '{}'",
        nf::path_string(&log),
        nf::path_string(&folder.join("events.json"))
    );
    let command = CalendarCommand::new(&template).unwrap();
    let ignoring: HashSet<String> = strings(&c["ignoring"]).into_iter().collect();
    let outcome = MeetingLookup::r#match(&recordings, &command, &ignoring, &calendar);
    let asked: Vec<String> =
        std::fs::read_to_string(&log).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
    d.eq(|| format!("lookup {i} asked"), asked, strings(&c["asked"]));
    match outcome {
        Ok(results) => {
            let out: Vec<Value> = results
                .iter()
                .map(|m| {
                    json!({
                        "stem": m.recording.stem, "start": date_bits(m.start), "duration": bits(m.duration),
                        "end": date_bits(m.end()), "result": dump_result(&m.result),
                    })
                })
                .collect();
            d.eq(|| format!("lookup {i}"), json!(out), c["out"].clone());
        }
        Err(error) => d.eq(
            || format!("lookup {i} error"),
            json!(error.to_string().replace(&nf::path_string(&folder), "{dir}")),
            c["error"].clone(),
        ),
    }
}

/// Every part of one fixture, with its documents read in the zone it names.
fn check(swift: &Value, name: &str) -> Diff {
    let dir = std::fs::canonicalize(StudioFixtures::temp_dir(&format!("differential-{name}"))).unwrap();
    let zone = TimeZone::new(s(&swift["time_zone"])).expect("the fixture's time zone");
    let mut d = Diff::default();

    for c in arr(&swift["documents"]) {
        let label = s(&c["in"]);
        match CalendarDocument::events_in(&contents(label), &zone) {
            Ok(events) => d.eq(
                || format!("document {label:?}"),
                json!(events.iter().map(dump_event).collect::<Vec<_>>()),
                c["events"].clone(),
            ),
            Err(error) => d.eq(|| format!("document {label:?} error"), opt_str(Some(error.to_string())), c["error"].clone()),
        }
    }
    for (i, c) in arr(&swift["matches"]).iter().enumerate() {
        match_case(&mut d, "match", i, c);
    }
    if !swift["generated"].is_null() {
        for (i, c) in arr(&swift["generated"]).iter().enumerate() {
            match_case(&mut d, "generated match", i, c);
        }
    }
    for (i, c) in arr(&swift["lookups"]).iter().enumerate() {
        lookup(&mut d, &dir, i, c);
    }
    for c in arr(&swift["runs"]) {
        let line = s(&c["template"]);
        let outcome = CalendarCommand::new(line).map_err(|e| e.to_string()).and_then(|command| {
            let utc = Calendar::gregorian(TimeZone::new("UTC").unwrap());
            let from = nf::date::from_time_interval_since_1970(1_790_000_000.0);
            let to = nf::date::from_time_interval_since_1970(1_790_100_000.0);
            command.events(from, to, &utc).map_err(|e| e.to_string())
        });
        match outcome {
            Ok(events) => d.eq(
                || format!("run {line:?}"),
                json!(events.iter().map(dump_event).collect::<Vec<_>>()),
                c["events"].clone(),
            ),
            Err(error) => d.eq(|| format!("run {line:?} error"), opt_str(Some(error)), c["error"].clone()),
        }
    }
    d
}

#[test]
fn calendar_documents_matches_lookups_and_runs() {
    let swift = reference("kit-calendar", "calendar", "calendar", Work::Dir, &[("TZ", "Europe/Athens")]);
    check(&swift, "calendar").finish(500);
}

/// Bare days, read in several time zones (one fixture per zone, produced
/// with `TZ=<zone>`).
#[test]
fn calendar_days_in_time_zones() {
    for zone in ["UTC", "America/New_York", "America/Sao_Paulo", "Pacific/Apia", "Africa/Cairo", "Europe/Athens"] {
        let golden = format!("calendar-days.{}", zone.replace('/', "_"));
        let swift = reference("kit-calendar", "calendar-days", &golden, Work::Dir, &[("TZ", zone)]);
        // (`TZ=UTC` is the zone Foundation calls `GMT`.)
        assert_eq!(s(&swift["time_zone"]), if zone == "UTC" { "GMT" } else { zone });
        check(&swift, &golden).finish(4);
    }
}
