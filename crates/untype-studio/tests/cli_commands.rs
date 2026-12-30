//! The commands the Swift app does not have (`cli`), run as a script runs
//! them: the binary, on the synthetic library, in a temporary home. A
//! scripted server on 127.0.0.1 answers Ask. The commands that write the
//! app's preferences are tested in `cli/settings.rs`, in memory: macOS keeps
//! preferences by the account, not by the home given here.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ntakker_core::foundation::process_environment;
use ntakker_settings_ui::{SettingsFile, SharedSettingsStore};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_untype-studio");
const WEEKLY: &str = "Weekly sync-recording-2026-12-21-10-00";
const MIXED: &str = "recording-2026-12-18-14-30";

struct Studio {
    _temp: tempfile::TempDir,
    home: PathBuf,
    library: PathBuf,
}

struct Done {
    code: i32,
    out: String,
    err: String,
}

impl Studio {
    fn new() -> Studio {
        let temp = tempfile::tempdir().expect("a temporary folder");
        let home = temp.path().canonicalize().expect("the home").join("home");
        let library = common::build(&home);
        Studio { _temp: temp, home, library }
    }

    fn run_with(&self, bin: &Path, args: &[&str], input: &str) -> Done {
        let mut child = Command::new(bin)
            .args(args)
            .env_clear()
            .env("CFFIXED_USER_HOME", &self.home)
            .env("HOME", &self.home)
            .env("PATH", "/usr/bin:/bin")
            .current_dir(&self.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the binary runs");
        // A command that reads nothing may have ended already.
        let _ = child.stdin.take().expect("stdin").write_all(input.as_bytes());
        let out = child.wait_with_output().expect("the binary ends");
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8 output");
        Done { code: out.status.code().expect("an exit code"), out: text(out.stdout), err: text(out.stderr) }
    }

    fn run(&self, args: &[&str]) -> Done {
        self.run_with(Path::new(BIN), args, "")
    }

    fn json(&self, args: &[&str]) -> Value {
        let done = self.run(args);
        assert_eq!(done.code, 0, "{args:?}: {}", done.err);
        serde_json::from_str(&done.out).unwrap_or_else(|e| panic!("{args:?}: {e}\n{}", done.out))
    }

    /// The exit code and the message of a command that is refused.
    fn refused(&self, args: &[&str]) -> (i32, String) {
        let done = self.run(args);
        assert_ne!(done.code, 0, "{args:?}: {}", done.out);
        assert_eq!(done.out, "", "{args:?}: nothing on standard output");
        (done.code, done.err)
    }

    /// Every file of the library with its content.
    fn files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(folder: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(folder).expect("a folder") {
                let path = entry.expect("an entry").path();
                if path.is_dir() { walk(&path, out) } else { out.push((path.clone(), std::fs::read(&path).expect("a file"))) }
            }
        }
        let mut out = Vec::new();
        walk(&self.library, &mut out);
        out.sort();
        out
    }
}

fn texts(transcript: &Value) -> Vec<&str> {
    transcript["lines"].as_array().expect("lines").iter().map(|l| l["text"].as_str().expect("text")).collect()
}

#[test]
fn settings_are_set_from_outside() {
    let studio = Studio::new();
    let done = studio.run_with(Path::new(BIN), &["settings", "set", "ANTHROPIC_API_KEY", "--stdin"], "not-a-real-key\n");
    assert_eq!((done.code, done.out.contains("not-a-real-key")), (0, false), "{}", done.err);
    let several = r#"{"UNTYPE_STUDIO_ASK_PROVIDER": "anthropic", "UNTYPE_STUDIO_ASK_MODEL": "a-model", "UNTYPE_STUDIO_CALENDAR_COMMAND": null}"#;
    let done = studio.run_with(Path::new(BIN), &["settings", "apply"], several);
    assert_eq!(done.code, 0, "{}", done.err);
    let env = std::fs::read_to_string(studio.home.join(".tool-agents/untype-studio/.env")).expect(".env");
    assert!(env.contains("ANTHROPIC_API_KEY=not-a-real-key\n") && env.contains("UNTYPE_STUDIO_ASK_PROVIDER=anthropic\n"), "{env}");
    assert!(!env.contains("CALENDAR_COMMAND"), "{env}");
    let check = studio.json(&["settings", "check"]);
    let ready = |name: &str| {
        check["functions"].as_array().expect("functions").iter().find(|f| f["function"] == name).expect(name)["ready"].clone()
    };
    assert_eq!((ready("library"), ready("ask and minutes"), ready("calendar")), (json!(true), json!(true), json!(false)));
    assert_eq!((ready("retranscribe with cohere"), ready("retranscribe with gemini")), (json!(true), json!(false)));

    let library = studio.home.join("Recordings/Videos");
    studio.json(&["settings", "set", "UNTYPE_STUDIO_RECORDINGS_DIR", library.to_str().unwrap()]);
    assert_eq!(studio.json(&["list"])["recordings"].as_array().unwrap().len(), 2);
    assert_eq!(studio.refused(&["settings", "set", "UNTYPE_STUDIO_TRANSCRIBE", "cohere"]).0, 64);
    assert_eq!(studio.refused(&["settings", "get", "NOPE"]).0, 64);
    assert_eq!(studio.refused(&["settings", "set", "UNTYPE_STUDIO_ASK_MODEL"]).0, 64);
    // A file that cannot be read as settings is not written over.
    let path = studio.home.join(".tool-agents/untype-studio/.env");
    std::fs::write(&path, "this is not a setting\n").unwrap();
    assert_eq!(studio.refused(&["settings", "set", "UNTYPE_STUDIO_ASK_MODEL", "x"]).0, 78);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "this is not a setting\n");
}

