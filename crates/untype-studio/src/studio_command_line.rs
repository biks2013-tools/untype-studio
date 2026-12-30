//! Port of `Sources/untype-studio/StudioCommandLine.swift` — 2026-10-18.
//!
//! The studio's entry point. With no arguments it opens the app; with a
//! command it runs that command in the terminal and exits:
//!
//!   untype-studio <folder>            (also: untype-studio open <folder>)
//!   untype-studio match-meetings [--from YYYY-MM-DD] [--to YYYY-MM-DD]
//!                                 [--name <text>] [--library <folder>]
//!   untype-studio join --name <text> [--library <folder>] [--dry-run]
//!   untype-studio clean-echo --name <text> [--library <folder>] [--all]
//!                             [--suppression off|low|high] [--dry-run]
//!
//! `<folder>` (2026-11-22) opens the app on the recording in that folder
//! alone, without the library: the folder is scanned directly, its
//! recording opens at once, and the sidebar lists only it and the copies
//! written next to it (`LibraryStore.focusFolders`). The folder does not
//! have to be inside the recordings folder of the settings, which is not
//! read or changed. Meant for cleaning up the audio, writing the minutes
//! or linking the meeting of one recording.
//!
//! `match-meetings` runs the calendar command (UNTYPE_STUDIO_CALENDAR_COMMAND in
//! ~/.tool-agents/untype-studio/.env) and prints, as JSON, the meeting each
//! recording of the library most likely is. Options narrow the recordings:
//! by start day (both included), by a case-insensitive part of the name,
//! and the library folder (default: UNTYPE_STUDIO_RECORDINGS_DIR).
//!
//! `join` and `clean-echo` (`JoinCommand`, `CleanEchoCommand` of the Swift
//! file) are in `join_command.rs` and `clean_echo_command.rs`.
//!
//! The other commands, which the Swift app does not have, are in `cli`.
//!
//! Exit codes: 0 success, 64 usage, 78 missing configuration, 1 failure.

use std::io::Write;
use std::path::{Path, PathBuf};

use apple_av::files;
use jiff::Timestamp;
use ntakker_core::config::shared_settings::{SharedSettings, keys};
use ntakker_core::foundation as nf;
use ntakker_core::EnvFileStore;
use untype_studio_kit::calendar::calendar_command::CalendarCommand;
use untype_studio_kit::calendar::meeting_lookup::{MeetingLookup, RecordingMeeting};
use untype_studio_kit::calendar::meeting_matcher::{MeetingMatch, MeetingMatcher, RecordingTiming};
use untype_studio_kit::foundation_ext::Calendar;
use untype_studio_kit::library::recording_library_scanner::RecordingLibraryScanner;

use crate::clean_echo_command::CleanEchoCommand;
use crate::cli;
use crate::foundation_bridge::{self as fb, InternetDateTimeFormatter, JsonAny};
use crate::join_command::JoinCommand;
use crate::model::library_store::LibraryStore;
use crate::untype_studio_app::UntypeStudioApp;

/// A command run in the terminal: its arguments (after the command's
/// name) in, the exit code out. (Swift: `XCommand.run(_:) async -> Int32`,
/// run to its end by `runBlocking`.)
pub type CommandRun = fn(&[String]) -> i32;

/// The commands of `StudioMain.main`'s `switch first`.
pub const COMMANDS: &[(&str, CommandRun)] = &[
    ("match-meetings", MatchMeetingsCommand::run),
    ("join", JoinCommand::run),
    ("clean-echo", CleanEchoCommand::run),
];

/// What `StudioMain.main` decided to do with the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// `UntypeStudioApp.main()`; `folder` is `LibraryStore.launchFolder`.
    App { folder: Option<PathBuf> },
    /// `exit(code)`.
    Exit(i32),
}

pub struct StudioMain;

