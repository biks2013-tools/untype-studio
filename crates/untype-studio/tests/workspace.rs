//! The open recording's models on the synthetic library: the workspace
//! (entries, speakers, waveforms, filters, edits, cuts, copies, Ask,
//! minutes, re-transcription), the player wrapper on an offline engine,
//! and the store's operations on the open recording (silence, tracks,
//! cuts in place, join, echo-free copies, minutes jobs).
//!
//! Nothing of the user's is used: the settings file and the library are in
//! a temporary home, preferences in throwaway stores in memory, the engine renders
//! offline, Ask and minutes talk to a scripted server on 127.0.0.1, and the
//! re-transcription provider is the core's fake. What the operations move
//! to the Trash carries a name of its own and is removed again.

mod common;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use apple_av::{AudioFormat, PcmBuffer};
use gpui::{AppContext, Entity, TestAppContext};
use ntakker_core::foundation::date as nfdate;
use ntakker_core::{FakeTranscriptionProvider, JSONLTranscriptReader, SourceTag, TranscriptionOptions, Uuid};
use ntakker_settings_ui::{SettingsFile, SharedSettingsStore, UserDefaults};
use untype_studio::model::library_store::{LibraryDefaults, LibraryStore, MinutesRowState, RenameSource};
use untype_studio::views::library_sidebar::LibrarySidebar;
use untype_studio::model::player_controller::{PlayerController, PlayerKeys};
use untype_studio::model::recording_workspace::RecordingWorkspace;
use untype_studio::model::studio_environment::{PlayerEngine, StudioEnvironment};
use untype_studio::untype_studio_app::PlaybackKeyTarget;
use untype_studio::views::inspector_pane::{InspectorPane, MinutesPanel, RetranscribePanel, Tab};
use untype_studio::views::join_view::JoinView;
use untype_studio::views::recording_detail_view::RecordingDetailView;
use untype_studio::views::transcript_pane::TranscriptPane;
use untype_studio_kit::ask::minutes_scope::MinutesScope;
use untype_studio_kit::audio::echo_processor::{Adaptation, EchoFilterSettings, Suppression};
use untype_studio_kit::cutting::cut_plan::CutRange;
use untype_studio_kit::library::recording::{AudioTrackRole, Recording};
use untype_studio_kit::library::cloud::Cloud;
use untype_studio_kit::transcript::studio_metadata::StudioMetadata;

const RATE: f64 = 16_000.0;

// MARK: - Fixture

/// A throwaway preferences store.
struct Suite {
    defaults: UserDefaults,
}

impl Suite {
    /// In memory: a named suite always leaves a file in `~/Library/Preferences`.
    fn new(_what: &str) -> Suite {
        Suite { defaults: UserDefaults::in_memory() }
    }
}

struct Fixture {
    _temp: tempfile::TempDir,
    home: PathBuf,
    library: PathBuf,
    standard: Suite,
    ask: HashMap<String, String>,
    settings: Option<Entity<SharedSettingsStore>>,
    cloud: Cloud,
}

impl Fixture {
    fn new() -> Fixture {
        let temp = tempfile::tempdir().expect("a temporary folder");
        let home = temp.path().canonicalize().expect("the home").join("home");
        let library = common::build(&home);
        Fixture { _temp: temp, home, library, standard: Suite::new("workspace"), ask: HashMap::new(), settings: None, cloud: Cloud::system() }
    }

    /// Ask and the minutes go to `server` as an OpenAI-compatible provider.
    fn asking(mut self, server: &AskServer) -> Fixture {
        self.ask = HashMap::from([
            ("UNTYPE_STUDIO_ASK_PROVIDER".to_string(), "openai".to_string()),
            ("OPENAI_API_KEY".to_string(), "sk-test".to_string()),
            ("OPENAI_BASE_URL".to_string(), format!("{}/v1", server.base)),
            ("UNTYPE_STUDIO_ASK_MODEL".to_string(), "test-model".to_string()),
        ]);
        self
    }

    fn environment(&self) -> StudioEnvironment {
        let ask = self.ask.clone();
        StudioEnvironment {
            player_engine: PlayerEngine::Offline { sample_rate: RATE, channels: 1, maximum_frame_count: 4_096 },
            listens: false,
            ask_environment: Arc::new(move || ask.clone()),
            make_provider: Arc::new(|id, languages, _| {
                if id != "fake" {
                    return Err(format!("no test provider is named {id}").into());
                }
                Ok((
                    Box::new(FakeTranscriptionProvider::new(vec!["a line from the fake provider".to_string()])),
                    TranscriptionOptions::new("fake", None, None, languages.to_vec(), None, None),
                ))
            }),
            echo_settings: Arc::new(|| EchoFilterSettings::STANDARD),
            cloud: self.cloud.clone(),
        }
    }

    /// The store on the scanned library.
    fn store(&mut self, cx: &mut TestAppContext) -> Entity<LibraryStore> {
        let defaults = LibraryDefaults { standard: self.standard.defaults.clone(), ntakker_suites: vec![None, None] };
        let home = self.home.clone();
        let environment = self.environment();
        let (store, settings) = cx.update(|cx| {
            let settings = cx.new(|_| SharedSettingsStore::new(SettingsFile::in_home(home)));
            (LibraryStore::install_with(defaults, settings.clone(), environment, cx), settings)
        });
        self.settings = Some(settings);
        store.update(cx, |store, cx| store.rescan(cx)).detach();
        cx.run_until_parked();
        store
    }

    /// A split recording of its own in the library, named like no other
    /// (so what an operation moves to the Trash can be found there):
    /// 3 s of microphone and system audio, three lines, minutes.
    fn unique_split(&self) -> Unique {
        let stem = format!("t{}", Uuid::new().uuid_string().replace('-', "").to_lowercase());
        let folder = self.library.join(&stem);
        std::fs::create_dir_all(&folder).expect("the folder");
        let from = self.library.join("Weekly sync-recording-2026-12-21-10-00");
        let at = common::local(2026, 9, 1, 10, 0);
        for (suffix, source) in [
            ("mic.wav", "recording-2026-12-21-10-00.mic.wav"),
            ("system.wav", "recording-2026-12-21-10-00.system.wav"),
            ("minutes.md", "recording-2026-12-21-10-00.minutes.md"),
        ] {
            let to = folder.join(format!("{stem}.{suffix}"));
            std::fs::copy(from.join(source), &to).expect("a copy");
            if suffix.ends_with("wav") {
                common::set_created(&to, at);
            }
        }
        common::transcript(
            &folder.join(format!("{stem}.transcript.jsonl")),
            at,
            &[
                (0.2, "Speaker 1", SourceTag::Microphone, "The first line of the unique recording."),
                (1.2, "Speaker 2", SourceTag::System, "The second line, from the other side."),
                (2.2, "Speaker 1", SourceTag::Microphone, "The third line closes it."),
            ],
        );
        Unique { stem, folder }
    }
}

struct Unique {
    stem: String,
    folder: PathBuf,
}

impl Unique {
    fn file(&self, suffix: &str) -> PathBuf {
        self.folder.join(format!("{}.{suffix}", self.stem))
    }

    /// Removes from the Trash the files of this recording an operation
    /// moved there; returns their names (sorted).
    fn empty_trash(&self) -> Vec<String> {
        let trash = common::account_home().join(".Trash");
        let mut found = Vec::new();
        for suffix in [
            "mic.wav",
            "system.wav",
            "transcript.jsonl",
            "transcript.jsonl.orig",
            "studio.json",
            "minutes.md",
            "mic.minutes.md",
            "system.minutes.md",
            "studio-qa.md",
        ] {
            let name = format!("{}.{suffix}", self.stem);
            let path = trash.join(&name);
            if path.is_file() {
                std::fs::remove_file(&path).expect("the test's file removed from the Trash");
                found.push(name);
            }
        }
        // A folder is not expected; were one moved, it goes too.
        let folder = trash.join(&self.stem);
        if folder.is_dir() {
            std::fs::remove_dir_all(&folder).expect("the test's folder removed from the Trash");
            found.push(self.stem.clone());
        }
        found.sort();
        found
    }
}

fn id_of(store: &Entity<LibraryStore>, cx: &mut TestAppContext, name: &str) -> String {
    recording(store, cx, name).id()
}

fn recording(store: &Entity<LibraryStore>, cx: &mut TestAppContext, name: &str) -> Recording {
    store.read_with(cx, |store, _| {
        store
            .recordings()
            .iter()
            .find(|r| r.display_name().contains(name))
            .unwrap_or_else(|| {
                panic!("no recording named {name} in {:?}", store.recordings().iter().map(|r| r.display_name()).collect::<Vec<_>>())
            })
            .clone()
    })
}

/// Select the recording named `name` and wait until it is loaded.
fn open(store: &Entity<LibraryStore>, cx: &mut TestAppContext, name: &str) -> Entity<RecordingWorkspace> {
    let id = id_of(store, cx, name);
    store.update(cx, |store, cx| store.set_selected_id(Some(id), cx));
    cx.run_until_parked();
    let ws = store.read_with(cx, |store, _| store.workspace().cloned()).expect("a workspace");
    ws.read_with(cx, |ws, _| assert!(ws.is_loaded(), "the workspace is loaded"));
    ws
}

fn player(ws: &Entity<RecordingWorkspace>, cx: &mut TestAppContext) -> Entity<PlayerController> {
    ws.read_with(cx, |ws, _| ws.player().clone())
}

fn names(store: &Entity<LibraryStore>, cx: &mut TestAppContext) -> Vec<String> {
    store.read_with(cx, |store, _| store.recordings().iter().map(|r| r.display_name()).collect())
}

fn texts(ws: &Entity<RecordingWorkspace>, cx: &mut TestAppContext) -> Vec<String> {
    ws.read_with(cx, |ws, _| ws.entries().iter().map(|e| e.segment.text.clone()).collect())
}

/// The 16-bit samples of a WAV the fixtures or the kit wrote.
fn samples(path: &Path) -> Vec<i16> {
    let bytes = std::fs::read(path).expect("the audio file");
    let data = bytes.windows(4).position(|w| w == b"data").expect("a data chunk") + 8;
    bytes[data..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}

// MARK: - The scripted Ask server

enum Reply {
    /// A streamed answer: `first` at once, `rest` when the test lets go.
    Stream { first: Vec<&'static str>, rest: Vec<&'static str> },
    /// A complete response with this status line and body.
    Status(&'static str, &'static str),
}

/// A local OpenAI-compatible endpoint that serves one connection per
/// reply, in order (the technique of `crates/ntakker-asking/tests`).
struct AskServer {
    base: String,
    released: Arc<(Mutex<usize>, Condvar)>,
    bodies: Arc<Mutex<Vec<String>>>,
}

impl AskServer {
    fn start(replies: Vec<Reply>) -> AskServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        let base = format!("http://{}", listener.local_addr().expect("the address"));
        let released = Arc::new((Mutex::new(0usize), Condvar::new()));
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let (gate, seen) = (released.clone(), bodies.clone());
        std::thread::spawn(move || {
            for (index, reply) in replies.into_iter().enumerate() {
                let Ok((mut stream, _)) = listener.accept() else { return };
                let Some(body) = read_request(&mut stream) else { continue };
                seen.lock().unwrap().push(body);
                match reply {
                    Reply::Status(status, body) => {
                        let _ = stream.write_all(
                            format!(
                                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                                body.len()
                            )
                            .as_bytes(),
                        );
                    }
                    Reply::Stream { first, rest } => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\n\r\n",
                        );
                        for piece in first {
                            let _ = stream.write_all(&chunk(piece));
                            let _ = stream.flush();
                        }
                        let (count, changed) = &*gate;
                        let mut count = count.lock().unwrap();
                        while *count <= index {
                            count = changed.wait(count).unwrap();
                        }
                        drop(count);
                        for piece in rest {
                            let _ = stream.write_all(&chunk(piece));
                            let _ = stream.flush();
                        }
                        let _ = stream.write_all(&chunk_bytes(b"data: [DONE]\n\n"));
                        let _ = stream.write_all(b"0\r\n\r\n");
                    }
                }
            }
        });
        AskServer { base, released, bodies }
    }

    /// Let every answer up to the `count`-th finish.
    fn release(&self, count: usize) {
        let (released, changed) = &*self.released;
        *released.lock().unwrap() = count;
        changed.notify_all();
    }

    fn bodies(&self) -> Vec<String> {
        self.bodies.lock().unwrap().clone()
    }
}

impl Drop for AskServer {
    fn drop(&mut self) {
        self.release(usize::MAX);
    }
}

fn read_request(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut data = Vec::new();
    let mut buffer = [0u8; 65_536];
    let head_end = loop {
        if let Some(index) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break index;
        }
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(n) => data.extend_from_slice(&buffer[..n]),
        }
    };
    let head = String::from_utf8_lossy(&data[..head_end]).to_lowercase();
    let length: usize = head
        .split("\r\n")
        .find_map(|line| line.strip_prefix("content-length:"))
        .map(|v| v.trim().parse().expect("a length"))
        .unwrap_or(0);
    while data.len() < head_end + 4 + length {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(n) => data.extend_from_slice(&buffer[..n]),
        }
    }
    Some(String::from_utf8_lossy(&data[head_end + 4..]).into_owned())
}

/// One OpenAI stream event carrying `text`, as an HTTP chunk.
fn chunk(text: &str) -> Vec<u8> {
    let event = format!(
        "data: {}\n\n",
        serde_json::json!({ "choices": [{ "delta": { "content": text } }] })
    );
    chunk_bytes(event.as_bytes())
}

