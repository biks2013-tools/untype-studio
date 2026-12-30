//! The command line against the Swift binary: every exit path and
//! `match-meetings`' bytes on the synthetic library with a scripted
//! calendar command; `join` and `clean-echo` on fresh copies of that
//! library, with the library they leave behind (`tests/fixtures/cli_ops.json`).
//!
//! The expected results are committed in `tests/fixtures/cli.json`
//! (written by `UNTYPE_STUDIO_WRITE_FIXTURES=1` from the Swift app's
//! binary, with the temporary home replaced by `<HOME>`). When the Swift
//! binary is there (`UNTYPE_STUDIO_SWIFT_BIN`, or the app in
//! `../untype-studio-s/dist`), the same runs are also compared with it live.
//!
//! Both binaries run with a clean environment and `CFFIXED_USER_HOME` set
//! to a temporary home: no real setting or recording is read.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use untype_studio::cli;
use untype_studio::studio_command_line::StudioCommandLine;

const RUST_BIN: &str = env!("CARGO_BIN_EXE_untype-studio");

fn swift_bin() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("UNTYPE_STUDIO_SWIFT_BIN") {
        let path = PathBuf::from(path);
        assert!(path.is_file(), "UNTYPE_STUDIO_SWIFT_BIN does not name a file: {}", path.display());
        return Some(path);
    }
    let dist = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../untype-studio-s/dist/untype-studio.app/Contents/MacOS/untype-studio");
    dist.is_file().then_some(dist)
}

fn fixture_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli.json")
}

/// The system's time zone (the times in the report are local).
fn zone() -> String {
    let link = std::fs::read_link("/etc/localtime").expect("/etc/localtime");
    let text = link.to_string_lossy().to_string();
    text.split("zoneinfo/").nth(1).expect("a zoneinfo link").to_string()
}

/// The runs: a name and the arguments, `<HOME>` standing for the temporary home.
fn cases() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        ("help", vec!["help"]),
        ("unknown command", vec!["nope"]),
        ("unknown command and more", vec!["nope", "more"]),
        ("missing folder", vec!["./nope"]),
        ("open without folder", vec!["open"]),
        ("open missing folder", vec!["open", "/nonexistent-untype-studio"]),
        ("open a file", vec!["open", "<HOME>/calendar.json"]),
        ("a file", vec!["<HOME>/calendar.json"]),
        ("folder without audio", vec!["<HOME>/.tool-agents"]),
        ("open folder without audio", vec!["open", "<HOME>/.tool-agents"]),
        ("the root", vec!["/"]),
        ("open the root", vec!["open", "/"]),
        ("open with two folders", vec!["open", "<HOME>/Recordings", "<HOME>/Recordings"]),
        ("two folders", vec!["<HOME>/Recordings", "<HOME>/Recordings"]),
        ("match", vec!["match-meetings"]),
        ("match by name", vec!["match-meetings", "--name", "SYNC"]),
        ("match by greek-free name without match", vec!["match-meetings", "--name", "zzz"]),
        ("match from", vec!["match-meetings", "--from", "2026-12-01"]),
        ("match to", vec!["match-meetings", "--to", "2026-11-30"]),
        ("match from to", vec!["match-meetings", "--from", "2026-12-04", "--to", "2026-12-20"]),
        ("match from after to", vec!["match-meetings", "--from", "2026-12-20", "--to", "2026-12-04"]),
        ("match library", vec!["match-meetings", "--library", "<HOME>/Recordings/Videos"]),
        ("match missing library", vec!["match-meetings", "--library", "<HOME>/none"]),
        ("match empty library", vec!["match-meetings", "--library", "<HOME>/.tool-agents"]),
        ("match bad day", vec!["match-meetings", "--from", "21-12-2026"]),
        ("match bad day 2", vec!["match-meetings", "--to", "2026-13-40"]),
        ("match option without value", vec!["match-meetings", "--name"]),
        ("match unknown option", vec!["match-meetings", "--bogus"]),
        ("match stray argument", vec!["match-meetings", "stray"]),
        ("match help", vec!["match-meetings", "--help"]),
        ("match repeated option", vec!["match-meetings", "--name", "a", "--name", "sync"]),
    ]
}

