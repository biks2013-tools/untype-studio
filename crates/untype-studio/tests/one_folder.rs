//! One-folder mode (`untype-studio <folder>`): the store scans that folder
//! and its copies only, and opens the folder's recording once. In a test
//! binary of its own, because the launch folder is the process's.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::{AppContext, TestAppContext};
use ntakker_settings_ui::{SettingsFile, SharedSettingsStore, UserDefaults};
use untype_studio::model::library_store::{LibraryDefaults, LibraryStore};
use untype_studio::model::studio_environment::{PlayerEngine, StudioEnvironment};
use untype_studio_kit::audio::echo_processor::EchoFilterSettings;
use untype_studio_kit::cutting::cut_plan::CutRange;

#[gpui::test]
fn the_folder_given_at_launch_is_opened_once(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().expect("a temporary folder");
    let home = temp.path().canonicalize().expect("the home").join("home");
    let library = common::build(&home);
    let folder = library.join("Weekly sync-recording-2026-12-21-10-00");

    let standard = UserDefaults::in_memory();
    let environment = StudioEnvironment {
        player_engine: PlayerEngine::Offline { sample_rate: 16_000.0, channels: 1, maximum_frame_count: 4_096 },
        listens: false,
        echo_settings: Arc::new(|| EchoFilterSettings::STANDARD),
        cloud: untype_studio_kit::library::cloud::Cloud::system(),
        ..StudioEnvironment::app()
    };

    LibraryStore::set_launch_folder(Some(folder.clone()));
    let store = cx.update(|cx| {
        let settings = cx.new(|_| SharedSettingsStore::new(SettingsFile::in_home(home.clone())));
        let defaults = LibraryDefaults { standard: standard.clone(), ntakker_suites: vec![None, None] };
        LibraryStore::install_with(defaults, settings, environment, cx)
    });
    store.update(cx, |store, cx| store.rescan(cx)).detach();
    cx.run_until_parked();

    // The folder's recording alone, and it is open.
    let ws = store.read_with(cx, |store, _| {
        assert!(store.is_focused());
        assert_eq!(store.root(), Some(library.as_path()));
        assert_eq!(store.focus_folders(), [folder.clone()]);
        assert_eq!(
            store.recordings().iter().map(|r| r.display_name()).collect::<Vec<_>>(),
            ["Weekly sync-recording-2026-12-21-10-00"]
        );
        assert_eq!(store.selection().len(), 1);
        store.workspace().cloned().expect("the recording is open")
    });
    ws.read_with(cx, |ws, _| {
        assert!(ws.is_loaded());
        assert_eq!(ws.entries().len(), 3);
    });

    // A copy the studio writes next to it joins the list; the original
    // stays the open one.
    ws.update(cx, |ws, cx| {
        ws.add_cut(CutRange::new(1.0, 2.0), cx);
        ws.export_cut(cx);
    });
    cx.run_until_parked();
    let copy = ws.read_with(cx, |ws, _| {
        assert_eq!(ws.last_error, None);
        ws.last_export().cloned().expect("the copy")
    });
    store.read_with(cx, |store, _| {
        assert_eq!(store.recordings().len(), 2);
        assert!(store.recordings().iter().any(|r| r.folder == copy.folder));
        assert_eq!(store.workspace().map(|w| w.entity_id()), Some(ws.entity_id()));
    });

    // Opened once: with nothing selected, a later scan does not open it again.
    store.update(cx, |store, cx| store.set_selection(BTreeSet::new(), cx));
    store.update(cx, |store, cx| store.rescan(cx)).detach();
    cx.run_until_parked();
    store.read_with(cx, |store, _| {
        assert!(store.selection().is_empty() && store.workspace().is_none());
        assert_eq!(store.recordings().len(), 2);
    });

    LibraryStore::set_launch_folder(None);
}