fn chunk_bytes(data: &[u8]) -> Vec<u8> {
    let mut out = format!("{:x}\r\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
    out
}

/// Apply what the minutes jobs' workers have sent until `done` (they run
/// on their own threads).
fn pump_until(store: &Entity<LibraryStore>, cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let jobs = store.read_with(cx, |store, _| store.minutes_jobs().clone());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        jobs.update(cx, |jobs, cx| {
            jobs.pump(cx);
        });
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

// MARK: - Load

#[gpui::test]
fn a_split_recording_loads_entries_speakers_and_waveforms(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let at = common::local(2026, 12, 21, 10, 0);
    ws.read_with(cx, |ws, cx| {
        assert_eq!(ws.recording().display_name(), "Weekly sync-recording-2026-12-21-10-00");
        assert_eq!(ws.metadata_error(), None);
        assert_eq!(ws.audio_start(), at);
        assert_eq!(ws.duration(), 3.0);
        assert!(ws.can_remove_echo() && ws.can_silence());
        assert!(!ws.has_edits());
        assert_eq!(ws.documents().len(), 1);
        assert_eq!(ws.visible_transcripts().len(), 1);

        // The lines, placed on the timeline.
        let entries = ws.entries();
        assert_eq!(entries.iter().map(|e| e.start).collect::<Vec<_>>(), [0.5, 2.5, 5.0]);
        assert_eq!(entries[1].segment.text, "The budget review moved to Thursday.");
        assert_eq!(entries[0].end, 2.5);
        assert_eq!(ws.shown_entries().len(), 3);
        assert_eq!(ws.active_entry_id_at(0.0), None);
        assert_eq!(ws.active_entry_id_at(0.5), Some(entries[0].id()));
        assert_eq!(ws.active_entry_id_at(2.6), Some(entries[1].id()));
        assert_eq!(ws.active_entry_id_at(12.9), Some(entries[2].id()));
        assert_eq!(ws.active_entry_id_at(15.1), None, "8 s after the last line's end nothing is active");
        assert_eq!(ws.active_entry_id(cx), None, "the player is at 0");

        // Speakers.
        let speakers = ws.speakers();
        assert_eq!(
            speakers.iter().map(|s| (s.key.as_str(), s.raw.as_deref(), s.label.as_str(), s.count, s.first)).collect::<Vec<_>>(),
            [("Speaker 1", Some("Speaker 1"), "Speaker Speaker 1", 2, 0.5), ("Speaker 2", Some("Speaker 2"), "Speaker Speaker 2", 1, 2.5)]
        );
        assert_eq!(ws.speaker_key(&entries[1].segment), "Speaker 2");
        assert_eq!(ws.speaker_label(&entries[1].segment), "Speaker Speaker 2");
        let text = ws.transcript_text();
        assert!(text.contains("The budget review moved to Thursday."), "{text}");

        // The waveform and the two lanes.
        assert_eq!(ws.waveform().peaks.len(), 2_400);
        assert_eq!(ws.waveform().duration, 3.0);
        assert!(ws.waveform().peaks.iter().any(|p| *p > 0.1));
        let lanes = ws.channel_waveforms();
        assert_eq!(lanes.keys().copied().collect::<HashSet<_>>(), HashSet::from([AudioTrackRole::Microphone, AudioTrackRole::System]));
        assert_eq!(lanes[&AudioTrackRole::System].peaks.len(), 2_400);

        // The linked meeting and the minutes on disk.
        assert_eq!(ws.metadata().meeting.as_ref().map(|m| m.subject.as_str()), Some("Weekly sync"));
        assert_eq!(ws.minutes_scope, MinutesScope::Whole);
        assert!(ws.has_minutes(MinutesScope::Whole));
        assert!(!ws.has_minutes(MinutesScope::Microphone));
        assert!(ws.minutes(cx).starts_with("# Weekly sync decisions"));
        assert!(!ws.minutes_generating(cx));
        assert_eq!(ws.minutes_error(cx), None);
        assert_eq!(ws.minutes_scopes(), MinutesScope::ALL_CASES.to_vec(), "lines of both channels");
        assert_eq!(ws.minutes_entries().len(), 3);
        assert_eq!(ws.exchanges().len(), 0);
        assert!(ws.follow_playback);

        // The player.
        let player = ws.player().read(cx);
        assert_eq!(player.duration(), 3.0);
        assert_eq!(player.load_error(), None);
        assert!(player.can_filter_echo());
        assert!(!player.is_playing());
        assert!(player.timer_is_running());
        assert_eq!(player.echo_settings(), EchoFilterSettings::STANDARD);
    });
    ws.update(cx, |ws, _| {
        ws.minutes_scope = MinutesScope::Microphone;
        assert_eq!(ws.minutes_entries().len(), 2);
        assert!(ws.minutes_url().to_string_lossy().ends_with("recording-2026-12-21-10-00.mic.minutes.md"));
    });

    // The detail column's view over it: what the header and the pickers say.
    ws.read_with(cx, |ws, _| {
        assert_eq!(RecordingDetailView::header_kind(ws), "mic + system");
        assert_eq!(RecordingDetailView::header_lines(ws.entries().len()), format!("{} lines", ws.entries().len()));
        let items = RecordingDetailView::transcript_picker_items(ws);
        assert_eq!(items.len(), ws.recording().transcripts.len());
        assert!(items.iter().any(|(_, on, _)| *on), "a transcript is shown");
    });
}

// MARK: - The detail view (RecordingDetailView, TranscriptPane)

fn detail(
    window: gpui::WindowHandle<Blank>,
    store: &Entity<LibraryStore>,
    ws: &Entity<RecordingWorkspace>,
    defaults: &UserDefaults,
    cx: &mut TestAppContext,
) -> Entity<RecordingDetailView> {
    let (store, ws, defaults) = (store.clone(), ws.clone(), defaults.clone());
    window
        .update(cx, |_, window, cx| cx.new(|cx| RecordingDetailView::with_defaults(ws, store, defaults, window, cx)))
        .expect("the window")
}

#[gpui::test]
fn the_inspector_width_is_clamped_stored_and_restored(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let suite = Suite::new("detail-width");
    let window = panel_window(cx);

    // Nothing stored: the standard width.
    assert_eq!(RecordingDetailView::stored_inspector_width(&suite.defaults), 390.);
    let view = detail(window, &store, &ws, &suite.defaults, cx);
    view.read_with(cx, |view, _| assert_eq!(view.inspector_width(), 390.));

    // A drag to the left widens the inspector by the translation, from the
    // width it had when the drag began; the transcript keeps 380 pt.
    view.update(cx, |view, cx| view.resize_dragged(-40., 390., 879., cx));
    view.read_with(cx, |view, _| assert_eq!(view.inspector_width(), 430.));
    view.update(cx, |view, cx| view.resize_dragged(-90., 430., 879., cx));
    view.read_with(cx, |view, _| assert_eq!(view.inspector_width(), 480., "from the drag's start, not from the last width"));
    view.update(cx, |view, cx| view.resize_dragged(-500., 480., 879., cx));
    view.read_with(cx, |view, _| assert_eq!(view.inspector_width(), 498.));
    view.update(cx, |view, cx| view.resize_dragged(400., 498., 879., cx));
    view.read_with(cx, |view, _| assert_eq!(view.inspector_width(), 300.));
    assert_eq!(suite.defaults.double(RecordingDetailView::INSPECTOR_WIDTH_KEY), 300.);

    // The next drag starts from the present width.
    view.update(cx, |view, _| view.resize_ended());
    view.update(cx, |view, cx| view.resize_dragged(-25., 300., 879., cx));
    view.read_with(cx, |view, _| assert_eq!(view.inspector_width(), 325.));
    view.update(cx, |view, _| view.resize_ended());

    // Another view (a relaunch) finds the width; a double-click restores the standard one.
    let again = detail(window, &store, &ws, &suite.defaults, cx);
    again.read_with(cx, |view, _| assert_eq!(view.inspector_width(), 325.));
    again.update(cx, |view, cx| view.resize_reset(cx));
    again.read_with(cx, |view, _| assert_eq!(view.inspector_width(), 390.));
    assert_eq!(suite.defaults.double(RecordingDetailView::INSPECTOR_WIDTH_KEY), 390.);
}

#[gpui::test]
fn a_drag_on_a_lane_selects_and_a_click_seeks(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let suite = Suite::new("detail-lane");
    let window = panel_window(cx);
    let view = detail(window, &store, &ws, &suite.defaults, cx);
    let duration = ws.read_with(cx, |ws, _| ws.duration());
    assert_eq!(duration, 3.0);

    // A drag across the system lane: the range under it, on that channel.
    view.update(cx, |view, cx| {
        view.lane_drag_began(Some(AudioTrackRole::System), 100., 600., cx);
        view.lane_drag_changed(102., cx);
    });
    ws.read_with(cx, |ws, _| assert_eq!(ws.selection, None, "within 3 pt of the start: still a click"));
    view.update(cx, |view, cx| view.lane_drag_changed(400., cx));
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.selection, Some(CutRange::new(0.5, 2.0)));
        assert_eq!(ws.selection_role, Some(AudioTrackRole::System));
    });
    // Backwards past the start, and beyond the lane's end.
    view.update(cx, |view, cx| view.lane_drag_changed(-50., cx));
    ws.read_with(cx, |ws, _| assert_eq!(ws.selection, Some(CutRange::new(0., 0.5))));
    view.update(cx, |view, cx| view.lane_drag_changed(900., cx));
    ws.read_with(cx, |ws, _| assert_eq!(ws.selection, Some(CutRange::new(0.5, 3.0))));
    view.update(cx, |view, cx| view.lane_drag_ended(900., cx));
    player(&ws, cx).read_with(cx, |p, _| assert_eq!(p.current_time(), 0., "a drag does not seek"));
    ws.read_with(cx, |ws, _| assert_eq!(ws.selection, Some(CutRange::new(0.5, 3.0)), "the selection stays"));

    // A click (released within 3 pt) seeks there.
    view.update(cx, |view, cx| {
        view.lane_drag_began(Some(AudioTrackRole::Microphone), 300., 600., cx);
        view.lane_drag_ended(301., cx);
    });
    player(&ws, cx).read_with(cx, |p, _| assert!((p.current_time() - 1.505).abs() < 1e-9, "{}", p.current_time()));

    // On the combined strip the selection belongs to no channel.
    view.update(cx, |view, cx| {
        view.lane_drag_began(None, 0., 600., cx);
        view.lane_drag_changed(300., cx);
        view.lane_drag_ended(300., cx);
    });
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.selection, Some(CutRange::new(0., 1.5)));
        assert_eq!(ws.selection_role, None);
    });
}

#[gpui::test]
fn the_transcript_pane_follows_the_filters_and_saves_an_edit(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let suite = Suite::new("detail-transcript");
    let window = panel_window(cx);
    let view = detail(window, &store, &ws, &suite.defaults, cx);
    let pane = view.read_with(cx, |view, _| view.transcript().clone());
    let file = f.library.join("Weekly sync-recording-2026-12-21-10-00/recording-2026-12-21-10-00.transcript.jsonl");

    // The filter field writes `filterText`.
    let field = pane.read_with(cx, |pane, _| pane.filter().clone());
    type_into(window, &field, "budget", cx);
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.filter_text, "budget");
        assert!(!ws.shown_entries().is_empty() && ws.shown_entries().len() < ws.entries().len());
    });
    type_into(window, &field, "", cx);
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| assert_eq!(ws.shown_entries().len(), ws.entries().len()));

    // A line's tap seeks to it, unless it is being edited.
    let entry = ws.read_with(cx, |ws, _| ws.entries()[1].clone());
    pane.update(cx, |pane, cx| pane.seek_unless_editing(entry.id(), entry.start, cx));
    player(&ws, cx).read_with(cx, |p, _| assert_eq!(p.current_time(), entry.start));
    ws.update(cx, |ws, cx| {
        ws.editing_id = Some(entry.id());
        cx.notify();
    });
    player(&ws, cx).update(cx, |p, cx| p.seek(0., cx));
    pane.update(cx, |pane, cx| pane.seek_unless_editing(entry.id(), entry.start, cx));
    player(&ws, cx).read_with(cx, |p, _| assert_eq!(p.current_time(), 0.));

    // Cancel leaves the file alone; Save writes the text and keeps the original.
    pane.update(cx, |pane, cx| pane.cancel_editing(cx));
    ws.read_with(cx, |ws, _| assert_eq!(ws.editing_id, None));
    assert!(!file.with_extension("jsonl.orig").exists());
}

#[gpui::test]
fn the_lines_menu_ranges_and_the_copy_with_time(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let first = ws.read_with(cx, |ws, _| ws.entries()[0].clone());
    let line = |start: f64, end: f64| {
        let mut entry = first.clone();
        (entry.start, entry.end) = (start, end);
        entry
    };
    let text = first.segment.text.clone();
    let entry = line(10., 12.5);
    assert_eq!(TranscriptPane::cut_for_line(&entry), CutRange::new(10., 12.5));
    assert_eq!(TranscriptPane::cut_for_line(&line(10., 10.1)), CutRange::new(10., 10.5), "at least half a second");
    assert_eq!(TranscriptPane::selection_starting_at(&entry, None), CutRange::new(10., 12.5));
    assert_eq!(TranscriptPane::selection_starting_at(&line(10., 10.1), None), CutRange::new(10., 11.), "at least a second");
    assert_eq!(TranscriptPane::selection_starting_at(&entry, Some(CutRange::new(2., 30.))), CutRange::new(10., 30.));
    assert_eq!(TranscriptPane::selection_starting_at(&entry, Some(CutRange::new(2., 4.))), CutRange::new(10., 10.));
    assert_eq!(TranscriptPane::selection_ending_at(&entry, None), CutRange::new(10., 12.5));
    assert_eq!(TranscriptPane::selection_ending_at(&entry, Some(CutRange::new(2., 4.))), CutRange::new(2., 12.5));
    assert_eq!(TranscriptPane::copy_with_time(&entry, "Ada", false), format!("[00:10] Ada: {text}"));
    assert_eq!(TranscriptPane::copy_with_time(&entry, "Ada", true), format!("[00:00:10] Ada: {text}"));
    assert_eq!(TranscriptPane::time_width(false), 48.);
    assert_eq!(TranscriptPane::time_width(true), 70.);
    assert_eq!(TranscriptPane::speaker_filter_title(6, 0), "All speakers");
    assert_eq!(TranscriptPane::speaker_filter_title(6, 2), "4 of 6 speakers");
}

