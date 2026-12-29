//! Port of `Sources/untype-studio/StudioCommandLine.swift` — `enum
//! JoinCommand` (lines 311–397).
//!
//! `untype-studio join --name TEXT [--library DIR] [--dry-run]` joins the
//! recordings whose name contains TEXT into a new recording in a new
//! folder next to the first one; the originals are not changed.
//! `--dry-run` prints the plan only.

use ntakker_core::EnvFileStore;
use ntakker_core::config::shared_settings::{SharedSettings, keys};
use ntakker_core::foundation::{self as nf, AnyError, date as nfdate};
use untype_studio_kit::joining::recording_joiner::{JoinPart, JoinPlan, RecordingJoiner};
use untype_studio_kit::library::recording_library_scanner::RecordingLibraryScanner;

use crate::foundation_bridge::{self as fb, InternetDateTimeFormatter, JsonAny};
use crate::model::studio_environment::localized_description;
use crate::studio_command_line::StudioCommandLine;

pub struct JoinCommand;

impl JoinCommand {
    /// `static func run(_ args: [String]) async -> Int32`.
    pub fn run(args: &[String]) -> i32 {
        let mut name: Option<String> = None;
        let mut library = None;
        let mut dry_run = false;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--name" | "--library" => {
                    if i + 1 >= args.len() {
                        StudioCommandLine::fail(&format!("{} needs a value\n\n{}", args[i], StudioCommandLine::USAGE));
                        return 64;
                    }
                    if args[i] == "--name" {
                        name = Some(args[i + 1].clone());
                    } else {
                        library = Some(StudioCommandLine::folder_url(&args[i + 1]));
                    }
                    i += 1;
                }
                "--dry-run" => dry_run = true,
                other => {
                    StudioCommandLine::fail(&format!("unknown option {other}\n\n{}", StudioCommandLine::USAGE));
                    return 64;
                }
            }
            i += 1;
        }
        let Some(name) = name.filter(|n| !n.is_empty()) else {
            StudioCommandLine::fail(&format!("join needs --name\n\n{}", StudioCommandLine::USAGE));
            return 64;
        };
        if library.is_none() {
            if let Err(error) = EnvFileStore::load_into_process(SharedSettings::TOOL_NAME) {
                StudioCommandLine::fail(&format!(
                    "could not read {}: {}",
                    StudioCommandLine::settings_file_path(),
                    error.localized_description()
                ));
                return 78;
            }
            library = nf::process_environment().get(keys::RECORDINGS_DIR).map(|v| StudioCommandLine::folder_url(v));
        }
        let Some(root) = library else {
            StudioCommandLine::fail(&format!(
                "no library folder: set {} in {} or pass --library",
                keys::RECORDINGS_DIR,
                StudioCommandLine::settings_file_path()
            ));
            return 78;
        };
        let recordings: Vec<_> = RecordingLibraryScanner::scan(&root)
            .into_iter()
            .filter(|r| {
                fb::localized_case_insensitive_contains(&r.display_name(), &name)
                    || fb::localized_case_insensitive_contains(&r.stem, &name)
            })
            .collect();
        let run = || -> Result<Vec<u8>, AnyError> {
            let parts = recordings.iter().map(JoinPart::load).collect::<Result<Vec<JoinPart>, AnyError>>()?;
            let plan = RecordingJoiner::plan(&parts)?;
            let mut doc: Vec<(String, JsonAny)> = vec![("plan".into(), Self::describe(&plan))];
            if !dry_run {
                let r = RecordingJoiner::join(&plan, nfdate::now(), &mut |_| {})?;
                doc.push((
                    "joined".into(),
                    JsonAny::Object(vec![
                        ("folder".into(), JsonAny::string(nf::path_string(&r.folder))),
                        ("stem".into(), JsonAny::string(&r.stem)),
                        ("parts".into(), JsonAny::Int(r.parts)),
                        ("durationSeconds".into(), JsonAny::Double((r.duration * 10.0).round() / 10.0)),
                        ("lines".into(), JsonAny::Int(r.lines)),
                    ]),
                ));
            }
            JsonAny::Object(doc).pretty_sorted_data().map_err(Into::into)
        };
        match run() {
            Ok(data) => {
                // `print(String(decoding: data, as: UTF8.self))`
                println!("{}", String::from_utf8_lossy(&data));
                0
            }
            Err(error) => {
                StudioCommandLine::fail(&localized_description(&error));
                1
            }
        }
    }

    /// `static func describe(_ plan: JoinPlan) -> [String: Any]`.
    pub fn describe(plan: &JoinPlan) -> JsonAny {
        // `ISO8601DateFormatter()` with `timeZone = .current`: its default
        // options are `.withInternetDateTime`.
        let iso = InternetDateTimeFormatter::new();
        fn s(x: f64) -> f64 {
            (x * 10.0).round() / 10.0
        }
        JsonAny::Object(vec![
            ("stem".into(), JsonAny::string(&plan.stem)),
            ("start".into(), JsonAny::String(iso.string(plan.audio_start()))),
            ("durationSeconds".into(), JsonAny::Double(s(plan.duration()))),
            ("tracks".into(), JsonAny::Array(plan.roles.iter().map(|r| JsonAny::string(r.file_token())).collect())),
            (
                "transcripts".into(),
                JsonAny::Array(
                    plan.transcript_labels()
                        .iter()
                        .map(|l| JsonAny::string(if l.is_empty() { "main" } else { l.as_str() }))
                        .collect(),
                ),
            ),
            (
                "parts".into(),
                JsonAny::Array(
                    plan.items
                        .iter()
                        .map(|item| {
                            let mut d: Vec<(String, JsonAny)> = vec![
                                ("recording".into(), JsonAny::string(item.part.recording.display_name())),
                                ("folder".into(), JsonAny::string(nf::path_string(&item.part.recording.folder))),
                                ("start".into(), JsonAny::String(iso.string(item.part.audio_start))),
                                ("durationSeconds".into(), JsonAny::Double(s(item.part.duration))),
                                ("offsetSeconds".into(), JsonAny::Double(s(item.offset))),
                                (
                                    "lines".into(),
                                    JsonAny::Int(item.part.entries_by_transcript.values().map(|v| v.len() as i64).sum()),
                                ),
                            ];
                            if let Some(p) = item.pause_before {
                                d.push(("pauseBeforeSeconds".into(), JsonAny::Double(s(p))));
                            }
                            JsonAny::Object(d)
                        })
                        .collect(),
                ),
            ),
        ])
    }
}