impl StudioMain {
    /// `static func main()`.
    pub fn main() {
        Self::leave_the_symbolic_link();
        // A Swift process that never bootstraps swift-log writes its
        // loggers' lines (level info and up) to standard error: the app and
        // the commands alike (`clean-echo` shows the echo canceller's line).
        ntakker_core::LoggerFactory::install_standard_error_handler();
        // Before anything reads the settings, or makes an empty file of them.
        match SharedSettings::adopt_recorders_file() {
            Ok(true) => log::info!(
                target: "untype-studio.settings",
                "settings copied from ~/.tool-agents/ntakker/.env to ~/.tool-agents/untype-studio/.env"
            ),
            Ok(false) => {}
            Err(error) => StudioCommandLine::fail(&format!(
                "could not copy the settings of earlier versions to {}: {}",
                StudioCommandLine::settings_file_path(),
                error.localized_description()
            )),
        }
        // `CommandLine.arguments`: bytes that are not UTF-8 are repaired.
        let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
        match Self::run(&args) {
            Launch::App { folder } => {
                if let Some(folder) = folder {
                    LibraryStore::set_launch_folder(Some(folder));
                    // AppKit would take the path for a document to open, and the
                    // app would then start without its window.
                    fb::register_unknown_arguments_are_not_documents();
                }
                UntypeStudioApp::main();
            }
            Launch::Exit(code) => {
                let _ = std::io::stdout().flush();
                std::process::exit(code);
            }
        }
    }

    /// Started through a symbolic link (one in a folder of the PATH), the
    /// process would not be the app for macOS: other preferences, no
    /// version. It starts again as the file the link leads to.
    fn leave_the_symbolic_link() {
        use std::os::unix::process::CommandExt;
        let Ok(this) = std::env::current_exe() else { return };
        let Ok(real) = this.canonicalize() else { return };
        let is_link = std::fs::symlink_metadata(&this).is_ok_and(|m| m.file_type().is_symlink());
        if is_link {
            let error = std::process::Command::new(&real).args(std::env::args_os().skip(1)).exec();
            StudioCommandLine::fail(&format!("could not start {}: {error}", real.display()));
            std::process::exit(1);
        }
    }

    /// The body of `main`, without the two things that end it (starting
    /// the app, `exit`).
    pub fn run(args: &[String]) -> Launch {
        // Not in Swift, which opens the app on these.
        match args.first().map(String::as_str) {
            Some("--help" | "-h") => return Self::run(&["help".to_string()]),
            Some("--version") => return Self::run(&["version".to_string()]),
            _ => {}
        }
        // Finder and `open` may pass -psn_… / -NSDocumentRevisionsDebugMode;
        // only a bare first word is a command.
        let Some(first) = args.first().filter(|first| !first.starts_with('-')) else {
            return Launch::App { folder: None };
        };
        // A folder (or `open <folder>`): the app, on that recording.
        if first == "open" || !Self::is_command(first) && Self::is_directory(first) {
            let is_open = first == "open";
            let path = if is_open { args.get(1) } else { Some(first) };
            let Some(path) = path.filter(|_| args.len() == if is_open { 2 } else { 1 }) else {
                StudioCommandLine::fail(&format!("open takes one folder\n\n{}", StudioCommandLine::USAGE));
                return Launch::Exit(64);
            };
            if !Self::is_directory(path) {
                StudioCommandLine::fail(&format!("{path} is not a folder"));
                return Launch::Exit(64);
            }
            // `URL(fileURLWithPath: path, isDirectory: true).standardizedFileURL`
            let folder = files::standardized_file_url(nf::file_url_with_path(path));
            // `folder.pathComponents.count > 1`: anything but the root.
            if nf::path_string(&folder) == "/" {
                StudioCommandLine::fail(&format!("{path} can't be opened as a recording's folder"));
                return Launch::Exit(64);
            }
            if RecordingLibraryScanner::scan(&folder).is_empty() {
                StudioCommandLine::fail(&format!("no recording found in {}", nf::path_string(&folder)));
                return Launch::Exit(1);
            }
            return Launch::App { folder: Some(folder) };
        }
        let rest = &args[1..];
        let code = if let Some((_, run)) = COMMANDS.iter().find(|(name, _)| *name == first.as_str()) {
            run(rest)
        } else if let Some(code) = cli::run(args) {
            code
        } else if first == "help" {
            println!("{}", cli::full_help());
            0
        } else if first.contains('/') || first.starts_with('~') || first.starts_with('.') {
            StudioCommandLine::fail(&format!("{first} is not a folder"));
            64
        } else {
            StudioCommandLine::fail(&format!("unknown command {first}\n\n{}", StudioCommandLine::USAGE));
            64
        };
        Launch::Exit(code)
    }