#[gpui::test]
fn mixed_and_part_recordings_load(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "recording-2026-12-18");
    ws.read_with(cx, |ws, cx| {
        assert!(!ws.can_silence());
        assert_eq!(ws.duration(), 2.0);
        assert!(ws.channel_waveforms().is_empty(), "one track: no lanes");
        assert_eq!(ws.waveform().peaks.len(), 2_400);
        assert_eq!(ws.entries().len(), 2);
        assert_eq!(ws.minutes_scopes(), [MinutesScope::Whole], "one channel's lines only");
        assert!(!ws.player().read(cx).can_filter_echo());
        assert_eq!(ws.minutes(cx), "");
    });

    // A `.partNN` session: each part is a recording; the store knows its session.
    let part = recording(&store, cx, "recording-2026-11-30-09-00 · part 2");
    let ws = open(&store, cx, "recording-2026-11-30-09-00 · part 2");
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.recording().part_number(), Some(2));
        assert_eq!(texts_of(ws), ["Second part: the budget again."]);
        assert_eq!(ws.audio_start(), nfdate::adding_time_interval(common::local(2026, 11, 30, 9, 0), 1200.0));
    });
    store.read_with(cx, |store, _| {
        assert_eq!(store.session_parts(&part).len(), 2);
        assert_eq!(store.workspace().map(|w| w.entity_id()), Some(ws.entity_id()));
    });

    // No transcript at all.
    let ws = open(&store, cx, "recording-2026-11-12");
    ws.read_with(cx, |ws, _| {
        assert!(ws.entries().is_empty() && ws.speakers().is_empty());
        assert_eq!(ws.transcript_text(), "");
    });
}

fn texts_of(ws: &RecordingWorkspace) -> Vec<String> {
    ws.entries().iter().map(|e| e.segment.text.clone()).collect()
}

#[gpui::test]
fn opening_another_recording_closes_the_previous_one(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let first = open(&store, cx, "Weekly sync");
    let first_player = player(&first, cx);
    let (weak_ws, weak_player) = (first.downgrade(), first_player.downgrade());
    first_player.read_with(cx, |p, _| assert!(p.timer_is_running()));

    let second = open(&store, cx, "Quarterly");
    assert_ne!(first.entity_id(), second.entity_id());
    first_player.read_with(cx, |p, _| assert!(!p.timer_is_running(), "close() tears the player down"));
    drop((first, first_player));
    // The entity's fields are dropped when the app next settles.
    cx.update(|_| {});
    assert!(weak_ws.upgrade().is_none() && weak_player.upgrade().is_none(), "the closed workspace is released");

    // Several selected: no workspace (the join panel's turn); none selected: none.
    let (a, b) = (id_of(&store, cx, "Weekly sync"), id_of(&store, cx, "Quarterly"));
    store.update(cx, |store, cx| store.set_selection(BTreeSet::from([a.clone(), b]), cx));
    cx.run_until_parked();
    store.read_with(cx, |store, _| assert!(store.workspace().is_none()));
    store.update(cx, |store, cx| store.set_selection(BTreeSet::from([a]), cx));
    cx.run_until_parked();
    store.read_with(cx, |store, _| assert!(store.workspace().is_some()));
    store.update(cx, |store, cx| store.set_selection(BTreeSet::new(), cx));
    store.read_with(cx, |store, _| assert!(store.workspace().is_none()));
}

// MARK: - Filters

#[gpui::test]
fn filters_by_text_speaker_and_transcript(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let shown = |ws: &RecordingWorkspace| ws.shown_entries().iter().map(|e| e.start).collect::<Vec<_>>();
    ws.update(cx, |ws, _| {
        ws.filter_text = "BUDGET".to_string();
        assert_eq!(shown(ws), [2.5], "folded, any case");
        ws.filter_text = "the   to".to_string();
        assert_eq!(shown(ws), [2.5, 5.0], "every word, anywhere in the line");
        ws.filter_text = "  ".to_string();
        assert_eq!(shown(ws).len(), 3);
        ws.filter_text = "nothing like it".to_string();
        assert!(shown(ws).is_empty());
        ws.filter_text.clear();
        ws.hidden_speakers.insert("Speaker 1".to_string());
        assert_eq!(shown(ws), [2.5]);
        ws.hidden_speakers.insert("Speaker 2".to_string());
        assert!(shown(ws).is_empty());
        assert_eq!(ws.entries().len(), 3, "hidden speakers stay in the entries");
        ws.hidden_speakers.clear();
    });

    // Two transcripts of one recording: both shown, each can be hidden.
    let ws = open(&store, cx, "Quarterly");
    let (main, whisper) = ws.read_with(cx, |ws, _| {
        let urls: Vec<PathBuf> = ws.recording().transcripts.iter().map(|t| t.url.clone()).collect();
        assert_eq!(ws.entries().len(), 2);
        assert_eq!(ws.visible_transcripts().len(), 2);
        let whisper = urls.iter().find(|u| u.to_string_lossy().contains("whisper")).expect("the whisper transcript").clone();
        let main = urls.iter().find(|u| **u != whisper).expect("the main transcript").clone();
        (main, whisper)
    });
    ws.update(cx, |ws, cx| ws.set_transcript_visible(&whisper, false, cx));
    assert_eq!(texts(&ws, cx).len(), 1);
    assert!(texts(&ws, cx)[0].starts_with("Planning starts with the budget of every team"));
    ws.update(cx, |ws, cx| ws.set_visible_transcripts(BTreeSet::from([whisper.clone()]), cx));
    assert_eq!(texts(&ws, cx), ["Planning starts with the budget."]);
    ws.update(cx, |ws, cx| ws.set_visible_transcripts(BTreeSet::new(), cx));
    assert!(texts(&ws, cx).is_empty());
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.placed_entries().len(), 2, "a hidden transcript still goes into a copy");
        assert!(ws.speakers().is_empty());
    });
    ws.update(cx, |ws, cx| ws.set_transcript_visible(&main, true, cx));
    assert_eq!(texts(&ws, cx).len(), 1);
}

// MARK: - Edits

#[gpui::test]
fn a_text_edit_is_saved_and_keeps_the_original(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let file = f.library.join("Weekly sync-recording-2026-12-21-10-00/recording-2026-12-21-10-00.transcript.jsonl");
    let original = std::fs::read(&file).expect("the transcript");
    let entry = ws.read_with(cx, |ws, _| ws.entries()[1].clone());

    // Nothing to do: the same text, or none.
    ws.update(cx, |ws, cx| ws.update_text(&entry, "  The budget review moved to Thursday. \n", cx));
    ws.update(cx, |ws, cx| ws.update_text(&entry, "   ", cx));
    assert_eq!(std::fs::read(&file).expect("the transcript"), original);
    assert!(!file.with_extension("jsonl.orig").exists());

    ws.update(cx, |ws, cx| ws.update_text(&entry, " The budget review moved to Friday.\n", cx));
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error, None);
        assert_eq!(ws.entries()[1].segment.text, "The budget review moved to Friday.");
        assert_eq!(ws.entries()[1].id(), entry.id());
    });
    let saved = JSONLTranscriptReader::read(&file);
    assert_eq!(saved.iter().map(|s| s.text.as_str()).collect::<Vec<_>>()[1], "The budget review moved to Friday.");
    assert_eq!(std::fs::read(file.with_extension("jsonl.orig")).expect("the untouched original"), original);

    // A second edit keeps the first original.
    let entry = ws.read_with(cx, |ws, _| ws.entries()[0].clone());
    ws.update(cx, |ws, cx| ws.update_text(&entry, "Good morning.", cx));
    assert_eq!(std::fs::read(file.with_extension("jsonl.orig")).expect("the untouched original"), original);
    assert_eq!(texts(&ws, cx)[0], "Good morning.");

    // The file cannot be written: the error names it.
    let folder = file.parent().expect("the folder").to_path_buf();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).expect("read-only folder");
    let entry = ws.read_with(cx, |ws, _| ws.entries()[2].clone());
    ws.update(cx, |ws, cx| ws.update_text(&entry, "Not saved.", cx));
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("writable folder");
    ws.read_with(cx, |ws, _| {
        let error = ws.last_error.clone().expect("an error");
        assert!(error.starts_with("Could not save recording-2026-12-21-10-00.transcript.jsonl: "), "{error}");
    });
}

#[gpui::test]
fn metadata_edits_are_saved_with_the_recording(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let file = f.library.join("Weekly sync-recording-2026-12-21-10-00/recording-2026-12-21-10-00.studio.json");
    let saved = || StudioMetadata::load(&file).expect("studio.json");

    // Speaker names.
    ws.update(cx, |ws, cx| ws.rename_speaker("Speaker 2", "  Ada  ", cx));
    assert_eq!(saved().speaker_names.get("Speaker 2").map(String::as_str), Some("Ada"));
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.speakers()[1].label, "Ada");
        assert!(ws.transcript_text().contains("Ada"));
    });
    ws.update(cx, |ws, cx| ws.rename_speaker("Speaker 2", " ", cx));
    assert!(saved().speaker_names.is_empty(), "an empty name removes it");
    ws.read_with(cx, |ws, _| assert_eq!(ws.speakers()[1].label, "Speaker Speaker 2"));

    // What another program (the command line) wrote since the recording was
    // opened is kept.
    let mut outside = saved();
    outside.speaker_names.insert("Speaker 1".to_string(), "Ben".to_string());
    outside.save(&file).expect("studio.json");
    ws.update(cx, |ws, cx| ws.rename_speaker("Speaker 2", "Ada", cx));
    let names = saved().speaker_names;
    assert_eq!((names["Speaker 1"].as_str(), names["Speaker 2"].as_str()), ("Ben", "Ada"));
    ws.update(cx, |ws, cx| ws.rename_speaker("Speaker 1", "", cx));
    ws.update(cx, |ws, cx| ws.rename_speaker("Speaker 2", "", cx));

    // The sync offset moves every line; kept to the hundredth.
    ws.update(cx, |ws, cx| ws.set_sync_offset(1.2349, cx));
    assert_eq!(saved().sync_offset_sec, 1.23);
    ws.read_with(cx, |ws, _| assert_eq!(ws.entries().iter().map(|e| e.start).collect::<Vec<_>>(), [1.73, 3.73, 6.23]));
    ws.update(cx, |ws, cx| ws.set_sync_offset(0.0, cx));

    // The echo delay set by hand: to 5 ms, and the player uses it.
    ws.update(cx, |ws, cx| ws.set_echo_delay_override(Some(42.0), cx));
    assert_eq!(saved().echo_delay_ms, Some(40.0));
    ws.read_with(cx, |ws, cx| {
        assert_eq!(ws.player().read(cx).echo_delay_override(), Some(0.04));
        assert_eq!(ws.player().read(cx).effective_echo_delay(), Some(0.04));
    });
    ws.update(cx, |ws, cx| ws.set_echo_delay_override(None, cx));
    assert_eq!(saved().echo_delay_ms, None);
    ws.read_with(cx, |ws, cx| assert_eq!(ws.player().read(cx).echo_delay_override(), None));

    // The audio start is pinned once.
    assert_eq!(saved().audio_start, None);
    ws.update(cx, |ws, cx| ws.pin_audio_start(cx));
    assert_eq!(saved().audio_start, Some(common::local(2026, 12, 21, 10, 0)));

    // The meeting.
    ws.update(cx, |ws, cx| ws.unlink_meeting(cx));
    assert_eq!(saved().meeting, None);
    ws.read_with(cx, |ws, _| assert_eq!(ws.last_error, None));

    // A saved override reaches the player of the next workspace.
    ws.update(cx, |ws, cx| ws.set_echo_delay_override(Some(120.0), cx));
    let other = open(&store, cx, "Quarterly");
    drop(other);
    let ws = open(&store, cx, "Weekly sync");
    ws.read_with(cx, |ws, cx| assert_eq!(ws.player().read(cx).echo_delay_override(), Some(0.12)));
}

#[gpui::test]
fn metadata_that_cannot_be_read_is_not_overwritten(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let file = f.library.join("recording-2026-12-18-14-30/recording-2026-12-18-14-30.studio.json");
    std::fs::write(&file, "{ not json").expect("a broken studio.json");
    let store = f.store(cx);
    let ws = open(&store, cx, "recording-2026-12-18");
    let error = ws.read_with(cx, |ws, _| ws.metadata_error().map(str::to_string)).expect("an error");
    assert!(error.starts_with("recording-2026-12-18-14-30.studio.json could not be read ("), "{error}");
    assert!(
        error.ends_with("); changes to speakers and timing will not be saved until it is fixed or removed."),
        "{error}"
    );
    ws.update(cx, |ws, cx| ws.rename_speaker("Speaker 1", "Ada", cx));
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error.as_deref(), Some(error.as_str()));
        assert!(ws.metadata().speaker_names.is_empty());
    });
    ws.update(cx, |ws, cx| ws.pin_audio_start(cx));
    assert_eq!(std::fs::read_to_string(&file).expect("studio.json"), "{ not json", "the file is left as it is");
}

#[gpui::test]
fn the_meeting_is_found_with_the_calendar_command(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    ws.update(cx, |ws, cx| {
        ws.find_meeting(cx);
        assert!(ws.finding_meeting());
        assert_eq!(ws.meeting_result(), None);
    });
    cx.run_until_parked();
    let event = ws.read_with(cx, |ws, _| {
        assert!(!ws.finding_meeting());
        assert_eq!(ws.meeting_error(), None);
        let result = ws.meeting_result().expect("a result");
        let best = result.best().expect("a match");
        assert_eq!(best.event.subject, "Weekly sync");
        best.event.clone()
    });
    ws.update(cx, |ws, cx| ws.unlink_meeting(cx));
    ws.update(cx, |ws, cx| ws.link_meeting(&event, cx));
    ws.read_with(cx, |ws, _| {
        let meeting = ws.metadata().meeting.as_ref().expect("the linked meeting");
        assert_eq!((meeting.id.as_str(), meeting.subject.as_str()), ("evt-weekly", "Weekly sync"));
    });

    // The words to ignore come from the shared settings, read at each lookup.
    let settings = f.settings.clone().expect("the settings");
    cx.update(|cx| SharedSettingsStore::set_in(&settings, "UNTYPE_STUDIO_CALENDAR_IGNORED_WORDS", Some("weekly, sync"), cx));
    ws.update(cx, |ws, cx| ws.find_meeting(cx));
    cx.run_until_parked();
    let with_ignored = ws.read_with(cx, |ws, _| ws.meeting_result().cloned()).expect("a result");
    cx.update(|cx| SharedSettingsStore::set_in(&settings, "UNTYPE_STUDIO_CALENDAR_IGNORED_WORDS", None, cx));
    ws.update(cx, |ws, cx| ws.find_meeting(cx));
    cx.run_until_parked();
    let without = ws.read_with(cx, |ws, _| ws.meeting_result().cloned()).expect("a result");
    assert_ne!(with_ignored, without, "ignoring the title's words changes the match");

    // No calendar command: the error is the kit's, and the result is cleared.
    cx.update(|cx| SharedSettingsStore::set_in(&settings, "UNTYPE_STUDIO_CALENDAR_COMMAND", None, cx));
    ws.update(cx, |ws, cx| ws.find_meeting(cx));
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert!(!ws.finding_meeting());
        assert_eq!(ws.meeting_result(), None);
        let error = ws.meeting_error().expect("an error");
        assert!(error.contains("UNTYPE_STUDIO_CALENDAR_COMMAND"), "{error}");
    });
}

