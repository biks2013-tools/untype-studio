//! Port of `Sources/UntypeStudioKit/Calendar/CalendarCommand.swift`.
//!
//! Runs the configured calendar command (`UNTYPE_STUDIO_CALENDAR_COMMAND` in
//! ~/.tool-agents/untype-studio/.env) for a range of days and decodes the JSON
//! it prints. The command is a shell command line in which `{from}` and
//! `{to}` are replaced by the first and last day (YYYY-MM-DD, local time,
//! both included), e.g.
//!
//!   /Users/me/.local/bin/fixer calendar export --from {from} --to {to} --no-description
//!
//! It runs through `/bin/sh -c` with the app's environment. Apps started
//! from Finder or the Dock have a short PATH (/usr/bin:/bin:…), so give
//! the program's full path. There is no built-in command: when the
//! setting is missing, `CalendarCommandError.notConfigured` is thrown.
//!
//! Swift's `async` functions are blocking calls here.

use std::collections::HashMap;
use std::fmt;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use jiff::Timestamp;
use ntakker_core::config::shared_settings::keys;
use ntakker_core::foundation::{self as nf, AnyError};
use unicode_segmentation::UnicodeSegmentation;

use crate::calendar::calendar_event::{CalendarDocument, CalendarEvent};
use crate::foundation_ext::{self as fx, Calendar};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarCommandError {
    NotConfigured,
    MissingPlaceholders,
    Failed { status: i32, stderr: String },
    TimedOut { seconds: i64 },
    Launch(String),
}

impl fmt::Display for CalendarCommandError {
    /// `errorDescription`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = keys::CALENDAR_COMMAND;
        match self {
            Self::NotConfigured => write!(
                f,
                "No calendar command is configured. Set {key} in ~/.tool-agents/untype-studio/.env (Settings ▸ Studio ▸ Calendar), e.g. `/full/path/fixer calendar export --from {{from}} --to {{to}} --no-description`."
            ),
            Self::MissingPlaceholders => write!(
                f,
                "{key} must contain {{from}} and {{to}}; they are replaced by the first and last day (YYYY-MM-DD)."
            ),
            Self::Failed { status, stderr } => {
                let detail = nf::trimming_whitespaces_and_newlines(stderr);
                if detail.is_empty() {
                    write!(f, "The calendar command failed (exit {status}).")
                } else {
                    // detail.prefix(400): 400 `Character`s.
                    let end = detail.grapheme_indices(true).nth(400).map_or(detail.len(), |(i, _)| i);
                    write!(f, "The calendar command failed (exit {status}): {}", &detail[..end])
                }
            }
            Self::TimedOut { seconds } => write!(f, "The calendar command did not finish within {seconds} s."),
            Self::Launch(detail) => write!(f, "The calendar command could not be started: {detail}"),
        }
    }
}

impl std::error::Error for CalendarCommandError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarCommand {
    template: String,
}

unsafe extern "C" {
    /// `kill(2)`.
    fn kill(pid: i32, sig: i32) -> i32;
}

const SIGTERM: i32 = 15;

impl CalendarCommand {
    /// Longest a single run may take.
    pub const TIMEOUT_SECONDS: i64 = 120;

    pub fn new(template: &str) -> Result<Self, CalendarCommandError> {
        let t = nf::trimming_whitespaces_and_newlines(template);
        if t.is_empty() {
            return Err(CalendarCommandError::NotConfigured);
        }
        if !(fx::contains(t, "{from}") && fx::contains(t, "{to}")) {
            return Err(CalendarCommandError::MissingPlaceholders);
        }
        Ok(CalendarCommand { template: t.to_string() })
    }

    pub fn template(&self) -> &str {
        &self.template
    }

    /// The command from the shared settings in `values` (the shared
    /// file's contents, or the process environment).
    pub fn configured(values: &HashMap<String, String>) -> Result<CalendarCommand, CalendarCommandError> {
        match values.get(keys::CALENDAR_COMMAND) {
            Some(t) if !t.is_empty() => CalendarCommand::new(t),
            _ => Err(CalendarCommandError::NotConfigured),
        }
    }