    /// `commands.contains(first)`.
    fn is_command(first: &str) -> bool {
        COMMANDS.iter().any(|(name, _)| *name == first) || cli::is_command(first) || first == "help"
    }

    /// `FileManager.default.fileExists(atPath:isDirectory:)` with a true
    /// `isDirectory` (a link to a folder counts).
    fn is_directory(path: &str) -> bool {
        !path.is_empty() && std::fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false)
    }
}

pub struct StudioCommandLine;

impl StudioCommandLine {
    /// `static let usage`.
    pub const USAGE: &'static str = "\
usage: untype-studio [folder | command]

  (no command)        open the app on the library
  FOLDER              open the app on the recording in FOLDER alone (also: open FOLDER)
  match-meetings      print, as JSON, the meeting each recording most likely is
      --from DAY        only recordings that started on or after DAY (YYYY-MM-DD)
      --to DAY          only recordings that started on or before DAY
      --name TEXT       only recordings whose name contains TEXT (any case)
      --library DIR     the library folder (default: UNTYPE_STUDIO_RECORDINGS_DIR)
  join                join recordings into one, in the order they were recorded
      --name TEXT       the recordings whose name contains TEXT (any case); at least two
      --library DIR     the library folder (default: UNTYPE_STUDIO_RECORDINGS_DIR)
      --dry-run         print the plan, write nothing
  clean-echo          write a copy with the system audio removed from the microphone track
      --name TEXT       the recording whose name contains TEXT (any case)
      --all             clean every match (without it, several matches are refused)
      --suppression L   off, low or high (default: the echo filter setting; high when unset)
      --library DIR     the library folder (default: UNTYPE_STUDIO_RECORDINGS_DIR)
      --dry-run         print what would be cleaned, write nothing

The calendar comes from UNTYPE_STUDIO_CALENDAR_COMMAND in ~/.tool-agents/untype-studio/.env:
a command line printing calendar JSON, with {from} and {to} replaced by days, e.g.
  /full/path/fixer calendar export --from {from} --to {to} --no-description
Words of recording names that say nothing about the meeting (besides recording,
meeting, call, …) go in UNTYPE_STUDIO_CALENDAR_IGNORED_WORDS, comma-separated.

For scripts and agents (COMMAND --help explains one, --help all of them):
  settings list       every setting, what it may hold, and its value
  settings get        one setting
  settings set        store a setting
  settings unset      remove a setting
  settings apply      store several settings, given as JSON
  settings check      which functions have the settings they need
  models list         the models that transcribe on this Mac
  models download     download one
  models remove       delete one
  update check        whether there is a newer version
  version             the version of this copy
  list                the recordings of the library
  info                all that is known about a recording
  transcript          its lines
  search              search every transcript
  speakers            its speakers; give them names
  line                correct a line
  timing              the placing of lines and echo in time
  meeting find        the calendar meetings it may be
  meeting link        save one of them with it
  meeting unlink      forget it
  rename              rename a recording
  trash               move it to the Trash
  cut                 remove or silence ranges, in a copy or in place
  join-recordings     join the recordings named into a new one
  extract             a new recording from a range or a track
  split-channels      a new recording from each track
  remove-track        move one track to the Trash
  ask                 ask a question about a recording
  minutes write       write its minutes
  minutes show        print them
  minutes delete      move them to the Trash
  retranscribe        transcribe it again";

    /// `static func fail(_ message: String)`.
    pub fn fail(message: &str) {
        let _ = std::io::stderr().write_all(format!("untype-studio: {message}\n").as_bytes());
    }

    /// `SharedSettings.fileURL.path`.
    pub(crate) fn settings_file_path() -> String {
        nf::path_string(&SharedSettings::file_url())
    }

