//! `LibraryStore` and `StudioUpdateModel` on the synthetic library: the
//! library's folder, kinds, selection, search (with its debounce), rename
//! proposals, renaming, the Trash; the update model's phases against a
//! local server.
//!
//! Preferences go to throwaway stores in memory; the settings
//! file is in a temporary home.

mod common;

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{AppContext, Entity, TestAppContext};
use ntakker_core::Uuid;
use ntakker_settings_ui::{SettingsFile, SharedSettingsStore, UserDefaults};
use untype_studio::model::library_store::{LibraryDefaults, LibraryStore, RenameSource};
use untype_studio::model::studio_environment::{PlayerEngine, StudioEnvironment};
use untype_studio::model::studio_update_model::{Phase, StudioUpdateModel, StudioUpdateSettingsSection, UpdateEnvironment};
use untype_studio::views::library_sidebar::{LibrarySidebar, RenameRecordingSheet};
use untype_studio_kit::audio::echo_processor::EchoFilterSettings;
use untype_studio_kit::library::recording::RecordingKind;
use untype_studio_kit::update::studio_updater::{StudioUpdateInstaller, StudioVersion};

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
    ntakker: Suite,
    legacy: Suite,
}

impl Fixture {
    fn new() -> Fixture {
        let temp = tempfile::tempdir().expect("a temporary folder");
        let home = temp.path().canonicalize().expect("the home").join("home");
        let library = common::build(&home);
        Fixture {
            _temp: temp,
            home,
            library,
            standard: Suite::new("standard"),
            ntakker: Suite::new("ntakker"),
            legacy: Suite::new("legacy"),
        }
    }

    fn defaults(&self) -> LibraryDefaults {
        LibraryDefaults {
            standard: self.standard.defaults.clone(),
            ntakker_suites: vec![Some(self.ntakker.defaults.clone()), Some(self.legacy.defaults.clone())],
        }
    }

    fn store(&self, cx: &mut TestAppContext) -> Entity<LibraryStore> {
        let defaults = self.defaults();
        let home = self.home.clone();
        cx.update(|cx| {
            // Without the file watcher (`SharedSettingsStore::entity`): its
            // events come from another thread, which the test scheduler refuses.
            let settings = cx.new(|_| SharedSettingsStore::new(SettingsFile::in_home(home)));
            // The app's environment but for the two things a test cannot
            // have: sound, and wakes from other threads.
            let environment = StudioEnvironment {
                player_engine: PlayerEngine::Offline { sample_rate: 16_000.0, channels: 1, maximum_frame_count: 4_096 },
                listens: false,
                echo_settings: Arc::new(|| EchoFilterSettings::STANDARD),
        cloud: untype_studio_kit::library::cloud::Cloud::system(),
                ..StudioEnvironment::app()
            };
            LibraryStore::install_with(defaults, settings, environment, cx)
        })
    }

    fn scanned(&self, cx: &mut TestAppContext) -> Entity<LibraryStore> {
        let store = self.store(cx);
        store.update(cx, |store, cx| store.rescan(cx)).detach();
        cx.run_until_parked();
        store
    }
}

fn names(store: &Entity<LibraryStore>, cx: &mut TestAppContext) -> Vec<String> {
    store.read_with(cx, |store, _| store.shown_recordings().iter().map(|r| r.display_name()).collect())
}

fn id_of(store: &Entity<LibraryStore>, cx: &mut TestAppContext, name: &str) -> String {
    store.read_with(cx, |store, _| {
        store
            .recordings()
            .iter()
            .find(|r| r.display_name().contains(name))
            .unwrap_or_else(|| {
                panic!("no recording named {name} in {:?}", store.recordings().iter().map(|r| r.display_name()).collect::<Vec<_>>())
            })
            .id()
    })
}

fn set(ids: &[&String]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).clone()).collect()
}