/// The settings variants a run is made under: the `.env` lines after the
/// recordings folder.
fn settings() -> Vec<(&'static str, Option<&'static str>)> {
    vec![
        ("scripted", Some("UNTYPE_STUDIO_CALENDAR_COMMAND=<HOME>/calendar.sh {from} {to}\n")),
        ("ignored words", Some("UNTYPE_STUDIO_CALENDAR_COMMAND=<HOME>/calendar.sh {from} {to}\nUNTYPE_STUDIO_CALENDAR_IGNORED_WORDS=weekly, Sync\n")),
        ("no calendar command", Some("")),
        ("no placeholders", Some("UNTYPE_STUDIO_CALENDAR_COMMAND=<HOME>/calendar.sh\n")),
        ("failing command", Some("UNTYPE_STUDIO_CALENDAR_COMMAND=/bin/sh -c 'echo no calendar >&2; exit 3' {from} {to}\n")),
        ("not json", Some("UNTYPE_STUDIO_CALENDAR_COMMAND=/bin/echo hello {from} {to}\n")),
        ("no settings file", None),
    ]
}

/// The runs made under settings other than "scripted".
const SETTINGS_CASES: &[&str] = &["match", "match library", "open folder without audio"];

fn write_settings(home: &Path, lines: Option<&str>, with_library: bool) {
    let env = home.join(".tool-agents/untype-studio/.env");
    match lines {
        None => {
            let _ = std::fs::remove_file(&env);
        }
        Some(lines) => {
            let home_text = home.to_string_lossy();
            let mut text = String::new();
            if with_library {
                text.push_str(&format!("UNTYPE_STUDIO_RECORDINGS_DIR={home_text}/Recordings\n"));
            }
            text.push_str(&lines.replace("<HOME>", &home_text));
            std::fs::write(&env, text).expect(".env");
        }
    }
}