    /// `URL(fileURLWithPath: (value as NSString).expandingTildeInPath, isDirectory: true)`.
    pub(crate) fn folder_url(value: &str) -> PathBuf {
        nf::file_url_with_path(&fb::expanding_tilde_in_path(value))
    }
}

pub struct MatchMeetingsCommand;

/// `MatchMeetingsCommand.Options`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MatchMeetingsOptions {
    pub from: Option<Timestamp>,
    pub to: Option<Timestamp>,
    pub name: Option<String>,
    pub library: Option<PathBuf>,
}

/// `MatchMeetingsCommand.UsageError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError {
    pub message: String,
}

impl UsageError {
    pub fn new(message: impl Into<String>) -> Self {
        UsageError { message: message.into() }
    }
}

impl std::fmt::Display for UsageError {
    /// `errorDescription`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for UsageError {}

impl MatchMeetingsCommand {
    /// `static func run(_ args: [String]) async -> Int32`.
    pub fn run(args: &[String]) -> i32 {
        let options = match Self::parse(args) {
            Ok(options) => options,
            Err(error) => {
                StudioCommandLine::fail(&format!("{error}\n\n{}", StudioCommandLine::USAGE));
                return 64;
            }
        };
        if let Err(error) = EnvFileStore::load_into_process(SharedSettings::TOOL_NAME) {
            StudioCommandLine::fail(&format!(
                "could not read {}: {}",
                StudioCommandLine::settings_file_path(),
                error.localized_description()
            ));
            return 78;
        }
        let env = nf::process_environment();
        let command = match CalendarCommand::configured(&env) {
            Ok(command) => command,
            Err(error) => {
                StudioCommandLine::fail(&error.to_string());
                return 78;
            }
        };
        let Some(root) =
            options.library.clone().or_else(|| env.get(keys::RECORDINGS_DIR).map(|v| StudioCommandLine::folder_url(v)))
        else {
            StudioCommandLine::fail(&format!(
                "no library folder: set {} in {} or pass --library",
                keys::RECORDINGS_DIR,
                StudioCommandLine::settings_file_path()
            ));
            return 78;
        };

        let calendar = Calendar::current();
        let recordings: Vec<_> = RecordingLibraryScanner::scan(&root)
            .into_iter()
            .filter(|r| {
                let day = calendar.start_of_day(RecordingTiming::start(r));
                if let Some(from) = options.from
                    && day < from
                {
                    return false;
                }
                if let Some(to) = options.to
                    && day > to
                {
                    return false;
                }
                if let Some(name) = &options.name
                    && !fb::localized_case_insensitive_contains(&r.display_name(), name)
                    && !fb::localized_case_insensitive_contains(&r.stem, name)
                {
                    return false;
                }
                true
            })
            .collect();
        let ignoring = MeetingMatcher::ignored_words(env.get(keys::CALENDAR_IGNORED_WORDS).map(String::as_str));
        let matched = match MeetingLookup::r#match(&recordings, &command, &ignoring, &calendar) {
            Ok(matched) => matched,
            Err(error) => {
                StudioCommandLine::fail(&error.to_string());
                return 1;
            }
        };
        match Self::report(&matched, &root) {
            Ok(data) => {
                // `print(String(decoding: data, as: UTF8.self))`
                println!("{}", String::from_utf8_lossy(&data));
                0
            }
            Err(error) => {
                StudioCommandLine::fail(&error);
                1
            }
        }
    }

    /// `static func parse(_ args: [String]) throws -> Options`.
    pub fn parse(args: &[String]) -> Result<MatchMeetingsOptions, UsageError> {
        let mut o = MatchMeetingsOptions::default();
        let mut i = 0;
        fn value(args: &[String], i: &mut usize) -> Result<String, UsageError> {
            if *i + 1 >= args.len() {
                return Err(UsageError::new(format!("{} needs a value", args[*i])));
            }
            *i += 1;
            Ok(args[*i].clone())
        }
        fn day(s: &str) -> Result<Timestamp, UsageError> {
            fb::day_from_string(s).ok_or_else(|| UsageError::new(format!("not a day (YYYY-MM-DD): {s}")))
        }
        while i < args.len() {
            match args[i].as_str() {
                "--from" => o.from = Some(day(&value(args, &mut i)?)?),
                "--to" => o.to = Some(day(&value(args, &mut i)?)?),
                "--name" => o.name = Some(value(args, &mut i)?),
                "--library" => o.library = Some(StudioCommandLine::folder_url(&value(args, &mut i)?)),
                other => return Err(UsageError::new(format!("unknown option {other}"))),
            }
            i += 1;
        }
        Ok(o)
    }

