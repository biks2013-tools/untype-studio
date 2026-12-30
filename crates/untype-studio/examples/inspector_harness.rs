//! Development harness for `views::inspector_pane` and `views::join_view`
//! (PHASE B2), used to compare them with the Swift app on a synthetic
//! library. Not part of the app.
//!
//!   inspector_harness build-home <home> <ask server port>
//!       the synthetic library of `examples/synthetic_library.rs` plus what
//!       the inspector's states need (see `build_home`).
//!   inspector_harness run [<recording folder>] [--top N] [--bottom N] [--real] [--do a,b,…]
//!       the app's window with the inspector of the open recording over the
//!       right 390 pt of the detail column, from N pt below the window's
//!       top. `--do` runs model actions one after the other (see `act`).
//!
//! Run with `CFFIXED_USER_HOME=<home>`; never with the account's home.

#[path = "../tests/common/mod.rs"]
mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{App, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div, prelude::*, px};
use native_look::prelude::*;
use native_look::shell::{self, WindowConfig};
use ntakker_core::foundation::date as nfdate;
use ntakker_core::{JSONLTranscriptWriter, SourceTag};
use untype_studio::model::library_store::LibraryStore;
use untype_studio::untype_studio_app::{OpenSettings, PlaybackKeys, StudioAppDelegate};
use untype_studio::views::content_view::ContentView;
use untype_studio::views::inspector_pane::{InspectorPane, Tab};
use untype_studio_kit::ask::minutes_scope::MinutesScope;
use untype_studio_kit::cutting::cut_plan::CutRange;
use untype_studio_kit::library::recording::AudioTrackRole;
use untype_studio_kit::test_support::StudioFixtures;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("build-home") => build_home(Path::new(&args[1]), &args[2]),
        Some("run") => run(&args[1..]),
        _ => {
            eprintln!("usage: inspector_harness build-home <home> <port> | run [<folder>] [--top N] [--bottom N] [--do …]");
            std::process::exit(64);
        }
    }
}

fn audio(path: &Path, seconds: f64, at: jiff::Timestamp) {
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
    StudioFixtures::write_wav_default(path, seconds);
    common::set_created(path, at);
}

