//! Port of `Sources/NtakkerCore/Logging/LoggerFactory.swift` — the part
//! the studio uses.
//!
//! The studio never calls `LoggerFactory.bootstrap`, so swift-log's
//! default handler is in effect: `StreamLogHandler.standardError` at level
//! `info`. [`StandardErrorLogHandler`] is that handler for the `log` crate.
//! Its line format (swift-log 1.12.0, `StreamLogHandler.log(event:)`) is
//!
//! ```text
//! <timestamp> <level> <label>:[ <key>=<value> …] [<source>] <message>\n
//! ```
//!
//!   * `<timestamp>`: local time, `strftime("%Y-%m-%dT%H:%M:%S%z")`, e.g.
//!     `2026-12-26T20:29:45+0200`.
//!   * `<level>`: `trace`, `debug`, `info`, `notice`, `warning`, `error`,
//!     `critical`.
//!   * `<label>`: the logger's label (`untype-studio.app`); the space
//!     before it is left out when the label is empty.
//!   * metadata: `key=value` pairs sorted by key, separated by spaces.
//!   * `<source>`: the Swift module of the call site (`untype_studio`,
//!     `UntypeStudioKit`, `NtakkerCore`, `NtakkerSettingsUI`).
//!
//! In the `log` crate the label is the record's `target` and the source is
//! derived from the record's module path (the crate name, mapped back to
//! the Swift module name). `log` has no `notice` or `critical` level.
//!
//! Not ported: `bootstrap(level:)`, `bootstrap(subsystem:fileURL:levelString:)`,
//! the OSLog and file sinks and `flush()` — nothing in the studio calls them.

use std::ffi::{c_char, c_long};
use std::fmt;
use std::io::Write;

use crate::config::recording_options::LogLevel;

impl LogLevel {
    /// Mapping into the logger's level. Per design §2.5:
    /// `.quiet → .warning`, `.info → .info`, `.debug → .debug`.
    pub fn logging_level(&self) -> log::Level {
        match self {
            LogLevel::Quiet => log::Level::Warn,
            LogLevel::Info => log::Level::Info,
            LogLevel::Debug => log::Level::Debug,
        }
    }
}

/// Errors raised by `LoggerFactory`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoggerFactoryError {
    /// A string-typed level argument was not one of `info | debug | trace`.
    InvalidLogLevel(String),
    /// File-backed log sink could not be opened.
    FileSinkOpenFailed { path: String, underlying: String },
}

impl fmt::Display for LoggerFactoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoggerFactoryError::InvalidLogLevel(raw) => {
                write!(f, "invalid log level '{raw}' (allowed: info | debug | trace)")
            }
            LoggerFactoryError::FileSinkOpenFailed { path, underlying } => {
                write!(f, "failed to open log file at {path}: {underlying}")
            }
        }
    }
}

impl std::error::Error for LoggerFactoryError {}

/// What `LoggerFactory.make(_:)` returns: a logger with a label. Log
/// through it with the `log` macros and `target: logger.label()`, e.g.
/// `log::info!(target: logger.label(), "loaded {n} settings")`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Logger {
    label: String,
}

impl Logger {
    /// `Logger(label:)`.
    pub fn new(label: impl Into<String>) -> Self {
        Logger { label: label.into() }
    }

    pub fn label(&self) -> &str {
        &self.label
    }
}

pub struct LoggerFactory;

impl LoggerFactory {
    /// Parses a level string into a level. `None` or empty is `info`.
    pub fn parse_level(raw: Option<&str>) -> Result<log::Level, LoggerFactoryError> {
        let Some(raw) = raw.filter(|r| !r.is_empty()) else { return Ok(log::Level::Info) };
        match raw.to_lowercase().as_str() {
            "info" => Ok(log::Level::Info),
            "debug" => Ok(log::Level::Debug),
            "trace" => Ok(log::Level::Trace),
            _ => Err(LoggerFactoryError::InvalidLogLevel(raw.to_string())),
        }
    }