fn run(bin: &Path, home: &Path, args: &[&str]) -> Value {
    let home_text = home.to_string_lossy().to_string();
    let args: Vec<String> = args.iter().map(|a| a.replace("<HOME>", &home_text)).collect();
    let out = Command::new(bin)
        .args(&args)
        .env_clear()
        .env("CFFIXED_USER_HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .current_dir(home)
        .output()
        .expect("the binary runs");
    // Foundation writes `/private/var/…` also as `/var/…`.
    let short = home_text.strip_prefix("/private").unwrap_or(&home_text).to_string();
    let text = |bytes: &[u8]| {
        String::from_utf8(bytes.to_vec()).expect("UTF-8 output").replace(&home_text, "<HOME>").replace(&short, "<HOME>")
    };
    json!({ "status": out.status.code(), "stdout": text(&out.stdout), "stderr": text(&out.stderr) })
}

fn run_all(bin: &Path, home: &Path) -> Value {
    let mut results = serde_json::Map::new();
    for (setting, lines) in settings() {
        write_settings(home, lines, true);
        for (name, args) in cases() {
            if setting != "scripted" && !SETTINGS_CASES.contains(&name) {
                continue;
            }
            results.insert(format!("{setting} / {name}"), run(bin, home, &args));
        }
    }
    // No recordings folder in the settings.
    write_settings(home, Some("UNTYPE_STUDIO_CALENDAR_COMMAND=<HOME>/calendar.sh {from} {to}\n"), false);
    results.insert("no recordings folder / match".to_string(), run(bin, home, &["match-meetings"]));
    // The settings file cannot be read (it is a folder).
    let env = home.join(".tool-agents/untype-studio/.env");
    std::fs::remove_file(&env).expect(".env removed");
    std::fs::create_dir(&env).expect(".env as a folder");
    results.insert("unreadable settings / match".to_string(), run(bin, home, &["match-meetings"]));
    std::fs::remove_dir(&env).expect(".env folder removed");
    write_settings(home, Some("UNTYPE_STUDIO_CALENDAR_COMMAND=<HOME>/calendar.sh {from} {to}\n"), true);
    Value::Object(results)
}

/// Swift's results with the texts that differ on purpose: the example of a calendar command names
/// fixer, which took the place of m365mail; the usage goes on with the commands Swift does not have
/// (`cli`, tested in `cli_commands.rs`), and `help` with their explanations.
fn with_our_texts(swift: &Value) -> Value {
    let text = swift.to_string().replace("/full/path/m365mail ", "/full/path/fixer ");
    let mut swift: Value = serde_json::from_str(&text).expect("JSON");
    for (name, result) in swift.as_object_mut().expect("results") {
        for stream in ["stdout", "stderr"] {
            let text = result[stream].as_str().expect("text");
            let Some((before, _)) = text.split_once("usage: untype-studio [folder") else { continue };
            let usage = if name.ends_with("/ help") { cli::full_help() } else { StudioCommandLine::USAGE.to_string() };
            // What Swift's usage says is still there, first.
            let swifts = text[before.len()..].trim_end();
            assert!(usage.starts_with(swifts), "{name}: the usage begins as Swift's\n{swifts}");
            result[stream] = json!(format!("{before}{usage}\n"));
        }
    }
    swift
}

fn assert_same(what: &str, rust: &Value, swift: &Value) {
    let swift = &with_our_texts(swift);
    let rust = rust.as_object().expect("results");
    let swift = swift.as_object().expect("results");
    assert_eq!(rust.keys().collect::<Vec<_>>(), swift.keys().collect::<Vec<_>>(), "{what}: the same runs");
    let mut differing = Vec::new();
    for (name, result) in rust {
        if result != &swift[name] {
            differing.push(format!("--- {name}\nrust:  {result}\nswift: {}", swift[name]));
        }
    }
    assert!(differing.is_empty(), "{what}: {} runs differ\n{}", differing.len(), differing.join("\n"));
}

#[test]
fn every_exit_path_and_match_meetings_bytes_are_swifts() {
    let temp = tempfile::tempdir().expect("a temporary folder");
    let home = temp.path().canonicalize().expect("the home").join("home");
    common::build(&home);
    let rust = run_all(Path::new(RUST_BIN), &home);

    // Sanity: the report is a real one.
    let report = rust["scripted / match"]["stdout"].as_str().expect("stdout");
    assert_eq!(rust["scripted / match"]["status"], json!(0));
    assert!(report.contains("\"subject\" : \"Weekly sync\""), "{report}");
    assert_eq!(rust["scripted / help"]["status"], json!(0));
    assert_eq!(rust["scripted / unknown command"]["status"], json!(64));

    let swift = swift_bin();
    if let Some(swift) = &swift {
        let live = run_all(swift, &home);
        if std::env::var_os("UNTYPE_STUDIO_WRITE_FIXTURES").is_some() {
            let document = json!({ "zone": zone(), "results": live });
            std::fs::write(fixture_path(), serde_json::to_string_pretty(&document).expect("JSON") + "\n")
                .expect("the fixture written");
        }
        assert_same("live Swift binary", &rust, &live);
    } else {
        eprintln!("cli: no Swift binary; compared with the committed fixture only");
    }

    let fixture: Value =
        serde_json::from_slice(&std::fs::read(fixture_path()).expect("tests/fixtures/cli.json")).expect("JSON");
    if fixture["zone"] == json!(zone()) {
        assert_same("committed Swift results", &rust, &fixture["results"]);
    } else {
        assert!(swift.is_some(), "the fixture is of zone {} and no Swift binary is here to compare with", fixture["zone"]);
        eprintln!("cli: the committed fixture is of zone {}; compared with the live Swift binary only", fixture["zone"]);
    }
}

// MARK: - join and clean-echo

/// A run of `join` / `clean-echo`: its name, how the library and the
/// settings are prepared, and the arguments.
struct OpCase {
    name: &'static str,
    prepare: Prepare,
    args: Vec<&'static str>,
}

#[derive(Clone, Copy, PartialEq)]
enum Prepare {
    /// The synthetic library and its settings file as `common::build` writes them.
    Plain,
    /// The settings file has these lines after the recordings folder.
    Settings(&'static str),
    /// The settings file names no recordings folder.
    NoRecordingsFolder,
    /// There is no settings file.
    NoSettingsFile,
    /// The settings file is a folder (it cannot be read).
    UnreadableSettings,
    /// One more split recording whose system track is not audio.
    BrokenSystemTrack,
    /// One more split recording next to "Weekly sync" that overlaps it.
    Overlapping,
}

fn op(name: &'static str, prepare: Prepare, args: &[&'static str]) -> OpCase {
    OpCase { name, prepare, args: args.to_vec() }
}

fn op_cases() -> Vec<OpCase> {
    use Prepare::*;
    const ECHO: &str = "UNTYPE_STUDIO_ECHO_STRENGTH=0.5\nUNTYPE_STUDIO_ECHO_SUPPRESSION=low\nUNTYPE_STUDIO_ECHO_ADAPTATION=stable\n";
    const ECHO_ODD: &str = "UNTYPE_STUDIO_ECHO_STRENGTH=much\nUNTYPE_STUDIO_ECHO_SUPPRESSION=loud\nUNTYPE_STUDIO_ECHO_ADAPTATION=\n";
    vec![
        // join: usage
        op("join", Plain, &["join"]),
        op("join name without value", Plain, &["join", "--name"]),
        op("join library without value", Plain, &["join", "--name", "sync", "--library"]),
        op("join empty name", Plain, &["join", "--name", ""]),
        op("join unknown option", Plain, &["join", "--name", "sync", "--all"]),
        op("join stray argument", Plain, &["join", "sync"]),
        op("join dry run without name", Plain, &["join", "--dry-run"]),
        // join: settings
        op("join no settings file", NoSettingsFile, &["join", "--name", "interview", "--dry-run"]),
        op("join no recordings folder", NoRecordingsFolder, &["join", "--name", "interview", "--dry-run"]),
        op("join unreadable settings", UnreadableSettings, &["join", "--name", "interview", "--dry-run"]),
        op(
            "join unreadable settings with library",
            UnreadableSettings,
            &["join", "--name", "interview", "--library", "<HOME>/Recordings", "--dry-run"],
        ),
        op("join tilde library", NoSettingsFile, &["join", "--name", "INTERVIEW", "--library", "~/Recordings", "--dry-run"]),
        op("join missing library", Plain, &["join", "--name", "interview", "--library", "<HOME>/none", "--dry-run"]),
        // join: refusals
        op("join nothing matches", Plain, &["join", "--name", "zzz"]),
        op("join one matches", Plain, &["join", "--name", "weekly", "--dry-run"]),
        op("join layouts differ", Plain, &["join", "--name", "recording-2026-12", "--dry-run"]),
        op("join layouts differ for real", Plain, &["join", "--name", "recording-2026-12"]),
        op("join overlapping", Overlapping, &["join", "--name", "2026-12-21", "--dry-run"]),
        op("join overlapping for real", Overlapping, &["join", "--name", "2026-12-21"]),
        // join: plans and joins of the layouts
        op("join shared folder dry run", Plain, &["join", "--name", "interview", "--dry-run"]),
        op("join shared folder", Plain, &["join", "--name", "interview"]),
        op("join session parts dry run", Plain, &["join", "--name", "2026-11-30", "--dry-run"]),
        op("join session parts", Plain, &["join", "--name", "2026-11-30"]),
        op("join split dry run", Plain, &["join", "--name", "LY ", "--dry-run"]),
        op("join split", Plain, &["join", "--name", "ly "]),
        op("join videos dry run", Plain, &["join", "--library", "<HOME>/Recordings/Videos", "--name", "k", "--dry-run"]),
        op("join videos", Plain, &["join", "--library", "<HOME>/Recordings/Videos", "--name", "k"]),
        op("join three mixed", Plain, &["join", "--name", "recording-2026-11", "--dry-run"]),
        op("join three mixed for real", Plain, &["join", "--name", "recording-2026-11"]),
        op("join repeated options", Plain, &["join", "--name", "zzz", "--dry-run", "--name", "interview", "--dry-run"]),
        // clean-echo: usage
        op("clean", Plain, &["clean-echo"]),
        op("clean name without value", Plain, &["clean-echo", "--name"]),
        op("clean suppression without value", Plain, &["clean-echo", "--name", "weekly", "--suppression"]),
        op("clean bad suppression", Plain, &["clean-echo", "--name", "weekly", "--suppression", "loud"]),
        op("clean bad suppression first", Plain, &["clean-echo", "--suppression", "High", "--bogus"]),
        op("clean empty name", Plain, &["clean-echo", "--name", "", "--all"]),
        op("clean unknown option", Plain, &["clean-echo", "--name", "weekly", "--force"]),
        // clean-echo: settings
        op("clean no settings file", NoSettingsFile, &["clean-echo", "--name", "weekly", "--dry-run"]),
        op(
            "clean no settings file with library",
            NoSettingsFile,
            &["clean-echo", "--name", "weekly", "--library", "<HOME>/Recordings", "--dry-run"],
        ),
        op("clean no recordings folder", NoRecordingsFolder, &["clean-echo", "--name", "weekly", "--dry-run"]),
        op(
            "clean unreadable settings with library",
            UnreadableSettings,
            &["clean-echo", "--name", "weekly", "--library", "<HOME>/Recordings", "--dry-run"],
        ),
        op("clean settings dry run", Settings(ECHO), &["clean-echo", "--name", "weekly", "--dry-run"]),
        op("clean settings", Settings(ECHO), &["clean-echo", "--name", "weekly"]),
        op("clean settings overridden", Settings(ECHO), &["clean-echo", "--name", "weekly", "--suppression", "high"]),
        op("clean odd settings", Settings(ECHO_ODD), &["clean-echo", "--name", "weekly", "--dry-run"]),
        // clean-echo: which recordings
        op("clean nothing matches", Plain, &["clean-echo", "--name", "zzz"]),
        op("clean none split", Plain, &["clean-echo", "--name", "interview"]),
        op("clean one not split", Plain, &["clean-echo", "--name", "keynote", "--all"]),
        op("clean several without all", Plain, &["clean-echo", "--name", "LY "]),
        op("clean several dry run", Plain, &["clean-echo", "--name", "ly ", "--all", "--dry-run"]),
        op("clean missing library", Plain, &["clean-echo", "--name", "weekly", "--library", "<HOME>/none"]),
        op("clean tilde library", Plain, &["clean-echo", "--name", "weekly", "--library", "~/Recordings", "--dry-run"]),
        // clean-echo: copies
        op("clean dry run", Plain, &["clean-echo", "--name", "weekly", "--dry-run"]),
        op("clean one", Plain, &["clean-echo", "--name", "WEEKLY"]),
        op("clean off", Plain, &["clean-echo", "--name", "weekly", "--suppression", "off"]),
        op("clean low", Plain, &["clean-echo", "--name", "weekly", "--suppression", "low"]),
        op("clean two transcripts", Plain, &["clean-echo", "--name", "quarterly"]),
        op("clean all with skipped", Plain, &["clean-echo", "--name", "recording", "--all"]),
        op("clean all dry run with skipped", Plain, &["clean-echo", "--name", "recording", "--all", "--dry-run"]),
        op("clean broken system track", BrokenSystemTrack, &["clean-echo", "--name", "broken"]),
        op("clean all with a broken one", BrokenSystemTrack, &["clean-echo", "--name", "recording-2026-1", "--all"]),
    ]
}

/// A fresh home with the synthetic library, prepared for the case.
fn prepare(home: &Path, prepare: Prepare) {
    if home.exists() {
        std::fs::remove_dir_all(home).expect("the old home removed");
    }
    let library = common::build(home);
    let env = home.join(".tool-agents/untype-studio/.env");
    match prepare {
        Prepare::Plain => {}
        Prepare::Settings(lines) => write_settings(home, Some(lines), true),
        Prepare::NoRecordingsFolder => write_settings(home, Some(""), false),
        Prepare::NoSettingsFile => write_settings(home, None, true),
        Prepare::UnreadableSettings => {
            std::fs::remove_file(&env).expect(".env removed");
            std::fs::create_dir(&env).expect(".env as a folder");
        }
        Prepare::BrokenSystemTrack => {
            let at = common::local(2026, 10, 20, 10, 0);
            let folder = library.join("Broken-recording-2026-10-20-10-00");
            std::fs::create_dir_all(&folder).expect("the folder");
            let mic = folder.join("recording-2026-10-20-10-00.mic.wav");
            std::fs::copy(
                library.join("Weekly sync-recording-2026-12-21-10-00/recording-2026-12-21-10-00.mic.wav"),
                &mic,
            )
            .expect("a mic track");
            common::set_created(&mic, at);
            let system = folder.join("recording-2026-10-20-10-00.system.wav");
            std::fs::write(&system, "this is not audio\n").expect("a system track that is not audio");
            common::set_created(&system, at);
        }
        Prepare::Overlapping => {
            // Starts one second into "Weekly sync" (3 s long).
            let at = common::local(2026, 12, 21, 10, 0) + std::time::Duration::from_secs(1);
            let folder = library.join("Overlap-recording-2026-12-21-10-00b");
            std::fs::create_dir_all(&folder).expect("the folder");
            for role in ["mic", "system"] {
                let to = folder.join(format!("recording-2026-12-21-10-00b.{role}.wav"));
                std::fs::copy(
                    library.join(format!("Weekly sync-recording-2026-12-21-10-00/recording-2026-12-21-10-00.{role}.wav")),
                    &to,
                )
                .expect("a track");
                common::set_created(&to, at);
            }
        }
    }
}

/// `text` with every `YYYY-MM-DD-HH-mm-ss` (the time a copy was written,
/// in the names of the folders the commands create) replaced by `<now>`.
fn without_stamps(text: &str) -> String {
    let bytes = text.as_bytes();
    let pattern = [4usize, 2, 2, 2, 2, 2];
    let matches_at = |start: usize| -> Option<usize> {
        let mut i = start;
        for (n, digits) in pattern.iter().enumerate() {
            if n > 0 {
                if bytes.get(i) != Some(&b'-') {
                    return None;
                }
                i += 1;
            }
            if i + digits > bytes.len() || !bytes[i..i + digits].iter().all(u8::is_ascii_digit) {
                return None;
            }
            i += digits;
        }
        Some(i)
    };
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let boundary = i == 0 || !bytes[i - 1].is_ascii_digit();
        if boundary && let Some(end) = matches_at(i) {
            out.push_str("<now>");
            i = end;
            continue;
        }
        let ch = text[i..].chars().next().expect("a character");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// The transcripts' line ids are random in every copy of the synthetic
/// library: each becomes `<id N>`, numbered as first met.
#[derive(Default)]
struct Ids(Vec<String>);

impl Ids {
    fn replace(&mut self, text: &str) -> String {
        let bytes = text.as_bytes();
        let groups = [8usize, 4, 4, 4, 12];
        let matches_at = |start: usize| -> Option<usize> {
            let mut i = start;
            for (n, digits) in groups.iter().enumerate() {
                if n > 0 {
                    if bytes.get(i) != Some(&b'-') {
                        return None;
                    }
                    i += 1;
                }
                if i + digits > bytes.len() || !bytes[i..i + digits].iter().all(u8::is_ascii_hexdigit) {
                    return None;
                }
                i += digits;
            }
            Some(i)
        };
        let mut out = String::new();
        let mut i = 0;
        while i < bytes.len() {
            if let Some(end) = matches_at(i) {
                let id = text[i..end].to_uppercase();
                let n = match self.0.iter().position(|known| *known == id) {
                    Some(n) => n,
                    None => {
                        self.0.push(id);
                        self.0.len() - 1
                    }
                };
                out.push_str(&format!("<id {n}>"));
                i = end;
                continue;
            }
            let ch = text[i..].chars().next().expect("a character");
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }
}

/// `text` with the time of every log line (`2026-12-27T06:18:59+0200` at
/// the start of a line) replaced by `<time>`.
fn without_log_times(text: &str) -> String {
    let stamped = |line: &str| {
        let b = line.as_bytes();
        let shape = b"dddd-dd-ddTdd:dd:dd+dddd";
        b.len() >= shape.len()
            && shape.iter().zip(b).all(|(s, c)| match s {
                b'd' => c.is_ascii_digit(),
                b'+' => *c == b'+' || *c == b'-',
                other => c == other,
            })
    };
    text.split('\n')
        .map(|line| if stamped(line) { format!("<time>{}", &line[24..]) } else { line.to_string() })
        .collect::<Vec<_>>()
        .join("\n")
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Everything under `<home>/Recordings` after a run: each folder, each
/// audio file with its bytes' digest and its creation date, and every
/// other file with its text.
fn describe_library(home: &Path) -> Value {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut paths: Vec<PathBuf> = entries.map(|e| e.expect("an entry").path()).collect();
        paths.sort();
        for path in paths {
            out.push(path.clone());
            if path.is_dir() {
                walk(&path, out);
            }
        }
    }
    let home_text = home.to_string_lossy().to_string();
    let short = home_text.strip_prefix("/private").unwrap_or(&home_text).to_string();
    let clean = |text: &str| without_stamps(&text.replace(&home_text, "<HOME>").replace(&short, "<HOME>"));
    let root = home.join("Recordings");
    let mut all = Vec::new();
    walk(&root, &mut all);
    let mut tree = serde_json::Map::new();
    let mut ids = Ids::default();
    for path in all {
        let relative = clean(&path.strip_prefix(&root).expect("under the library").to_string_lossy());
        let entry = if path.is_dir() {
            json!("folder")
        } else {
            let bytes = std::fs::read(&path).expect("the file");
            let extension = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
            if ["wav", "caf", "m4a"].contains(&extension.as_str()) {
                let created = apple_av::files::creation_date(&path).map(|d| d.since_reference_date.to_bits());
                json!({ "size": bytes.len(), "sha256": sha256_hex(&bytes), "created": created })
            } else {
                match String::from_utf8(bytes) {
                    // Swift's `JSONEncoder` writes a line's keys in an order
                    // that changes from run to run: the lines are compared
                    // as the objects they are, with their lengths.
                    Ok(text) if extension == "jsonl" => {
                        let text = ids.replace(&clean(&text));
                        let lines: Vec<Value> = text
                            .split('\n')
                            .filter(|l| !l.is_empty())
                            .map(|l| json!({ "length": l.len(), "object": serde_json::from_str::<Value>(l).expect("a JSON line") }))
                            .collect();
                        json!({ "jsonl": lines, "endsWithNewline": text.ends_with('\n') })
                    }
                    Ok(text) => json!({ "text": ids.replace(&clean(&text)) }),
                    Err(e) => json!({ "sha256": sha256_hex(e.as_bytes()) }),
                }
            }
        };
        assert!(tree.insert(relative.clone(), entry).is_none(), "two entries named {relative}");
    }
    Value::Object(tree)
}

fn run_ops(bin: &Path, home: &Path) -> Value {
    let mut results = serde_json::Map::new();
    for case in op_cases() {
        prepare(home, case.prepare);
        let before = describe_library(home);
        let mut result = run(bin, home, &case.args);
        for stream in ["stdout", "stderr"] {
            result[stream] = json!(without_log_times(&without_stamps(result[stream].as_str().expect("text"))));
        }
        let after = describe_library(home);
        // The library as the run left it, when it changed anything.
        result["library"] = if after == before { json!("unchanged") } else { after };
        assert!(results.insert(case.name.to_string(), result).is_none(), "two cases named {}", case.name);
    }
    Value::Object(results)
}

fn ops_fixture_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli_ops.json")
}

/// `join` and `clean-echo` on fresh copies of the synthetic library: what
/// they print, their exit codes and the library they leave behind are the
/// Swift binary's. What is replaced before comparing: the temporary
/// home's path (`<HOME>`); the second a copy was written at, which is in
/// the new folder's name (`<now>`); the ids of the transcript lines, random
/// in every copy of the library (`<id N>`); the time at the start of a log
/// line on standard error (`<time>`). Transcript lines are compared as
/// JSON objects with their lengths (Swift orders their keys anew in each run).
#[test]
fn join_and_clean_echo_are_swifts() {
    let temp = tempfile::tempdir().expect("a temporary folder");
    let home = temp.path().canonicalize().expect("the home").join("home");
    let rust = run_ops(Path::new(RUST_BIN), &home);

    // Sanity: the runs did what their names say.
    assert_eq!(rust["join"]["status"], json!(64), "{}", rust["join"]);
    assert_eq!(rust["join shared folder"]["status"], json!(0), "{}", rust["join shared folder"]);
    assert_ne!(rust["join shared folder"]["library"], json!("unchanged"));
    assert_eq!(rust["join shared folder dry run"]["library"], json!("unchanged"));
    assert_eq!(rust["join split"]["status"], json!(0), "{}", rust["join split"]);
    assert_eq!(rust["clean one"]["status"], json!(0), "{}", rust["clean one"]);
    assert_ne!(rust["clean one"]["library"], json!("unchanged"));
    assert_eq!(rust["clean dry run"]["library"], json!("unchanged"));
    assert_eq!(rust["clean broken system track"]["status"], json!(1), "{}", rust["clean broken system track"]);
    assert_eq!(rust["clean several without all"]["status"], json!(64));

    let swift = swift_bin();
    if let Some(swift) = &swift {
        let live = run_ops(swift, &home);
        if std::env::var_os("UNTYPE_STUDIO_WRITE_FIXTURES").is_some() {
            let document = json!({ "zone": zone(), "results": live });
            std::fs::write(ops_fixture_path(), serde_json::to_string_pretty(&document).expect("JSON") + "\n")
                .expect("the fixture written");
        }
        assert_same("live Swift binary", &rust, &live);
    } else {
        eprintln!("cli: no Swift binary; compared with the committed fixture only");
    }

    let fixture: Value =
        serde_json::from_slice(&std::fs::read(ops_fixture_path()).expect("tests/fixtures/cli_ops.json")).expect("JSON");
    if fixture["zone"] == json!(zone()) {
        assert_same("committed Swift results", &rust, &fixture["results"]);
    } else {
        assert!(swift.is_some(), "the fixture is of zone {} and no Swift binary is here to compare with", fixture["zone"]);
        eprintln!("cli: the committed fixture is of zone {}; compared with the live Swift binary only", fixture["zone"]);
    }
}