// MARK: - Cuts and copies

#[gpui::test]
fn cuts_preview_and_export_into_a_copy(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let before = names(&store, cx).len();

    ws.update(cx, |ws, cx| {
        // Too short a selection is not a cut.
        ws.selection = Some(CutRange::new(1.0, 1.04));
        ws.add_selection_as_cut(cx);
        assert!(ws.cuts().is_empty() && ws.selection.is_some());
        ws.export_cut(cx);
        assert_eq!(ws.export_progress(), None, "nothing to export");

        ws.selection = Some(CutRange::new(1.0, 1.5));
        ws.add_selection_as_cut(cx);
        assert_eq!(ws.selection, None);
        ws.add_cut(CutRange::new(1.4, 2.0), cx);
        assert_eq!(ws.cuts().iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(), [(1.0, 2.0)], "overlapping cuts merge");
        ws.add_cut(CutRange::new(2.5, 9.0), cx);
        assert_eq!(ws.cuts().iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(), [(1.0, 2.0), (2.5, 3.0)], "kept inside the recording");
        assert!(ws.has_edits());
        let plan = ws.cut_plan();
        assert_eq!((plan.removed_duration(), plan.result_duration()), (1.5, 1.5));
        assert!(plan.is_removed(1.5) && !plan.is_removed(2.2));

        // "Skip cuts": the player skips them only while the preview is on.
        assert!(ws.player().read(cx).skip_ranges().is_empty());
        ws.set_preview_cuts(true, cx);
        assert_eq!(ws.player().read(cx).skip_ranges().to_vec(), [1.0..=2.0, 2.5..=3.0]);
        let last = ws.cuts()[1];
        ws.remove_cut(last, cx);
        assert_eq!(ws.player().read(cx).skip_ranges().to_vec(), [1.0..=2.0]);
        ws.set_preview_cuts(false, cx);
        assert!(ws.player().read(cx).skip_ranges().is_empty());
        ws.clear_cuts(cx);
        assert!(ws.cuts().is_empty() && !ws.has_edits());

        // Removing the echo alone is an edit of a split recording.
        ws.export_removes_echo = true;
        assert!(ws.has_edits());
        ws.export_removes_echo = false;

        ws.add_cut(CutRange::new(1.0, 2.0), cx);
        ws.export_cut(cx);
        assert_eq!(ws.export_progress(), Some(0.0));
        assert_eq!(ws.last_export(), None);
        // A second export while one runs does nothing.
        ws.export_cut(cx);
    });
    cx.run_until_parked();
    let result = ws.read_with(cx, |ws, _| {
        assert_eq!(ws.export_progress(), None);
        assert_eq!(ws.last_error, None);
        assert_eq!(ws.last_export_note(), None);
        ws.last_export().cloned().expect("the copy")
    });
    assert_eq!(result.removed_seconds, 1.0);
    assert!(!result.is_extract);
    let name = result.folder.file_name().expect("a name").to_string_lossy().to_string();
    assert!(name.starts_with("Weekly sync-recording-2026-12-21-10-00-cut-"), "{name}");
    assert_eq!(samples(&result.folder.join(format!("{}.mic.wav", result.recording_stem))).len(), 32_000, "2 s are left");
    // The library shows the copy; the original is still open, with its cuts.
    assert_eq!(names(&store, cx).len(), before + 1);
    assert!(names(&store, cx).contains(&name));
    store.read_with(cx, |store, _| assert_eq!(store.workspace().map(|w| w.entity_id()), Some(ws.entity_id())));
    ws.read_with(cx, |ws, _| assert_eq!(ws.cuts().len(), 1));

    // The copy opens with its lines re-timed.
    store.update(cx, |store, cx| store.reveal(&result.folder, cx));
    cx.run_until_parked();
    let copy = store.read_with(cx, |store, _| store.workspace().cloned()).expect("the copy's workspace");
    copy.read_with(cx, |copy, _| {
        assert_eq!(copy.duration(), 2.0);
        assert_eq!(copy.entries().iter().map(|e| e.start).collect::<Vec<_>>(), [0.5, 1.5, 4.0]);
    });
}

#[gpui::test]
fn a_new_recording_from_a_range_or_a_channel(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");

    ws.update(cx, |ws, cx| {
        ws.new_recording(None, None, cx);
        assert_eq!(ws.export_progress(), None, "neither a range nor a channel");
        ws.new_recording(Some(CutRange::new(1.0, 1.04)), None, cx);
        assert_eq!(ws.export_progress(), None, "too short a range");
        ws.new_recording(Some(CutRange::new(0.0, 1.0)), None, cx);
        assert_eq!(ws.export_progress(), Some(0.0));
    });
    cx.run_until_parked();
    let part = ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error, None);
        ws.last_export().cloned().expect("the new recording")
    });
    assert!(part.is_extract && part.only_role.is_none());
    let name = part.folder.file_name().expect("a name").to_string_lossy().to_string();
    assert!(name.contains("-part-"), "{name}");
    assert_eq!(samples(&part.folder.join(format!("{}.mic.wav", part.recording_stem))).len(), 16_000);
    assert_eq!(samples(&part.folder.join(format!("{}.system.wav", part.recording_stem))).len(), 16_000);

    // One channel only, with what was silenced written silent.
    ws.update(cx, |ws, cx| {
        ws.selection = Some(CutRange::new(0.0, 1.0));
        ws.selection_role = Some(AudioTrackRole::System);
        ws.silence_selection(AudioTrackRole::System, cx);
        assert_eq!((ws.selection, ws.selection_role), (None, None));
        ws.new_recording(None, Some(AudioTrackRole::System), cx);
    });
    cx.run_until_parked();
    let system = ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error, None);
        ws.last_export().cloned().expect("the new recording")
    });
    assert_eq!(system.only_role, Some(AudioTrackRole::System));
    let folder_files: Vec<String> = std::fs::read_dir(&system.folder)
        .expect("the folder")
        .map(|e| e.expect("an entry").file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".wav"))
        .collect();
    assert_eq!(folder_files.len(), 1, "one track: {folder_files:?}");
    let written = samples(&system.folder.join(&folder_files[0]));
    assert_eq!(written.len(), 48_000);
    // (The edges of a silenced range fade over 10 ms.)
    assert!(written[200..15_800].iter().all(|s| *s == 0), "the first second is silent");
    assert!(written[16_200..].iter().any(|s| *s != 0));
    assert!(names(&store, cx).iter().any(|n| *n == system.folder.file_name().expect("a name").to_string_lossy()));
}

#[gpui::test]
fn splitting_the_channels_writes_two_recordings_with_their_minutes(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let folder = f.library.join("Weekly sync-recording-2026-12-21-10-00");
    std::fs::write(folder.join("recording-2026-12-21-10-00.mic.minutes.md"), "# My side\n\n- I said good morning.\n")
        .expect("the mic side's minutes");
    let store = f.store(cx);
    let before = names(&store, cx).len();

    // A mixed recording has nothing to split.
    let mixed = open(&store, cx, "recording-2026-12-18");
    mixed.update(cx, |ws, cx| {
        ws.split_channels(cx);
        assert_eq!(ws.export_progress(), None);
    });

    let ws = open(&store, cx, "Weekly sync");
    ws.update(cx, |ws, cx| {
        assert!(ws.has_minutes(MinutesScope::Microphone));
        ws.split_channels(cx);
        assert_eq!(ws.export_progress(), Some(0.0));
    });
    cx.run_until_parked();
    let (system, note) = ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error, None);
        assert_eq!(ws.export_progress(), None);
        (ws.last_export().cloned().expect("the system side"), ws.last_export_note().expect("a note").to_string())
    });
    assert_eq!(system.only_role, Some(AudioTrackRole::System));
    let mic_name = note
        .strip_prefix("The microphone side is in ")
        .and_then(|n| n.strip_suffix('.'))
        .unwrap_or_else(|| panic!("the note: {note}"))
        .to_string();
    let mic_folder = f.library.join(&mic_name);
    assert!(mic_folder.is_dir(), "{}", mic_folder.display());
    assert_ne!(mic_folder, system.folder);
    assert_eq!(names(&store, cx).len(), before + 2);

    // Each side has its channel's lines; the mic side took its minutes.
    let mic = open(&store, cx, &mic_name);
    mic.read_with(cx, |mic, cx| {
        assert_eq!(mic.entries().len(), 2);
        assert!(mic.entries().iter().all(|e| e.segment.source == SourceTag::Microphone));
        assert!(!mic.can_silence());
        assert!(mic.minutes(cx).starts_with("# My side"), "{}", mic.minutes(cx));
    });
    let system_name = system.folder.file_name().expect("a name").to_string_lossy().to_string();
    let side = open(&store, cx, &system_name);
    side.read_with(cx, |side, cx| {
        assert_eq!(side.entries().len(), 1);
        assert_eq!(side.minutes(cx), "", "the system side had no minutes");
    });
}

// MARK: - The store's operations on the open recording

#[gpui::test]
fn silence_is_heard_then_written_into_the_recording(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let unique = f.unique_split();
    let store = f.store(cx);
    let ws = open(&store, cx, &unique.stem);
    let rec = ws.read_with(cx, |ws, _| ws.recording().clone());
    let original = samples(&unique.file("system.wav"));

    let silence = ws.update(cx, |ws, cx| {
        ws.selection = Some(CutRange::new(1.0, 1.005));
        ws.silence_selection(AudioTrackRole::System, cx);
        assert!(ws.silence().is_empty(), "too short a selection");
        ws.selection = None;

        ws.silence_whole_track(AudioTrackRole::System, cx);
        assert_eq!(ws.silence().ranges(AudioTrackRole::System).iter().map(|r| (r.start, r.end)).collect::<Vec<_>>(), [(0.0, 3.0)]);
        assert!(ws.has_edits());
        // The player hears the same ranges as silence.
        assert_eq!(ws.player().read(cx).silence(), ws.silence());
        let whole = ws.silence().ranges(AudioTrackRole::System)[0];
        ws.remove_silence(whole, AudioTrackRole::System, cx);
        assert!(ws.silence().is_empty() && ws.player().read(cx).silence().is_empty());

        ws.selection = Some(CutRange::new(1.0, 2.0));
        ws.silence_selection(AudioTrackRole::System, cx);
        ws.selection = Some(CutRange::new(0.0, 0.5));
        ws.silence_selection(AudioTrackRole::Microphone, cx);
        ws.clear_silences(cx);
        assert!(ws.silence().is_empty() && ws.player().read(cx).silence().is_empty());

        ws.selection = Some(CutRange::new(1.0, 2.0));
        ws.silence_selection(AudioTrackRole::System, cx);
        ws.silence().clone()
    });

    let weak = ws.downgrade();
    drop(ws);
    let done = store.update(cx, |store, cx| {
        let done = store.write_silence(&silence, &rec, cx);
        // The open recording is closed first: its player holds the files.
        assert!(store.workspace().is_none() && store.selection().is_empty());
        assert_eq!(store.job_progress(), Some(0.0));
        assert_eq!(store.job_label(), Some(format!("Writing silence into {}", unique.stem).as_str()));
        assert!(store.is_busy_with_files());
        assert!(!store.can_remove_echo(Some(&BTreeSet::from([rec.id()]))), "one file job at a time");
        // A second job is not started while one runs.
        store.remove_track(AudioTrackRole::System, &rec, cx).detach();
        done
    });
    cx.run_until_parked();
    cx.foreground_executor().block_on(done);
    cx.run_until_parked();
    assert!(weak.upgrade().is_none(), "the workspace that was open is gone");
    store.read_with(cx, |store, _| {
        assert_eq!(store.file_op_error, None);
        assert_eq!(store.job_progress(), None);
        assert!(!store.is_busy_with_files());
        assert_eq!(store.selected_id(), Some(rec.id()), "the recording is open again");
    });
    let reopened = store.read_with(cx, |store, _| store.workspace().cloned()).expect("the workspace");
    cx.run_until_parked();
    reopened.read_with(cx, |ws, _| {
        assert!(ws.is_loaded());
        assert!(ws.silence().is_empty(), "a new workspace: nothing marked");
        assert_eq!(ws.duration(), 3.0);
    });
    let written = samples(&unique.file("system.wav"));
    assert_eq!(written.len(), original.len());
    // (The edges of a silenced range fade over 10 ms.)
    assert_eq!(written[..15_800], original[..15_800]);
    assert!(written[16_200..31_800].iter().all(|s| *s == 0), "the second second is silent");
    assert_eq!(written[32_200..], original[32_200..]);
    assert_eq!(samples(&unique.file("mic.wav")), original, "the microphone track is as it was");
    // The file as it was is in the Trash.
    assert_eq!(unique.empty_trash(), [format!("{}.system.wav", unique.stem)]);
}

#[gpui::test]
fn removing_a_track_reopens_the_recording_without_it(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let unique = f.unique_split();
    let store = f.store(cx);
    let ws = open(&store, cx, &unique.stem);
    let rec = ws.read_with(cx, |ws, _| ws.recording().clone());
    drop(ws);
    let done = store.update(cx, |store, cx| {
        let done = store.remove_track(AudioTrackRole::System, &rec, cx);
        assert!(store.workspace().is_none());
        assert_eq!(store.job_progress(), None, "no progress for this one");
        done
    });
    cx.run_until_parked();
    cx.foreground_executor().block_on(done);
    cx.run_until_parked();
    assert!(!unique.file("system.wav").exists());
    store.read_with(cx, |store, _| {
        assert_eq!(store.file_op_error, None);
        assert_eq!(store.selected_id(), Some(rec.id()));
    });
    let reopened = store.read_with(cx, |store, _| store.workspace().cloned()).expect("the workspace");
    reopened.read_with(cx, |ws, cx| {
        assert!(ws.is_loaded());
        assert_eq!(ws.recording().tracks.iter().map(|t| t.role).collect::<Vec<_>>(), [AudioTrackRole::Microphone]);
        assert!(!ws.can_silence() && !ws.player().read(cx).can_filter_echo());
        assert!(ws.channel_waveforms().is_empty());
    });
    assert_eq!(unique.empty_trash(), [format!("{}.system.wav", unique.stem)]);

    // The only track left cannot be removed: the kit says why.
    let rec = reopened.read_with(cx, |ws, _| ws.recording().clone());
    drop(reopened);
    let done = store.update(cx, |store, cx| store.remove_track(AudioTrackRole::Microphone, &rec, cx));
    cx.run_until_parked();
    cx.foreground_executor().block_on(done);
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        let error = store.file_op_error.clone().expect("an error");
        assert!(error.starts_with("Removing the track failed: "), "{error}");
        assert_eq!(store.selected_id(), Some(rec.id()), "open again all the same");
    });
    assert!(unique.file("mic.wav").exists());
    assert!(unique.empty_trash().is_empty());
}