#[gpui::test]
fn the_library_is_the_shared_recordings_folder(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let store = f.scanned(cx);
    store.read_with(cx, |store, _| {
        assert_eq!(store.root(), Some(f.library.as_path()));
        assert!(!store.is_focused());
        assert!(!store.is_scanning());
        assert_eq!(store.count(RecordingKind::Meeting), 8);
        assert_eq!(store.count(RecordingKind::Video), 2);
        assert_eq!(store.shown_kind(), RecordingKind::Meeting);
        assert!(store.indexed_lines() >= 9, "{} lines", store.indexed_lines());
    });
    // Newest first, under their months.
    let shown = names(&store, cx);
    assert_eq!(shown[0], "Weekly sync-recording-2026-12-21-10-00");
    let months: Vec<(String, usize)> = store.read_with(cx, |store, _| {
        LibrarySidebar::months(&store.shown_recordings()).into_iter().map(|(title, recs)| (title, recs.len())).collect()
    });
    assert_eq!(
        months,
        [("December 2026".to_string(), 3), ("November 2026".to_string(), 3), ("October 2026".to_string(), 2)]
    );
    store.read_with(cx, |store, _| {
        assert_eq!(LibrarySidebar::footer(store), format!("8 recordings · {} lines indexed", store.indexed_lines()));
    });
}

#[gpui::test]
fn a_folder_chosen_before_is_carried_over_once(cx: &mut TestAppContext) {
    let f = Fixture::new();
    // No recordings folder in the settings; ntakker's panel had one.
    let env = f.home.join(".tool-agents/untype-studio/.env");
    std::fs::write(&env, "").expect(".env");
    f.legacy.defaults.set_string(LibraryStore::RECORDER_FOLDER_KEY, "/legacy/folder");
    f.ntakker.defaults.set_string(LibraryStore::RECORDER_FOLDER_KEY, &f.library.to_string_lossy());
    let store = f.store(cx);
    store.read_with(cx, |store, _| assert_eq!(store.root(), Some(f.library.as_path())));
    let text = std::fs::read_to_string(&env).expect(".env");
    assert!(text.contains(&format!("UNTYPE_STUDIO_RECORDINGS_DIR={}", f.library.display())), "{text}");

    // The studio's own earlier choice wins over ntakker's.
    std::fs::write(&env, "").expect(".env");
    f.standard.defaults.set_string(LibraryStore::FOLDER_KEY, "/studio/folder");
    let store = f.store(cx);
    store.read_with(cx, |store, _| assert_eq!(store.root(), Some(Path::new("/studio/folder"))));
}

#[gpui::test]
fn without_a_folder_there_is_no_library(cx: &mut TestAppContext) {
    let f = Fixture::new();
    std::fs::write(f.home.join(".tool-agents/untype-studio/.env"), "").expect(".env");
    let store = f.scanned(cx);
    store.read_with(cx, |store, _| {
        assert_eq!(store.root(), None);
        assert!(store.recordings().is_empty());
    });
    // Choosing one writes the shared setting and scans.
    let library = f.library.clone();
    store.update(cx, |store, cx| store.use_folder(&library, cx));
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        assert_eq!(store.root(), Some(f.library.as_path()));
        assert_eq!(store.recordings().len(), 10);
    });
    let text = std::fs::read_to_string(f.home.join(".tool-agents/untype-studio/.env")).expect(".env");
    assert!(text.contains("UNTYPE_STUDIO_RECORDINGS_DIR="), "{text}");
}

#[gpui::test]
fn the_shown_kind_is_remembered_and_clears_the_selection(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let store = f.scanned(cx);
    let weekly = id_of(&store, cx, "Weekly sync");
    store.update(cx, |store, cx| store.set_selection(set(&[&weekly]), cx));
    store.update(cx, |store, cx| store.set_shown_kind(RecordingKind::Video, cx));
    assert_eq!(names(&store, cx), ["Rust talk", "Keynote"]);
    store.read_with(cx, |store, _| {
        assert!(store.selection().is_empty(), "a selection of the other kind does not stay");
        assert_eq!(LibrarySidebar::footer(store), format!("2 videos · {} lines indexed", store.indexed_lines()));
    });
    assert_eq!(f.standard.defaults.string(LibraryStore::SHOWN_KIND_KEY).as_deref(), Some("video"));
    // A new store starts on it.
    let again = f.store(cx);
    again.read_with(cx, |store, _| assert_eq!(store.shown_kind(), RecordingKind::Video));
}