/// The store of a running studio, and a command of another process.
#[test]
fn a_running_studio_takes_the_settings_over() {
    let studio = Studio::new();
    let mut store = SharedSettingsStore::new(SettingsFile::in_home(&studio.home));
    let events = store.watch_events().expect("the file is watched");
    let name = "UNTYPE_STUDIO_ASK_MODEL";
    // Ask reads the environment of the process.
    let mut follow = |expected: Option<&str>| {
        let end = Instant::now() + Duration::from_secs(10);
        while store.string(name).as_deref() != expected && Instant::now() < end {
            if let Some(event) = events.wait(Duration::from_millis(200)) {
                store.handle_watch_event(event);
            }
        }
        assert_eq!(store.string(name).as_deref(), expected);
        assert_eq!(process_environment().get(name).map(String::as_str), expected);
    };
    studio.json(&["settings", "set", name, "a-model"]);
    follow(Some("a-model"));
    studio.json(&["settings", "unset", name]);
    follow(None);
}

#[test]
fn help_and_errors() {
    let studio = Studio::new();
    for args in [&["cut", "--help"][..], &["settings", "--help"], &["--help"], &["-h"]] {
        let done = studio.run(args);
        assert_eq!((done.code, done.err.as_str()), (0, ""), "{args:?}");
        assert!(done.out.starts_with("usage: untype-studio "), "{args:?}: {}", done.out);
    }
    let version = studio.json(&["--version"]);
    assert!(version["version"].is_string());
    let (code, message) = studio.refused(&["cut", MIXED]);
    assert_eq!((code, message.as_str()), (64, "untype-studio: cut needs --remove, --silence or --remove-echo\n"));
    let (code, message) = studio.refused(&["cut"]);
    assert!(code == 64 && message.contains("an argument is missing") && message.contains("--in-place"), "{message}");
    // Through a link, as from a folder of the PATH.
    let link = studio.home.join("studio");
    std::os::unix::fs::symlink(BIN, &link).unwrap();
    assert_eq!(studio.run_with(&link, &["list", "--name", "SYNC"], "").out, studio.run(&["list", "--name", "SYNC"]).out);
}

