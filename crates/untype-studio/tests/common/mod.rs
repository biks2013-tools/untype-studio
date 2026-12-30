//! The synthetic library both apps are compared on and the tests run on
//! (also built by `examples/synthetic_library.rs`).
//!
//! `build(home)` writes `<home>/Recordings` (meetings and videos over
//! several months, a `.partNN` session, split and mixed recordings, a
//! folder shared by two recordings, transcripts with searchable text, Greek
//! included, minutes and a linked meeting) and
//! `<home>/.tool-agents/untype-studio/.env` with `UNTYPE_STUDIO_RECORDINGS_DIR` and a
//! scripted `UNTYPE_STUDIO_CALENDAR_COMMAND` (`<home>/calendar.sh`). It refuses
//! the account's real home. The dates are fixed (local time).

#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use apple_av::files::{self, FileDate};
use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, date as nfdate};
use ntakker_core::{JSONLTranscriptWriter, SourceTag};
use untype_studio_kit::foundation_ext as fx;
use untype_studio_kit::test_support::StudioFixtures;
use untype_studio_kit::transcript::studio_metadata::{LinkedMeeting, StudioMetadata};

pub fn local(year: i16, month: i8, day: i8, hour: i8, minute: i8) -> Timestamp {
    let text = format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}");
    fx::posix_strict_date(&text, "yyyy-MM-dd HH:mm", &fx::TimeZone::current()).expect("a local time")
}

/// The file as written at `at`: the kit takes an audio file written in
/// the last seconds for one that is still being recorded.
pub fn set_created(path: &Path, at: Timestamp) {
    let modified = std::time::UNIX_EPOCH + std::time::Duration::from_secs(at.as_second() as u64);
    std::fs::File::options().write(true).open(path).expect("the file").set_modified(modified).expect("modification date");
    files::set_creation_date(path, FileDate::from_unix_seconds_nanos(at.as_second(), at.subsec_nanosecond()))
        .expect("creation date");
}

/// One audio file of `seconds`, created at `at`.
fn audio(path: &Path, seconds: f64, at: Timestamp) {
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("the recording's folder");
    StudioFixtures::write_wav_default(path, seconds);
    set_created(path, at);
}

/// A transcript: `(offset seconds, speaker, source, text)` lines from `start`.
pub fn transcript(path: &Path, start: Timestamp, lines: &[(f64, &str, SourceTag, &str)]) {
    let mut out = String::new();
    for (offset, speaker, source, text) in lines {
        let at = nfdate::adding_time_interval(start, *offset);
        let segment = StudioFixtures::segment(text, at, Some(2.0), Some("soniox"), *source, Some(speaker));
        out.push_str(&JSONLTranscriptWriter::encode(&segment).expect("a segment"));
        out.push('\n');
    }
    StudioFixtures::touch(path, &out);
}

/// The account's home from the password database, whatever HOME says.
pub fn account_home() -> PathBuf {
    let real = std::process::Command::new("/bin/sh")
        .args(["-c", "eval echo ~$(id -un)"])
        .env_remove("HOME")
        .output()
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim().to_string()))
        .expect("the account's home");
    real.canonicalize().unwrap_or(real)
}