#[gpui::test]
fn the_cuts_are_removed_from_the_recording_itself(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let unique = f.unique_split();
    let store = f.store(cx);
    let ws = open(&store, cx, &unique.stem);
    let id = ws.read_with(cx, |ws, _| ws.recording().id());

    // Without cuts there is nothing to do.
    store.update(cx, |store, cx| store.apply_cuts(&ws, cx)).detach();
    store.read_with(cx, |store, _| assert!(store.workspace().is_some() && store.job_progress().is_none()));

    ws.update(cx, |ws, cx| ws.add_cut(CutRange::new(1.0, 2.0), cx));
    let done = store.update(cx, |store, cx| {
        let done = store.apply_cuts(&ws, cx);
        assert!(store.workspace().is_none() && store.selection().is_empty());
        assert_eq!(store.job_progress(), Some(0.0));
        assert_eq!(store.job_label(), Some(format!("Removing the cuts from {}", unique.stem).as_str()));
        done
    });
    drop(ws);
    cx.run_until_parked();
    cx.foreground_executor().block_on(done);
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        assert_eq!(store.file_op_error, None);
        assert_eq!(store.job_progress(), None);
        assert_eq!(store.selected_id(), Some(id.clone()));
    });
    let reopened = store.read_with(cx, |store, _| store.workspace().cloned()).expect("the workspace");
    reopened.read_with(cx, |ws, _| {
        assert!(ws.is_loaded());
        assert_eq!(ws.duration(), 2.0);
        assert!(ws.cuts().is_empty());
        // The line that started inside the cut starts where the cut was.
        assert_eq!(ws.entries().iter().map(|e| (e.start * 10.0).round() / 10.0).collect::<Vec<_>>(), [0.2, 1.0, 1.2]);
    });
    assert_eq!(samples(&unique.file("mic.wav")).len(), 32_000);
    let trashed = unique.empty_trash();
    assert!(trashed.contains(&format!("{}.mic.wav", unique.stem)), "{trashed:?}");
    assert!(trashed.contains(&format!("{}.system.wav", unique.stem)), "{trashed:?}");
}

#[gpui::test]
fn the_echo_is_removed_into_a_copy(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let (split, mixed) = (id_of(&store, cx, "Weekly sync"), id_of(&store, cx, "recording-2026-12-18"));
    store.read_with(cx, |store, _| {
        assert!(!store.can_remove_echo(None), "nothing selected");
        assert!(store.can_remove_echo(Some(&BTreeSet::from([split.clone()]))));
        assert!(!store.can_remove_echo(Some(&BTreeSet::from([mixed.clone()]))), "one track");
        assert!(!store.can_remove_echo(Some(&BTreeSet::from([split.clone(), mixed.clone()]))), "two recordings");
    });
    // Not for a recording without the two tracks.
    store.update(cx, |store, cx| store.remove_echo_into_copy(Some(&BTreeSet::from([mixed])), cx));
    store.read_with(cx, |store, _| assert_eq!(store.job_progress(), None));

    let before = names(&store, cx).len();
    let revision = store.read_with(cx, |store, _| store.revision());
    store.update(cx, |store, cx| {
        store.set_selected_id(Some(split.clone()), cx);
        assert!(store.can_remove_echo(None));
        store.remove_echo_into_copy(None, cx);
        assert_eq!(store.job_progress(), Some(0.0));
        assert_eq!(store.job_label(), Some("Removing echo from Weekly sync-recording-2026-12-21-10-00"));
        assert!(!store.can_remove_echo(None), "not while a copy is being written");
        assert!(store.revision() > revision, "the menu follows");
        assert!(store.workspace().is_some(), "the original stays open meanwhile");
    });
    cx.run_until_parked();
    let copy = store.read_with(cx, |store, _| {
        assert_eq!(store.file_op_error, None);
        assert_eq!(store.job_progress(), None);
        assert_eq!(store.job_label(), Some("Removing echo from Weekly sync-recording-2026-12-21-10-00"), "the label stays");
        assert_eq!(store.recordings().len(), before + 1);
        store.selected_recordings().first().cloned().expect("the copy is selected")
    });
    assert!(copy.display_name().starts_with("Weekly sync-recording-2026-12-21-10-00-clean-"), "{}", copy.display_name());
    assert!(copy.has_echo_reference());
    let ws = store.read_with(cx, |store, _| store.workspace().cloned()).expect("the copy is open");
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.recording().id(), copy.id());
        assert_eq!(ws.entries().len(), 3);
    });
    assert!(f.library.join("Weekly sync-recording-2026-12-21-10-00/recording-2026-12-21-10-00.mic.wav").is_file());
}

#[gpui::test]
fn joining_the_selected_recordings(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let (a, b) = (id_of(&store, cx, "interview-a"), id_of(&store, cx, "interview-b"));
    let split = id_of(&store, cx, "Weekly sync");

    store.update(cx, |store, cx| {
        store.join(cx);
        assert_eq!(store.join_progress(), None, "no plan, no join");
        store.set_selection(BTreeSet::from([a.clone(), b.clone()]), cx);
        assert!(store.join_preparing());
        assert!(store.join_plan().is_none() && store.join_plan_error().is_none());
        assert_eq!(JoinView::lines(store)[2..], ["Reading the recordings…".to_string()]);
        assert_eq!(JoinView::lines(store)[0], "Join 2 recordings");
    });
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        assert!(!store.join_preparing());
        assert_eq!(store.join_plan_error(), None);
        let plan = store.join_plan().expect("a plan");
        assert_eq!(plan.items.len(), 2);
        assert_eq!(plan.items[0].part.recording.id(), b, "oldest first");
        assert_eq!(plan.duration(), 4.0);
        assert_eq!(plan.items[1].offset, 2.0);
        assert!(plan.items[1].pause_before.is_some());
    });

    // Another selection: the plan is made again; layouts that differ are refused.
    store.update(cx, |store, cx| {
        store.set_selection(BTreeSet::from([a.clone(), split.clone()]), cx);
        assert!(store.join_plan().is_none() && store.join_preparing());
    });
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        assert!(store.join_plan().is_none() && !store.join_preparing());
        let error = store.join_plan_error().expect("an error");
        assert!(error.contains("tracks"), "{error}");
    });
    // One selected: no join state.
    store.update(cx, |store, cx| store.set_selection(BTreeSet::from([a.clone()]), cx));
    store.read_with(cx, |store, _| {
        assert!(!store.join_preparing() && store.join_plan().is_none() && store.join_plan_error().is_none());
    });

    let before = names(&store, cx).len();
    store.update(cx, |store, cx| store.set_selection(BTreeSet::from([a.clone(), b.clone()]), cx));
    cx.run_until_parked();
    store.update(cx, |store, cx| {
        store.join(cx);
        assert_eq!(store.join_progress(), Some(0.0));
        assert!(store.is_busy_with_files());
        // A second join while one runs does nothing.
        store.join(cx);
    });
    cx.run_until_parked();
    let joined = store.read_with(cx, |store, _| {
        assert_eq!(store.join_error(), None);
        assert_eq!(store.join_progress(), None);
        assert!(!store.is_busy_with_files());
        assert_eq!(store.recordings().len(), before + 1);
        assert_eq!(store.selection().len(), 1, "the joined recording is opened");
        store.selected_recordings()[0].clone()
    });
    assert!(joined.folder.file_name().expect("a name").to_string_lossy().contains("-joined-"), "{}", joined.folder.display());
    let ws = store.read_with(cx, |store, _| store.workspace().cloned()).expect("the joined recording is open");
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.recording().id(), joined.id());
        assert_eq!(ws.duration(), 4.0);
        assert_eq!(texts_of(ws), ["Tell me about your last project."]);
    });
    store.read_with(cx, |store, _| assert!(store.join_plan().is_none(), "one selected again"));
}

// MARK: - Search hits

#[gpui::test]
fn a_search_hit_opens_its_recording_at_the_line(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    store.update(cx, |store, cx| store.set_query("budget", cx));
    cx.executor().advance_clock(LibraryStore::SEARCH_DEBOUNCE);
    cx.run_until_parked();
    let hits = store.read_with(cx, |store, _| store.hits().to_vec());
    let weekly = hits.iter().find(|h| h.text.contains("moved to Thursday")).expect("the weekly sync's line").clone();
    let whisper = hits.iter().find(|h| h.text == "Planning starts with the budget.").expect("the whisper line").clone();

    // Not open yet: the seek waits until the recording is loaded.
    store.update(cx, |store, cx| {
        store.open(&weekly, cx);
        assert_eq!(store.pending_seek().map(|p| (p.id.clone(), p.time)), Some((weekly.recording_id.clone(), 2.5)));
        assert_eq!(store.selected_id(), Some(weekly.recording_id.clone()));
    });
    cx.run_until_parked();
    let ws = store.read_with(cx, |store, _| {
        assert_eq!(store.pending_seek(), None);
        store.workspace().cloned().expect("the workspace")
    });
    ws.read_with(cx, |ws, cx| {
        assert_eq!(ws.player().read(cx).current_time(), 2.5);
        assert_eq!(ws.active_entry_id(cx), Some(weekly.segment_id));
    });

    // Already open and loaded: seek at once, no new workspace.
    let first = store.read_with(cx, |store, _| store.hits().iter().find(|h| h.text.contains("Good morning")).cloned());
    let first = first.unwrap_or_else(|| {
        // "budget" does not find that line; take it from the entries.
        let mut hit = weekly.clone();
        hit.start = 0.5;
        hit
    });
    store.update(cx, |store, cx| store.open(&first, cx));
    store.read_with(cx, |store, _| {
        assert_eq!(store.pending_seek(), None);
        assert_eq!(store.workspace().map(|w| w.entity_id()), Some(ws.entity_id()));
    });
    ws.read_with(cx, |ws, cx| assert_eq!(ws.player().read(cx).current_time(), 0.5));

    // A hit in a transcript that was hidden shows it again.
    let quarterly = open(&store, cx, "Quarterly");
    quarterly.update(cx, |ws, cx| ws.set_transcript_visible(&whisper.transcript_url, false, cx));
    assert_eq!(texts(&quarterly, cx).len(), 1);
    store.update(cx, |store, cx| store.open(&whisper, cx));
    quarterly.read_with(cx, |ws, cx| {
        assert!(ws.visible_transcripts().contains(&whisper.transcript_url));
        assert_eq!(ws.entries().len(), 2);
        assert_eq!(ws.player().read(cx).current_time(), 1.0);
    });
}

// MARK: - The player

#[gpui::test]
fn the_player_plays_follows_preferences_and_lets_go_of_the_files(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    // The preference from an earlier launch: the echo filter was on.
    f.standard.defaults.set_bool(PlayerController::ECHO_FILTER_KEY, true);
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let p = player(&ws, cx);
    p.read_with(cx, |p, _| {
        assert!(p.can_filter_echo());
        assert!(p.echo_filter(), "the preference is applied to a recording that can filter");
        assert_eq!(p.rate(), 1.0);
        assert_eq!(PlayerController::AVAILABLE_RATES.len(), 6);
        assert!(p.muted_roles().is_empty());
    });
    p.update(cx, |p, cx| {
        p.toggle_echo_filter(cx);
        assert!(!p.echo_filter());
    });
    assert!(!f.standard.defaults.bool(PlayerController::ECHO_FILTER_KEY), "the button writes the preference");
    p.update(cx, |p, cx| {
        p.set_echo_filter(true, cx);
        p.set_rate(1.5, cx);
        assert_eq!(p.rate(), 1.5);
        p.set_rate(1.0, cx);
        p.toggle_muted(AudioTrackRole::System, cx);
        assert_eq!(p.muted_roles(), &HashSet::from([AudioTrackRole::System]));
        p.toggle_muted(AudioTrackRole::System, cx);
        assert!(p.muted_roles().is_empty());
    });
    assert!(!f.standard.defaults.bool(PlayerController::ECHO_FILTER_KEY), "setting it alone does not");

    // The echo settings follow the shared settings file, live.
    let settings = f.settings.clone().expect("the settings");
    cx.update(|cx| {
        SharedSettingsStore::set_in(&settings, "UNTYPE_STUDIO_ECHO_STRENGTH", Some("0.4"), cx);
        SharedSettingsStore::set_in(&settings, "UNTYPE_STUDIO_ECHO_SUPPRESSION", Some("low"), cx);
    });
    cx.run_until_parked();
    p.read_with(cx, |p, _| {
        assert_eq!(
            p.echo_settings(),
            EchoFilterSettings { strength: 0.4, suppression: Suppression::Low, adaptation: Adaptation::Fast }
        );
    });
    // And the settings sheet writes them there.
    let new = EchoFilterSettings { strength: 0.8, suppression: Suppression::Off, adaptation: Adaptation::Stable };
    p.update(cx, |p, cx| p.set_echo_settings_and_save(new, cx));
    cx.run_until_parked();
    p.read_with(cx, |p, _| assert_eq!(p.echo_settings(), new));
    let file = std::fs::read_to_string(f.home.join(".tool-agents/untype-studio/.env")).expect(".env");
    assert!(file.contains("UNTYPE_STUDIO_ECHO_SUPPRESSION=off"), "{file}");
    assert!(file.contains("UNTYPE_STUDIO_ECHO_ADAPTATION=stable"), "{file}");
    assert!(file.contains("UNTYPE_STUDIO_ECHO_STRENGTH=0.8"), "{file}");

    // Space and the Playback menu act on this player.
    let keys = PlayerKeys(p.clone());
    cx.update(|cx| keys.toggle_play(cx));
    p.read_with(cx, |p, _| assert!(p.is_playing()));
    cx.update(|cx| keys.toggle_play(cx));
    p.read_with(cx, |p, _| assert!(!p.is_playing()));
    cx.update(|cx| keys.skip(1.5, cx));
    p.read_with(cx, |p, _| assert_eq!(p.current_time(), 1.5));
    cx.update(|cx| keys.skip(-5.0, cx));
    p.read_with(cx, |p, _| assert_eq!(p.current_time(), 0.0));

    // Play: the engine renders (here: offline, pulled by the test), and
    // the 20 Hz timer moves the time.
    p.update(cx, |p, cx| p.play(cx));
    let format = AudioFormat::standard(RATE, 1).expect("a format");
    let mut out = PcmBuffer::new(&format, 4_096).expect("a buffer");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut rendered = 0u32;
    while rendered < 4_000 {
        p.update(cx, |p, cx| {
            p.pump(cx);
            p.engine().render_offline(1_024, &mut out).expect("rendered");
        });
        rendered += 1_024;
        std::thread::sleep(Duration::from_millis(2));
        assert!(Instant::now() < deadline);
    }
    p.read_with(cx, |p, _| assert_eq!(p.current_time(), 0.0, "the time moves with the timer only"));
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    let now = p.read_with(cx, |p, _| p.current_time());
    assert!(now > 0.1 && now < 0.45, "about a quarter of a second was rendered: {now}");
    ws.read_with(cx, |ws, cx| assert_eq!(ws.active_entry_id(cx), None, "before the first line at 0.5"));
    p.update(cx, |p, cx| {
        p.pause(cx);
        p.seek(2.6, cx);
    });
    ws.read_with(cx, |ws, cx| assert_eq!(ws.active_entry_id(cx), Some(ws.entries()[1].id())));

    // Closing lets go of the files: the timer ends, the entities are
    // released, and the folder can be renamed and removed.
    let (weak_ws, weak_p) = (ws.downgrade(), p.downgrade());
    drop((ws, p, keys));
    store.update(cx, |store, cx| store.set_selection(BTreeSet::new(), cx));
    cx.run_until_parked();
    cx.update(|_| {});
    assert!(weak_ws.upgrade().is_none() && weak_p.upgrade().is_none());
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    let folder = f.library.join("Weekly sync-recording-2026-12-21-10-00");
    let moved = f.library.join("moved away");
    std::fs::rename(&folder, &moved).expect("the folder renamed");
    std::fs::remove_dir_all(&moved).expect("the folder removed");
}