#[gpui::test]
fn selection_single_and_several(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let store = f.scanned(cx);
    let weekly = id_of(&store, cx, "Weekly sync");
    let greek = id_of(&store, cx, "recording-2026-12-18");
    let revision = store.read_with(cx, |store, _| store.revision());

    store.update(cx, |store, cx| store.set_selection(set(&[&weekly]), cx));
    store.read_with(cx, |store, _| {
        assert_eq!(store.selected_id(), Some(weekly.clone()));
        assert_eq!(store.selected_recordings().len(), 1);
        assert!(store.single(None).is_some());
        assert!(store.revision() > revision);
    });
    store.update(cx, |store, cx| store.set_selection(set(&[&weekly, &greek]), cx));
    store.read_with(cx, |store, _| {
        assert_eq!(store.selected_id(), None, "several rows: nothing is open");
        assert_eq!(store.selected_recordings().len(), 2);
        assert!(store.single(None).is_none());
        // Asked about one row (the context menu of a row outside the selection).
        assert_eq!(store.single(Some(&set(&[&greek]))).map(|r| r.id()), Some(greek.clone()));
    });
    store.update(cx, |store, cx| store.set_selected_id(Some(greek.clone()), cx));
    store.read_with(cx, |store, _| assert_eq!(store.selection(), &set(&[&greek])));
    store.update(cx, |store, cx| store.set_selected_id(None, cx));
    store.read_with(cx, |store, _| assert!(store.selection().is_empty()));
}

#[gpui::test]
fn search_waits_for_the_debounce_and_two_letters(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let store = f.scanned(cx);

    store.update(cx, |store, cx| store.set_query("b", cx));
    cx.executor().advance_clock(LibraryStore::SEARCH_DEBOUNCE);
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        assert!(store.hits().is_empty());
        assert!(!store.searching());
        assert_eq!(LibrarySidebar::no_hits_text(store.searching(), store.query()), "Type at least 2 letters");
    });

    store.update(cx, |store, cx| store.set_query("budget", cx));
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        assert!(store.hits().is_empty(), "nothing before the debounce has passed");
        assert!(store.searching());
    });
    cx.executor().advance_clock(LibraryStore::SEARCH_DEBOUNCE / 2);
    cx.run_until_parked();
    store.read_with(cx, |store, _| assert!(store.hits().is_empty(), "nothing at half the debounce"));
    cx.executor().advance_clock(LibraryStore::SEARCH_DEBOUNCE);
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        assert!(!store.searching());
        // Meetings: weekly sync, quarterly planning (two transcripts), part 2. The video's line is of the other kind.
        let hits = store.shown_hits();
        assert!(hits.iter().any(|h| h.text == "The budget review moved to Thursday."), "{hits:?}");
        assert!(hits.iter().any(|h| h.text == "Second part: the budget again."));
        assert!(hits.iter().all(|h| h.text != "Ownership is the budget of memory."));
        assert_eq!(store.hits().len(), hits.len() + 1, "the video's hit is counted in all hits");
        // The list shows the recordings whose name or lines match.
        assert!(store.filtered_recordings().is_empty(), "no recording is named budget");
        assert_eq!(store.shown_recordings().len(), 8);
    });

    // Typing again before the debounce passes starts the wait again.
    store.update(cx, |store, cx| store.set_query("budg", cx));
    cx.executor().advance_clock(LibraryStore::SEARCH_DEBOUNCE / 2);
    store.update(cx, |store, cx| store.set_query("προϋπολογισμό", cx));
    cx.executor().advance_clock(LibraryStore::SEARCH_DEBOUNCE / 2);
    cx.run_until_parked();
    store.read_with(cx, |store, _| assert!(store.searching(), "the second wait is not over"));
    cx.executor().advance_clock(LibraryStore::SEARCH_DEBOUNCE);
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        assert_eq!(store.hits().len(), 1);
        assert_eq!(store.hits()[0].text, "Καλημέρα, ξεκινάμε με τον προϋπολογισμό.");
    });

    // Opening a hit selects its recording and leaves the seek for the detail.
    let hit = store.read_with(cx, |store, _| store.hits()[0].clone());
    store.update(cx, |store, cx| store.open(&hit, cx));
    store.read_with(cx, |store, _| {
        assert_eq!(store.selected_id().as_deref(), Some(hit.recording_id.as_str()));
        let seek = store.pending_seek().expect("a pending seek");
        assert_eq!(seek.id, hit.recording_id);
        assert_eq!(seek.time, hit.start);
    });

    store.update(cx, |store, cx| store.set_query("", cx));
    cx.executor().advance_clock(LibraryStore::SEARCH_DEBOUNCE);
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        assert!(store.hits().is_empty());
        assert_eq!(store.filtered_recordings().len(), 8);
    });
    // The list is filtered by name as typed, without waiting.
    store.update(cx, |store, cx| store.set_query("WEEKLY sync", cx));
    store.read_with(cx, |store, _| {
        let names: Vec<String> = store.filtered_recordings().iter().map(|r| r.display_name()).collect();
        assert_eq!(names, ["Weekly sync-recording-2026-12-21-10-00"]);
    });
}

