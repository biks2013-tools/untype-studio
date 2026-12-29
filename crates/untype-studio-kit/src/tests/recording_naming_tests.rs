//! Port of `Tests/UntypeStudioTests/RecordingNamingTests.swift`.
//!
//! Naming a recording after its meeting or its minutes (2026-11-22).

use jiff::Timestamp;
use ntakker_core::foundation::{character_count, date as nfdate};

use crate::foundation_ext::TimeZone;
use crate::library::recording_naming::RecordingNaming;

fn athens() -> TimeZone {
    TimeZone::new("Europe/Athens").unwrap()
}

/// 2026-11-13 17:02 in Athens.
fn start() -> Timestamp {
    nfdate::iso8601_date("2026-11-13T17:02:00+02:00").unwrap()
}

fn name(title: &str, current: &str) -> Option<String> {
    RecordingNaming::name(title, current, start(), &athens())
}

/// the title goes in front of recording-date-time
#[test]
fn replaces_label() {
    assert_eq!(
        name("Partner sync", "sync-with-partner-recording-2026-11-13-17-02").as_deref(),
        Some("Partner sync-recording-2026-11-13-17-02")
    );
}

/// what follows the date (a copy's suffix, a part) is kept
#[test]
fn keeps_suffix() {
    assert_eq!(
        name("Weekly", "x-recording-2026-11-13-17-02-clean-2026-11-21-23-40-10").as_deref(),
        Some("Weekly-recording-2026-11-13-17-02-clean-2026-11-21-23-40-10")
    );
    assert_eq!(
        name("Weekly", "x-recording-2026-11-13-17-02.part01").as_deref(),
        Some("Weekly-recording-2026-11-13-17-02.part01")
    );
}

/// an older name with the date only keeps its date
#[test]
fn date_only() {
    assert_eq!(
        name("Northwind steerco", "northwind-2026-06-19-15-01").as_deref(),
        Some("Northwind steerco-2026-06-19-15-01")
    );
}

/// a name without a date gets recording-date-time from the start
#[test]
fn no_date() {
    assert_eq!(name("Budget review", "my meeting").as_deref(), Some("Budget review-recording-2026-11-13-17-02"));
}

/// a name that is only recording-date-time gets the title in front
#[test]
fn bare_name() {
    assert_eq!(name("Budget", "recording-2026-11-13-17-02").as_deref(), Some("Budget-recording-2026-11-13-17-02"));
}

/// characters a file name can't hold are replaced, long titles cut
#[test]
fn sanitizes() {
    assert_eq!(RecordingNaming::sanitized("  .FW: Q3/Q4  plan\nreview - "), "FW - Q3-Q4 plan review");
    assert_eq!(character_count(&RecordingNaming::sanitized(&"α".repeat(200))), RecordingNaming::MAX_TITLE_LENGTH);
    assert_eq!(name(" /: ", "x-recording-2026-11-13-17-02"), None);
}

/// the minutes' title is their first heading
#[test]
fn minutes_title() {
    assert_eq!(
        RecordingNaming::minutes_title("\n# **Roadmap** για το Q3\n\n**Date:** …\n## Summary").as_deref(),
        Some("Roadmap για το Q3")
    );
    assert_eq!(RecordingNaming::minutes_title("## Summary\n# Late title"), None);
    assert_eq!(RecordingNaming::minutes_title(""), None);
}
