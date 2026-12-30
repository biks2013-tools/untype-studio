//! Builds the synthetic library the views of the open recording are
//! compared on (phase B2), inside a temporary HOME:
//!
//!   cargo run -p untype-studio --example detail_library -- <home>
//!
//! Writes `<home>/Recordings` and `<home>/.tool-agents/untype-studio/.env`
//! (`UNTYPE_STUDIO_RECORDINGS_DIR` only). Refuses the account's real home. Run
//! the apps with `CFFIXED_USER_HOME=<home>`.
//!
//!   * a split recording (mic + system files) of 200 s with two
//!     transcripts, four speakers (one renamed), lines without a speaker
//!     and a linked meeting;
//!   * a mixed recording of 95 s;
//!   * a session in two parts (`.part01`, `.part02`);
//!   * a recording without a transcript;
//!   * a recording of 1 h 1 min (time codes in the long form).
//!
//! The audio is generated: every transcript line is a tone burst on its
//! channel (220 Hz mic, 330 Hz system) whose loudness depends on the line,
//! so the waveforms have a shape that can be compared; the mic also holds
//! the system audio 80 ms late at a fifth of its level (the echo).

#[path = "../tests/common/mod.rs"]
mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use common::{local, set_created};
use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, date as nfdate};
use ntakker_core::{JSONLTranscriptWriter, SourceTag};
use untype_studio_kit::test_support::StudioFixtures;
use untype_studio_kit::transcript::studio_metadata::{LinkedMeeting, StudioMetadata};

const RATE: f64 = 16_000.0;

/// `(offset, duration, speaker, source, text)`.
type Line = (f64, f64, Option<&'static str>, SourceTag, &'static str);

fn transcript(path: &Path, start: Timestamp, model: &str, lines: &[Line]) {
    let mut out = String::new();
    for (offset, duration, speaker, source, text) in lines {
        let at = nfdate::adding_time_interval(start, *offset);
        let segment = StudioFixtures::segment(text, at, Some(*duration), Some(model), *source, *speaker);
        out.push_str(&JSONLTranscriptWriter::encode(&segment).expect("a segment"));
        out.push('\n');
    }
    StudioFixtures::touch(path, &out);
}

/// The burst of the lines of `source` at time `t`: a tone under a raised
/// cosine, louder or quieter by the line's index.
fn voice(lines: &[Line], source: Option<SourceTag>, hz: f64, t: f64) -> f32 {
    let mut v = 0.0f64;
    for (index, (offset, duration, _, line_source, _)) in lines.iter().enumerate() {
        if source.is_some_and(|s| s != *line_source) || t < *offset || t >= offset + duration {
            continue;
        }
        let x = (t - offset) / duration;
        let envelope = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * x).cos();
        let syllables = 0.6 + 0.4 * (2.0 * std::f64::consts::PI * 3.0 * (t - offset)).sin().abs();
        let level = 0.25 + 0.6 * (((index * 37) % 10) as f64 / 10.0);
        v += level * envelope * syllables * (2.0 * std::f64::consts::PI * hz * t).sin();
    }
    v as f32
}

fn wav(path: &Path, seconds: f64, rate: f64, at: Timestamp, sample: impl Fn(f64) -> f32) {
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("the recording's folder");
    StudioFixtures::write_wav(path, seconds, rate, 1, |i| sample(i as f64 / rate).clamp(-1.0, 1.0));
    set_created(path, at);
}