    // MARK: - Output

    /// A meeting of the report; `full` with who takes part and where.
    pub(crate) fn meeting(m: &MeetingMatch, full: bool) -> JsonAny {
        let iso = InternetDateTimeFormatter::new();
        let minutes = |s: f64| (s / 60.0 * 10.0).round() / 10.0;
        let percent = |x: f64| (x * 100.0).round() as i64;
        let mut d: Vec<(String, JsonAny)> = vec![
            ("subject".into(), JsonAny::string(&m.event.subject)),
            ("start".into(), JsonAny::String(iso.string(m.event.start))),
            ("end".into(), JsonAny::String(iso.string(m.event.end))),
            ("overlapMinutes".into(), JsonAny::Double(minutes(m.overlap))),
            ("recordingCoveragePercent".into(), JsonAny::Int(percent(m.recording_coverage))),
            ("meetingCoveragePercent".into(), JsonAny::Int(percent(m.meeting_coverage))),
            ("startOffsetMinutes".into(), JsonAny::Double(minutes(m.start_offset))),
            ("fitPercent".into(), JsonAny::Int(percent(m.fit))),
            ("nameMatches".into(), JsonAny::Bool(m.name_matches)),
        ];
        if full {
            d.push(("id".into(), JsonAny::string(&m.event.id)));
            if let Some(o) = &m.event.organizer {
                d.push(("organizer".into(), JsonAny::String(o.display())));
            }
            d.push((
                "attendees".into(),
                JsonAny::Array(m.event.attendees.iter().map(|a| JsonAny::String(a.display())).collect()),
            ));
            if let Some(r) = &m.event.my_response {
                d.push(("myResponse".into(), JsonAny::string(r)));
            }
            if let Some(l) = &m.event.location {
                d.push(("location".into(), JsonAny::string(l)));
            }
            if let Some(w) = &m.event.web_link {
                d.push(("webLink".into(), JsonAny::string(w)));
            }
        }
        JsonAny::Object(d)
    }