#[gpui::test]
fn rename_proposals_and_requests(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let store = f.scanned(cx);
    let weekly = id_of(&store, cx, "Weekly sync");
    let greek = id_of(&store, cx, "recording-2026-12-18");
    let part1 = id_of(&store, cx, "recording-2026-11-30-09-00 · part 1");

    store.read_with(cx, |store, _| {
        let rec = store.single(Some(&set(&[&weekly]))).expect("the recording");
        assert_eq!(store.rename_title(&rec, RenameSource::Minutes).as_deref(), Some("Weekly sync decisions"));
        assert_eq!(store.rename_title(&rec, RenameSource::Meeting).as_deref(), Some("Weekly sync"));
        assert_eq!(
            store.rename_proposal(&rec, RenameSource::Minutes).as_deref(),
            Some("Weekly sync decisions-recording-2026-12-21-10-00")
        );
        // Already named after the meeting: the proposal is its name (LibraryStore.swift:336).
        assert_eq!(
            store.rename_proposal(&rec, RenameSource::Meeting).as_deref(),
            Some("Weekly sync-recording-2026-12-21-10-00")
        );
        assert!(store.can_rename(Some(&set(&[&weekly])), RenameSource::Minutes));
        assert!(store.can_rename(Some(&set(&[&weekly])), RenameSource::Meeting));
        assert!(store.rename_renames_session(&rec) || !rec.shares_folder);
        assert_eq!(store.rename_name(&rec), "Weekly sync-recording-2026-12-21-10-00");
        // No minutes, no meeting.
        assert!(!store.can_rename(Some(&set(&[&greek])), RenameSource::Minutes));
        assert!(!store.can_rename(Some(&set(&[&greek])), RenameSource::Meeting));
        // Several rows: no rename.
        assert!(!store.can_rename(Some(&set(&[&weekly, &greek])), RenameSource::Minutes));
        // Nothing selected, asked of the selection.
        assert!(!store.can_rename(None, RenameSource::Minutes));
        // Split recording with both tracks.
        assert!(store.can_remove_echo(Some(&set(&[&weekly]))));
        assert!(!store.can_remove_echo(Some(&set(&[&greek]))));
        // A session in parts is renamed as a whole.
        let part = store.single(Some(&set(&[&part1]))).expect("part 1");
        assert_eq!(store.session_parts(&part).len(), 2);
        assert!(store.rename_renames_session(&part));
        assert_eq!(
            RenameRecordingSheet::note(store, &part),
            "Renames the session folder, so every part of the session takes the new name."
        );
        assert_eq!(RenameRecordingSheet::note(store, &rec), "Renames the recording's folder.");
        let loose = store.recordings().iter().find(|r| r.display_name() == "interview-a").expect("interview-a");
        assert_eq!(
            RenameRecordingSheet::note(store, loose),
            "Renames the recording's files (audio, transcripts, minutes and notes) in Loose."
        );
    });

    store.update(cx, |store, cx| store.request_rename_from(Some(&set(&[&weekly])), RenameSource::Minutes, cx));
    store.read_with(cx, |store, _| {
        assert_eq!(store.rename_request.as_ref().map(|r| r.id()), Some(weekly.clone()));
        assert_eq!(store.rename_suggestion.as_deref(), Some("Weekly sync decisions-recording-2026-12-21-10-00"));
    });
    store.update(cx, |store, cx| {
        store.rename_request = None;
        store.rename_suggestion = None;
        store.request_rename(Some(&set(&[&greek])), cx);
    });
    store.read_with(cx, |store, _| {
        assert_eq!(store.rename_request.as_ref().map(|r| r.id()), Some(greek.clone()));
        assert_eq!(store.rename_suggestion, None);
    });
    // The menu command works on the selection.
    store.update(cx, |store, cx| {
        store.rename_request = None;
        store.request_rename(None, cx);
    });
    store.read_with(cx, |store, _| assert!(store.rename_request.is_none(), "nothing is selected"));
}