#[allow(non_upper_case_globals)]
fn main() {
    let Some(home) = std::env::args().nth(1) else {
        eprintln!("usage: detail_library <home>");
        std::process::exit(64);
    };
    let home = Path::new(&home);
    std::fs::create_dir_all(home).expect("the home folder");
    let home = home.canonicalize().expect("the home folder");
    let real = common::account_home();
    assert!(home != real && !real.starts_with(&home), "refusing the account's home ({})", home.display());
    let library = home.join("Recordings");
    if library.exists() {
        std::fs::remove_dir_all(&library).expect("the old synthetic library removed");
    }
    const Mic: SourceTag = SourceTag::Microphone;
    const Sys: SourceTag = SourceTag::System;

    // The split recording.
    let at = local(2026, 12, 22, 11, 0);
    let folder = library.join("Product review-recording-2026-12-22-11-00");
    let stem = "recording-2026-12-22-11-00";
    let lines: Vec<Line> = vec![
        (1.0, 4.0, Some("Speaker 1"), Mic, "Good morning everyone, thank you for joining the product review."),
        (6.0, 5.0, Some("Speaker 3"), Sys, "Morning. Can you hear us well on your side?"),
        (12.0, 3.0, Some("Speaker 1"), Mic, "Yes, loud and clear."),
        (16.0, 9.0, Some("Speaker 4"), Sys, "Before we start: the numbers of last week are in the shared folder, and I would like everyone to look at the third page, because the conversion rate there is not what we expected when we planned the quarter."),
        (26.0, 4.0, Some("Speaker 2"), Mic, "I have it open. The drop is in the second step of the signup."),
        (31.0, 6.0, None, Sys, "A line without a speaker, from the system side."),
        (38.0, 5.0, Some("Speaker 1"), Mic, "Then the roadmap is the first topic today, and the budget the second."),
        (44.0, 7.0, Some("Speaker 3"), Sys, "Agreed. For the roadmap we have three candidates: the new editor, the import tool and the mobile release."),
        (52.0, 4.0, None, Mic, "A line without a speaker, from the microphone."),
        (57.0, 6.0, Some("Speaker 2"), Mic, "The import tool is the one customers ask for most often."),
        (64.0, 8.0, Some("Speaker 4"), Sys, "But the editor is what the sales team needs for the two large accounts they are talking to this month."),
        (73.0, 5.0, Some("Speaker 1"), Mic, "Can we do the editor first and a small version of the import?"),
        (79.0, 6.0, Some("Speaker 3"), Sys, "That depends on the budget, which brings us to the second topic."),
        (86.0, 9.0, Some("Speaker 2"), Mic, "The budget review moved to Thursday, so today we can only agree on the order and leave the numbers for then."),
        (96.0, 5.0, Some("Speaker 4"), Sys, "Fine with me. Editor first."),
        (102.0, 4.0, Some("Speaker 1"), Mic, "Editor first, then the import tool."),
        (107.0, 7.0, Some("Speaker 3"), Sys, "And the mobile release stays where it is, in the next quarter, unless something changes."),
        (115.0, 5.0, Some("Speaker 2"), Mic, "I will write that down in the minutes."),
        (121.0, 8.0, Some("Speaker 4"), Sys, "One more thing about the signup: we should test the shorter form with a tenth of the visitors for two weeks."),
        (130.0, 4.0, Some("Speaker 1"), Mic, "Who owns that test?"),
        (135.0, 3.0, Some("Speaker 2"), Mic, "I can take it."),
        (139.0, 6.0, Some("Speaker 3"), Sys, "Thank you. Please share the plan by Friday."),
        (146.0, 7.0, Some("Speaker 1"), Mic, "Next: the release notes. They were late twice, and support found out from customers."),
        (154.0, 8.0, Some("Speaker 4"), Sys, "We will add the notes to the release checklist, so that a release cannot go out without them."),
        (163.0, 5.0, Some("Speaker 2"), Mic, "Good. That solves it for me."),
        (169.0, 6.0, Some("Speaker 3"), Sys, "Anything else before we close?"),
        (176.0, 4.0, Some("Speaker 1"), Mic, "Nothing from our side."),
        (181.0, 7.0, Some("Speaker 4"), Sys, "Then thank you all, and see you on Thursday for the budget."),
        (189.0, 3.0, Some("Speaker 1"), Mic, "Thank you, goodbye."),
        (193.0, 3.0, Some("Speaker 3"), Sys, "Bye."),
    ];
    let seconds = 200.0;
    {
        let lines = lines.clone();
        wav(&folder.join(format!("{stem}.system.wav")), seconds, RATE, at, move |t| voice(&lines, Some(Sys), 330.0, t));
    }
    {
        let lines = lines.clone();
        wav(&folder.join(format!("{stem}.mic.wav")), seconds, RATE, at, move |t| {
            voice(&lines, Some(Mic), 220.0, t) + 0.2 * voice(&lines, Some(Sys), 330.0, t - 0.08)
        });
    }
    transcript(&folder.join(format!("{stem}.transcript.jsonl")), at, "soniox", &lines);
    transcript(
        &folder.join(format!("{stem}.whisper.transcript.jsonl")),
        at,
        "whisper-1",
        &[
            (1.0, 4.0, None, Mic, "Good morning everyone, thank you for joining the product review."),
            (12.0, 3.0, None, Mic, "Yes, loud and clear."),
            (26.0, 4.0, None, Mic, "I have it open, the drop is in the second step of the sign-up."),
        ],
    );
    let mut metadata = StudioMetadata::default();
    metadata.meeting =
        Some(LinkedMeeting::new("evt-review", "Product review", at, nfdate::adding_time_interval(at, 1800.0)));
    metadata.speaker_names.insert("Speaker 1".to_string(), "Ada".to_string());
    metadata.save(&folder.join(format!("{stem}.studio.json"))).expect("studio.json");

    // A mixed recording.
    let at = local(2026, 12, 19, 15, 30);
    let folder = library.join("recording-2026-12-19-15-30");
    let stem = "recording-2026-12-19-15-30";
    let mixed: Vec<Line> = vec![
        (2.0, 6.0, Some("Speaker 1"), Mic, "This is the mixed recording: one file with both sides in it."),
        (10.0, 8.0, Some("Speaker 2"), Mic, "Καλημέρα, ξεκινάμε με τον προϋπολογισμό και μετά το χρονοδιάγραμμα."),
        (20.0, 12.0, Some("Speaker 1"), Mic, "The first point takes a long sentence to explain in full, so that this line wraps over several lines in the transcript pane and its row is taller than the others."),
        (35.0, 5.0, Some("Speaker 2"), Mic, "Understood."),
        (44.0, 9.0, Some("Speaker 1"), Mic, "The second point is short."),
        (58.0, 10.0, Some("Speaker 2"), Mic, "Η επόμενη συνάντηση είναι την Πέμπτη."),
        (72.0, 8.0, Some("Speaker 1"), Mic, "Then we are done for today."),
        (84.0, 6.0, Some("Speaker 2"), Mic, "Goodbye."),
    ];
    {
        let mixed = mixed.clone();
        wav(&folder.join(format!("{stem}.wav")), 95.0, RATE, at, move |t| voice(&mixed, None, 260.0, t));
    }
    transcript(&folder.join(format!("{stem}.transcript.jsonl")), at, "soniox", &mixed);

    // A session in two parts.
    let at = local(2026, 11, 30, 9, 0);
    let folder = library.join("recording-2026-11-30-09-00");
    let stem = "recording-2026-11-30-09-00";
    let first: Vec<Line> = vec![
        (1.0, 8.0, Some("Speaker 1"), Mic, "First part: the hiring plan."),
        (14.0, 10.0, Some("Speaker 2"), Mic, "Two engineers and a designer."),
        (30.0, 20.0, Some("Speaker 1"), Mic, "And the budget for them is approved."),
    ];
    let second: Vec<Line> = vec![
        (2.0, 9.0, Some("Speaker 1"), Mic, "Second part: the budget again."),
        (16.0, 14.0, Some("Speaker 2"), Mic, "It is the same as last time."),
    ];
    let later = nfdate::adding_time_interval(at, 1200.0);
    {
        let first = first.clone();
        wav(&folder.join(format!("{stem}.part01.wav")), 60.0, RATE, at, move |t| voice(&first, None, 200.0, t));
    }
    {
        let second = second.clone();
        wav(&folder.join(format!("{stem}.part02.wav")), 45.0, RATE, later, move |t| voice(&second, None, 200.0, t));
    }
    transcript(&folder.join(format!("{stem}.part01.transcript.jsonl")), at, "soniox", &first);
    transcript(&folder.join(format!("{stem}.part02.transcript.jsonl")), later, "soniox", &second);

    // No transcript.
    let at = local(2026, 11, 12, 16, 45);
    let folder = library.join("recording-2026-11-12-16-45");
    wav(&folder.join("recording-2026-11-12-16-45.wav"), 30.0, RATE, at, |t| {
        (0.5 * (t * 0.7).sin().abs() * (2.0 * std::f64::consts::PI * 180.0 * t).sin()) as f32
    });

    // Over an hour: time codes in the long form.
    let at = local(2026, 10, 14, 9, 0);
    let folder = library.join("Workshop-recording-2026-10-14-09-00");
    let stem = "recording-2026-10-14-09-00";
    let long: Vec<Line> = vec![
        (5.0, 20.0, Some("Speaker 1"), Mic, "Welcome to the workshop."),
        (600.0, 30.0, Some("Speaker 2"), Mic, "Ten minutes in: the first exercise."),
        (1800.0, 40.0, Some("Speaker 1"), Mic, "Half an hour in: the break."),
        (3000.0, 60.0, Some("Speaker 2"), Mic, "Fifty minutes in: the second exercise."),
        (3605.0, 30.0, Some("Speaker 1"), Mic, "Past the hour: the summary."),
    ];
    {
        let long = long.clone();
        wav(&folder.join(format!("{stem}.wav")), 3660.0, 8_000.0, at, move |t| {
            voice(&long, None, 150.0, t) + (0.05 * (t / 60.0).sin() * (2.0 * std::f64::consts::PI * 90.0 * t).sin()) as f32
        });
    }
    transcript(&folder.join(format!("{stem}.transcript.jsonl")), at, "soniox", &long);

    let settings = home.join(".tool-agents/untype-studio");
    std::fs::create_dir_all(&settings).expect("the settings folder");
    std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o700)).expect("the settings folder mode");
    let env = settings.join(".env");
    std::fs::write(&env, format!("UNTYPE_STUDIO_RECORDINGS_DIR={}\n", nf::path_string(&library))).expect(".env");
    std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o600)).expect(".env mode");
    println!("{}", library.display());
}