    /// Returns a `Logger` labelled with the given subsystem string.
    pub fn make(subsystem: &str) -> Logger {
        Logger::new(subsystem)
    }

    /// Installs [`StandardErrorLogHandler`] as the process's logger — the
    /// state a Swift process is in when it never bootstraps swift-log.
    /// Later calls change nothing.
    pub fn install_standard_error_handler() {
        static HANDLER: StandardErrorLogHandler = StandardErrorLogHandler;
        if log::set_logger(&HANDLER).is_ok() {
            log::set_max_level(log::LevelFilter::Info);
        }
    }
}

/// swift-log's `StreamLogHandler.standardError` at its default level,
/// `info`.
pub struct StandardErrorLogHandler;

impl StandardErrorLogHandler {
    /// The line swift-log writes for this record, with `timestamp` in place
    /// of the current time.
    pub fn format(record: &log::Record<'_>, timestamp: &str) -> String {
        let level = match record.level() {
            log::Level::Error => "error",
            log::Level::Warn => "warning",
            log::Level::Info => "info",
            log::Level::Debug => "debug",
            log::Level::Trace => "trace",
        };
        let label = record.target();
        let separator = if label.is_empty() { "" } else { " " };

        struct Pairs(Vec<(String, String)>);
        impl<'kvs> log::kv::VisitSource<'kvs> for Pairs {
            fn visit_pair(&mut self, key: log::kv::Key<'kvs>, value: log::kv::Value<'kvs>) -> Result<(), log::kv::Error> {
                self.0.push((key.as_str().to_string(), value.to_string()));
                Ok(())
            }
        }
        let mut pairs = Pairs(Vec::new());
        let _ = record.key_values().visit(&mut pairs);
        pairs.0.sort_by(|a, b| a.0.cmp(&b.0));
        let metadata = if pairs.0.is_empty() {
            String::new()
        } else {
            format!(" {}", pairs.0.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" "))
        };

        let source = swift_module(record.module_path().unwrap_or(""));
        format!("{timestamp} {level}{separator}{label}:{metadata} [{source}] {}\n", record.args())
    }
}

/// The Swift module (`#fileID`'s first component) the Rust crate of
/// `module_path` was ported from; `n/a` when there is no module path, as
/// swift-log prints for a file without one.
fn swift_module(module_path: &str) -> &str {
    let crate_name = module_path.split("::").next().unwrap_or("");
    match crate_name {
        "" => "n/a",
        "ntakker_core" | "ntakker_aec" | "ntakker_asking" | "ntakker_providers" => "NtakkerCore",
        "ntakker_settings_ui" => "NtakkerSettingsUI",
        "untype_studio_kit" => "UntypeStudioKit",
        other => other,
    }
}

impl log::Log for StandardErrorLogHandler {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = Self::format(record, &timestamp());
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(line.as_bytes());
        let _ = stderr.flush();
    }

    fn flush(&self) {
        let _ = std::io::stderr().flush();
    }
}

#[repr(C)]
struct Tm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
    tm_gmtoff: c_long,
    tm_zone: *const c_char,
}

unsafe extern "C" {
    fn time(t: *mut c_long) -> c_long;
    fn localtime_r(t: *const c_long, out: *mut Tm) -> *mut Tm;
    fn strftime(buf: *mut c_char, max: usize, format: *const c_char, tm: *const Tm) -> usize;
}