#[gpui::test]
fn renaming_keeps_the_recording_selected(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let store = f.scanned(cx);
    let greek = id_of(&store, cx, "recording-2026-12-18");
    store.update(cx, |store, cx| store.set_selection(set(&[&greek]), cx));
    let rec = store.read_with(cx, |store, _| store.single(None).expect("the recording"));

    // A name that cannot be a file name is refused with the kit's message.
    let refused = store.update(cx, |store, cx| store.rename(&rec, "a/b", cx));
    cx.run_until_parked();
    let message = cx.foreground_executor().block_on(refused);
    assert!(message.is_some(), "a slash is refused");
    assert!(f.library.join("recording-2026-12-18-14-30").is_dir());

    let done = store.update(cx, |store, cx| store.rename(&rec, "Budget talk-recording-2026-12-18-14-30", cx));
    cx.run_until_parked();
    assert_eq!(cx.foreground_executor().block_on(done), None);
    cx.run_until_parked();
    assert!(f.library.join("Budget talk-recording-2026-12-18-14-30").is_dir());
    assert!(!f.library.join("recording-2026-12-18-14-30").exists());
    store.read_with(cx, |store, _| {
        let selected = store.selected_recordings();
        assert_eq!(selected.len(), 1, "the renamed recording stays selected");
        assert_eq!(selected[0].display_name(), "Budget talk-recording-2026-12-18-14-30");
        assert_eq!(store.recordings().len(), 10);
    });
}

#[gpui::test]
fn moving_to_the_trash(cx: &mut TestAppContext) {
    let f = Fixture::new();
    // A recording under a name nothing else has, so that only it is
    // looked for in the Trash afterwards.
    let unique = format!("untype-studio-test-{}", Uuid::new().uuid_string());
    let folder = f.library.join(&unique);
    std::fs::create_dir_all(&folder).expect("the folder");
    untype_studio_kit::test_support::StudioFixtures::write_wav_default(&folder.join("trashme.wav"), 1.0);
    common::set_created(&folder.join("trashme.wav"), common::local(2026, 9, 1, 10, 0));
    let store = f.scanned(cx);
    let id = id_of(&store, cx, &unique);
    let weekly = id_of(&store, cx, "Weekly sync");
    store.update(cx, |store, cx| store.set_selection(set(&[&id, &weekly]), cx));

    // The question first.
    store.update(cx, |store, cx| store.request_trash(Some(&set(&[&id])), cx));
    let asked = store.read_with(cx, |store, _| store.trash_request.clone());
    assert_eq!(asked.len(), 1);
    assert_eq!(LibrarySidebar::trash_title(&asked), format!("Move “{unique}” to the Trash?"));
    assert!(LibrarySidebar::trash_message(&asked).starts_with("Its audio ("));
    assert!(
        LibrarySidebar::trash_message(&asked)
            .ends_with("), transcripts, minutes and notes go to the Trash. Finder's Put Back restores them.")
    );
    assert_eq!(LibrarySidebar::trash_menu_title(1), "Move to Trash");
    assert_eq!(LibrarySidebar::trash_menu_title(3), "Move 3 Recordings to Trash");

    store.update(cx, |store, cx| store.move_to_trash(&asked, cx)).detach();
    cx.run_until_parked();
    assert!(!folder.exists(), "the folder went to the Trash");
    store.read_with(cx, |store, _| {
        assert_eq!(store.file_op_error, None);
        assert_eq!(store.recordings().len(), 10);
        assert_eq!(store.selection(), &set(&[&weekly]), "the trashed recording left the selection");
    });

    // Clean up: only the item of this test, found by its unique name.
    let trash = common::account_home().join(".Trash").join(&unique);
    assert!(trash.join("trashme.wav").is_file(), "the item is in the Trash: {}", trash.display());
    std::fs::remove_dir_all(&trash).expect("the test's item removed from the Trash");
}

