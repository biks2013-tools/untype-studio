//! The commands for scripts and agents: every setting and every function of
//! the studio that does not need its window (`docs/tools/untype-studio-cli.md`).
//! Not in Swift, whose three commands are in `studio_command_line`,
//! `join_command` and `clean_echo_command`.
//!
//! A command prints JSON to standard output (two print text when asked),
//! and progress and errors to standard error. Exit codes: 0 success, 64
//! usage, 78 missing configuration, 1 failure.

mod assistant;
mod audio;
mod recordings;
mod settings;

use std::io::Write;

use ntakker_core::NtakkerError;
use ntakker_core::foundation::AnyError;

use crate::foundation_bridge::JsonAny;
use crate::model::studio_environment::localized_description;
use crate::studio_command_line::StudioCommandLine;

pub enum Output {
    Json(JsonAny),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: i32,
    pub message: String,
}

impl Failure {
    pub fn usage(message: impl Into<String>) -> Self {
        Failure { code: 64, message: message.into() }
    }

    pub fn configuration(message: impl Into<String>) -> Self {
        Failure { code: 78, message: message.into() }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Failure { code: 1, message: message.into() }
    }
}

impl From<NtakkerError> for Failure {
    fn from(error: NtakkerError) -> Self {
        let code = match &error {
            // A setting that holds something else than it may.
            NtakkerError::InvalidConfigValue { .. } | NtakkerError::DotEnvParseError { .. } => 78,
            NtakkerError::TranscriptionConfigConflict { .. } => 64,
            other if other.exit_code() == 78 => 78,
            _ => 1,
        };
        Failure { code, message: error.to_string() }
    }
}

impl From<AnyError> for Failure {
    fn from(error: AnyError) -> Self {
        match error.downcast::<NtakkerError>() {
            Ok(error) => (*error).into(),
            Err(error) => Failure::failed(localized_description(&error)),
        }
    }
}

pub type Outcome = Result<Output, Failure>;

pub struct Command {
    /// One word, or two.
    pub name: &'static str,
    /// What follows the name, and what the command does.
    pub help: &'static str,
    /// Options followed by a value.
    pub values: &'static [&'static str],
    pub flags: &'static [&'static str],
    /// How many arguments that are not options it takes.
    pub words: std::ops::RangeInclusive<usize>,
    pub run: fn(&Args) -> Outcome,
}

pub fn commands() -> impl Iterator<Item = &'static Command> {
    settings::COMMANDS.iter().chain(recordings::COMMANDS).chain(audio::COMMANDS).chain(assistant::COMMANDS)
}

/// The arguments of a command.
#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub words: Vec<String>,
    values: Vec<(String, String)>,
    flags: Vec<String>,
}

impl Args {
    fn parse(command: &Command, args: &[String]) -> Result<Args, Failure> {
        let mut out = Args::default();
        let mut rest = args.iter();
        let mut options_ended = false;
        while let Some(arg) = rest.next() {
            if options_ended || !arg.starts_with("--") {
                out.words.push(arg.clone());
            } else if arg == "--" {
                options_ended = true;
            } else if command.values.contains(&arg.as_str()) {
                let value = rest.next().ok_or_else(|| Failure::usage(format!("{arg} needs a value")))?;
                out.values.push((arg.clone(), value.clone()));
            } else if command.flags.contains(&arg.as_str()) {
                out.flags.push(arg.clone());
            } else {
                return Err(Failure::usage(format!("unknown option {arg}")));
            }
        }
        if !command.words.contains(&out.words.len()) {
            return Err(Failure::usage(if out.words.len() < *command.words.start() {
                "an argument is missing".to_string()
            } else {
                format!("unexpected argument {}", out.words[*command.words.end()])
            }));
        }
        Ok(out)
    }

    /// The last value given to `option`.
    pub fn value(&self, option: &str) -> Option<&str> {
        self.values.iter().rev().find(|(name, _)| name == option).map(|(_, value)| value.as_str())
    }

    pub fn all(&self, option: &str) -> Vec<&str> {
        self.values.iter().filter(|(name, _)| name == option).map(|(_, value)| value.as_str()).collect()
    }

    pub fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|f| f == flag)
    }
}

/// The command `args` begins with and how many words name it.
fn find(args: &[String]) -> Option<(&'static Command, usize)> {
    let first = args.first()?;
    let two = args.get(1).map(|second| format!("{first} {second}"));
    commands()
        .find(|c| two.as_deref() == Some(c.name))
        .map(|c| (c, 2))
        .or_else(|| commands().find(|c| c.name == first).map(|c| (c, 1)))
}

/// Whether `first` begins the name of a command.
pub fn is_command(first: &str) -> bool {
    commands().any(|c| c.name.split(' ').next() == Some(first))
}

fn help_of(command: &Command) -> String {
    format!("usage: untype-studio {} {}", command.name, command.help)
}

/// The help of every command whose name begins with the word `first`.
fn help_of_group(first: &str) -> String {
    let group: Vec<String> = commands().filter(|c| c.name.split(' ').next() == Some(first)).map(help_of).collect();
    group.join("\n\n")
}

pub fn full_help() -> String {
    let all: Vec<String> = commands().map(help_of).collect();
    format!("{}\n\n{}\n\n{}", StudioCommandLine::USAGE, CONVENTIONS, all.join("\n\n"))
}