// MARK: - Ask

#[gpui::test]
fn ask_streams_the_answer_and_saves_the_exchange(cx: &mut TestAppContext) {
    let server = AskServer::start(vec![
        Reply::Stream { first: vec!["The budget ", "review "], rest: vec!["moved to Thursday."] },
        Reply::Status("500 Internal Server Error", r#"{"error":{"message":"the model fell over"}}"#),
        Reply::Stream { first: vec!["Second ", "answer."], rest: vec![] },
    ]);
    let mut f = Fixture::new().asking(&server);
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let notes = f.library.join("Weekly sync-recording-2026-12-21-10-00/recording-2026-12-21-10-00.studio-qa.md");

    ws.update(cx, |ws, cx| {
        ws.ask("   ", cx);
        assert!(!ws.is_asking(), "nothing asked");
        ws.ask("  What moved?\n", cx);
        assert!(ws.is_asking());
        assert_eq!(ws.pending_question(), Some("What moved?"));
        assert_eq!(ws.streaming_answer(), "");
        assert_eq!(ws.ask_provider_line(), Some("OpenAI · test-model"));
        // One question at a time.
        ws.ask("And then?", cx);
        assert_eq!(ws.pending_question(), Some("What moved?"));
    });
    server.release(1);
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error, None);
        assert!(!ws.is_asking());
        assert_eq!(ws.streaming_answer(), "");
        assert_eq!(ws.exchanges().len(), 1);
        assert_eq!(ws.exchanges()[0].question, "What moved?");
        assert_eq!(ws.exchanges()[0].answer, "The budget review moved to Thursday.");
    });
    let text = std::fs::read_to_string(&notes).expect("the notes");
    assert!(text.starts_with("# Questions\n\n## What moved?\n\n_"), "{text}");
    assert!(text.contains(" · openai · test-model_\n\nThe budget review moved to Thursday.\n\n---\n\n"), "{text}");
    // The request carried the transcript.
    let bodies = server.bodies();
    assert!(bodies[0].contains("What moved?") && bodies[0].contains("The budget review moved to Thursday."), "{}", bodies[0]);

    // A failing provider: the error is shown, nothing is saved.
    ws.update(cx, |ws, cx| ws.ask("Again?", cx));
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert!(!ws.is_asking());
        let error = ws.last_error.clone().expect("an error");
        assert!(error.starts_with("Ask failed: "), "{error}");
        assert!(error.contains("500"), "{error}");
        assert_eq!(ws.exchanges().len(), 1);
    });
    assert_eq!(std::fs::read_to_string(&notes).expect("the notes"), text);

    // The next question carries the earlier exchange.
    ws.update(cx, |ws, cx| {
        ws.last_error = None;
        ws.ask("And after that?", cx);
    });
    server.release(3);
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error, None);
        assert_eq!(ws.exchanges().len(), 2);
        assert_eq!(ws.exchanges()[1].answer, "Second answer.");
    });
    let bodies = server.bodies();
    assert!(bodies[2].contains("What moved?") && bodies[2].contains("And after that?"), "{}", bodies[2]);
    let text = std::fs::read_to_string(&notes).expect("the notes");
    assert_eq!(text.matches("## ").count(), 2, "{text}");
}

#[gpui::test]
fn ask_can_be_stopped_and_needs_a_provider(cx: &mut TestAppContext) {
    let server = AskServer::start(vec![Reply::Stream { first: vec!["Half an "], rest: vec!["answer."] }]);
    let mut f = Fixture::new().asking(&server);
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    ws.update(cx, |ws, cx| {
        ws.ask("Will you finish?", cx);
        assert!(ws.is_asking());
        ws.stop_asking();
    });
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert!(!ws.is_asking());
        assert_eq!(ws.pending_question(), None);
        assert_eq!(ws.streaming_answer(), "");
        assert_eq!(ws.last_error, None, "a stopped question is not an error");
        // As in Swift, the stream of a cancelled task just ends: what had
        // arrived is kept as the answer (RecordingWorkspace.swift:525–528).
        assert_eq!(ws.exchanges().len(), 1);
        assert!("Half an answer.".starts_with(&ws.exchanges()[0].answer), "{:?}", ws.exchanges()[0].answer);
        assert_ne!(ws.exchanges()[0].answer, "Half an answer.", "the rest was never sent");
    });
    drop(server);

    // No provider configured: the kit's message, as it is.
    let mut bare = Fixture::new();
    let store = bare.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    ws.update(cx, |ws, cx| ws.ask("Anyone there?", cx));
    ws.read_with(cx, |ws, _| {
        assert!(!ws.is_asking());
        let error = ws.last_error.clone().expect("an error");
        assert!(!error.starts_with("Ask failed"), "{error}");
        assert!(error.contains("UNTYPE_STUDIO_ASK_PROVIDER"), "{error}");
    });
    ws.update(cx, |ws, cx| {
        ws.last_error = None;
        ws.generate_minutes(None, cx);
    });
    ws.read_with(cx, |ws, cx| {
        assert!(!ws.minutes_generating(cx));
        assert!(ws.last_error.as_deref().is_some_and(|e| e.contains("UNTYPE_STUDIO_ASK_PROVIDER")));
    });
}

// MARK: - Minutes

#[gpui::test]
fn minutes_are_written_in_the_background_while_recordings_are_switched(cx: &mut TestAppContext) {
    let server = AskServer::start(vec![
        Reply::Stream { first: vec!["# Notes\n\n", "- one"], rest: vec![" and two\n"] },
        Reply::Stream { first: vec!["# My side"], rest: vec!["\n\n- spoke first\n"] },
    ]);
    let mut f = Fixture::new().asking(&server);
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let rec = ws.read_with(cx, |ws, _| ws.recording().clone());
    let id = rec.id();
    let name = "Weekly sync-recording-2026-12-21-10-00";
    let file = f.library.join(name).join("recording-2026-12-21-10-00.minutes.md");
    let old = std::fs::read_to_string(&file).expect("the minutes written before");
    let jobs = store.read_with(cx, |store, _| store.minutes_jobs().clone());

    ws.update(cx, |ws, cx| {
        ws.generate_minutes(Some("English"), cx);
        assert!(ws.minutes_generating(cx));
        assert!(ws.is_minutes_running(MinutesScope::Whole, cx) && !ws.is_minutes_running(MinutesScope::Microphone, cx));
        assert_eq!(ws.ask_provider_line(), Some("OpenAI · test-model"));
        assert_eq!(ws.minutes(cx), "", "the text being received, not the saved one");
        // Asking again while they are written does nothing.
        ws.generate_minutes(None, cx);
    });
    cx.run_until_parked();
    store.read_with(cx, |store, cx| {
        assert_eq!(store.running_minutes(cx), [name.to_string()]);
        assert_eq!(store.minutes_row_state(&id, cx), MinutesRowState::Running);
        assert!(!store.is_busy_with_files(), "minutes are not a file job");
    });
    pump_until(&store, cx, "the first tokens", |cx| ws.read_with(cx, |ws, cx| ws.minutes(cx) == "# Notes\n\n- one"));
    let body = server.bodies().remove(0);
    assert!(body.contains("English") && body.contains("The budget review moved to Thursday."), "{body}");

    // Meanwhile the recording can neither be renamed nor trashed.
    let busy = format!("The minutes of “{name}” are being written. Wait for them to finish, or stop them, first.");
    let refused = store.update(cx, |store, cx| store.rename(&rec, "Other name", cx));
    assert_eq!(cx.foreground_executor().block_on(refused).as_deref(), Some(busy.as_str()));
    store.update(cx, |store, cx| store.move_to_trash(std::slice::from_ref(&rec), cx)).detach();
    store.update(cx, |store, _| {
        assert_eq!(store.file_op_error.as_deref(), Some(busy.as_str()));
        assert!(store.workspace().is_some(), "still open");
        store.file_op_error = None;
    });
    assert!(f.library.join(name).is_dir());
    // Nor can its cuts be written into it.
    ws.update(cx, |ws, cx| ws.add_cut(CutRange::new(1.0, 2.0), cx));
    store.update(cx, |store, cx| store.apply_cuts(&ws, cx)).detach();
    store.update(cx, |store, _| {
        assert_eq!(store.file_op_error.take().as_deref(), Some(busy.as_str()));
        assert!(store.workspace().is_some() && store.job_progress().is_none());
    });
    // Another recording is not held up.
    let other = recording(&store, cx, "recording-2026-12-18");
    store.read_with(cx, |store, cx| assert_eq!(store.minutes_busy(&other, true, cx), None));

    // Switch to another recording: the job goes on.
    drop(ws);
    let _other = open(&store, cx, "recording-2026-12-18");
    store.read_with(cx, |store, cx| assert_eq!(store.minutes_row_state(&id, cx), MinutesRowState::Running));
    assert_eq!(std::fs::read_to_string(&file).expect("the minutes"), old, "nothing written yet");
    server.release(1);
    let ended = jobs.update(cx, |jobs, cx| jobs.wait(&id, cx));
    assert_eq!(ended.len(), 1);
    assert!(ended[0].saved && ended[0].error.is_none());
    cx.run_until_parked();
    let written = std::fs::read_to_string(&file).expect("the minutes");
    assert!(written.starts_with("# Notes\n\n- one and two\n\n---\n_Generated by untype studio · openai · test-model · "), "{written}");
    store.read_with(cx, |store, cx| {
        assert!(store.running_minutes(cx).is_empty());
        assert_eq!(store.minutes_row_state(&id, cx), MinutesRowState::None);
        assert!(!store.is_scanning(), "the library was scanned again for the row's mark");
    });

    // Back on the recording: the new minutes; and one side's minutes are
    // written while it is open.
    let ws = open(&store, cx, "Weekly sync");
    ws.update(cx, |ws, cx| {
        assert_eq!(ws.minutes(cx), written);
        ws.minutes_scope = MinutesScope::Microphone;
        assert_eq!(ws.minutes(cx), "");
        ws.generate_minutes(None, cx);
        assert!(ws.minutes_generating(cx));
    });
    store.read_with(cx, |store, cx| {
        assert_eq!(store.running_minutes(cx), [format!("{name} (Mic)")]);
    });
    server.release(2);
    let mic_id = MinutesScope::Microphone.job_id(&id);
    let ended = jobs.update(cx, |jobs, cx| jobs.wait(&mic_id, cx));
    assert!(ended[0].saved, "{ended:?}");
    cx.run_until_parked();
    ws.read_with(cx, |ws, cx| {
        assert!(!ws.minutes_generating(cx));
        assert!(ws.has_minutes(MinutesScope::Microphone), "the open workspace read the file again");
        assert!(ws.minutes(cx).starts_with("# My side\n\n- spoke first\n\n---\n"), "{}", ws.minutes(cx));
        assert!(ws.has_minutes(MinutesScope::Whole));
    });
    let body = server.bodies().remove(1);
    assert!(body.contains("Good morning") && !body.contains("The budget review moved to Thursday."), "the mic side's lines only: {body}");
    // Now it can be renamed.
    store.read_with(cx, |store, cx| assert_eq!(store.minutes_busy(&rec, true, cx), None));
}