// MARK: - StudioUpdateModel

/// A local stand-in for GitHub's `releases/latest`.
struct ReleaseServer {
    url: String,
    asked: Arc<AtomicUsize>,
}

impl ReleaseServer {
    fn new(status: u16, body: String) -> ReleaseServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        let url = format!("http://{}/repos/x/y/releases/latest", listener.local_addr().expect("the address"));
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut buffer = [0u8; 4096];
                let _ = stream.read(&mut buffer);
                count.fetch_add(1, Ordering::SeqCst);
                let reason = if status == 200 { "OK" } else { "Error" };
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            }
        });
        ReleaseServer { url, asked }
    }

    fn release(version: &str) -> String {
        format!(
            r#"{{"tag_name":"v{version}","draft":false,"prerelease":false,"html_url":"https://example.com/releases/v{version}","body":"- A change\n- Another","assets":[{{"name":"untype-studio-{version}.zip","browser_download_url":"https://example.com/untype-studio-{version}.zip"}},{{"name":"SHA256SUMS","browser_download_url":"https://example.com/SHA256SUMS"}}]}}"#
        )
    }
}

fn update_model(
    cx: &mut TestAppContext,
    suite: &Suite,
    server: &ReleaseServer,
    signed_app: bool,
) -> Entity<StudioUpdateModel> {
    let url = server.url.clone();
    let environment = UpdateEnvironment {
        defaults: suite.defaults.clone(),
        current: StudioVersion::new("0.9.2"),
        is_signed: signed_app,
        bundle_url: PathBuf::from("/Applications/untype studio.app"),
        latest_release: Arc::new(move || StudioUpdateInstaller::latest_release_at(&url)),
    };
    cx.new(|_| StudioUpdateModel::new(environment))
}

#[gpui::test]
fn update_check_up_to_date(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let suite = Suite::new("update");
    let server = ReleaseServer::new(200, ReleaseServer::release("0.9.2"));
    let model = update_model(cx, &suite, &server, true);
    model.read_with(cx, |model, _| {
        assert_eq!(model.phase(), &Phase::Idle);
        assert!(model.can_update());
        assert!(model.checks_automatically(), "on unless switched off");
        assert_eq!(model.version_label(), "0.9.2");
        assert_eq!(model.last_checked(), None);
    });
    model.update(cx, |model, cx| model.check(true, cx));
    model.read_with(cx, |model, _| assert_eq!(model.phase(), &Phase::Checking));
    cx.run_until_parked();
    model.read_with(cx, |model, _| {
        assert_eq!(model.phase(), &Phase::UpToDate);
        assert!(model.release().is_none());
        assert!(!model.is_update_available());
        assert!(model.last_checked().is_some());
        assert!(StudioUpdateSettingsSection::status_text(model).contains("0.9.2"));
    });
    assert_eq!(server.asked.load(Ordering::SeqCst), 1);
}

#[gpui::test]
fn update_available_but_skipped_is_not_offered(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let suite = Suite::new("update");
    suite.defaults.set_string("studio.updates.skipped", "0.9.3");
    let server = ReleaseServer::new(200, ReleaseServer::release("0.9.3"));
    let model = update_model(cx, &suite, &server, true);
    model.read_with(cx, |model, _| assert_eq!(model.skipped(), Some("0.9.3")));
    // The timer's tick: a check is due at the start.
    model.update(cx, |model, cx| model.tick(cx));
    cx.run_until_parked();
    model.read_with(cx, |model, _| {
        assert_eq!(model.phase(), &Phase::Available);
        assert!(model.is_update_available());
        assert_eq!(model.release().map(|r| r.version.to_string()).as_deref(), Some("0.9.3"));
        assert_eq!(model.offered(), None, "a skipped version is not put in front of the user");
    });
    assert!(cx.windows().is_empty());
    // The next tick is not due for a check: nothing is asked again.
    model.update(cx, |model, cx| model.tick(cx));
    cx.run_until_parked();
    assert_eq!(server.asked.load(Ordering::SeqCst), 1);
}

