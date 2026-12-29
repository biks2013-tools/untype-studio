//! What the shell and the sidebar write, against Swift: `MarkdownText`'s
//! blocks and inline runs, the sidebar's month titles and row dates, the
//! Trash question's size and the hits' timecodes.
//!
//! Expected results: `tests/fixtures/app-shell.json`, written by
//! `swiftref app-shell tests/fixtures/app-shell.cases.json …`
//! (test_scripts/swift-reference). With `SWIFTREF_BIN` set, the cases are
//! also run through the harness live. The dates depend on the locale and
//! time zone; the committed ones are compared when both are the fixture's.

use std::path::{Path, PathBuf};
use std::process::Command;

use ntakker_core::foundation::date as nfdate;
use serde_json::{Value, json};
use untype_studio::foundation_bridge as fb;
use untype_studio::views::library_sidebar::{LibrarySidebar, RecordingRow};
use untype_studio::views::markdown_text::{self, Block};
use untype_studio_kit::library::recording::{Recording, RecordingKind};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).expect("JSON")
}

fn inline(text: &str) -> Value {
    Value::Array(
        markdown_text::inline(text)
            .into_iter()
            .fold(Vec::<(String, u64, Option<String>)>::new(), |mut out, run| {
                // As the harness writes them: neighbours with the same
                // intent and link are one run.
                match out.last_mut() {
                    Some(last) if last.1 == run.intent && last.2 == run.link => last.0.push_str(&run.text),
                    _ => out.push((run.text, run.intent, run.link)),
                }
                out
            })
            .into_iter()
            .map(|(text, intent, link)| json!({ "text": text, "intent": intent, "link": link }))
            .collect(),
    )
}

fn recording(created_at: jiff::Timestamp) -> Recording {
    Recording {
        folder: PathBuf::from("/nowhere/rec"),
        stem: "rec".to_string(),
        tracks: Vec::new(),
        transcripts: Vec::new(),
        attachments: Vec::new(),
        created_at,
        byte_size: 0,
        shares_folder: false,
        kind: RecordingKind::Meeting,
    }
}

/// The Rust side of `swiftref app-shell`.
fn rust_results(cases: &Value) -> Value {
    let markdown: Vec<Value> = cases["markdown"]
        .as_array()
        .expect("markdown")
        .iter()
        .map(|text| {
            let text = text.as_str().expect("a string");
            let blocks: Vec<Value> = markdown_text::blocks(text)
                .into_iter()
                .map(|block| match block {
                    Block::Heading(level, t) => json!({ "kind": "heading", "level": level, "text": t, "inline": inline(&t) }),
                    Block::Bullet { indent, text, checked } => {
                        json!({ "kind": "bullet", "indent": indent, "text": text, "checked": checked, "inline": inline(&text) })
                    }
                    Block::Rule => json!({ "kind": "rule" }),
                    Block::Paragraph(t) => json!({ "kind": "paragraph", "text": t, "inline": inline(&t) }),
                })
                .collect();
            json!({ "in": text, "blocks": blocks })
        })
        .collect();
    let dates: Vec<Value> = cases["dates"]
        .as_array()
        .expect("dates")
        .iter()
        .map(|t| {
            let seconds = t.as_f64().expect("a number");
            let rec = recording(nfdate::from_time_interval_since_reference_date(seconds));
            let months = LibrarySidebar::months(std::slice::from_ref(&rec));
            json!({ "t": t, "month": months[0].0, "row": RecordingRow::date_text(&rec) })
        })
        .collect();
    let bytes: Vec<Value> = cases["bytes"]
        .as_array()
        .expect("bytes")
        .iter()
        .map(|n| json!({ "bytes": n, "out": fb::byte_count_file(n.as_i64().expect("an integer")) }))
        .collect();
    let timecodes: Vec<Value> = cases["timecodes"]
        .as_array()
        .expect("timecodes")
        .iter()
        .map(|t| {
            let seconds = t.as_f64().expect("a number");
            json!({ "t": t, "out": untype_studio_kit::ask::studio_ask::StudioAsk::timecode(seconds, seconds >= 3600.0) })
        })
        .collect();
    json!({ "markdown": markdown, "dates": dates, "bytes": bytes, "timecodes": timecodes })
}