/// What the inspector's states need on top of the synthetic library:
/// three recordings of one session to join, a split recording with no
/// minutes and no meeting (two calendar events overlap it, one with an
/// organizer, nine attendees and a link), microphone minutes beside the
/// Weekly sync's, a transcript without speaker labels, uniquely named
/// split recordings for what moves files to the Trash, and the Ask
/// settings of a scripted local server.
fn build_home(home: &Path, port: &str) {
    #[allow(non_upper_case_globals)]
    const Microphone: SourceTag = SourceTag::Microphone;
    #[allow(non_upper_case_globals)]
    const System: SourceTag = SourceTag::System;
    let library = common::build(home);
    let home = home.canonicalize().expect("the home");

    // One session in three recordings: a pause, then none.
    for (i, (minute, second, seconds, line)) in [
        (0, 0, 4.0, "Part one: the agenda of the workshop."),
        (20, 0, 3.0, "Part two: the exercises."),
        (20, 3, 5.0, "Part three: the wrap-up and next steps."),
    ]
    .into_iter()
    .enumerate()
    {
        let at = nfdate::adding_time_interval(common::local(2026, 9, 15, 10, minute), second as f64 + 0.4 * (i == 2) as i32 as f64);
        let stem = format!("recording-2026-09-15-10-{minute:02}{}", if second > 0 { "b" } else { "" });
        let folder = library.join(format!("Workshop {}-{stem}", i + 1));
        audio(&folder.join(format!("{stem}.wav")), seconds, at);
        common::transcript(
            &folder.join(format!("{stem}.transcript.jsonl")),
            at,
            &[(0.5, "Speaker 1", Microphone, line), (2.0, "Speaker 2", Microphone, "Agreed.")],
        );
    }

    // A split recording with nothing made from it yet.
    let at = common::local(2026, 12, 22, 11, 0);
    let stem = "recording-2026-12-22-11-00";
    let folder = library.join(format!("Design review-{stem}"));
    audio(&folder.join(format!("{stem}.mic.wav")), 8.0, at);
    audio(&folder.join(format!("{stem}.system.wav")), 8.0, at);
    common::transcript(
        &folder.join(format!("{stem}.transcript.jsonl")),
        at,
        &[
            (0.5, "Speaker 1", Microphone, "Welcome to the design review of the new inspector."),
            (2.0, "Speaker 2", System, "The tab picker should keep its six symbols."),
            (3.5, "Speaker 3", System, "And every label has to read exactly as before."),
            (5.0, "Speaker 1", Microphone, "Agreed. We compare screenshots side by side."),
            (6.5, "Speaker 2", System, "Then we are done for today."),
        ],
    );
    StudioFixtures::touch(&folder.join(format!("{stem}.notes.md")), "# Notes\n");

    // Microphone minutes beside the whole recording's.
    StudioFixtures::touch(
        &library.join("Weekly sync-recording-2026-12-21-10-00/recording-2026-12-21-10-00.mic.minutes.md"),
        "# The microphone side\n\n## Topics\n\n- The weekly sync started [00:00].\n- The **roadmap** is the first topic [00:05].\n",
    );

    // No speaker labels.
    let at = common::local(2026, 12, 16, 9, 0);
    let stem = "recording-2026-12-16-09-00";
    let folder = library.join(stem);
    audio(&folder.join(format!("{stem}.wav")), 3.0, at);
    let mut out = String::new();
    for (offset, line) in [(0.2, "A line without a speaker."), (1.5, "Another one.")] {
        let segment = StudioFixtures::segment(
            line,
            nfdate::adding_time_interval(at, offset),
            Some(1.0),
            Some("soniox"),
            Microphone,
            None,
        );
        out.push_str(&JSONLTranscriptWriter::encode(&segment).expect("a segment"));
        out.push('\n');
    }
    StudioFixtures::touch(&folder.join(format!("{stem}.transcript.jsonl")), &out);

    // Uniquely named, for what goes to the Trash.
    let from = library.join("Weekly sync-recording-2026-12-21-10-00");
    for (n, name) in ["minutes", "silence", "track", "cut"].into_iter().enumerate() {
        let stem = format!("app3zq{name}");
        let folder = library.join(&stem);
        let at = common::local(2026, 8, 3 + n as i8, 10, 0);
        for suffix in ["mic.wav", "system.wav", "minutes.md"] {
            let to = folder.join(format!("{stem}.{suffix}"));
            std::fs::create_dir_all(&folder).expect("the folder");
            std::fs::copy(from.join(format!("recording-2026-12-21-10-00.{suffix}")), &to).expect("a copy");
            if suffix.ends_with("wav") {
                common::set_created(&to, at);
            }
        }
        common::transcript(
            &folder.join(format!("{stem}.transcript.jsonl")),
            at,
            &[
                (0.2, "Speaker 1", Microphone, "The first line of the unique recording."),
                (1.2, "Speaker 2", System, "The second line, from the other side."),
                (2.2, "Speaker 1", Microphone, "The third line closes it."),
            ],
        );
    }

    // The calendar: two events over the design review.
    let iso = nfdate::iso8601_string;
    let review = common::local(2026, 12, 22, 11, 0);
    let weekly = common::local(2026, 12, 21, 10, 0);
    let attendees: Vec<String> = ["Ben", "Cleo", "Dimitra", "Eleni", "Fotis", "Giannis", "Hara", "Ioanna", "Kostas"]
        .iter()
        .map(|n| format!(r#"{{"name":"{n} Example","address":"{}@example.com"}}"#, n.to_lowercase()))
        .collect();
    let calendar = format!(
        r#"{{"events":[
 {{"id":"evt-review","subject":"Design review","start":"{}","end":"{}","organizer":{{"name":"Ada Example","address":"ada@example.com"}},"attendees":[{}],"location":"Room 1","webLink":"https://calendar.example.com/evt-review","myResponse":"accepted"}},
 {{"id":"evt-focus","subject":"Focus time: write the quarterly report for the whole product and engineering group before lunch","start":"{}","end":"{}","attendees":[]}},
 {{"id":"evt-weekly","subject":"Weekly sync","start":"{}","end":"{}","attendees":[]}}
]}}"#,
        iso(review),
        iso(nfdate::adding_time_interval(review, 1800.0)),
        attendees.join(","),
        iso(nfdate::adding_time_interval(review, -1800.0)),
        iso(nfdate::adding_time_interval(review, 900.0)),
        iso(weekly),
        iso(nfdate::adding_time_interval(weekly, 1800.0)),
    );
    std::fs::write(home.join("calendar.json"), calendar).expect("calendar.json");

    // Ask and minutes: a scripted local server.
    let env = home.join(".tool-agents/untype-studio/.env");
    let mut settings = std::fs::read_to_string(&env).expect(".env");
    settings.push_str(&format!(
        "UNTYPE_STUDIO_ASK_PROVIDER=openai\nOPENAI_API_KEY=sk-test\nOPENAI_BASE_URL=http://127.0.0.1:{port}/v1\nUNTYPE_STUDIO_ASK_MODEL=test-model\n"
    ));
    std::fs::write(&env, settings).expect(".env");
    println!("{}", library.display());
}

struct Harness {
    library: Entity<LibraryStore>,
    content: Entity<ContentView>,
    inspector: Option<(String, Entity<InspectorPane>)>,
    top: f32,
    bottom: f32,
    /// No pane of the harness's own: the app as it is.
    real: bool,
}