    /// The command line for `from`…`to` (days in `calendar`'s time zone).
    pub fn command_line(&self, from: Timestamp, to: Timestamp, calendar: &Calendar) -> String {
        let with_from = nf::replacing_occurrences(&self.template, "{from}", &Self::day(from, calendar));
        nf::replacing_occurrences(&with_from, "{to}", &Self::day(to, calendar))
    }

    pub(crate) fn day(date: Timestamp, calendar: &Calendar) -> String {
        let (year, month, day) = calendar.year_month_day(date);
        // String(format: "%04d-%02d-%02d", …): `%d` reads an Int32.
        format!("{:04}-{:02}-{:02}", year as i32, month as i32, day as i32)
    }

    /// Run for the days `from`…`to` and return the events it printed.
    pub fn events(&self, from: Timestamp, to: Timestamp, calendar: &Calendar) -> Result<Vec<CalendarEvent>, AnyError> {
        let data = Self::run(&self.command_line(from, to, calendar))?;
        Ok(CalendarDocument::events(&data)?)
    }

    /// Run `line` with `/bin/sh -c`; stdout on success.
    pub(crate) fn run(line: &str) -> Result<Vec<u8>, CalendarCommandError> {
        Self::run_with_timeout(line, Self::TIMEOUT_SECONDS, Duration::from_secs(Self::TIMEOUT_SECONDS as u64))
    }

    /// `run` with the watchdog's wait given (tests use a short one);
    /// `seconds` is what a timeout reports.
    pub(crate) fn run_with_timeout(line: &str, seconds: i64, wait: Duration) -> Result<Vec<u8>, CalendarCommandError> {
        // `Process` hands its arguments over as the file system spells
        // them (`fileSystemRepresentation`): composed letters arrive decomposed.
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg(fx::file_system_representation(line))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| CalendarCommandError::Launch(e.to_string()))?;

        // Read both pipes while the command runs, so a large calendar
        // cannot fill a pipe buffer and stall it.
        let mut out_pipe = child.stdout.take().expect("stdout is piped");
        let mut err_pipe = child.stderr.take().expect("stderr is piped");
        let stdout = std::thread::spawn(move || {
            let mut data = Vec::new();
            let _ = out_pipe.read_to_end(&mut data);
            data
        });
        let stderr = std::thread::spawn(move || {
            let mut data = Vec::new();
            let _ = err_pipe.read_to_end(&mut data);
            data
        });

        let fired = Arc::new(AtomicBool::new(false));
        let (done, cancelled) = mpsc::channel::<()>();
        let pid = child.id() as i32;
        let watchdog = {
            let fired = Arc::clone(&fired);
            std::thread::spawn(move || {
                if cancelled.recv_timeout(wait) == Err(mpsc::RecvTimeoutError::Timeout) {
                    // `if process.isRunning { fired.set(); process.terminate() }`:
                    // the process is not reaped before the watchdog is told to stop,
                    // so the id still names it.
                    fired.store(true, Ordering::SeqCst);
                    // SAFETY: plain system call with a process id and a signal number.
                    unsafe { kill(pid, SIGTERM) };
                }
            })
        };
        let o = stdout.join().unwrap_or_default();
        let e = stderr.join().unwrap_or_default();
        let status = child.wait();
        let _ = done.send(());
        let _ = watchdog.join();
        if fired.load(Ordering::SeqCst) {
            return Err(CalendarCommandError::TimedOut { seconds });
        }
        let code = match status {
            Ok(status) => termination_status(status),
            Err(error) => return Err(CalendarCommandError::Launch(error.to_string())),
        };
        if code != 0 {
            return Err(CalendarCommandError::Failed { status: code, stderr: String::from_utf8_lossy(&e).into_owned() });
        }
        Ok(o)
    }
}

/// `process.terminationStatus`: the exit code, or the number of the
/// signal that ended the process.
pub(crate) fn termination_status(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status.code().or_else(|| status.signal()).unwrap_or(0)
}