const CONVENTIONS: &str = "\
RECORDING is the id that `list` prints, the path of a folder with one recording,
or a recording's exact name. TIME is seconds (90.5) or a timecode (1:30, 1:02:03).
--library DIR is the library folder (default: UNTYPE_STUDIO_RECORDINGS_DIR).
Results are JSON on standard output, errors and progress on standard error.
Exit codes: 0 success, 64 usage, 78 missing configuration, 1 failure.";

/// Runs the command `args` name; `None` when they name none.
pub fn run(args: &[String]) -> Option<i32> {
    let first = args.first().filter(|first| is_command(first))?;
    let asks_help = |rest: &[String]| {
        rest.iter().take_while(|a| *a != "--").any(|a| a == "--help" || a == "-h")
    };
    let Some((command, words)) = find(args) else {
        if asks_help(&args[1..]) {
            println!("{}", help_of_group(first));
            return Some(0);
        }
        StudioCommandLine::fail(&format!("{first} what?\n\n{}", help_of_group(first)));
        return Some(64);
    };
    let rest = &args[words..];
    if asks_help(rest) {
        println!("{}", help_of(command));
        return Some(0);
    }
    let failure = match Args::parse(command, rest) {
        Ok(args) => match (command.run)(&args) {
            Ok(output) => return Some(print(output)),
            Err(failure) => failure,
        },
        Err(failure) => Failure { message: format!("{}\n\n{}", failure.message, help_of(command)), ..failure },
    };
    StudioCommandLine::fail(&failure.message);
    Some(failure.code)
}

fn print(output: Output) -> i32 {
    let mut bytes = match output {
        Output::Text(text) => text.into_bytes(),
        Output::Json(value) => match value.pretty_sorted_data() {
            Ok(data) => data,
            Err(error) => {
                StudioCommandLine::fail(&error);
                return 1;
            }
        },
    };
    bytes.push(b'\n');
    // A reader that has closed the pipe has what it wanted.
    let _ = std::io::stdout().write_all(&bytes);
    0
}

// MARK: - What the commands share

fn object(members: Vec<(&str, JsonAny)>) -> JsonAny {
    JsonAny::Object(members.into_iter().map(|(key, value)| (key.to_string(), value)).collect())
}

fn strings<S: Into<String>>(items: impl IntoIterator<Item = S>) -> JsonAny {
    JsonAny::Array(items.into_iter().map(JsonAny::string).collect())
}

/// Writes `what` and a percentage to standard error, every tenth.
fn progress(what: &str) -> impl FnMut(f64) + use<> {
    let what = what.to_string();
    let mut last = -1;
    move |fraction| {
        let tenth = (fraction * 10.0) as i32;
        if tenth > last {
            last = tenth;
            note(&format!("{what}: {} %", tenth * 10));
        }
    }
}

fn note(line: &str) {
    let _ = std::io::stderr().write_all(format!("{line}\n").as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn the_usage_names_every_command() {
        for command in commands() {
            assert!(StudioCommandLine::USAGE.contains(&format!("\n  {}", command.name)), "{}", command.name);
        }
    }

    #[test]
    fn every_option_is_explained_and_the_other_way_round() {
        for command in commands() {
            let help = help_of(command);
            let named: Vec<&str> = help
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .filter(|w| w.starts_with("--") && w.len() > 2)
                .collect();
            for option in command.values.iter().chain(command.flags) {
                assert!(named.contains(option), "{}: {option} is not explained", command.name);
            }
            for option in named {
                assert!(command.values.contains(&option) || command.flags.contains(&option), "{}: {option}", command.name);
            }
        }
    }

    #[test]
    fn arguments() {
        let (cut, count) = find(&words("cut x")).unwrap();
        assert_eq!((cut.name, count), ("cut", 1));
        let args = Args::parse(cut, &words("x --remove 1-2 --remove 3-4 --in-place")).unwrap();
        assert_eq!(args.words, ["x"]);
        assert_eq!(args.all("--remove"), ["1-2", "3-4"]);
        assert_eq!(args.value("--remove"), Some("3-4"));
        assert!(args.has("--in-place") && !args.has("--dry-run"));
        let message = |line: &str| Args::parse(cut, &words(line)).unwrap_err().message;
        assert_eq!(message("x --remove"), "--remove needs a value");
        assert_eq!(message("x --bogus"), "unknown option --bogus");
        assert_eq!(message("x y"), "unexpected argument y");
        assert_eq!(message("--dry-run"), "an argument is missing");
        assert_eq!(Args::parse(cut, &words("-- --odd")).unwrap().words, ["--odd"]);
        assert_eq!(find(&words("settings list")).unwrap().0.name, "settings list");
        assert!(find(&words("settings")).is_none() && is_command("settings"));
        assert!(!is_command("join"));
    }

    #[test]
    fn exit_codes_of_errors() {
        let code = |error: NtakkerError| Failure::from(Box::new(error) as AnyError).code;
        assert_eq!(code(NtakkerError::MissingRequiredConfig { key: "K".into(), sources_checked: vec![] }), 78);
        assert_eq!(code(NtakkerError::TranscriptionApiKeyMissing { provider: "gemini".into() }), 78);
        assert_eq!(code(NtakkerError::TranscriptionConfigConflict { reason: "r".into() }), 64);
        assert_eq!(code(NtakkerError::IoError("r".into())), 1);
    }
}