impl Harness {
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.library.read(cx).workspace().cloned();
        let id = workspace.as_ref().map(|ws| ws.read(cx).recording().id());
        if self.real || id == self.inspector.as_ref().map(|(id, _)| id.clone()) {
            return;
        }
        self.inspector = workspace.zip(id).map(|(ws, id)| (id, cx.new(|cx| InspectorPane::new(ws, window, cx))));
        cx.notify();
    }

    fn recording_id(&self, name: &str, cx: &App) -> String {
        self.library
            .read(cx)
            .recordings()
            .iter()
            .find(|r| r.display_name().contains(name))
            .unwrap_or_else(|| panic!("no recording named {name}"))
            .id()
    }

    /// One `--do` action.
    fn act(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (verb, value) = action.split_once('=').unwrap_or((action, ""));
        if self.real && verb == "tab" {
            panic!("--real: the tab is the stored one (studio.inspectorTab)");
        }
        let role = |v: &str| if v == "mic" { AudioTrackRole::Microphone } else { AudioTrackRole::System };
        if verb == "open" {
            let id = self.recording_id(value, cx);
            self.library.update(cx, |library, cx| library.set_selection(BTreeSet::from([id]), cx));
            return;
        }
        if verb == "join" {
            let ids: BTreeSet<String> = value.split('|').map(|name| self.recording_id(name, cx)).collect();
            self.library.update(cx, |library, cx| library.set_selection(ids, cx));
            return;
        }
        if verb == "settings" {
            window.dispatch_action(Box::new(OpenSettings), cx);
            return;
        }
        if verb == "dark" {
            NativeTheme::set_appearance(Appearance::Dark, cx);
            return;
        }
        if verb == "rename" {
            self.library.update(cx, |library, cx| library.request_rename(None, cx));
            return;
        }
        if verb == "dojoin" {
            self.library.update(cx, |library, cx| library.join(cx));
            return;
        }
        let Some(ws) = self.library.read(cx).workspace().cloned() else { panic!("{action}: no recording is open") };
        match verb {
            "tab" => {
                let tab = Tab::from_raw_value(value).expect("a tab");
                if let Some((_, inspector)) = &self.inspector {
                    inspector.update(cx, |inspector, cx| inspector.set_tab(tab, window, cx));
                }
            }
            "ask" => ws.update(cx, |ws, cx| ws.ask(value, cx)),
            "sel" => {
                let (range, on) = value.split_once(':').unwrap_or((value, ""));
                let (a, b) = range.split_once('-').expect("a-b");
                ws.update(cx, |ws, cx| {
                    ws.selection = Some(CutRange::new(a.parse().expect("a"), b.parse().expect("b")));
                    ws.selection_role = if on.is_empty() { None } else { Some(role(on)) };
                    cx.notify();
                });
            }
            "addcut" => ws.update(cx, |ws, cx| ws.add_selection_as_cut(cx)),
            "silence" => ws.update(cx, |ws, cx| ws.silence_selection(role(value), cx)),
            "export" => ws.update(cx, |ws, cx| ws.export_cut(cx)),
            "find" => ws.update(cx, |ws, cx| ws.find_meeting(cx)),
            "link" => ws.update(cx, |ws, cx| {
                let event = ws.meeting_result().expect("a result").matches[0].event.clone();
                ws.link_meeting(&event, cx);
            }),
            "minutes" => ws.update(cx, |ws, cx| ws.generate_minutes(None, cx)),
            "scope" => ws.update(cx, |ws, cx| {
                ws.minutes_scope = match value {
                    "mic" => MinutesScope::Microphone,
                    "system" => MinutesScope::System,
                    _ => MinutesScope::Whole,
                };
                cx.notify();
            }),
            _ => panic!("unknown action {action}"),
        }
    }
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = NativeTheme::global(cx).window_background;
        div().size_full().relative().child(self.content.clone()).when_some(self.inspector.clone(), |this, (_, pane)| {
            this.child(
                div()
                    .absolute()
                    .top(px(self.top))
                    .bottom(px(self.bottom))
                    .right_0()
                    .w(px(390.))
                    .bg(background)
                    .child(pane),
            )
        })
    }
}