#[gpui::test]
fn minutes_can_be_stopped_and_a_failure_stays_until_dismissed(cx: &mut TestAppContext) {
    let server = AskServer::start(vec![
        Reply::Stream { first: vec!["# Never"], rest: vec![" finished"] },
        Reply::Status("500 Internal Server Error", r#"{"error":{"message":"the model fell over"}}"#),
        Reply::Stream { first: vec![], rest: vec!["# Third time"] },
    ]);
    let mut f = Fixture::new().asking(&server);
    let store = f.store(cx);
    let ws = open(&store, cx, "Quarterly");
    let id = ws.read_with(cx, |ws, _| ws.recording().id());
    let file = ws.read_with(cx, |ws, _| ws.minutes_url());
    let jobs = store.read_with(cx, |store, _| store.minutes_jobs().clone());
    assert!(!file.exists());

    // Stopped: nothing is saved, and it is not an error.
    ws.update(cx, |ws, cx| ws.generate_minutes(None, cx));
    pump_until(&store, cx, "the first token", |cx| ws.read_with(cx, |ws, cx| ws.minutes(cx) == "# Never"));
    ws.update(cx, |ws, cx| ws.stop_minutes(cx));
    server.release(1);
    let ended = jobs.update(cx, |jobs, cx| jobs.wait(&id, cx));
    cx.run_until_parked();
    assert!(ended.len() == 1 && !ended[0].saved && ended[0].error.is_none(), "{ended:?}");
    assert!(!file.exists());
    ws.read_with(cx, |ws, cx| {
        assert!(!ws.minutes_generating(cx));
        assert_eq!(ws.minutes_error(cx), None);
        assert_eq!(ws.minutes(cx), "");
    });
    store.read_with(cx, |store, cx| assert_eq!(store.minutes_row_state(&id, cx), MinutesRowState::None));

    // Failed: the error stays with the recording, also while another is open.
    ws.update(cx, |ws, cx| ws.generate_minutes(None, cx));
    let ended = jobs.update(cx, |jobs, cx| jobs.wait(&id, cx));
    cx.run_until_parked();
    assert!(!ended[0].saved);
    let error = ws.read_with(cx, |ws, cx| ws.minutes_error(cx)).expect("an error");
    assert!(error.starts_with("Minutes failed: ") && error.contains("500"), "{error}");
    assert_eq!(ended[0].error.as_deref(), Some(error.as_str()));
    store.read_with(cx, |store, cx| {
        assert_eq!(store.minutes_row_state(&id, cx), MinutesRowState::Failed);
        assert!(store.running_minutes(cx).is_empty());
    });
    drop(ws);
    let _other = open(&store, cx, "Weekly sync");
    let ws = open(&store, cx, "Quarterly");
    ws.read_with(cx, |ws, cx| {
        assert_eq!(ws.minutes_error(cx).as_deref(), Some(error.as_str()));
        assert!(!ws.minutes_generating(cx));
    });
    assert!(!file.exists());
    ws.update(cx, |ws, cx| ws.dismiss_minutes_error(cx));
    ws.read_with(cx, |ws, cx| assert_eq!(ws.minutes_error(cx), None));
    store.read_with(cx, |store, cx| assert_eq!(store.minutes_row_state(&id, cx), MinutesRowState::None));

    // Started again, it replaces the failure and is written.
    ws.update(cx, |ws, cx| ws.generate_minutes(None, cx));
    server.release(3);
    let ended = jobs.update(cx, |jobs, cx| jobs.wait(&id, cx));
    cx.run_until_parked();
    assert!(ended[0].saved);
    ws.read_with(cx, |ws, cx| assert!(ws.minutes(cx).starts_with("# Third time\n\n---\n"), "{}", ws.minutes(cx)));
    store.read_with(cx, |store, _| {
        let rec = store.recordings().iter().find(|r| r.id() == id).expect("the recording");
        assert!(rec.attachments.iter().any(|a| a.to_string_lossy().ends_with(".minutes.md")), "the row's mark");
    });
}

#[gpui::test]
fn minutes_go_to_the_trash(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let unique = f.unique_split();
    let store = f.store(cx);
    let ws = open(&store, cx, &unique.stem);
    ws.update(cx, |ws, cx| {
        assert!(ws.has_minutes(MinutesScope::Whole));
        // Nothing to delete for a side without minutes.
        ws.minutes_scope = MinutesScope::System;
        ws.delete_minutes(cx);
        assert_eq!(ws.last_error, None);
        ws.minutes_scope = MinutesScope::Whole;
        ws.delete_minutes(cx);
        assert_eq!(ws.last_error, None);
        assert!(!ws.has_minutes(MinutesScope::Whole));
        assert_eq!(ws.minutes(cx), "");
    });
    assert!(!unique.file("minutes.md").exists());
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        let rec = store.recordings().iter().find(|r| r.stem == unique.stem).expect("the recording");
        assert!(!rec.attachments.iter().any(|a| a.to_string_lossy().ends_with(".minutes.md")), "the row's mark is gone");
        assert_eq!(store.workspace().map(|w| w.entity_id()), Some(ws.entity_id()), "still open");
    });
    assert_eq!(unique.empty_trash(), [format!("{}.minutes.md", unique.stem)]);
}

// MARK: - Re-transcription

#[gpui::test]
fn retranscription_adds_a_transcript_and_shows_it_alone(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "recording-2026-12-18");
    let folder = f.library.join("recording-2026-12-18-14-30");

    // A provider that cannot be made: the reason, and nothing starts.
    ws.update(cx, |ws, cx| {
        ws.retranscribe("soniox", &[], cx);
        assert!(!ws.is_retranscribing());
        assert_eq!(ws.last_error.take().as_deref(), Some("no test provider is named soniox"));
        assert_eq!(ws.retranscribe_progress(), None);
    });

    // Cancelled before it ran: silent.
    ws.update(cx, |ws, cx| {
        ws.retranscribe("fake", &["el".to_string()], cx);
        assert!(ws.is_retranscribing());
        let progress = ws.retranscribe_progress().expect("progress");
        assert_eq!((progress.fraction, progress.segments_so_far, progress.last_text.clone()), (0.0, 0, None));
        // One at a time.
        ws.retranscribe("fake", &[], cx);
        ws.cancel_retranscribe();
    });
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert!(!ws.is_retranscribing());
        assert_eq!(ws.retranscribe_progress(), None);
        assert_eq!(ws.retranscribe_done(), None);
        assert_eq!(ws.last_error, None);
        assert_eq!(ws.entries().len(), 2);
    });

    ws.update(cx, |ws, cx| ws.retranscribe("fake", &["el".to_string()], cx));
    cx.run_until_parked();
    let new = ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error, None);
        assert!(!ws.is_retranscribing());
        assert_eq!(ws.retranscribe_progress(), None);
        let done = ws.retranscribe_done().expect("a result");
        assert_eq!(done.files.len(), 1);
        assert!(done.segment_count >= 1);
        done.files[0].clone()
    });
    let name = new.file_name().expect("a name").to_string_lossy().to_string();
    assert!(name.starts_with("recording-2026-12-18-14-30.fake-") && name.ends_with(".transcript.jsonl"), "{name}");
    assert!(folder.join(&name).is_file());
    // The library rescanned, the workspace adopted the recording and shows
    // the new transcript alone; its lines are placed exactly.
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.recording().transcripts.len(), 2);
        assert_eq!(ws.documents().len(), 2);
        assert_eq!(ws.visible_transcripts(), &BTreeSet::from([new.clone()]));
        assert!(!ws.entries().is_empty());
        assert!(ws.entries().iter().all(|e| e.segment.text == "a line from the fake provider"), "{:?}", texts_of(ws));
        assert_eq!(ws.entries()[0].start, 0.0);
        let file = ws.recording().transcripts.iter().find(|t| t.url == new).expect("the new transcript");
        assert!(ws.is_exact(file));
        assert_eq!(ws.metadata().exact_timing_transcripts, [name.clone()]);
    });
    store.read_with(cx, |store, _| {
        assert_eq!(store.workspace().map(|w| w.entity_id()), Some(ws.entity_id()), "the same workspace");
    });
}

/// The library is often a link (`~/Recordings` to a folder in iCloud
/// Drive): the scan and the retranscriber then write the same file's path
/// differently.
#[gpui::test]
fn retranscription_is_shown_in_a_library_that_is_a_link(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let real = f.home.join("the real library");
    std::fs::rename(&f.library, &real).expect("moved");
    std::os::unix::fs::symlink(&real, &f.library).expect("the link");
    let store = f.store(cx);
    let ws = open(&store, cx, "recording-2026-12-18");
    ws.update(cx, |ws, cx| ws.retranscribe("fake", &["el".to_string()], cx));
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error, None);
        let shown: Vec<_> = ws.recording().transcripts.iter().filter(|t| ws.visible_transcripts().contains(&t.url)).collect();
        assert_eq!(shown.len(), 1, "the new transcript alone");
        assert!(!ws.entries().is_empty());
        assert!(ws.entries().iter().all(|e| e.segment.text == "a line from the fake provider"), "{:?}", texts_of(ws));
    });
}

// MARK: - The inspector's panels (views/inspector_pane.rs)

/// A window with nothing in it: the panels are made in it (their fields
/// need one) and never drawn.
struct Blank;

impl gpui::Render for Blank {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        gpui::div()
    }
}

fn panel_window(cx: &mut TestAppContext) -> gpui::WindowHandle<Blank> {
    // What `native_look::theme::init` does, without AppKit's colours
    // (those want the main thread; nothing is drawn here).
    cx.update(gpui_component::init);
    cx.add_window(|_, _| Blank)
}

fn inspector(
    window: gpui::WindowHandle<Blank>,
    ws: &Entity<RecordingWorkspace>,
    defaults: &UserDefaults,
    cx: &mut TestAppContext,
) -> Entity<InspectorPane> {
    let (ws, defaults) = (ws.clone(), defaults.clone());
    window
        .update(cx, |_, window, cx| cx.new(|cx| InspectorPane::with_defaults(ws, defaults, window, cx)))
        .expect("the window")
}

/// What typing `text` into a field does: the value, then `Change`
/// (`set_value` alone is not an edit).
fn type_into(
    window: gpui::WindowHandle<Blank>,
    field: &Entity<native_look::prelude::InputState>,
    text: &str,
    cx: &mut TestAppContext,
) {
    let (field, text) = (field.clone(), text.to_string());
    window
        .update(cx, |_, window, cx| {
            field.update(cx, |state, cx| {
                state.set_value(text, window, cx);
                cx.emit(native_look::prelude::InputEvent::Change);
            })
        })
        .expect("the window");
    cx.run_until_parked();
}

#[gpui::test]
fn the_inspector_tab_is_stored_and_its_panel_made_anew(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let suite = Suite::new("inspector-tab");
    assert_eq!(InspectorPane::stored_tab(&suite.defaults), Tab::Ask, "nothing stored: Ask");
    suite.defaults.set_string(InspectorPane::TAB_KEY, "Nonsense");
    assert_eq!(InspectorPane::stored_tab(&suite.defaults), Tab::Ask, "no such tab: Ask");
    suite.defaults.set_string(InspectorPane::TAB_KEY, "Re-transcribe");

    let window = panel_window(cx);
    let pane = inspector(window, &ws, &suite.defaults, cx);
    pane.read_with(cx, |pane, _| {
        assert_eq!(pane.tab(), Tab::Retranscribe);
        assert!(pane.retranscribe_panel().is_some() && pane.ask_panel().is_none());
    });
    for tab in Tab::ALL_CASES {
        window.update(cx, |_, window, cx| pane.update(cx, |pane, cx| pane.set_tab(tab, window, cx))).expect("the window");
        assert_eq!(suite.defaults.string(InspectorPane::TAB_KEY).as_deref(), Some(tab.raw_value()));
        pane.read_with(cx, |pane, _| {
            assert_eq!(pane.tab(), tab);
            let shown = [
                pane.ask_panel().is_some(),
                pane.minutes_panel().is_some(),
                pane.speakers_panel().is_some(),
                pane.cut_panel().is_some(),
                pane.retranscribe_panel().is_some(),
                pane.info_panel().is_some(),
            ];
            let expected: Vec<bool> = Tab::ALL_CASES.iter().map(|t| *t == tab).collect();
            assert_eq!(shown.to_vec(), expected, "one panel, the tab's");
        });
    }
    // Another recording's pane starts on the stored tab.
    let other = inspector(window, &ws, &suite.defaults, cx);
    other.read_with(cx, |pane, _| assert_eq!(pane.tab(), Tab::Info));
}

#[gpui::test]
fn the_ask_panel_sends_the_question_and_empties_the_field(cx: &mut TestAppContext) {
    let server = AskServer::start(vec![Reply::Stream { first: vec!["Thursday ", "it is."], rest: vec![] }]);
    let mut f = Fixture::new().asking(&server);
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let suite = Suite::new("inspector-ask");
    let window = panel_window(cx);
    let pane = inspector(window, &ws, &suite.defaults, cx);
    let panel = pane.read_with(cx, |pane, _| pane.ask_panel().cloned()).expect("the Ask panel");
    let question = panel.read_with(cx, |panel, _| panel.question().clone());

    panel.read_with(cx, |panel, cx| assert!(!panel.can_ask(cx), "no question"));
    let set = |text: &str, cx: &mut TestAppContext| {
        let (question, text) = (question.clone(), text.to_string());
        window.update(cx, |_, window, cx| question.update(cx, |state, cx| state.set_value(text, window, cx))).expect("the window");
    };
    set("   ", cx);
    panel.read_with(cx, |panel, cx| assert!(!panel.can_ask(cx), "white space is no question"));
    set("  When is the review? ", cx);
    panel.read_with(cx, |panel, cx| assert!(panel.can_ask(cx)));

    window.update(cx, |_, window, cx| panel.update(cx, |panel, cx| panel.send(window, cx))).expect("the window");
    ws.read_with(cx, |ws, _| {
        assert!(ws.is_asking());
        assert_eq!(ws.pending_question(), Some("When is the review?"));
    });
    assert_eq!(question.read_with(cx, |state, _| state.value().to_string()), "", "`question = \"\"`");
    set("And after that?", cx);
    panel.read_with(cx, |panel, cx| assert!(!panel.can_ask(cx), "one question at a time"));

    server.release(1);
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error, None);
        assert_eq!(ws.exchanges().len(), 1);
        assert_eq!(ws.exchanges()[0].answer, "Thursday it is.");
    });
    panel.read_with(cx, |panel, cx| assert!(panel.can_ask(cx), "the next question can be asked"));
}