/// swift-log's `timestamp()`: `strftime("%Y-%m-%dT%H:%M:%S%z")` of the
/// local time.
fn timestamp() -> String {
    let mut buffer = [0 as c_char; 255];
    // SAFETY: `time` accepts null; `localtime_r` fills `tm`; `strftime`
    // writes at most `buffer.len()` bytes including the terminator.
    unsafe {
        let now = time(std::ptr::null_mut());
        let mut tm = std::mem::zeroed::<Tm>();
        if localtime_r(&now, &mut tm).is_null() {
            return "<unknown>".to_string();
        }
        let written = strftime(buffer.as_mut_ptr(), buffer.len(), c"%Y-%m-%dT%H:%M:%S%z".as_ptr(), &tm);
        let bytes: Vec<u8> = buffer[..written].iter().map(|&c| c as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The expected lines are what swift-log 1.12.0's default handler printed
    // for the same label, level, metadata and message (a SwiftPM package
    // with an `untype-studio` executable, run on 2026-12-26), with the
    // timestamp of that run.
    #[test]
    fn line_format_matches_swift_log() {
        let line = StandardErrorLogHandler::format(
            &log::Record::builder()
                .level(log::Level::Info)
                .target("untype-studio.app")
                .module_path(Some("untype_studio::app"))
                .args(format_args!("loaded 3 settings from ~/.tool-agents/untype-studio/.env"))
                .build(),
            "2026-12-26T20:29:45+0200",
        );
        assert_eq!(
            line,
            "2026-12-26T20:29:45+0200 info untype-studio.app: [untype_studio] loaded 3 settings from ~/.tool-agents/untype-studio/.env\n"
        );
    }

    #[test]
    fn metadata_is_sorted_by_key_and_levels_use_swift_names() {
        let kvs: [(&str, &str); 3] = [("query", "a b"), ("matchCount", "2"), ("uids", "u1, u2")];
        let line = StandardErrorLogHandler::format(
            &log::Record::builder()
                .level(log::Level::Warn)
                .target("untype-studio.app")
                .module_path(Some("untype_studio"))
                .key_values(&kvs)
                .args(format_args!("w"))
                .build(),
            "2026-12-26T20:29:45+0200",
        );
        assert_eq!(
            line,
            "2026-12-26T20:29:45+0200 warning untype-studio.app: matchCount=2 query=a b uids=u1, u2 [untype_studio] w\n"
        );
        let line = StandardErrorLogHandler::format(
            &log::Record::builder()
                .level(log::Level::Error)
                .target("")
                .module_path(Some("untype_studio_kit::retranscribe"))
                .args(format_args!("empty label"))
                .build(),
            "T",
        );
        assert_eq!(line, "T error: [UntypeStudioKit] empty label\n");
    }

    #[test]
    fn default_level_is_info() {
        use log::Log;
        let handler = StandardErrorLogHandler;
        assert!(handler.enabled(&log::Metadata::builder().level(log::Level::Info).build()));
        assert!(handler.enabled(&log::Metadata::builder().level(log::Level::Error).build()));
        assert!(!handler.enabled(&log::Metadata::builder().level(log::Level::Debug).build()));
    }

    #[test]
    fn timestamp_shape() {
        let t = timestamp();
        assert_eq!(t.len(), 24, "{t}");
        assert_eq!(&t[10..11], "T");
        assert!(t[19..20] == *"+" || t[19..20] == *"-");
    }

    #[test]
    fn parse_level_and_bridge() {
        assert_eq!(LoggerFactory::parse_level(None).unwrap(), log::Level::Info);
        assert_eq!(LoggerFactory::parse_level(Some("")).unwrap(), log::Level::Info);
        assert_eq!(LoggerFactory::parse_level(Some("DEBUG")).unwrap(), log::Level::Debug);
        assert_eq!(LoggerFactory::parse_level(Some("trace")).unwrap(), log::Level::Trace);
        assert_eq!(
            LoggerFactory::parse_level(Some("loud")).unwrap_err().to_string(),
            "invalid log level 'loud' (allowed: info | debug | trace)"
        );
        assert_eq!(LogLevel::Quiet.logging_level(), log::Level::Warn);
        assert_eq!(LoggerFactory::make("untype-studio.app").label(), "untype-studio.app");
    }
}
