//! The "what does merely opening each pane write" experiment: the settings
//! file after the Rust pane models opened a pane must be byte for byte the
//! file the real SwiftUI pane left (fixtures recorded by
//! `reference/open-panes.sh`, see `tests/fixtures/open_pane/README.md`).

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use ntakker_settings_ui::panes::asking_settings_view::AskingSettingsView;
use ntakker_settings_ui::panes::azure_batch_settings_view::AzureBatchSettingsView;
use ntakker_settings_ui::panes::azure_realtime_settings_view::AzureRealtimeSettingsView;
use ntakker_settings_ui::panes::eleven_labs_settings_view::ElevenLabsSettingsView;
use ntakker_settings_ui::panes::gemini_settings_view::GeminiSettingsView;
use ntakker_settings_ui::panes::scroll_pane::ScrollPane;
use ntakker_settings_ui::panes::shared_core_panes::StudioSettings;
use ntakker_settings_ui::panes::soniox_settings_view::SonioxSettingsView;
use ntakker_settings_ui::{SettingsFile, SharedSettingsStore, SharedSettingsView};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/open_pane")
}

/// Opens `pane` as the Settings window does: the store first
/// (`SharedSettingsView`), then the pane's rows appear and their debounces
/// run out.
fn open(pane: &str, file: &SettingsFile) {
    let _store = SharedSettingsStore::new(file.clone());
    let rows = |mut rows: ScrollPane| {
        let pending = rows.appear();
        rows.elapse_debounces(pending);
    };
    match pane {
        // The app's own pane and the two panes that only show the store.
        "general" | "recording" | "transcription" => {}
        "asking" => {
            let mut asking = AskingSettingsView::new(file);
            let pending = asking.appear();
            asking.pane_mut().elapse_debounces(pending);
        }
        "gemini" => rows(GeminiSettingsView::pane(file)),
        "soniox" => rows(SonioxSettingsView::pane(file)),
        "azure" => rows(AzureBatchSettingsView::pane(file)),
        "azureRealtime" => rows(AzureRealtimeSettingsView::pane(file)),
        "elevenlabs" => rows(ElevenLabsSettingsView::pane(file)),
        "studio" => rows(StudioSettings::calendar_rows(file)),
        other => panic!("no pane {other}"),
    }
}

#[test]
fn opening_a_pane_writes_what_the_swift_pane_writes() {
    let mut panes = vec!["general".to_string()];
    panes.extend(SharedSettingsView::shared_pane_ids());
    assert_eq!(panes.len(), 10);
    let mut checked = 0;
    let mut failures = Vec::new();
    for seed in ["missing", "values", "odd", "no-trailing-newline", "padded"] {
        for pane in &panes {
            let home = tempfile::tempdir().expect("temp home");
            let file = SettingsFile::in_home(home.path());
            assert!(!file.is_shared());
            if seed != "missing" {
                std::fs::create_dir_all(file.folder()).unwrap();
                std::fs::set_permissions(file.folder(), std::fs::Permissions::from_mode(0o700)).unwrap();
                std::fs::copy(fixtures().join("seeds").join(format!("{seed}.env")), file.path()).unwrap();
                std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o600)).unwrap();
            }
            open(pane, &file);
            let expected = std::fs::read(fixtures().join(seed).join(format!("{pane}.env"))).expect("fixture");
            // The first line of a new file names this app; one that is there stays.
            let expected = match seed {
                "missing" => String::from_utf8(expected)
                    .expect("UTF-8")
                    .replace("# ntakker-cli environment overrides", "# untype studio settings")
                    .into_bytes(),
                _ => expected,
            };
            let actual = std::fs::read(file.path()).expect("settings file");
            if actual != expected {
                failures.push(format!(
                    "{seed}/{pane}:\n--- swift\n{}\n--- rust\n{}",
                    String::from_utf8_lossy(&expected),
                    String::from_utf8_lossy(&actual)
                ));
            }
            let mode = std::fs::metadata(file.path()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{seed}/{pane}: mode");
            checked += 1;
        }
    }
    assert_eq!(checked, 50);
    assert!(failures.is_empty(), "{} of {checked} differ:\n{}", failures.len(), failures.join("\n\n"));
}