#[gpui::test]
fn speaker_names_are_drafted_then_saved(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "Weekly sync");
    let suite = Suite::new("inspector-speakers");
    suite.defaults.set_string(InspectorPane::TAB_KEY, "Speakers");
    let window = panel_window(cx);
    let pane = inspector(window, &ws, &suite.defaults, cx);
    let panel = pane.read_with(cx, |pane, _| pane.speakers_panel().cloned()).expect("the Speakers panel");
    let raws: Vec<String> = ws.read_with(cx, |ws, _| ws.speakers().into_iter().filter_map(|s| s.raw).collect());
    assert!(raws.len() >= 2, "{raws:?}");
    let field = |raw: &str, cx: &mut TestAppContext| panel.read_with(cx, |panel, _| panel.field(raw).cloned()).expect("a field");

    // Nothing drafted: saving changes nothing.
    window.update(cx, |_, window, cx| panel.update(cx, |panel, cx| panel.save_all(window, cx))).expect("the window");
    ws.read_with(cx, |ws, _| assert!(ws.metadata().speaker_names.is_empty()));

    type_into(window, &field(&raws[0], cx), "Ada", cx);
    type_into(window, &field(&raws[1], cx), "Ben", cx);
    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.drafts().get(&raws[0]).map(String::as_str), Some("Ada"));
        assert_eq!(panel.drafts().len(), 2);
    });
    ws.read_with(cx, |ws, _| assert!(ws.metadata().speaker_names.is_empty(), "a draft is not a name yet"));

    // `.onSubmit { save(raw) }`: that speaker alone.
    let first = raws[0].clone();
    window.update(cx, |_, window, cx| panel.update(cx, |panel, cx| panel.save(&first, window, cx))).expect("the window");
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.metadata().speaker_names.get(&raws[0]).map(String::as_str), Some("Ada"));
        assert_eq!(ws.metadata().speaker_names.get(&raws[1]), None);
    });
    panel.read_with(cx, |panel, _| assert_eq!(panel.drafts().keys().collect::<Vec<_>>(), [&raws[1]]));

    // Save Names: every draft.
    window.update(cx, |_, window, cx| panel.update(cx, |panel, cx| panel.save_all(window, cx))).expect("the window");
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| assert_eq!(ws.metadata().speaker_names.get(&raws[1]).map(String::as_str), Some("Ben")));
    panel.read_with(cx, |panel, _| assert!(panel.drafts().is_empty()));
    assert_eq!(field(&raws[0], cx).read_with(cx, |state, _| state.value().to_string()), "Ada", "the field shows the saved name");
}

#[gpui::test]
fn the_minutes_language_and_the_retranscription_choices_are_stored(cx: &mut TestAppContext) {
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "recording-2026-12-18");
    let suite = Suite::new("inspector-stored");
    suite.defaults.set_string(InspectorPane::TAB_KEY, "Minutes");
    suite.defaults.set_string(MinutesPanel::LANGUAGE_KEY, "Greek");
    let window = panel_window(cx);
    let pane = inspector(window, &ws, &suite.defaults, cx);

    let minutes = pane.read_with(cx, |pane, _| pane.minutes_panel().cloned()).expect("the Minutes panel");
    let language = minutes.read_with(cx, |panel, _| panel.language().clone());
    assert_eq!(language.read_with(cx, |state, _| state.value().to_string()), "Greek");
    type_into(window, &language, "German", cx);
    assert_eq!(suite.defaults.string(MinutesPanel::LANGUAGE_KEY).as_deref(), Some("German"));

    window.update(cx, |_, window, cx| pane.update(cx, |pane, cx| pane.set_tab(Tab::Retranscribe, window, cx))).expect("the window");
    let panel = pane.read_with(cx, |pane, _| pane.retranscribe_panel().cloned()).expect("the Re-transcribe panel");
    panel.read_with(cx, |panel, cx| {
        assert_eq!(panel.provider(), "cohere", "nothing stored: Cohere Transcribe 2");
        assert_eq!(panel.languages().read(cx).value().as_ref(), "");
    });
    // A choice from before 0.11: Cohere Transcribe 2 stands for it.
    suite.defaults.set_string(RetranscribePanel::PROVIDER_KEY, "parakeet");
    let old = inspector(window, &ws, &suite.defaults, cx);
    let old = old.read_with(cx, |pane, _| pane.retranscribe_panel().cloned()).expect("the Re-transcribe panel");
    old.read_with(cx, |panel, _| assert_eq!(panel.provider(), "cohere"));
    panel.update(cx, |panel, cx| panel.set_provider("fake", cx));
    assert_eq!(suite.defaults.string(RetranscribePanel::PROVIDER_KEY).as_deref(), Some("fake"));
    let languages = panel.read_with(cx, |panel, _| panel.languages().clone());
    type_into(window, &languages, " el, ,en ", cx);
    assert_eq!(suite.defaults.string(RetranscribePanel::LANGUAGES_KEY).as_deref(), Some(" el, ,en "));

    // The button: the stored provider with the languages listed.
    panel.update(cx, |panel, cx| panel.start(cx));
    ws.read_with(cx, |ws, _| assert!(ws.is_retranscribing()));
    cx.run_until_parked();
    ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error, None);
        assert_eq!(ws.retranscribe_done().expect("a result").files.len(), 1);
    });

    // A pane made later starts from what was stored.
    let later = inspector(window, &ws, &suite.defaults, cx);
    let panel = later.read_with(cx, |pane, _| pane.retranscribe_panel().cloned()).expect("the Re-transcribe panel");
    panel.read_with(cx, |panel, cx| {
        assert_eq!(panel.provider(), "fake");
        assert_eq!(panel.languages().read(cx).value().as_ref(), " el, ,en ");
    });
}

#[gpui::test]
fn settings_and_the_retranscribe_tab_share_the_languages_and_show_the_model(cx: &mut TestAppContext) {
    use untype_studio::views::on_device_settings::{OnDeviceModelDownload, OnDeviceSettingsPane};
    use untype_studio_kit::retranscribe::{OnDeviceModel, OnDeviceModelKind, OnDeviceModelStatus};
    let mut f = Fixture::new();
    let store = f.store(cx);
    let ws = open(&store, cx, "recording-2026-12-18");
    let suite = Suite::new("cohere-settings");
    let models = tempfile::tempdir().unwrap();
    // A part of the smallest file: an interrupted download.
    std::fs::write(models.path().join("silero-vad-v6.2-F32.gguf.partial"), b"half").unwrap();
    std::fs::write(models.path().join("not-ours"), b"x").unwrap();
    let download = cx.update(|cx| {
        let kind = OnDeviceModelKind::Cohere;
        OnDeviceModelDownload::install(kind, Ok(OnDeviceModel::in_folder(kind, models.path().to_path_buf())), cx)
    });

    let window = panel_window(cx);
    let inspector = inspector(window, &ws, &suite.defaults, cx);
    window.update(cx, |_, window, cx| inspector.update(cx, |pane, cx| pane.set_tab(Tab::Retranscribe, window, cx))).unwrap();
    let tab = inspector.read_with(cx, |pane, _| pane.retranscribe_panel().cloned()).expect("the Re-transcribe panel");
    let tab = tab.read_with(cx, |panel, _| panel.languages().clone());
    let defaults = suite.defaults.clone();
    let pane = window.update(cx, |_, window, cx| cx.new(|cx| OnDeviceSettingsPane::new(OnDeviceModelKind::Cohere, defaults, window, cx))).unwrap();
    let field = pane.read_with(cx, |pane, _| pane.languages().clone());

    // What is typed in one place is in the other, and stored.
    type_into(window, &field, "el, en", cx);
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |state, _| state.value().to_string()), "el, en");
    assert_eq!(suite.defaults.string(RetranscribePanel::LANGUAGES_KEY).as_deref(), Some("el, en"));
    type_into(window, &tab, "de", cx);
    cx.run_until_parked();
    assert_eq!(field.read_with(cx, |state, _| state.value().to_string()), "de");

    let status = download.read_with(cx, |d, _| d.status()).expect("a folder");
    assert_eq!((status.bytes, status.is_installed()), (4, false));
    let of = |bytes| OnDeviceSettingsPane::status_text(OnDeviceModelStatus { bytes, total: 2_380_296_544 });
    assert_eq!(of(0), "Not downloaded (2.4 GB)");
    assert_eq!(of(1_200_000_000), "1.2 GB of 2.4 GB downloaded");
    assert_eq!(of(2_380_296_544), "Downloaded (2.4 GB)");

    // Remove takes the model's files only.
    download.update(cx, |d, cx| d.remove(cx));
    download.read_with(cx, |d, _| assert_eq!((d.error(), d.status().unwrap().bytes), (None, 0)));
    assert!(models.path().join("not-ours").exists());
    assert!(OnDeviceModel::languages_error(OnDeviceModelKind::Cohere, &["tr".to_string()]).unwrap().contains("does not know the language 'tr'"));
    assert_eq!(OnDeviceModel::languages_error(OnDeviceModelKind::Cohere, &["el-GR".to_string(), "en".to_string()]), None);
    assert_eq!(OnDeviceModel::languages_error(OnDeviceModelKind::Whisper, &["tr".to_string()]), None);
}

// MARK: - Files in iCloud (not in Swift)

/// Stands in for iCloud: a file that is evicted keeps its name and loses its
/// content, so whoever reads it before it was fetched reads nothing.
#[derive(Clone, Default)]
struct FakeCloud {
    away: Arc<std::sync::Mutex<HashMap<PathBuf, Vec<u8>>>>,
    offline: Arc<std::sync::atomic::AtomicBool>,
}

impl FakeCloud {
    fn evict(&self, path: &Path) {
        let content = std::fs::read(path).expect("the file to evict");
        std::fs::write(path, b"").expect("the file emptied");
        self.away.lock().unwrap().insert(path.to_path_buf(), content);
    }

    fn cloud(&self) -> Cloud {
        let (away, held, offline) = (self.away.clone(), self.away.clone(), self.offline.clone());
        Cloud {
            is_missing: Arc::new(move |path| away.lock().unwrap().contains_key(path)),
            fetch: Arc::new(move |path| {
                if offline.load(std::sync::atomic::Ordering::SeqCst) {
                    return Err(std::io::Error::other("offline"));
                }
                let content = held.lock().unwrap().remove(path).expect("only a missing file is fetched");
                std::fs::write(path, content)
            }),
        }
    }
}

const WEEKLY: &str = "Weekly sync-recording-2026-12-21-10-00/recording-2026-12-21-10-00";

#[gpui::test]
fn a_recording_in_icloud_is_fetched_before_anything_opens_it(cx: &mut TestAppContext) {
    let fake = FakeCloud::default();
    let mut f = Fixture::new();
    f.cloud = fake.cloud();
    let store = f.store(cx);
    let file = |suffix: &str| f.library.join(format!("{WEEKLY}.{suffix}"));
    for suffix in ["mic.wav", "system.wav", "transcript.jsonl", "studio.json", "minutes.md"] {
        fake.evict(&file(suffix));
    }
    // Menus ask for these each time they are built: they do not wait.
    let rec = recording(&store, cx, "Weekly sync");
    store.read_with(cx, |store, _| {
        assert_eq!(store.rename_title(&rec, RenameSource::Minutes), None);
        assert_eq!(store.rename_title(&rec, RenameSource::Meeting), None);
    });

    store.update(cx, |store, cx| store.set_selected_id(Some(rec.id()), cx));
    let ws = store.read_with(cx, |store, _| store.workspace().cloned()).expect("a workspace");
    ws.read_with(cx, |ws, _| assert!(ws.is_downloading() && !ws.is_loaded()));
    // Nothing is saved over a studio.json that has not come.
    ws.update(cx, |ws, cx| ws.unlink_meeting(cx));
    ws.update(cx, |ws, _| assert!(ws.last_error.take().is_some_and(|e| e.contains("still coming from iCloud"))));

    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let states = seen.clone();
    let _watching = cx.update(|cx| {
        cx.observe(&ws, move |ws, cx| {
            let ws = ws.read(cx);
            states.borrow_mut().push((ws.is_loaded(), ws.is_downloading(), ws.player().read(cx).duration()));
        })
    });
    cx.run_until_parked();
    // The transcript is there while the audio is still on its way.
    assert!(seen.borrow().contains(&(true, true, 0.0)), "{:?}", seen.borrow());
    assert_eq!(seen.borrow().last(), Some(&(true, false, 3.0)));
    ws.read_with(cx, |ws, cx| {
        assert_eq!(ws.entries().len(), 3);
        assert_eq!(ws.metadata_error(), None);
        assert_eq!(ws.metadata().meeting.as_ref().map(|m| m.subject.as_str()), Some("Weekly sync"));
        assert!(ws.minutes(cx).starts_with("# Weekly sync decisions"));
        assert_eq!(ws.waveform().duration, 3.0);
        assert_eq!(ws.player().read(cx).load_error(), None);
    });
    assert!(fake.away.lock().unwrap().is_empty());
}

#[gpui::test]
fn audio_that_does_not_come_from_icloud_is_said_and_the_transcript_stays(cx: &mut TestAppContext) {
    let fake = FakeCloud::default();
    let mut f = Fixture::new();
    f.cloud = fake.cloud();
    let store = f.store(cx);
    fake.evict(&f.library.join(format!("{WEEKLY}.system.wav")));
    fake.offline.store(true, std::sync::atomic::Ordering::SeqCst);
    let ws = open(&store, cx, "Weekly sync");
    ws.read_with(cx, |ws, cx| {
        assert_eq!(ws.entries().len(), 3);
        assert!(!ws.is_downloading());
        let error = ws.player().read(cx).load_error().expect("an error").to_string();
        assert_eq!(error, "recording-2026-12-21-10-00.system.wav could not be downloaded from iCloud (offline).");
    });
}

#[gpui::test]
fn the_search_takes_what_is_here_first_and_the_rest_as_it_comes(cx: &mut TestAppContext) {
    let fake = FakeCloud::default();
    let mut f = Fixture::new();
    f.cloud = fake.cloud();
    fake.evict(&f.library.join(format!("{WEEKLY}.transcript.jsonl")));
    fake.offline.store(true, std::sync::atomic::Ordering::SeqCst);
    let store = f.store(cx);
    let lines = store.read_with(cx, |store, _| {
        assert_eq!(store.not_indexed(), 1);
        assert!(store.indexed_lines() > 0, "what is on this Mac is searched");
        assert!(LibrarySidebar::footer(store).ends_with("lines indexed · 1 in iCloud"));
        store.indexed_lines()
    });
    // The connection is back; the next rescan brings it.
    fake.offline.store(false, std::sync::atomic::Ordering::SeqCst);
    store.update(cx, |store, cx| store.rescan(cx)).detach();
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        assert_eq!((store.not_indexed(), store.indexed_lines()), (0, lines + 3));
        assert!(LibrarySidebar::footer(store).ends_with("lines indexed"));
    });
}