fn run(args: &[String]) {
    let mut folder: Option<PathBuf> = None;
    let (mut top, mut bottom) = (0.0_f32, 0.0_f32);
    let mut actions: Vec<String> = Vec::new();
    let mut real = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--top" => {
                top = args[i + 1].parse().expect("--top");
                i += 1;
            }
            "--bottom" => {
                bottom = args[i + 1].parse().expect("--bottom");
                i += 1;
            }
            "--real" => real = true,
            "--do" => {
                actions = args[i + 1].split(',').map(str::to_string).collect();
                i += 1;
            }
            path => folder = Some(PathBuf::from(path).canonicalize().expect("the folder")),
        }
        i += 1;
    }
    assert!(
        dirs_home() != common::account_home(),
        "refusing the account's home: run with CFFIXED_USER_HOME=<synthetic home>"
    );
    if folder.is_some() {
        LibraryStore::set_launch_folder(folder);
    }
    shell::run(move |cx| {
        let library = LibraryStore::new_current(cx);
        StudioAppDelegate::application_will_finish_launching(cx);
        // Of `applicationDidFinishLaunching`, all but the update check.
        cx.set_quit_mode(gpui::QuitMode::LastWindowClosed);
        PlaybackKeys::install(cx);
        let store = library.clone();
        shell::open_window(
            WindowConfig::main("untype studio").size(1180., 732.).min_size(1180., 680.),
            cx,
            move |window, cx| {
                install_toolbar(
                    window,
                    cx,
                    vec![ToolbarItem::new("settings", "Settings", OpenSettings).symbol("gearshape")],
                );
                cx.new(|cx| {
                    let content = cx.new(|cx| ContentView::new(store.clone(), window, cx));
                    cx.observe_in(&store, window, |this: &mut Harness, _, window, cx| this.follow(window, cx)).detach();
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(1500)).await;
                        for action in actions {
                            let pause = action.strip_prefix("wait=").map(|ms| ms.parse::<u64>().expect("ms"));
                            if let Some(event) = Input::parse(&action) {
                                // Through the window's own event path, outside any entity's update.
                                // One event a frame, as the system's come.
                                if let Input::Key(key) = event {
                                    let _ = cx.update(|window, cx| window.dispatch_keystroke(key, cx));
                                    continue;
                                }
                                for event in event.events() {
                                    let _ = cx.update(|window, cx| {
                                        window.dispatch_event(event, cx);
                                    });
                                    cx.background_executor().timer(Duration::from_millis(60)).await;
                                }
                            } else if pause.is_none() {
                                let _ = this.update_in(cx, |this, window, cx| this.act(&action, window, cx));
                            }
                            cx.background_executor().timer(Duration::from_millis(pause.unwrap_or(500))).await;
                        }
                    })
                    .detach();
                    Harness { library: store, content, inspector: None, top, bottom, real }
                })
            },
        )
        .detach();
        library.update(cx, |library, cx| library.rescan(cx).detach());
    });
}

/// A press or a key given to the window as the system gives it:
/// `click=x:y`, `double=x:y`, `right=x:y`, `drag=x:y:x2:y2` (points from the
/// window's top left), `key=cmd-a`.
enum Input {
    Mouse { button: gpui::MouseButton, from: gpui::Point<gpui::Pixels>, to: gpui::Point<gpui::Pixels>, count: usize },
    Key(gpui::Keystroke),
}

impl Input {
    fn parse(action: &str) -> Option<Input> {
        let (verb, value) = action.split_once('=')?;
        if verb == "key" {
            return Some(Input::Key(gpui::Keystroke::parse(value.to_string().leak()).ok().expect("a keystroke")));
        }
        let (button, count) = match verb {
            "click" | "drag" => (gpui::MouseButton::Left, 1),
            "double" => (gpui::MouseButton::Left, 2),
            "right" => (gpui::MouseButton::Right, 1),
            _ => return None,
        };
        let at: Vec<f32> = value.split(':').map(|n| n.parse().expect("points")).collect();
        let from = gpui::point(px(at[0]), px(at[1]));
        let to = if verb == "drag" { gpui::point(px(at[2]), px(at[3])) } else { from };
        Some(Input::Mouse { button, from, to, count })
    }

    fn events(self) -> Vec<gpui::PlatformInput> {
        use gpui::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
        let modifiers = gpui::Modifiers::default();
        match self {
            Input::Key(_) => Vec::new(),
            Input::Mouse { button, from, to, count } => {
                let moved = |position, pressed_button| PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button, modifiers });
                let mut events = vec![moved(from, None)];
                for click_count in 1..=count {
                    events.push(PlatformInput::MouseDown(MouseDownEvent { button, position: from, modifiers, click_count, first_mouse: false }));
                    if to != from {
                        events.extend([moved(from + (to - from) / 2., Some(button)), moved(to, Some(button))]);
                    }
                    events.push(PlatformInput::MouseUp(MouseUpEvent { button, position: to, modifiers, click_count }));
                }
                events
            }
        }
    }
}

/// The home Foundation gives this process (`CFFIXED_USER_HOME` counts).
fn dirs_home() -> PathBuf {
    let home = ntakker_core::foundation::home_directory_for_current_user();
    home.canonicalize().unwrap_or(home)
}