fn cases_input(result: &Value) -> String {
    result.get("t").or_else(|| result.get("bytes")).map(|v| v.to_string()).unwrap_or_default()
}

fn compare(what: &str, rust: &Value, swift: &Value, with_dates: bool) {
    let mut sections = vec!["markdown", "timecodes"];
    if with_dates {
        // Sizes are written with the locale's decimal separator.
        sections.extend(["dates", "bytes"]);
    }
    for section in sections {
        let rust = rust[section].as_array().expect("a list");
        let swift = swift[section].as_array().unwrap_or_else(|| panic!("{what}: no {section}"));
        assert_eq!(rust.len(), swift.len(), "{what}: {section}");
        for (i, (r, s)) in rust.iter().zip(swift).enumerate() {
            if section == "markdown" {
                assert_eq!(r, s, "{what}: {section} #{i}");
            } else {
                // The inputs are in the same order; JSON writes -3.0 and -3 differently.
                for key in ["out", "month", "row"] {
                    assert_eq!(r.get(key), s.get(key), "{what}: {section} #{i} {key} (input {})", cases_input(r));
                }
            }
        }
    }
}

/// The process's locale and time zone, as the harness records them.
fn locale_and_zone() -> (String, String) {
    let locale = Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLocale"]).output().expect("defaults");
    let link = std::fs::read_link("/etc/localtime").expect("/etc/localtime");
    let zone = link.to_string_lossy().split("zoneinfo/").nth(1).expect("a zoneinfo link").to_string();
    (String::from_utf8_lossy(&locale.stdout).trim().to_string(), zone)
}

#[test]
fn markdown_months_rows_sizes_and_timecodes_are_swifts() {
    let cases_path = fixtures().join("app-shell.cases.json");
    let cases = read(&cases_path);
    let rust = rust_results(&cases);

    let committed = read(&fixtures().join("app-shell.json"));
    let (locale, zone) = locale_and_zone();
    let same_place = committed["locale"] == json!(locale) && committed["zone"] == json!(zone);
    if !same_place {
        eprintln!(
            "swift_reference: the fixture is of {} / {}, this machine is {locale} / {zone}: dates and sizes compared live only",
            committed["locale"], committed["zone"]
        );
    }
    compare("committed", &rust, &committed, same_place);

    match std::env::var("SWIFTREF_BIN") {
        Ok(bin) => {
            let out = tempfile::tempdir().expect("a temporary folder");
            let out_file = out.path().join("out.json");
            let status = Command::new(&bin).arg("app-shell").arg(&cases_path).arg(&out_file).status().expect("swiftref runs");
            assert!(status.success(), "swiftref app-shell failed");
            compare("live", &rust, &read(&out_file), true);
        }
        Err(_) => {
            assert!(same_place, "no SWIFTREF_BIN and the fixture is of another locale or zone: dates not compared");
            eprintln!("swift_reference: SWIFTREF_BIN is not set; compared with the committed fixture only");
        }
    }
}