#[test]
fn recordings_are_found_and_read() {
    let studio = Studio::new();
    let before = studio.files();
    let all = studio.json(&["list"]);
    assert_eq!(all["recordings"].as_array().unwrap().len(), 10);
    let count = |args: &[&str]| studio.json(args)["recordings"].as_array().unwrap().len();
    assert_eq!(count(&["list", "--kind", "video"]), 2);
    assert_eq!(count(&["list", "--from", "2026-12-18", "--to", "2026-12-21"]), 2);
    // One recording by its id, its folder, its name and its stem.
    let id = all["recordings"][0]["id"].as_str().unwrap();
    let folder = studio.library.join(WEEKLY);
    for name in [id, folder.to_str().unwrap(), WEEKLY, "recording-2026-12-21-10-00"] {
        assert_eq!(studio.json(&["info", name])["id"], id, "{name}");
    }
    let (code, message) = studio.refused(&["info", studio.library.join("Loose").to_str().unwrap()]);
    assert!(code == 64 && message.contains("holds 2 recordings") && message.contains("Loose/interview-b"), "{message}");
    assert_eq!(studio.refused(&["info", "Weekly"]).0, 1, "a part of a name is not enough");

    let info = studio.json(&["info", WEEKLY]);
    assert_eq!((&info["durationSeconds"], &info["meeting"]["subject"]), (&json!(3), &json!("Weekly sync")));
    let transcript = studio.json(&["transcript", WEEKLY]);
    assert_eq!(texts(&transcript).len(), 3);
    assert_eq!(texts(&studio.json(&["transcript", WEEKLY, "--speaker", "Speaker 2"])), ["The budget review moved to Thursday."]);
    let planning = "recording-2026-12-03-09-15";
    assert_eq!(texts(&studio.json(&["transcript", planning])).len(), 2);
    assert_eq!(texts(&studio.json(&["transcript", planning, "--transcript", "whisper"])), ["Planning starts with the budget."]);
    assert_eq!(studio.refused(&["transcript", planning, "--transcript", "none"]).0, 64);
    let text = studio.run(&["transcript", MIXED, "--text"]).out;
    assert!(text.contains("[00:03]") && text.contains("Η επόμενη συνάντηση"), "{text}");
    let hits = studio.json(&["search", "προυπολογισμο"]);
    assert_eq!(hits["hits"].as_array().unwrap().len(), 1, "case and accents do not matter");
    let minutes = studio.run(&["minutes", "show", WEEKLY, "--text"]).out;
    assert!(minutes.starts_with("# Weekly sync decisions"), "{minutes}");
    assert!(studio.files() == before, "nothing was changed");
}

#[test]
fn what_is_known_about_a_recording_is_changed() {
    let studio = Studio::new();
    let speakers = studio.json(&["speakers", WEEKLY, "--rename", "Speaker 1=Ada = A", "--rename", "Speaker 2=Ben"]);
    assert_eq!(speakers["speakers"][0]["name"], "Ada = A");
    studio.json(&["speakers", WEEKLY, "--rename", "Speaker 2="]);
    assert_eq!(studio.refused(&["speakers", WEEKLY, "--rename", "Nobody=X"]).0, 64);
    let timing = studio.json(&["timing", WEEKLY, "--offset", "-1.5", "--echo-delay", "122"]);
    assert_eq!(timing["timing"], json!({"offsetSeconds": -1.5, "echoDelay": 120}));
    assert_eq!(studio.refused(&["timing", WEEKLY, "--echo-delay", "500"]).0, 64);
    let info = studio.json(&["info", WEEKLY]);
    assert_eq!(info["speakers"][0]["name"], "Ada = A");
    assert_ne!(info["speakers"][1]["name"], "Ben");
    assert_eq!(info["meeting"]["id"], "evt-weekly", "the rest stays");

    studio.json(&["meeting", "unlink", WEEKLY]);
    assert_eq!(studio.json(&["info", WEEKLY]).get("meeting"), None);
    assert_eq!(studio.refused(&["meeting", "link", WEEKLY, "--event", "nope"]).0, 1);
    studio.json(&["meeting", "link", WEEKLY, "--best"]);
    assert_eq!(studio.json(&["info", WEEKLY])["meeting"]["attendees"], json!(["Ben Example"]));

    let id = studio.json(&["transcript", MIXED])["lines"][1]["id"].as_str().unwrap().to_string();
    let line = studio.json(&["line", MIXED, "--id", &id, "--text", " Διορθωμένη γραμμή. "]);
    assert_eq!(line["before"], "Η επόμενη συνάντηση είναι την Πέμπτη.");
    assert_eq!(texts(&studio.json(&["transcript", MIXED]))[1], "Διορθωμένη γραμμή.");
    assert!(studio.library.join(MIXED).join(format!("{MIXED}.transcript.jsonl.orig")).exists());

    // A studio.json that cannot be read is not written over.
    let broken = studio.library.join(MIXED).join(format!("{MIXED}.studio.json"));
    std::fs::write(&broken, "{broken").unwrap();
    assert_eq!(studio.refused(&["timing", MIXED, "--offset", "1"]).0, 1);
    assert_eq!(std::fs::read_to_string(&broken).unwrap(), "{broken");
}