    /// `static func report(_ matched: [RecordingMeeting], library: URL) throws -> Data`.
    pub fn report(matched: &[RecordingMeeting], library: &Path) -> Result<Vec<u8>, String> {
        let iso = InternetDateTimeFormatter::new();
        fn minutes(s: f64) -> f64 {
            (s / 60.0 * 10.0).round() / 10.0
        }
        let meeting = Self::meeting;
        let confidence = |r: &RecordingMeeting| r.result.confidence.map(|c| c.raw_value()).unwrap_or("none");
        let rows: Vec<JsonAny> = matched
            .iter()
            .map(|r| {
                let mut row: Vec<(String, JsonAny)> = vec![
                    ("recording".into(), JsonAny::String(r.recording.display_name())),
                    ("stem".into(), JsonAny::string(&r.recording.stem)),
                    ("folder".into(), JsonAny::String(nf::path_string(&r.recording.folder))),
                    ("start".into(), JsonAny::String(iso.string(r.start))),
                    ("end".into(), JsonAny::String(iso.string(r.end()))),
                    ("durationMinutes".into(), JsonAny::Double(minutes(r.duration))),
                    ("confidence".into(), JsonAny::string(confidence(r))),
                ];
                if let Some(best) = r.result.best() {
                    row.push(("meeting".into(), meeting(best, true)));
                }
                if r.result.spans_several_meetings() {
                    row.push(("spansSeveralMeetings".into(), JsonAny::Bool(true)));
                    row.push((
                        "meetingsCovered".into(),
                        JsonAny::Array(r.result.covered.iter().map(|m| meeting(m, false)).collect()),
                    ));
                }
                row.push((
                    "alternatives".into(),
                    JsonAny::Array(r.result.matches.iter().skip(1).map(|m| meeting(m, false)).collect()),
                ));
                JsonAny::Object(row)
            })
            .collect();
        let mut counts: Vec<(&str, i64)> =
            vec![("strong", 0), ("likely", 0), ("weak", 0), ("none", 0), ("spansSeveralMeetings", 0)];
        let mut add = |key: &str| {
            if let Some(entry) = counts.iter_mut().find(|(k, _)| *k == key) {
                entry.1 += 1;
            }
        };
        for r in matched {
            add(confidence(r));
            if r.result.spans_several_meetings() {
                add("spansSeveralMeetings");
            }
        }
        let doc = JsonAny::Object(vec![
            ("library".into(), JsonAny::String(nf::path_string(library))),
            ("recordings".into(), JsonAny::Int(matched.len() as i64)),
            (
                "matched".into(),
                JsonAny::Object(counts.into_iter().map(|(k, v)| (k.to_string(), JsonAny::Int(v))).collect()),
            ),
            ("results".into(), JsonAny::Array(rows)),
        ]);
        doc.pretty_sorted_data()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn no_arguments_or_a_dash_argument_open_the_app() {
        assert_eq!(StudioMain::run(&[]), Launch::App { folder: None });
        assert_eq!(StudioMain::run(&strings(&["-psn_0_12345"])), Launch::App { folder: None });
        // The Swift app opens on these too (StudioCommandLine.swift:51).
        for option in ["--help", "-h", "--version"] {
            assert_eq!(StudioMain::run(&strings(&[option])), Launch::Exit(0), "{option}");
        }
    }

    #[test]
    fn commands() {
        for name in ["match-meetings", "join", "clean-echo", "help", "settings", "list"] {
            assert!(StudioMain::is_command(name), "{name}");
        }
        assert!(!StudioMain::is_command("open"));
        assert!(!StudioMain::is_command("Help"));
    }

    #[test]
    fn parse_reads_every_option() {
        let o = MatchMeetingsCommand::parse(&strings(&[
            "--from", "2026-12-01", "--to", "2026-12-31", "--name", "sync", "--library", "/tmp/some library/",
        ]))
        .unwrap();
        assert_eq!(o.from, fb::day_from_string("2026-12-01"));
        assert!(o.from.is_some());
        assert_eq!(o.to, fb::day_from_string("2026-12-31"));
        assert_eq!(o.name.as_deref(), Some("sync"));
        assert_eq!(o.library, Some(PathBuf::from("/tmp/some library")));
    }

    #[test]
    fn parse_errors_are_the_swift_messages() {
        let message = |args: &[&str]| MatchMeetingsCommand::parse(&strings(args)).unwrap_err().message;
        assert_eq!(message(&["--from"]), "--from needs a value");
        assert_eq!(message(&["--name", "x", "--library"]), "--library needs a value");
        assert_eq!(message(&["--from", "yesterday"]), "not a day (YYYY-MM-DD): yesterday");
        assert_eq!(message(&["--to", ""]), "not a day (YYYY-MM-DD): ");
        assert_eq!(message(&["--verbose"]), "unknown option --verbose");
        assert_eq!(message(&["sync"]), "unknown option sync");
        // The last of a repeated option wins; a value may look like an option.
        let o = MatchMeetingsCommand::parse(&strings(&["--name", "a", "--name", "--from"])).unwrap();
        assert_eq!(o.name.as_deref(), Some("--from"));
    }

    #[test]
    fn a_relative_library_is_resolved_against_the_current_directory() {
        let o = MatchMeetingsCommand::parse(&strings(&["--library", "lib"])).unwrap();
        let cwd = nf::current_directory_path();
        assert_eq!(o.library, Some(PathBuf::from(format!("{}/lib", cwd.trim_end_matches('/')))));
        let home = MatchMeetingsCommand::parse(&strings(&["--library", "~/x"])).unwrap();
        assert_eq!(home.library, Some(nf::home_directory_for_current_user().join("x")));
    }
}
