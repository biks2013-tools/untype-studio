//! `swiftref kit-naming`: names from dates in many time zones and
//! calendars, and the calendar command's template.

use std::collections::HashMap;

use serde_json::Value;

use super::{Diff, Work, arr, date_from_bits, opt_str, reference, s};
use crate::calendar::calendar_command::CalendarCommand;
use crate::foundation_ext::{Calendar, TimeZone};
use crate::library::recording_naming::RecordingNaming;

/// The calendar a case names (as Swift spells `Calendar.Identifier`).
pub(super) fn calendar(name: &str, zone: TimeZone) -> Calendar {
    let identifier = match name {
        "islamicUmmAlQura" => "islamic-umalqura",
        other => other,
    };
    Calendar::new(identifier, zone).unwrap_or_else(|| panic!("calendar {name}"))
}

fn zone(id: &Value) -> TimeZone {
    TimeZone::new(s(id)).unwrap_or_else(|| panic!("time zone {id}"))
}

#[test]
fn naming() {
    let swift = reference("kit-naming", "naming", "naming", Work::None, &[]);
    let mut d = Diff::default();

    for c in arr(&swift["tails"]) {
        let date = date_from_bits(&c["date"]);
        d.eq(
            || format!("timestampTail(for: {date}, {})", c["zone"]),
            RecordingNaming::timestamp_tail_for(date, &zone(&c["zone"])).as_str(),
            s(&c["out"]),
        );
    }
    let command = CalendarCommand::new("{from}|{to}").unwrap();
    for c in arr(&swift["command_lines"]) {
        let (from, to) = (date_from_bits(&c["from"]), date_from_bits(&c["to"]));
        let calendar = calendar(s(&c["calendar"]), zone(&c["zone"]));
        d.eq(
            || format!("commandLine({from}, {to}) {} {}", c["calendar"], c["zone"]),
            command.command_line(from, to, &calendar).as_str(),
            s(&c["out"]),
        );
    }
    for c in arr(&swift["names"]) {
        let start = date_from_bits(&c["start"]);
        d.eq(
            || format!("name({}, {}, {start}, {})", c["title"], c["current"], c["zone"]),
            opt_str(RecordingNaming::name(s(&c["title"]), s(&c["current"]), start, &zone(&c["zone"]))),
            c["out"].clone(),
        );
    }
    for c in arr(&swift["templates"]) {
        let input = s(&c["in"]);
        match CalendarCommand::new(input) {
            Ok(command) => d.eq(|| format!("template {input:?}"), opt_str(Some(command.template())), c["template"].clone()),
            Err(error) => d.eq(|| format!("template {input:?} error"), opt_str(Some(error.to_string())), c["error"].clone()),
        }
    }
    for c in arr(&swift["configured"]) {
        let values: HashMap<String, String> =
            c["in"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), s(v).to_string())).collect();
        match CalendarCommand::configured(&values) {
            Ok(command) => d.eq(|| format!("configured {values:?}"), opt_str(Some(command.template())), c["template"].clone()),
            Err(error) => d.eq(|| format!("configured {values:?} error"), opt_str(Some(error.to_string())), c["error"].clone()),
        }
    }
    d.finish(3000);
}