#[gpui::test]
fn update_not_offered_while_busy_and_skip_is_remembered(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let suite = Suite::new("update");
    let server = ReleaseServer::new(200, ReleaseServer::release("1.0.0"));
    let model = update_model(cx, &suite, &server, true);
    model.update(cx, |model, cx| {
        model.busy_reason = Box::new(|_| Some("Minutes are being written.".to_string()));
        model.tick(cx);
    });
    cx.run_until_parked();
    model.read_with(cx, |model, _| {
        assert_eq!(model.phase(), &Phase::Available);
        assert_eq!(model.offered(), None, "not while the studio is busy");
    });
    assert!(cx.windows().is_empty());
    model.update(cx, |model, cx| model.skip(cx));
    model.read_with(cx, |model, _| assert_eq!(model.skipped(), Some("1.0.0")));
    assert_eq!(suite.defaults.string("studio.updates.skipped").as_deref(), Some("1.0.0"));
}

#[gpui::test]
fn update_check_failures(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let suite = Suite::new("update");
    let server = ReleaseServer::new(500, "{}".to_string());
    let model = update_model(cx, &suite, &server, true);
    // An automatic look that fails says nothing.
    model.update(cx, |model, cx| model.check(false, cx));
    cx.run_until_parked();
    model.read_with(cx, |model, _| {
        assert_eq!(model.phase(), &Phase::Idle);
        assert_eq!(model.last_checked(), None);
    });
    // One the user asked for says why.
    model.update(cx, |model, cx| model.check(true, cx));
    cx.run_until_parked();
    model.read_with(cx, |model, _| match model.phase() {
        Phase::Failed(message) => assert!(message.starts_with("Could not look for updates: "), "{message}"),
        other => panic!("{other:?}"),
    });
    assert_eq!(server.asked.load(Ordering::SeqCst), 2);
}

#[gpui::test]
fn a_copy_that_cannot_update_does_not_look(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let suite = Suite::new("update");
    let server = ReleaseServer::new(200, ReleaseServer::release("1.0.0"));
    let model = update_model(cx, &suite, &server, false);
    model.read_with(cx, |model, _| {
        assert!(model.is_installed_app());
        assert!(!model.can_update(), "not Developer ID signed");
    });
    model.update(cx, |model, cx| {
        model.check(true, cx);
        model.start(cx);
    });
    cx.executor().advance_clock(StudioUpdateModel::TICK_INTERVAL);
    cx.run_until_parked();
    model.read_with(cx, |model, _| assert_eq!(model.phase(), &Phase::Idle));
    assert_eq!(server.asked.load(Ordering::SeqCst), 0);
}

#[gpui::test]
fn the_timer_looks_after_thirty_seconds_unless_switched_off(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let suite = Suite::new("update");
    let server = ReleaseServer::new(200, ReleaseServer::release("0.9.2"));
    let model = update_model(cx, &suite, &server, true);
    model.update(cx, |model, cx| model.start(cx));
    cx.executor().advance_clock(StudioUpdateModel::FIRST_TICK_DELAY - std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(server.asked.load(Ordering::SeqCst), 0, "not before 30 s");
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(server.asked.load(Ordering::SeqCst), 1);
    model.read_with(cx, |model, _| assert_eq!(model.phase(), &Phase::UpToDate));

    // Switched off: remembered, and the ticks do nothing.
    model.update(cx, |model, cx| model.set_checks_automatically(false, cx));
    assert!(suite.defaults.has("studio.updates.automatic"));
    assert!(!suite.defaults.bool("studio.updates.automatic"));
    let off = update_model(cx, &suite, &server, true);
    off.read_with(cx, |model, _| assert!(!model.checks_automatically()));
    off.update(cx, |model, cx| model.tick(cx));
    cx.run_until_parked();
    assert_eq!(server.asked.load(Ordering::SeqCst), 1);
}