#[test]
fn recordings_are_renamed() {
    let studio = Studio::new();
    let before = studio.files();
    let plan = studio.json(&["rename", WEEKLY, "--after", "minutes", "--dry-run"]);
    assert_eq!(plan["name"], "Weekly sync decisions-recording-2026-12-21-10-00");
    assert!(studio.files() == before, "a dry run renames nothing");
    let done = studio.json(&["rename", WEEKLY, "--after", "minutes"]);
    assert_eq!(studio.json(&["info", done["id"].as_str().unwrap()])["name"], plan["name"]);
    assert_eq!(studio.refused(&["rename", MIXED, "--to", plan["name"].as_str().unwrap()]).0, 1, "the name is taken");
    assert_eq!(studio.refused(&["rename", MIXED, "--after", "minutes"]).0, 1);
    let part = "recording-2026-11-30-09-00.part01";
    assert_eq!(studio.json(&["rename", part, "--to", "Hiring", "--dry-run"])["renamesWholeSession"], true);
    // A recording outside the library is read, not renamed.
    let videos = studio.library.join("Videos");
    let path = studio.library.join(MIXED);
    let (code, _) =
        studio.refused(&["rename", path.to_str().unwrap(), "--to", "X", "--library", videos.to_str().unwrap()]);
    assert_eq!(code, 1);
}

#[test]
fn copies_are_made_and_the_original_stays() {
    let studio = Studio::new();
    let before = studio.files();
    let dry = studio.json(&["cut", WEEKLY, "--remove", "0:01-0:02", "--silence", "mic:all", "--dry-run"]);
    assert_eq!((&dry["resultSeconds"], dry.get("copy")), (&json!(2), None));
    assert!(studio.files() == before, "a dry run writes nothing");
    let duration = |outcome: &Value| studio.json(&["info", outcome["id"].as_str().unwrap()])["durationSeconds"].clone();
    let cut = studio.json(&["cut", WEEKLY, "--remove", "0:01-0:02", "--silence", "mic:0-0.5"]);
    assert_eq!((duration(&cut["copy"]), &cut["copy"]["removedSeconds"]), (json!(2), &json!(1)));
    let extract = studio.json(&["extract", WEEKLY, "--range", "1-2.5", "--track", "system"]);
    assert_eq!(duration(&extract["copy"]), 1.5);
    let info = studio.json(&["info", extract["copy"]["id"].as_str().unwrap()]);
    assert_eq!(info["tracks"].as_array().unwrap().len(), 1);
    let split = studio.json(&["split-channels", WEEKLY]);
    for side in ["microphone", "system"] {
        assert_eq!(duration(&split[side]), 3, "{side}");
    }
    let clean = studio.json(&["cut", WEEKLY, "--remove-echo"]);
    assert_eq!(duration(&clean["copy"]), 3);
    let joined = studio.json(&["join-recordings", WEEKLY, "recording-2026-12-03-09-15"]);
    assert_eq!((duration(&joined["joined"]), &joined["joined"]["lines"]), (json!(5), &json!(5)));
    assert_eq!(studio.refused(&["join-recordings", MIXED, MIXED]).0, 64);
    assert_eq!(studio.refused(&["join-recordings", MIXED]).0, 64);
    assert_eq!(studio.refused(&["join-recordings", MIXED, WEEKLY]).0, 1, "their tracks are not the same");
    let after = studio.files();
    assert!(before.iter().all(|file| after.contains(file)), "the original is not changed");

    for wrong in [
        &["cut", WEEKLY, "--remove", "5-6"][..],
        &["cut", WEEKLY, "--remove", "2-1"],
        &["cut", WEEKLY, "--remove-echo", "--in-place"],
        &["cut", WEEKLY, "--silence", "left:all"],
        &["extract", WEEKLY],
    ] {
        assert_eq!(studio.refused(wrong).0, 64, "{wrong:?}");
    }
    assert_eq!(studio.refused(&["split-channels", MIXED]).0, 1, "it has one track");
    assert_eq!(studio.refused(&["extract", MIXED, "--track", "mic"]).0, 1);
}

#[test]
fn what_would_go_to_the_trash_is_said_first() {
    let studio = Studio::new();
    let before = studio.files();
    let trash = studio.json(&["trash", WEEKLY, "--dry-run"]);
    assert_eq!(trash["items"], json!([studio.library.join(WEEKLY)]));
    let one = studio.json(&["trash", studio.library.join("Loose/interview-a").to_str().unwrap(), "--dry-run"]);
    assert_eq!(one["items"].as_array().unwrap().len(), 2, "the other recording of the folder stays");
    let track = studio.json(&["remove-track", WEEKLY, "--track", "mic", "--dry-run"]);
    assert_eq!(track["items"].as_array().unwrap().len(), 1);
    studio.json(&["minutes", "delete", WEEKLY, "--dry-run"]);
    studio.json(&["cut", WEEKLY, "--remove", "0-1", "--in-place", "--dry-run"]);
    assert!(studio.files() == before);
    // One that is being recorded is left alone.
    let mic = studio.library.join(WEEKLY).join("recording-2026-12-21-10-00.mic.wav");
    std::fs::File::options().write(true).open(&mic).unwrap().set_modified(std::time::SystemTime::now()).unwrap();
    for args in [
        &["trash", WEEKLY][..],
        &["remove-track", WEEKLY, "--track", "mic"],
        &["cut", WEEKLY, "--silence", "mic:all", "--in-place"],
        &["cut", WEEKLY, "--remove", "0-1", "--in-place"],
    ] {
        assert_eq!(studio.refused(args).0, 1, "{args:?}");
    }
    assert!(studio.files() == before);
}