/// The Rust side of `swiftref inspector-format`.
fn inspector_results(cases: &Value) -> Value {
    use std::collections::HashMap;
    use untype_studio::views::inspector_pane::{self as inspector, InfoPanel, MeetingSection, RetranscribePanel, dates};
    use untype_studio::views::join_view::JoinView;
    use untype_studio_kit::cutting::recording_cut_exporter::CutExportResult;
    use untype_studio_kit::library::recording::AudioTrackRole;

    let dates: Vec<Value> = cases["dates"]
        .as_array()
        .expect("dates")
        .iter()
        .map(|t| {
            let seconds = t.as_f64().expect("a number");
            let start = nfdate::from_time_interval_since_reference_date(seconds);
            let end = nfdate::from_time_interval_since_reference_date(seconds + 1800.0);
            json!({
                "t": t,
                "timeRange": MeetingSection::time_range(start, end),
                "audioStarted": dates::day_month_year_hour_minute_second(start),
                "joinStart": dates::abbreviated_date_shortened_time(start),
                "partStart": dates::standard_time(start),
            })
        })
        .collect();
    let numbers: Vec<Value> = cases["numbers"]
        .as_array()
        .expect("numbers")
        .iter()
        .map(|x| {
            let v = x.as_f64().expect("a number");
            let progress = RetranscribePanel::progress_text(v, 0);
            json!({
                "x": x,
                "seconds": inspector::seconds_text(v),
                "offset": InfoPanel::offset_text(v),
                "percent": MeetingSection::percent(v),
                "progress": progress.split(" · ").next().expect("a first part"),
                "pause": JoinView::pause_text(v).0,
            })
        })
        .collect();
    let role = |o: &Value, key: &str| match o[key].as_str() {
        Some("microphone") => Some(AudioTrackRole::Microphone),
        Some("system") => Some(AudioTrackRole::System),
        Some(other) => panic!("role {other}"),
        None => None,
    };
    let exports: Vec<Value> = cases["exports"]
        .as_array()
        .expect("exports")
        .iter()
        .map(|o| {
            let mut silenced = HashMap::new();
            if let Some(s) = o["silencedMicrophone"].as_f64() {
                silenced.insert(AudioTrackRole::Microphone, s);
            }
            if let Some(s) = o["silencedSystem"].as_f64() {
                silenced.insert(AudioTrackRole::System, s);
            }
            let result = CutExportResult {
                folder: PathBuf::from("/x/copy"),
                recording_stem: "copy".to_string(),
                removed_seconds: o["removedSeconds"].as_f64().unwrap_or(0.0),
                dropped_lines: o["droppedLines"].as_i64().unwrap_or(0),
                echo_delay: o["echoDelay"].as_f64(),
                silenced_seconds: silenced,
                only_role: role(o, "onlyRole"),
                is_extract: o["isExtract"].as_bool().unwrap_or(false),
            };
            json!({ "in": o, "out": inspector::export_summary(&result) })
        })
        .collect();
    json!({ "dates": dates, "numbers": numbers, "exports": exports })
}

fn compare_inspector(what: &str, rust: &Value, swift: &Value, with_dates: bool) {
    let mut sections = vec!["numbers", "exports"];
    if with_dates {
        sections.push("dates");
    }
    for section in sections {
        let rust = rust[section].as_array().expect("a list");
        let swift = swift[section].as_array().unwrap_or_else(|| panic!("{what}: no {section}"));
        assert_eq!(rust.len(), swift.len(), "{what}: {section} count");
        for (index, (r, s)) in rust.iter().zip(swift).enumerate() {
            assert_eq!(r, s, "{what}: {section}[{index}]");
        }
    }
}

#[test]
fn inspector_and_join_dates_numbers_and_summaries_are_swifts() {
    let cases_path = fixtures().join("inspector-format.cases.json");
    let cases = read(&cases_path);
    let rust = inspector_results(&cases);

    let committed = read(&fixtures().join("inspector-format.json"));
    let (locale, zone) = locale_and_zone();
    let same_place = committed["locale"] == json!(locale) && committed["zone"] == json!(zone);
    if !same_place {
        eprintln!(
            "swift_reference: the fixture is of {} / {}, this machine is {locale} / {zone}: dates compared live only",
            committed["locale"], committed["zone"]
        );
    }
    compare_inspector("committed", &rust, &committed, same_place);

    match std::env::var("SWIFTREF_BIN") {
        Ok(bin) => {
            let out = tempfile::tempdir().expect("a temporary folder");
            let out_file = out.path().join("out.json");
            let status =
                Command::new(&bin).arg("inspector-format").arg(&cases_path).arg(&out_file).status().expect("swiftref runs");
            assert!(status.success(), "swiftref inspector-format failed");
            compare_inspector("live", &rust, &read(&out_file), true);
        }
        Err(_) => {
            assert!(same_place, "no SWIFTREF_BIN and the fixture is of another locale or zone: dates not compared");
            eprintln!("swift_reference: SWIFTREF_BIN is not set; compared with the committed fixture only");
        }
    }
}
