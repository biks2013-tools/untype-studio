//! Port of `Sources/untype-studio/StudioCommandLine.swift` — `enum
//! CleanEchoCommand` (lines 399–497).
//!
//! `untype-studio clean-echo --name TEXT [--library DIR]
//! [--suppression off|low|high] [--all] [--dry-run]` writes a copy of each
//! matching recording that has separate microphone and system tracks, with
//! the system audio removed from the microphone track; the originals are
//! not changed.

use std::io::Write;

use ntakker_core::CancelFlag;
use ntakker_core::config::shared_settings::{SharedSettings, keys};
use ntakker_core::foundation::{self as nf, date as nfdate};
use untype_studio_kit::audio::echo_processor::{EchoFilterSettings, Suppression};
use untype_studio_kit::cutting::recording_cut_exporter::RecordingCutExporter;
use untype_studio_kit::library::recording_library_scanner::RecordingLibraryScanner;

use crate::foundation_bridge::{self as fb, JsonAny};
use crate::model::studio_environment::localized_description;
use crate::studio_command_line::StudioCommandLine;

pub struct CleanEchoCommand;

impl CleanEchoCommand {
    /// `static func run(_ args: [String]) async -> Int32`.
    pub fn run(args: &[String]) -> i32 {
        let mut name: Option<String> = None;
        let mut library = None;
        let mut suppression: Option<Suppression> = None;
        let mut all = false;
        let mut dry_run = false;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--name" | "--library" | "--suppression" => {
                    if i + 1 >= args.len() {
                        StudioCommandLine::fail(&format!("{} needs a value\n\n{}", args[i], StudioCommandLine::USAGE));
                        return 64;
                    }
                    let value = &args[i + 1];
                    match args[i].as_str() {
                        "--name" => name = Some(value.clone()),
                        "--library" => library = Some(StudioCommandLine::folder_url(value)),
                        _ => {
                            let Some(s) = Suppression::from_raw_value(value) else {
                                StudioCommandLine::fail(&format!("--suppression is off, low or high, not {value}"));
                                return 64;
                            };
                            suppression = Some(s);
                        }
                    }
                    i += 1;
                }
                "--all" => all = true,
                "--dry-run" => dry_run = true,
                other => {
                    StudioCommandLine::fail(&format!("unknown option {other}\n\n{}", StudioCommandLine::USAGE));
                    return 64;
                }
            }
            i += 1;
        }
        let Some(name) = name.filter(|n| !n.is_empty()) else {
            StudioCommandLine::fail(&format!("clean-echo needs --name\n\n{}", StudioCommandLine::USAGE));
            return 64;
        };
        let values = match SharedSettings::read_all() {
            Ok(values) => values,
            Err(error) => {
                StudioCommandLine::fail(&format!(
                    "could not read {}: {}",
                    StudioCommandLine::settings_file_path(),
                    error.localized_description()
                ));
                return 78;
            }
        };
        let Some(root) = library.or_else(|| values.get(keys::RECORDINGS_DIR).map(|v| StudioCommandLine::folder_url(v)))
        else {
            StudioCommandLine::fail(&format!(
                "no library folder: set {} in {} or pass --library",
                keys::RECORDINGS_DIR,
                StudioCommandLine::settings_file_path()
            ));
            return 78;
        };
        let mut settings = EchoFilterSettings::from(&values);
        if let Some(suppression) = suppression {
            settings.suppression = suppression;
        }

        let matches: Vec<_> = RecordingLibraryScanner::scan(&root)
            .into_iter()
            .filter(|r| {
                fb::localized_case_insensitive_contains(&r.display_name(), &name)
                    || fb::localized_case_insensitive_contains(&r.stem, &name)
            })
            .collect();
        let split: Vec<_> = matches.iter().filter(|r| r.has_echo_reference()).collect();
        if split.is_empty() {
            StudioCommandLine::fail(&if matches.is_empty() {
                format!("no recording's name contains {name}")
            } else {
                format!(
                    "none of the {} recordings matching {name} has separate microphone and system tracks",
                    matches.len()
                )
            });
            return 1;
        }
        if !(split.len() == 1 || all) {
            let list: Vec<String> =
                split.iter().map(|r| format!("  {} ({})", nf::path_string(&r.folder), r.stem)).collect();
            StudioCommandLine::fail(&format!(
                "{} recordings match {name}; narrow the name or pass --all:\n{}",
                split.len(),
                list.join("\n")
            ));
            return 64;
        }

        let mut rows: Vec<JsonAny> = Vec::new();
        let mut failed = false;
        for rec in &split {
            let mut row: Vec<(String, JsonAny)> = vec![
                ("recording".into(), JsonAny::string(rec.display_name())),
                ("folder".into(), JsonAny::string(nf::path_string(&rec.folder))),
                ("stem".into(), JsonAny::string(&rec.stem)),
            ];
            if !dry_run {
                // `FileHandle.standardError.write(…)`
                let _ = std::io::stderr()
                    .write_all(format!("removing echo from {}…\n", rec.display_name()).as_bytes());
                match RecordingCutExporter::clean_copy(rec, settings, nfdate::now(), &CancelFlag::new(), &mut |_| {}) {
                    Ok(r) => {
                        row.push(("copy".into(), JsonAny::string(nf::path_string(&r.folder))));
                        if let Some(d) = r.echo_delay {
                            row.push(("echoDelayMs".into(), JsonAny::Int((d * 1000.0).round() as i64)));
                        }
                    }
                    Err(error) => {
                        row.push(("error".into(), JsonAny::string(localized_description(&error))));
                        failed = true;
                    }
                }
            }
            rows.push(JsonAny::Object(row));
        }
        let doc = JsonAny::Object(vec![
            ("library".into(), JsonAny::string(nf::path_string(&root))),
            ("dryRun".into(), JsonAny::Bool(dry_run)),
            (
                "settings".into(),
                JsonAny::Object(vec![
                    ("strength".into(), JsonAny::Double(settings.strength)),
                    ("suppression".into(), JsonAny::string(settings.suppression.raw_value())),
                    ("adaptation".into(), JsonAny::string(settings.adaptation.raw_value())),
                ]),
            ),
            (
                "skippedNotSplit".into(),
                JsonAny::Array(
                    matches.iter().filter(|r| !r.has_echo_reference()).map(|r| JsonAny::string(r.display_name())).collect(),
                ),
            ),
            ("recordings".into(), JsonAny::Array(rows)),
        ]);
        if let Ok(data) = doc.pretty_sorted_data() {
            println!("{}", String::from_utf8_lossy(&data));
        }
        if failed { 1 } else { 0 }
    }
}