/// Builds the library under `home`; returns `<home>/Recordings`.
#[allow(non_upper_case_globals)]
pub fn build(home: &Path) -> PathBuf {
    std::fs::create_dir_all(home).expect("the home folder");
    let home = home.canonicalize().expect("the home folder");
    let real = account_home();
    assert!(home != real && !real.starts_with(&home), "refusing the account's home ({})", home.display());
    let library = home.join("Recordings");
    if library.exists() {
        std::fs::remove_dir_all(&library).expect("the old synthetic library removed");
    }

    const Microphone: SourceTag = SourceTag::Microphone;
    const System: SourceTag = SourceTag::System;

    // December 2026 — a split recording named after its meeting, with
    // minutes and a linked meeting.
    let at = local(2026, 12, 21, 10, 0);
    let folder = library.join("Weekly sync-recording-2026-12-21-10-00");
    let stem = "recording-2026-12-21-10-00";
    audio(&folder.join(format!("{stem}.mic.wav")), 3.0, at);
    audio(&folder.join(format!("{stem}.system.wav")), 3.0, at);
    transcript(
        &folder.join(format!("{stem}.transcript.jsonl")),
        at,
        &[
            (0.5, "Speaker 1", Microphone, "Good morning, let us start the weekly sync."),
            (2.5, "Speaker 2", System, "The budget review moved to Thursday."),
            (5.0, "Speaker 1", Microphone, "Then the roadmap is the first topic today."),
        ],
    );
    StudioFixtures::touch(
        &folder.join(format!("{stem}.minutes.md")),
        "# Weekly sync decisions\n\n- The budget review moved to Thursday [00:02].\n- The roadmap comes first.\n",
    );
    let mut metadata = StudioMetadata::default();
    metadata.meeting =
        Some(LinkedMeeting::new("evt-weekly", "Weekly sync", at, nfdate::adding_time_interval(at, 1800.0)));
    metadata.save(&folder.join(format!("{stem}.studio.json"))).expect("studio.json");

    // A mixed recording with Greek text.
    let at = local(2026, 12, 18, 14, 30);
    let folder = library.join("recording-2026-12-18-14-30");
    let stem = "recording-2026-12-18-14-30";
    audio(&folder.join(format!("{stem}.wav")), 2.0, at);
    transcript(
        &folder.join(format!("{stem}.transcript.jsonl")),
        at,
        &[
            (0.0, "Speaker 1", Microphone, "Καλημέρα, ξεκινάμε με τον προϋπολογισμό."),
            (3.0, "Speaker 2", Microphone, "Η επόμενη συνάντηση είναι την Πέμπτη."),
        ],
    );

    // A long name (truncation) and two transcripts.
    let at = local(2026, 12, 3, 9, 15);
    let folder =
        library.join("Quarterly planning with the whole product and engineering group-recording-2026-12-03-09-15");
    let stem = "recording-2026-12-03-09-15";
    audio(&folder.join(format!("{stem}.mic.wav")), 2.0, at);
    audio(&folder.join(format!("{stem}.system.wav")), 2.0, at);
    transcript(
        &folder.join(format!("{stem}.transcript.jsonl")),
        at,
        &[(1.0, "Speaker 1", Microphone, "Planning starts with the budget of every team, which takes a long sentence to explain in full, so that this line is long enough to be cut after three lines in the narrow sidebar of the studio.")],
    );
    transcript(
        &folder.join(format!("{stem}.whisper.transcript.jsonl")),
        at,
        &[(1.0, "Speaker 1", Microphone, "Planning starts with the budget.")],
    );

    // November 2026 — a session in two parts.
    let at = local(2026, 11, 30, 9, 0);
    let folder = library.join("recording-2026-11-30-09-00");
    let stem = "recording-2026-11-30-09-00";
    audio(&folder.join(format!("{stem}.part01.wav")), 2.0, at);
    audio(&folder.join(format!("{stem}.part02.wav")), 2.0, nfdate::adding_time_interval(at, 1200.0));
    transcript(
        &folder.join(format!("{stem}.part01.transcript.jsonl")),
        at,
        &[(0.0, "Speaker 1", Microphone, "First part: the hiring plan.")],
    );
    transcript(
        &folder.join(format!("{stem}.part02.transcript.jsonl")),
        nfdate::adding_time_interval(at, 1200.0),
        &[(0.0, "Speaker 1", Microphone, "Second part: the budget again.")],
    );

    // No transcript.
    let at = local(2026, 11, 12, 16, 45);
    let folder = library.join("recording-2026-11-12-16-45");
    audio(&folder.join("recording-2026-11-12-16-45.wav"), 2.0, at);

    // October 2026 — two recordings sharing one folder.
    let folder = library.join("Loose");
    audio(&folder.join("interview-a.wav"), 2.0, local(2026, 10, 8, 11, 0));
    audio(&folder.join("interview-b.wav"), 2.0, local(2026, 10, 7, 11, 0));
    transcript(
        &folder.join("interview-a.transcript.jsonl"),
        local(2026, 10, 8, 11, 0),
        &[(0.0, "Speaker 1", Microphone, "Tell me about your last project.")],
    );

    // Videos (untype's digests).
    let at = local(2026, 12, 10, 20, 0);
    let folder = library.join("Videos").join("Rust talk");
    audio(&folder.join("talk.wav"), 2.0, at);
    StudioFixtures::touch(&folder.join("talk.video.json"), "{}");
    StudioFixtures::touch(&folder.join("talk.digest.html"), "<html></html>");
    transcript(
        &folder.join("talk.transcript.jsonl"),
        at,
        &[(0.0, "Speaker 1", System, "Ownership is the budget of memory.")],
    );
    let at = local(2026, 11, 2, 18, 30);
    let folder = library.join("Videos").join("Keynote");
    audio(&folder.join("keynote.wav"), 2.0, at);
    StudioFixtures::touch(&folder.join("keynote.video.json"), "{}");

    // The scripted calendar and the settings file.
    let iso = |t: Timestamp| nfdate::iso8601_string(t);
    let weekly = local(2026, 12, 21, 10, 0);
    let greek = local(2026, 12, 18, 14, 0);
    let calendar = format!(
        r#"{{"events":[
 {{"id":"evt-weekly","subject":"Weekly sync","start":"{}","end":"{}","organizer":{{"name":"Ada Example","address":"ada@example.com"}},"attendees":[{{"name":"Ben Example","address":"ben@example.com"}}],"location":"Room 1","myResponse":"accepted"}},
 {{"id":"evt-budget","subject":"Budget review","start":"{}","end":"{}","attendees":[]}}
]}}"#,
        iso(weekly),
        iso(nfdate::adding_time_interval(weekly, 1800.0)),
        iso(greek),
        iso(nfdate::adding_time_interval(greek, 3600.0)),
    );
    let calendar_file = home.join("calendar.json");
    std::fs::write(&calendar_file, calendar).expect("calendar.json");
    let script = home.join("calendar.sh");
    std::fs::write(&script, format!("#!/bin/sh\n# {{from}} {{to}} are given as $1 $2\ncat '{}'\n", calendar_file.display()))
        .expect("calendar.sh");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("calendar.sh mode");

    let settings = home.join(".tool-agents/untype-studio");
    std::fs::create_dir_all(&settings).expect("the settings folder");
    std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o700)).expect("the settings folder mode");
    let env = settings.join(".env");
    std::fs::write(
        &env,
        format!(
            "UNTYPE_STUDIO_RECORDINGS_DIR={}\nUNTYPE_STUDIO_CALENDAR_COMMAND={} {{from}} {{to}}\n",
            nf::path_string(&library),
            nf::path_string(&script)
        ),
    )
    .expect(".env");
    std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o600)).expect(".env mode");
    library
}