/// Answers each request with `answer`; gives back what was asked.
fn ask_server(answers: Vec<&'static str>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let base = format!("http://{}", listener.local_addr().expect("the address"));
    let served = std::thread::spawn(move || {
        let mut asked = Vec::new();
        for answer in answers {
            let (stream, _) = listener.accept().expect("a request");
            let mut reader = BufReader::new(stream);
            let (mut line, mut length) = (String::new(), 0);
            while reader.read_line(&mut line).expect("a header") > 2 {
                if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().expect("a length");
                }
                line.clear();
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).expect("the body");
            asked.push(String::from_utf8(body).expect("UTF-8"));
            let event = json!({"choices": [{"index": 0, "delta": {"content": answer}}]});
            let text = format!("data: {event}\n\ndata: [DONE]\n\n");
            write!(
                reader.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            )
            .expect("the answer");
        }
        asked
    });
    (base, served)
}

#[test]
fn ask_and_minutes() {
    let studio = Studio::new();
    assert_eq!(studio.refused(&["ask", WEEKLY, "What?"]).0, 78, "no provider is configured");
    let (base, served) = ask_server(vec!["It moved to Thursday.", "# System side\n\nThe review moved."]);
    studio.json(&["settings", "set", "UNTYPE_STUDIO_ASK_PROVIDER", "mlx"]);
    studio.json(&["settings", "set", "UNTYPE_STUDIO_ASK_MODEL", "a-model"]);
    studio.json(&["settings", "set", "MLX_BASE_URL", &format!("{base}/v1")]);
    let answer = studio.json(&["ask", WEEKLY, "When is the review?"]);
    assert_eq!((&answer["answer"], &answer["model"]), (&json!("It moved to Thursday."), &json!("a-model")));
    let saved = std::fs::read_to_string(answer["savedIn"].as_str().unwrap()).unwrap();
    assert!(saved.contains("## When is the review?") && saved.contains("It moved to Thursday."), "{saved}");
    let minutes = studio.json(&["minutes", "write", WEEKLY, "--scope", "system", "--language", "Greek"]);
    assert!(minutes["minutes"].as_str().unwrap().starts_with("# System side"));
    assert_eq!(studio.json(&["minutes", "show", WEEKLY, "--scope", "system"])["minutes"], minutes["minutes"]);
    assert!(studio.run(&["minutes", "show", WEEKLY, "--text"]).out.starts_with("# Weekly sync decisions"), "the others stay");
    let asked = served.join().unwrap();
    assert!(asked[0].contains("roadmap") && asked[0].contains("When is the review?"));
    assert!(asked[1].contains("Greek") && asked[1].contains("budget review") && !asked[1].contains("roadmap"), "{}", asked[1]);

    assert_eq!(studio.refused(&["minutes", "write", MIXED, "--scope", "system"]).0, 1, "its lines are of one side");
    assert_eq!(studio.refused(&["ask", "recording-2026-11-12-16-45", "What?"]).0, 1, "it has no transcript");
    // The server is gone: an error, and no minutes.
    assert_eq!(studio.refused(&["minutes", "write", MIXED]).0, 1);
    assert_eq!(studio.refused(&["minutes", "show", MIXED]).0, 1);
}

#[test]
fn retranscription_is_refused_before_it_starts() {
    let studio = Studio::new();
    let before = studio.files();
    assert_eq!(studio.refused(&["retranscribe", WEEKLY, "--provider", "soniox"]).0, 64);
    assert_eq!(studio.refused(&["retranscribe", WEEKLY, "--provider", "gemini"]).0, 78, "no key");
    assert_eq!(studio.refused(&["retranscribe", WEEKLY, "--provider", "cohere", "--languages", "xx"]).0, 64);
    assert!(studio.files() == before);
    let models = studio.json(&["models", "list"]);
    assert_eq!(models["models"][0]["id"], "cohere");
    assert_eq!(models["models"][0]["downloaded"], false, "not in this home");
    assert_eq!(studio.refused(&["models", "download", "parakeet"]).0, 64);
}
