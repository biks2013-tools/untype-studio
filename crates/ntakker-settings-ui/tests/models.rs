//! The store, the setting wrappers and the panes' model logic, each on a
//! settings file under a temporary home. Tests take `LOCK`: writes also set
//! process environment variables.

use std::os::unix::fs::PermissionsExt;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use ntakker_core::config::shared_settings::keys;
use ntakker_core::AudioInputDevice;
use ntakker_settings_ui::api_key_status_chip::ApiKeyStatusChip;
use ntakker_settings_ui::api_key_status_row::ApiKeyStatusRow;
use ntakker_settings_ui::panes::asking_settings_view::AskingSettingsView;
use ntakker_settings_ui::panes::azure_realtime_settings_view::AzureRealtimeSettingsView;
use ntakker_settings_ui::panes::eleven_labs_settings_view::ElevenLabsSettingsView;
use ntakker_settings_ui::panes::scroll_pane::{PaneItem, ScrollPane};
use ntakker_settings_ui::panes::shared_core_panes::{
    RecordingSettings, SharedFileFootnote, StudioSettings, TranscriptionSettings, selected_index,
};
use ntakker_settings_ui::panes::soniox_settings_view::SonioxSettingsView;
use ntakker_settings_ui::provider_key_field::ProviderKeyField;
use ntakker_settings_ui::settings_row_helpers::{
    NumberBadge, PickerOption, RowEffects, SaveState, SettingsFloatRow, SettingsIntRow, SettingsPickerRow,
    SettingsTextRow, SettingsToggleRow, float_description,
};
use ntakker_settings_ui::shared_settings_store::{WatchSource, SharedBoolSetting, SharedSetting};
use ntakker_settings_ui::transcription_setting_wrappers::{
    SharedLanguageSlot, SharedTranscriptionEnabled, SharedTranscriptionProvider, TranscriptionChoice,
};
use ntakker_settings_ui::{SettingsFile, SharedSettingsStore, SharedSettingsView, UserDefaults};

static LOCK: Mutex<()> = Mutex::new(());

struct Home {
    _lock: MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
    file: SettingsFile,
}

fn home() -> Home {
    let lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = tempfile::tempdir().expect("temp home");
    let file = SettingsFile::in_home(dir.path());
    Home { _lock: lock, _dir: dir, file }
}

fn seeded(content: &str) -> Home {
    let home = home();
    std::fs::create_dir_all(home.file.folder()).unwrap();
    std::fs::write(home.file.path(), content).unwrap();
    home
}

fn content(file: &SettingsFile) -> String {
    std::fs::read_to_string(file.path()).unwrap()
}

fn defaults(name: &str) -> (UserDefaults, String) {
    // In memory: a named suite always leaves a file in `~/Library/Preferences`.
    (UserDefaults::in_memory(), format!("ntakker-settings-ui.tests.models.{name}"))
}

// MARK: - Store

#[test]
fn store_creates_the_folder_and_seed_file() {
    let home = home();
    let store = SharedSettingsStore::new(home.file.clone());
    assert!(store.values().is_empty());
    assert_eq!(store.load_error(), None);
    assert_eq!(content(&home.file), "# untype studio settings\n# Format: KEY=value");
    assert_eq!(std::fs::metadata(home.file.path()).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(home.file.folder()).unwrap().permissions().mode() & 0o777, 0o700);
    assert!(home.file.path().ends_with(".tool-agents/untype-studio/.env"));
    assert_eq!(home.file.display_path(), "~/.tool-agents/untype-studio/.env");
}

#[test]
fn store_reads_writes_and_removes() {
    let home = seeded("# mine\nUNTYPE_STUDIO_FORMAT=wav\nUNTYPE_STUDIO_MIC_AEC=YES\nEMPTY=\n");
    let mut store = SharedSettingsStore::new(home.file.clone());
    assert_eq!(store.string("UNTYPE_STUDIO_FORMAT").as_deref(), Some("wav"));
    assert_eq!(store.string("EMPTY"), None);
    assert_eq!(store.string("MISSING"), None);
    assert_eq!(store.bool("UNTYPE_STUDIO_MIC_AEC"), Some(true));
    assert_eq!(store.bool("UNTYPE_STUDIO_FORMAT"), None);

    // The same value: nothing is written, nothing changes.
    assert!(!store.set("UNTYPE_STUDIO_FORMAT", Some("wav")));
    assert!(!store.set("UNTYPE_STUDIO_FORMAT", Some("  wav \n")));
    assert_eq!(content(&home.file), "# mine\nUNTYPE_STUDIO_FORMAT=wav\nUNTYPE_STUDIO_MIC_AEC=YES\nEMPTY=\n");

    // A new value replaces the line in place; the value is trimmed.
    assert!(store.set("UNTYPE_STUDIO_FORMAT", Some(" m4a ")));
    assert_eq!(store.string("UNTYPE_STUDIO_FORMAT").as_deref(), Some("m4a"));
    assert_eq!(std::env::var("UNTYPE_STUDIO_FORMAT").as_deref(), Ok("m4a"));
    assert!(content(&home.file).contains("UNTYPE_STUDIO_FORMAT=m4a\n"));
    assert_eq!(std::fs::metadata(home.file.path()).unwrap().permissions().mode() & 0o777, 0o600);

    // Empty and nil remove the key from the file and the environment.
    assert!(store.set("UNTYPE_STUDIO_FORMAT", Some("")));
    assert_eq!(store.string("UNTYPE_STUDIO_FORMAT"), None);
    assert!(std::env::var("UNTYPE_STUDIO_FORMAT").is_err());
    assert!(!content(&home.file).contains("UNTYPE_STUDIO_FORMAT"));
    assert!(store.set("UNTYPE_STUDIO_MIC_AEC", None));
    assert!(!content(&home.file).contains("UNTYPE_STUDIO_MIC_AEC"));
    assert!(content(&home.file).starts_with("# mine\n"));

    assert!(store.set_bool("UNTYPE_STUDIO_MIC_AEC", true));
    assert!(content(&home.file).contains("UNTYPE_STUDIO_MIC_AEC=true"));
    assert_eq!(store.bool("UNTYPE_STUDIO_MIC_AEC"), Some(true));
    for (text, value) in [("1", true), ("On", true), ("yes", true), ("0", false), ("OFF", false), ("no", false), ("false", false)] {
        store.set("FLAG_FOR_TEST", Some(text));
        assert_eq!(store.bool("FLAG_FOR_TEST"), Some(value), "{text}");
    }
    store.set("FLAG_FOR_TEST", None);
}

#[test]
fn store_setting_wrappers_use_the_default_without_writing_it() {
    let home = home();
    let mut store = SharedSettingsStore::new(home.file.clone());
    let before = content(&home.file);
    let format = SharedSetting::new(keys::FORMAT, "m4a");
    let aec = SharedBoolSetting::new(keys::MIC_AEC, false);
    assert_eq!(format.get(&store), "m4a");
    assert!(!aec.get(&store));
    assert_eq!(content(&home.file), before);
    assert!(format.set(&mut store, "caf"));
    assert!(aec.set(&mut store, true));
    assert_eq!(format.get(&store), "caf");
    assert!(aec.get(&store));
    assert!(content(&home.file).contains("UNTYPE_STUDIO_FORMAT=caf"));
    assert!(content(&home.file).contains("UNTYPE_STUDIO_MIC_AEC=true"));
    store.set(keys::FORMAT, None);
    store.set(keys::MIC_AEC, None);
}

/// Waits for watcher events until `done` says the store has what is expected.
fn follow(store: &mut SharedSettingsStore, mut done: impl FnMut(&SharedSettingsStore) -> bool) -> Vec<WatchSource> {
    let events = store.watch_events().expect("the folder is watched");
    let mut seen = Vec::new();
    for _ in 0..40 {
        if done(store) {
            break;
        }
        if let Some(event) = events.wait(Duration::from_millis(500)) {
            seen.push(event.source);
            store.handle_watch_event(event);
        }
    }
    seen
}

/// Handles what the watchers still have to say, until they are quiet.
fn settle(store: &mut SharedSettingsStore) -> Vec<WatchSource> {
    let events = store.watch_events().expect("the folder is watched");
    let mut seen = Vec::new();
    while let Some(event) = events.wait(Duration::from_millis(400)) {
        seen.push(event.source);
        store.handle_watch_event(event);
    }
    seen
}

#[test]
fn store_follows_an_atomic_replace_and_an_edit_in_place() {
    let home = seeded("UNTYPE_STUDIO_LAYOUT=mixed\n");
    let mut store = SharedSettingsStore::new(home.file.clone());
    assert_eq!(store.string("UNTYPE_STUDIO_LAYOUT").as_deref(), Some("mixed"));

    // The other app: writes a temporary file and renames it over the file.
    let temporary = home.file.folder().join(".env.tmp");
    std::fs::write(&temporary, "UNTYPE_STUDIO_LAYOUT=split\n").unwrap();
    std::fs::rename(&temporary, home.file.path()).unwrap();
    let seen = follow(&mut store, |s| s.string("UNTYPE_STUDIO_LAYOUT").as_deref() == Some("split"));
    assert_eq!(store.string("UNTYPE_STUDIO_LAYOUT").as_deref(), Some("split"), "events: {seen:?}");
    assert!(seen.contains(&WatchSource::Folder), "events: {seen:?}");
    settle(&mut store);

    // An editor or `>>`: the (new) file changes in place. Only the file
    // watcher, re-armed after the replace, can see this.
    {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new().append(true).open(home.file.path()).unwrap();
        file.write_all(b"UNTYPE_STUDIO_TRANSCRIBE_FORMAT=srt\n").unwrap();
    }
    let seen = follow(&mut store, |s| s.string("UNTYPE_STUDIO_TRANSCRIBE_FORMAT").as_deref() == Some("srt"));
    assert_eq!(store.string("UNTYPE_STUDIO_TRANSCRIBE_FORMAT").as_deref(), Some("srt"), "events: {seen:?}");
    // The folder does not change when a file in it is written to.
    assert_eq!(seen, [WatchSource::File], "events: {seen:?}");
    settle(&mut store);

    // And once more in place, after an in-place edit.
    std::fs::write(home.file.path(), "UNTYPE_STUDIO_LAYOUT=stereo-split\n").unwrap();
    follow(&mut store, |s| s.string("UNTYPE_STUDIO_LAYOUT").as_deref() == Some("stereo-split"));
    assert_eq!(store.string("UNTYPE_STUDIO_LAYOUT").as_deref(), Some("stereo-split"));
    assert_eq!(store.string("UNTYPE_STUDIO_TRANSCRIBE_FORMAT"), None);

    // The store's own write is an atomic replace too.
    assert!(store.set("UNTYPE_STUDIO_LAYOUT", Some("mixed")));
    std::fs::write(home.file.path(), "UNTYPE_STUDIO_LAYOUT=split\n").unwrap();
    follow(&mut store, |s| s.string("UNTYPE_STUDIO_LAYOUT").as_deref() == Some("split"));
    assert_eq!(store.string("UNTYPE_STUDIO_LAYOUT").as_deref(), Some("split"));
    store.set("UNTYPE_STUDIO_LAYOUT", None);
}

// MARK: - Wrappers

#[test]
fn transcription_choice_remembers_the_provider_while_off() {
    let home = home();
    let mut store = SharedSettingsStore::new(home.file.clone());
    let (defaults, suite) = defaults("choice");
    assert_eq!(TranscriptionChoice::raw(&store), "apple");
    assert!(SharedTranscriptionEnabled::get(&store));
    assert_eq!(SharedTranscriptionProvider::get(&store, &defaults), "apple");

    assert!(SharedTranscriptionProvider::set(&mut store, &defaults, "soniox"));
    assert_eq!(store.string(keys::TRANSCRIBE).as_deref(), Some("soniox"));
    // Switching to the state it is in does nothing.
    assert!(!SharedTranscriptionEnabled::set(&mut store, &defaults, true));

    assert!(SharedTranscriptionEnabled::set(&mut store, &defaults, false));
    assert_eq!(store.string(keys::TRANSCRIBE).as_deref(), Some("none"));
    assert_eq!(defaults.string(TranscriptionChoice::LAST_PROVIDER_KEY).as_deref(), Some("soniox"));
    assert_eq!(SharedTranscriptionProvider::get(&store, &defaults), "soniox");

    // While off, a provider choice goes to the preferences only.
    assert!(!SharedTranscriptionProvider::set(&mut store, &defaults, "gemini"));
    assert_eq!(store.string(keys::TRANSCRIBE).as_deref(), Some("none"));
    assert!(SharedTranscriptionEnabled::set(&mut store, &defaults, true));
    assert_eq!(store.string(keys::TRANSCRIBE).as_deref(), Some("gemini"));

    // "NONE" in any case is off; with nothing remembered the default returns.
    store.set(keys::TRANSCRIBE, Some("NONE"));
    assert!(!SharedTranscriptionEnabled::get(&store));
    defaults.remove(TranscriptionChoice::LAST_PROVIDER_KEY);
    assert_eq!(SharedTranscriptionProvider::get(&store, &defaults), "apple");
    store.set(keys::TRANSCRIBE, None);
    defaults.remove_persistent_domain(&suite);
}

#[test]
fn language_slots_trim_drop_empties_and_duplicates() {
    let home = seeded("UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE=\"el-GR, en-US,,de-DE,fr-FR\"\n");
    let mut store = SharedSettingsStore::new(home.file.clone());
    assert_eq!(SharedLanguageSlot::slots(&store), ["el-GR".to_string(), "en-US".to_string(), "de-DE".to_string()]);
    assert_eq!(SharedLanguageSlot::new(1).get(&store), "en-US");

    // Writing a slot rewrites the list from the three slots (a fourth is lost).
    assert!(SharedLanguageSlot::new(2).set(&mut store, " it-IT "));
    assert_eq!(store.string(keys::TRANSCRIBE_LANGUAGE).as_deref(), Some("el-GR,en-US,it-IT"));
    // A duplicate is kept once, at its first place.
    assert!(SharedLanguageSlot::new(2).set(&mut store, "el-GR"));
    assert_eq!(store.string(keys::TRANSCRIBE_LANGUAGE).as_deref(), Some("el-GR,en-US"));
    // An emptied slot closes the gap.
    assert!(SharedLanguageSlot::new(0).set(&mut store, ""));
    assert_eq!(store.string(keys::TRANSCRIBE_LANGUAGE).as_deref(), Some("en-US"));
    assert_eq!(SharedLanguageSlot::slots(&store), ["en-US".to_string(), String::new(), String::new()]);
    // All empty removes the key.
    assert!(SharedLanguageSlot::new(0).set(&mut store, " "));
    assert_eq!(store.string(keys::TRANSCRIBE_LANGUAGE), None);
    assert!(!content(&home.file).contains("UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE"));
}

// MARK: - Rows

#[test]
fn text_row_saves_after_the_debounce_trimmed_and_removes_when_emptied() {
    let home = seeded("ROW_TEXT=old\n");
    let mut row = SettingsTextRow::new(&home.file, "Label", "ROW_TEXT", "placeholder", Some("help"), None);
    assert_eq!(row.state(), SaveState::Clean);
    // Appearing with a stored value starts a debounce that writes nothing.
    let appear = row.appear();
    assert_eq!(row.typed(), "old");
    let token = appear.debounce.expect("the loaded value counts as a change");
    assert_eq!(row.debounce_elapsed(token), RowEffects::default());
    assert_eq!(content(&home.file), "ROW_TEXT=old\n");
    assert_eq!(row.state(), SaveState::Clean);

    // Typing: dirty at once, nothing written until the last debounce runs out.
    let first = row.typed_changed("new").debounce.unwrap();
    assert_eq!(row.state(), SaveState::Dirty);
    assert_eq!(SettingsTextRow::badge_help(&row.state()), "Editing… auto-save in ~600 ms (or press Enter).");
    let second = row.typed_changed("  newer value ").debounce.unwrap();
    assert_eq!(row.debounce_elapsed(first), RowEffects::default());
    assert_eq!(content(&home.file), "ROW_TEXT=old\n");
    let saved = row.debounce_elapsed(second);
    assert_eq!(content(&home.file), "ROW_TEXT=newer value\n");
    assert_eq!(row.state(), SaveState::Saved);
    assert_eq!(SettingsTextRow::badge_help(&row.state()), "Saved.");
    let snapshot = saved.feedback_clear.expect("the Saved badge is cleared later");
    row.feedback_clear_elapsed(&snapshot);
    assert_eq!(row.state(), SaveState::Clean);
    assert_eq!(SettingsTextRow::badge_help(&row.state()), "On disk.");

    // Return saves at once; the same text again writes nothing.
    row.typed_changed("x");
    assert!(row.commit().feedback_clear.is_some());
    assert_eq!(content(&home.file), "ROW_TEXT=x\n");
    assert_eq!(row.commit(), RowEffects::default());

    // Emptied: the key goes.
    row.typed_changed("   ");
    row.commit();
    assert_eq!(content(&home.file), "");
    ntakker_core::foundation::unset_environment_variable("ROW_TEXT");

    // A row whose key is not stored starts no debounce.
    let mut unset = SettingsTextRow::new(&home.file, "Label", "ROW_TEXT_UNSET", "", None, Some("shown nowhere"));
    assert_eq!(unset.appear(), RowEffects::default());
    assert_eq!(unset.typed(), "");
}

#[test]
fn toggle_row_writes_a_true_value_on_appearing() {
    let home = seeded("T_ODD=maybe\nT_NO=No\nT_YES=YES\nT_ZERO=0\n");
    let toggle = |key: &str, default: bool| {
        let mut row = SettingsToggleRow::new(&home.file, "Label", key, None, default);
        assert!(!row.value(), "a row starts false");
        row.appear();
        row
    };
    // Unset with default false, and stored false values: shown, not written.
    assert!(!toggle("T_UNSET", false).value());
    assert!(!toggle("T_NO", true).value());
    assert!(!toggle("T_ZERO", true).value());
    assert_eq!(content(&home.file), "T_ODD=maybe\nT_NO=No\nT_YES=YES\nT_ZERO=0\n");
    // Stored true in another spelling: rewritten as "true".
    assert!(toggle("T_YES", false).value());
    assert_eq!(content(&home.file), "T_ODD=maybe\nT_NO=No\nT_YES=true\nT_ZERO=0\n");
    // Unreadable with default true, and unset with default true: the default is written.
    assert!(toggle("T_ODD", true).value());
    assert!(toggle("T_DEFAULT_ON", true).value());
    assert_eq!(content(&home.file), "T_ODD=true\nT_NO=No\nT_YES=true\nT_ZERO=0\n\nT_DEFAULT_ON=true\n");
    // Unreadable with default false: left as it is.
    std::fs::write(home.file.path(), "T_ODD=maybe\n").unwrap();
    assert!(!toggle("T_ODD", false).value());
    assert_eq!(content(&home.file), "T_ODD=maybe\n");

    // The user's change is written at once, both ways; the same value is not.
    let mut row = toggle("T_USER", false);
    row.set(true);
    assert_eq!(content(&home.file), "T_ODD=maybe\n\nT_USER=true\n");
    row.set(false);
    assert_eq!(content(&home.file), "T_ODD=maybe\n\nT_USER=false\n");
    for key in ["T_ODD", "T_YES", "T_DEFAULT_ON", "T_USER"] {
        ntakker_core::foundation::unset_environment_variable(key);
    }
}

#[test]
fn picker_row_writes_its_selection_on_appearing_unless_it_is_empty() {
    let home = seeded("P_BAD=nonsense\nP_OK=b\n");
    let options = || vec![PickerOption::new("a", "A"), PickerOption::new("b", "B")];
    let with_empty = || vec![PickerOption::new("", "Default"), PickerOption::new("b", "B")];
    let picker = |key: &str, options: Vec<PickerOption>, default: &str| {
        let mut row = SettingsPickerRow::new(&home.file, "Label", key, options, None, default);
        assert_eq!(row.selection(), "");
        row.appear();
        row
    };
    // A stored option: selected and rewritten (no change in the file).
    let ok = picker("P_OK", options(), "a");
    assert_eq!((ok.selection(), ok.selected_index()), ("b", Some(1)));
    assert_eq!(content(&home.file), "P_BAD=nonsense\nP_OK=b\n");
    // Not an option: the default replaces it. Unset: the default is appended.
    assert_eq!(picker("P_BAD", options(), "a").selection(), "a");
    assert_eq!(picker("P_UNSET", options(), "a").selection(), "a");
    assert_eq!(content(&home.file), "P_BAD=a\nP_OK=b\n\nP_UNSET=a\n");
    // An empty default writes nothing, even over a value that is no option.
    std::fs::write(home.file.path(), "P_BAD=nonsense\n").unwrap();
    assert_eq!(picker("P_BAD", with_empty(), "").selected_index(), Some(0));
    assert_eq!(picker("P_UNSET2", with_empty(), "").selection(), "");
    assert_eq!(content(&home.file), "P_BAD=nonsense\n");

    // The user's choice is written at once; choosing the empty option removes the key.
    let mut row = picker("P_BAD", with_empty(), "");
    row.select("b");
    assert_eq!(content(&home.file), "P_BAD=b\n");
    row.select("");
    assert_eq!(content(&home.file), "");
    for key in ["P_BAD", "P_OK", "P_UNSET"] {
        ntakker_core::foundation::unset_environment_variable(key);
    }
}

#[test]
fn int_row_parses_as_swift_and_keeps_bad_input_out_of_the_file() {
    let home = home();
    std::fs::create_dir_all(home.file.folder()).unwrap();
    std::fs::write(home.file.path(), "").unwrap();
    let mut row = SettingsIntRow::new(&home.file, "Label", "ROW_INT", 1..=30, None, Some(5));
    assert_eq!(row.default_placeholder(), "default 5");
    assert_eq!(SettingsIntRow::new(&home.file, "Label", "ROW_INT", 1..=32, None, None).default_placeholder(), "(unset)");
    assert_eq!(row.appear(), RowEffects::default());
    assert_eq!(row.badge(), NumberBadge::Clean);

    for (text, stored) in [("7", Some("7")), ("+7", Some("7")), ("007", Some("7")), (" 12 ", Some("12")), ("30", Some("30"))] {
        let token = row.raw_changed(text).debounce.unwrap();
        assert_eq!(row.badge(), NumberBadge::Dirty, "{text}");
        let effects = row.debounce_elapsed(token);
        assert!(effects.saved_flash, "{text}");
        assert_eq!(row.badge(), NumberBadge::Saved, "{text}");
        assert_eq!(row.error_text(), None);
        assert_eq!(home.file.read("ROW_INT").as_deref(), stored, "{text}");
        row.saved_flash_elapsed();
    }
    for text in ["0", "31", "-3", "7.0", "1e2", "seven", "0x10", "99999999999999999999"] {
        row.raw_changed(text);
        assert_eq!(row.commit(), RowEffects::default(), "{text}");
        assert_eq!(row.error_text(), Some("Must be an integer in 1..30."), "{text}");
        assert_eq!(row.badge(), NumberBadge::Error, "{text}");
        assert_eq!(home.file.read("ROW_INT").as_deref(), Some("30"), "{text}");
    }
    // Emptied: removed, the error goes.
    row.raw_changed("");
    assert!(row.commit().saved_flash);
    assert_eq!(row.error_text(), None);
    assert_eq!(content(&home.file), "");
    ntakker_core::foundation::unset_environment_variable("ROW_INT");
}

#[test]
fn float_row_stores_swifts_description_of_the_float() {
    let home = home();
    std::fs::create_dir_all(home.file.folder()).unwrap();
    std::fs::write(home.file.path(), "").unwrap();
    let mut row = SettingsFloatRow::new(&home.file, "Label", "ROW_FLOAT", 0.0..=1.0, None, Some(0.5));
    assert_eq!(row.default_placeholder(), "default 0.50");
    row.appear();
    for (text, stored) in [("0.50", "0.5"), ("1", "1.0"), ("0", "0.0"), (".25", "0.25"), ("0.123456789", "0.12345679"), ("1e-5", "1e-05")] {
        row.raw_changed(text);
        assert!(row.commit().saved_flash, "{text}");
        assert_eq!(home.file.read("ROW_FLOAT").as_deref(), Some(stored), "{text}");
    }
    for text in ["1.01", "-0.1", "0,5", "half", "nan", "inf"] {
        row.raw_changed(text);
        assert_eq!(row.commit(), RowEffects::default(), "{text}");
        assert_eq!(row.error_text(), Some("Must be a decimal in 0.00..1.00."), "{text}");
        assert_eq!(home.file.read("ROW_FLOAT").as_deref(), Some("1e-05"), "{text}");
    }
    ntakker_core::foundation::unset_environment_variable("ROW_FLOAT");
}

/// `String(Float(text)!)` as printed by Swift 6 (recorded 2026-12-27).
#[test]
fn float_description_is_swifts() {
    for (text, expected) in [
        ("0", "0.0"),
        ("0.5", "0.5"),
        ("0.70", "0.7"),
        ("1", "1.0"),
        ("0.1", "0.1"),
        ("0.05", "0.05"),
        ("0.333", "0.333"),
        ("0.0001", "0.0001"),
        ("0.00001", "1e-05"),
        ("0.000012345", "1.2345e-05"),
        ("-0", "-0.0"),
        ("0.123456789", "0.12345679"),
        ("0.30000001", "0.3"),
        ("0.999999999", "1.0"),
        ("16777216", "16777216.0"),
        ("16777218", "1.6777218e+07"),
        ("100000000", "1e+08"),
        ("1.5e8", "1.5e+08"),
        ("123.456", "123.456"),
    ] {
        assert_eq!(float_description(text.parse::<f32>().unwrap()), expected, "{text}");
    }
    assert_eq!(float_description(f32::NAN), "nan");
    assert_eq!(float_description(f32::INFINITY), "inf");
}

// MARK: - API key rows

#[test]
fn api_key_row_and_chip_states() {
    assert!(!ApiKeyStatusRow::is_present(None));
    assert!(!ApiKeyStatusRow::is_present(Some("")));
    assert!(ApiKeyStatusRow::is_present(Some("k")));
    assert_eq!(ApiKeyStatusRow::header("Soniox"), "SONIOX API KEY");
    assert_eq!(ApiKeyStatusRow::collapsed_text(None), "No key configured");
    assert_eq!(ApiKeyStatusRow::collapsed_text(Some("a-long-key-of-any-length")), "•".repeat(26));
    assert_eq!(ApiKeyStatusRow::collapsed_button(None), "Add…");
    assert_eq!(ApiKeyStatusRow::collapsed_button(Some("k")), "Replace…");
    assert_eq!(ApiKeyStatusChip::new(true).text(), "Configured");
    assert_eq!(ApiKeyStatusChip::new(false).text(), "Not configured");

    let mut row = ApiKeyStatusRow::new();
    assert!(!row.is_editing());
    row.begin_editing();
    assert!(row.is_editing() && !row.can_save());
    row.set_draft("  \n");
    assert!(!row.can_save());
    assert_eq!(row.save(), None);
    assert!(row.is_editing());
    row.set_draft(" key-1 \n");
    assert!(row.can_save());
    assert_eq!(row.save().as_deref(), Some("key-1"));
    assert!(!row.is_editing());
    assert_eq!(row.draft_key(), "");
    row.begin_editing();
    row.set_draft("x");
    row.cancel();
    assert!(!row.is_editing());
    assert_eq!(row.draft_key(), "");
}

#[test]
fn provider_key_field_reads_on_appearing_and_saves_the_trimmed_draft() {
    let home = seeded("FAKE_PROVIDER_API_KEY=stored\n");
    let mut field = ProviderKeyField::new(&home.file, "soniox", "FAKE_PROVIDER_API_KEY", " Soniox API key ", Some("https://example.invalid"));
    assert_eq!(field.resolved_key(), None);
    field.appear();
    assert_eq!(field.resolved_key(), Some("stored"));
    assert_eq!(field.provider_display_name(), "Soniox");
    assert_eq!(field.edit_placeholder(), "Paste FAKE_PROVIDER_API_KEY value");
    assert_eq!(field.accessibility_identifier(), "ProviderKeyField.soniox.row");
    let plain = ProviderKeyField::new(&home.file, "x", "X", "Proxy token", None);
    assert_eq!(plain.provider_display_name(), "Proxy token");

    field.row.begin_editing();
    field.row.set_draft("  replaced-key \n");
    field.save_draft();
    assert_eq!(field.resolved_key(), Some("replaced-key"));
    assert_eq!(content(&home.file), "FAKE_PROVIDER_API_KEY=replaced-key\n");
    assert_eq!(std::fs::metadata(home.file.path()).unwrap().permissions().mode() & 0o777, 0o600);
    // A blank draft saves nothing and stays in editing.
    field.row.begin_editing();
    field.row.set_draft("   ");
    field.save_draft();
    assert!(field.row.is_editing());
    assert_eq!(content(&home.file), "FAKE_PROVIDER_API_KEY=replaced-key\n");
    field.clear();
    assert_eq!(field.resolved_key(), None);
    assert_eq!(content(&home.file), "");
}

// MARK: - Panes

fn titles(pane: &ScrollPane) -> Vec<String> {
    pane.entries()
        .iter()
        .filter_map(|e| match &e.item {
            PaneItem::Title(t) | PaneItem::SectionHeader(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_window_lists_the_shared_panes_in_swifts_order() {
    let panes = SharedSettingsView::shared_panes();
    let listed: Vec<(String, String, String)> =
        panes.iter().map(|p| (p.id.to_string(), p.title.to_string(), p.system_image.to_string())).collect();
    let expected = [
        ("recording", "Recording", "record.circle"),
        ("transcription", "Transcription", "text.quote"),
        ("asking", "Asking (Q&A)", "bubble.left.and.text.bubble.right"),
        ("gemini", "Gemini", "sparkles"),
        ("soniox", "Soniox", "waveform.path"),
        ("azure", "Azure OpenAI", "cloud"),
        ("azureRealtime", "Azure OpenAI Realtime", "cloud.bolt"),
        ("elevenlabs", "ElevenLabs", "mic.badge.plus"),
        ("studio", "Studio", "waveform"),
    ];
    assert_eq!(listed.len(), expected.len());
    for (got, want) in listed.iter().zip(expected) {
        assert_eq!((got.0.as_str(), got.1.as_str(), got.2.as_str()), want);
    }
    // The remembered pane when it exists, else the first one.
    let ids: Vec<String> = ["general", "recording", "asking"].iter().map(|s| s.to_string()).collect();
    assert_eq!(SharedSettingsView::current_pane("asking", &ids), "asking");
    assert_eq!(SharedSettingsView::current_pane("", &ids), "general");
    assert_eq!(SharedSettingsView::current_pane("gone", &ids), "general");
    assert_eq!(SharedSettingsView::current_pane("x", &[]), "");
}

#[test]
fn provider_panes_have_swifts_sections_and_rows() {
    let home = home();
    let soniox = SonioxSettingsView::pane(&home.file);
    assert_eq!(titles(&soniox), ["Soniox", "API key", "Model", "Diarization", "Endpoint (regional)", "Key expiry (optional)"]);
    let eleven = ElevenLabsSettingsView::pane(&home.file);
    assert_eq!(
        titles(&eleven),
        ["ElevenLabs Scribe v2", "API key", "Model & language", "Diarisation & audio events", "Advanced", "Key expiry (optional)"]
    );
    let stored: Vec<&str> = eleven
        .entries()
        .iter()
        .filter_map(|e| match &e.item {
            PaneItem::TextRow(r) => Some(r.env_var_name.as_str()),
            PaneItem::ToggleRow(r) => Some(r.env_var_name.as_str()),
            PaneItem::PickerRow(r) => Some(r.env_var_name.as_str()),
            PaneItem::IntRow(r) => Some(r.env_var_name.as_str()),
            PaneItem::FloatRow(r) => Some(r.env_var_name.as_str()),
            PaneItem::KeyField(f) => Some(f.env_var_name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        stored,
        [
            "ELEVENLABS_API_KEY",
            "ELEVENLABS_MODEL_ID",
            "ELEVENLABS_LANGUAGE_CODE",
            "ELEVENLABS_KEYTERMS",
            "ELEVENLABS_DIARIZE",
            "ELEVENLABS_NUM_SPEAKERS",
            "ELEVENLABS_TAG_AUDIO_EVENTS",
            "ELEVENLABS_FILE_FORMAT",
            "ELEVENLABS_ENTITY_DETECTION",
            "ELEVENLABS_API_KEY_EXPIRES_AT",
        ]
    );
}

#[test]
fn a_pane_appears_bottom_up_and_user_changes_go_to_the_right_row() {
    let home = home();
    let mut pane = ElevenLabsSettingsView::pane(&home.file);
    let pending = pane.appear();
    assert!(pane.elapse_debounces(pending).is_empty());
    let keys: Vec<String> = content(&home.file)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('=').map(|(k, v)| format!("{k}={v}")))
        .collect();
    assert_eq!(
        keys,
        ["ELEVENLABS_FILE_FORMAT=pcm_s16le_16", "ELEVENLABS_TAG_AUDIO_EVENTS=true", "ELEVENLABS_DIARIZE=true", "ELEVENLABS_MODEL_ID=scribe_v2"]
    );
    let id_of = |pane: &ScrollPane, key: &str| {
        pane.entries()
            .iter()
            .find(|e| match &e.item {
                PaneItem::TextRow(r) => r.env_var_name == key,
                PaneItem::ToggleRow(r) => r.env_var_name == key,
                PaneItem::PickerRow(r) => r.env_var_name == key,
                PaneItem::IntRow(r) => r.env_var_name == key,
                _ => false,
            })
            .map(|e| e.id)
            .unwrap()
    };
    pane.toggle(id_of(&pane, "ELEVENLABS_DIARIZE"), false);
    assert_eq!(home.file.read("ELEVENLABS_DIARIZE").as_deref(), Some("false"));
    pane.select(id_of(&pane, "ELEVENLABS_ENTITY_DETECTION"), 1);
    assert_eq!(home.file.read("ELEVENLABS_ENTITY_DETECTION").as_deref(), Some("pii"));
    pane.select(id_of(&pane, "ELEVENLABS_ENTITY_DETECTION"), 0);
    assert_eq!(home.file.read("ELEVENLABS_ENTITY_DETECTION"), None);
    let speakers = id_of(&pane, "ELEVENLABS_NUM_SPEAKERS");
    let effects = pane.text_changed(speakers, "3");
    pane.debounce_elapsed(speakers, effects.debounce.unwrap());
    assert_eq!(home.file.read("ELEVENLABS_NUM_SPEAKERS").as_deref(), Some("3"));
    let terms = id_of(&pane, "ELEVENLABS_KEYTERMS");
    pane.text_changed(terms, "Athens, Kubernetes");
    assert!(pane.submit(terms).feedback_clear.is_some());
    assert_eq!(home.file.read("ELEVENLABS_KEYTERMS").as_deref(), Some("Athens, Kubernetes"));
    for key in ["ELEVENLABS_FILE_FORMAT", "ELEVENLABS_TAG_AUDIO_EVENTS", "ELEVENLABS_DIARIZE", "ELEVENLABS_MODEL_ID", "ELEVENLABS_NUM_SPEAKERS", "ELEVENLABS_KEYTERMS"] {
        ntakker_core::foundation::unset_environment_variable(key);
    }
}

#[test]
fn asking_pane_follows_its_provider() {
    let home = seeded("UNTYPE_STUDIO_ASK_PROVIDER=Gemini\n");
    let mut asking = AskingSettingsView::new(&home.file);
    assert_eq!(asking.provider(), "");
    assert_eq!(titles(asking.pane()), ["Asking — in-recording Q&A", "Provider"]);
    let options = AskingSettingsView::provider_options();
    assert_eq!(options.len(), 9);
    assert_eq!(options[0], ("", "— Not configured —"));
    assert_eq!(options.iter().map(|o| o.0).collect::<Vec<_>>(), ["", "azure-openai", "openai", "anthropic", "google", "azure-ai-inference", "ollama", "litellm", "mlx"]);

    // Appearing: the alias is shown as its canonical option and written back.
    asking.appear();
    assert_eq!(asking.provider(), "google");
    assert_eq!(asking.selected_index(), Some(4));
    assert_eq!(content(&home.file), "UNTYPE_STUDIO_ASK_PROVIDER=google\n");
    assert_eq!(titles(asking.pane()), ["Asking — in-recording Q&A", "Provider", "Credentials"]);
    let captions = |asking: &AskingSettingsView| -> Vec<String> {
        asking.pane().entries().iter().filter_map(|e| if let PaneItem::Caption(c) = &e.item { Some(c.clone()) } else { None }).collect()
    };
    assert_eq!(captions(&asking), ["Cloud provider — first question opens a one-time privacy disclosure."]);
    let model_row = |asking: &AskingSettingsView| -> (String, String) {
        asking
            .pane()
            .entries()
            .iter()
            .find_map(|e| match &e.item {
                PaneItem::TextRow(r) if r.env_var_name == "UNTYPE_STUDIO_ASK_MODEL" => Some((r.placeholder.clone(), r.help_text.clone().unwrap())),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(model_row(&asking).0, "gemini-2.5-flash");

    // A local provider: other credentials, caption, placeholder; saved at once.
    asking.select(6);
    assert_eq!(content(&home.file), "UNTYPE_STUDIO_ASK_PROVIDER=ollama\n");
    assert_eq!(captions(&asking), ["Local provider — no data leaves your machine."]);
    assert_eq!(model_row(&asking), ("llama3.1:8b".to_string(), "Required. No fallback — without an explicit model the Asking pane raises a configuration error.".to_string()));
    let rows: Vec<&str> = asking.pane().entries().iter().filter_map(|e| if let PaneItem::TextRow(r) = &e.item { Some(r.env_var_name.as_str()) } else { None }).collect();
    assert_eq!(rows, ["UNTYPE_STUDIO_ASK_MODEL", "OLLAMA_HOST"]);

    // Azure OpenAI shows whether the transcription pane's values are set.
    home.file.upsert("AZURE_OPENAI_ENDPOINT", "https://example.invalid").unwrap();
    asking.select(1);
    let status: Vec<(String, bool)> = asking
        .pane()
        .entries()
        .iter()
        .filter_map(|e| if let PaneItem::KeyStatusRow { label, configured, .. } = &e.item { Some((label.clone(), *configured)) } else { None })
        .collect();
    assert_eq!(
        status,
        [
            ("AZURE_OPENAI_API_KEY".to_string(), false),
            ("AZURE_OPENAI_ENDPOINT".to_string(), true),
            ("AZURE_OPENAI_DEPLOYMENT".to_string(), false),
            ("AZURE_OPENAI_API_VERSION".to_string(), false),
        ]
    );
    home.file.upsert("AZURE_OPENAI_ENDPOINT", "").unwrap();

    // "Not configured": the key is removed, the credentials go.
    asking.select(0);
    assert_eq!(content(&home.file), "");
    assert_eq!(titles(asking.pane()), ["Asking — in-recording Q&A", "Provider"]);
    assert_eq!(captions(&asking), ["Required. Without a provider the Asking pane shows an inline configuration error."]);
    assert_eq!(model_row(&asking).0, "(default)");
    // The same option again does nothing.
    assert!(asking.select(0).is_empty());
    ntakker_core::foundation::unset_environment_variable("UNTYPE_STUDIO_ASK_PROVIDER");

    // Every provider has its credentials section.
    for index in 1..options.len() {
        asking.select(index);
        assert_eq!(titles(asking.pane()).last().map(String::as_str), Some("Credentials"), "{}", options[index].0);
    }
    asking.select(0);
}

#[test]
fn realtime_pane_mirrors_the_batch_values_redacting_the_key() {
    let home = home();
    std::fs::create_dir_all(home.file.folder()).unwrap();
    std::fs::write(home.file.path(), "MIRROR_SHORT=abc123\nMIRROR_LONG=abcdefghijklmnopqrstuvwxyz\nMIRROR_PLAIN=https://example.invalid\n").unwrap();
    let show = |key: &str, redact: bool, fallback: Option<&str>| AzureRealtimeSettingsView::display_value(&home.file, key, redact, fallback);
    assert_eq!(show("MIRROR_UNSET_ANYWHERE", false, None), "(not set)");
    assert_eq!(show("MIRROR_UNSET_ANYWHERE", true, Some("2025-04-01-preview (default)")), "2025-04-01-preview (default)");
    assert_eq!(show("MIRROR_PLAIN", false, None), "https://example.invalid");
    assert_eq!(show("MIRROR_SHORT", true, None), "(set, 6 chars)");
    assert_eq!(show("MIRROR_LONG", true, None), "abcdef…wxyz (26 chars)");
    // Without a value in the file the process environment is shown.
    ntakker_core::foundation::set_environment_variable("MIRROR_FROM_ENVIRONMENT", "from-the-shell");
    assert_eq!(show("MIRROR_FROM_ENVIRONMENT", false, None), "from-the-shell");
    ntakker_core::foundation::unset_environment_variable("MIRROR_FROM_ENVIRONMENT");
}

#[test]
fn recording_pane_choices() {
    let home = home();
    let tags = |choices: Vec<ntakker_settings_ui::panes::shared_core_panes::Choice>| -> Vec<(String, String)> {
        choices.into_iter().map(|c| (c.tag, c.label)).collect()
    };
    assert_eq!(tags(RecordingSettings::format_choices()).iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["m4a", "wav", "caf"]);
    assert_eq!(
        tags(RecordingSettings::layout_choices()),
        [
            ("mixed".to_string(), "Mixed — one track".to_string()),
            ("split".to_string(), "Split — mic and system files".to_string()),
            ("stereo-split".to_string(), "Stereo split — mic left, system right".to_string()),
        ]
    );
    let devices = [AudioInputDevice::new("Built-in", "uid-1", 44_100.0..=48_000.0, 1), AudioInputDevice::new("USB", "uid-2", 48_000.0..=48_000.0, 2)];
    let labels = |mic: &str| -> Vec<String> { RecordingSettings::device_choices(&devices, mic).into_iter().map(|c| c.label).collect() };
    assert_eq!(labels(""), ["System default", "Built-in", "USB"]);
    assert_eq!(labels("uid-2"), ["System default", "Built-in", "USB"]);
    assert_eq!(labels("uid-gone"), ["System default", "Built-in", "USB", "uid-gone (not connected)"]);
    let choices = RecordingSettings::device_choices(&devices, "uid-gone");
    assert_eq!(selected_index(&choices, "uid-gone"), Some(3));
    assert_eq!(selected_index(&choices, ""), Some(0));
    assert_eq!(selected_index(&RecordingSettings::format_choices(), "flac"), None);

    let mut store = SharedSettingsStore::new(home.file.clone());
    assert_eq!(RecordingSettings::FOLDER.get(&store), "");
    assert_eq!(RecordingSettings::FORMAT.get(&store), "m4a");
    assert_eq!(RecordingSettings::LAYOUT.get(&store), "mixed");
    assert!(!RecordingSettings::MIC_AEC.get(&store));
    RecordingSettings::FOLDER.set(&mut store, "/tmp/some folder");
    assert!(content(&home.file).contains("UNTYPE_STUDIO_RECORDINGS_DIR=/tmp/some folder"));
    assert_eq!(
        SharedFileFootnote::text(&home.file, &RecordingSettings::FOOTNOTE_KEYS),
        "Saved in ~/.tool-agents/untype-studio/.env as UNTYPE_STUDIO_RECORDINGS_DIR, UNTYPE_STUDIO_FORMAT, UNTYPE_STUDIO_LAYOUT, UNTYPE_STUDIO_MIC_DEVICE, UNTYPE_STUDIO_MIC_AEC."
    );
    store.set(keys::RECORDINGS_DIR, None);
}

#[test]
fn transcription_pane_languages() {
    let home = home();
    let mut store = SharedSettingsStore::new(home.file.clone());
    assert_eq!(TranscriptionSettings::PROVIDERS.len(), 8);
    assert_eq!(TranscriptionSettings::PROVIDER.get(&store), "apple");
    assert_eq!(selected_index(&TranscriptionSettings::provider_choices("apple"), "apple"), Some(1));
    // The studio does not use these: one that is set stays shown, and is not offered otherwise.
    assert_eq!(TranscriptionSettings::provider_choices("soniox").len(), 8);
    let kept = TranscriptionSettings::provider_choices("parakeet");
    assert_eq!(selected_index(&kept, "parakeet"), Some(8));
    assert_eq!(kept[8].label, "Parakeet (not used by untype studio)");
    assert_eq!(
        TranscriptionSettings::source_choices().iter().map(|c| c.tag.as_str()).collect::<Vec<_>>(),
        ["mixed", "mic", "system", "both"]
    );
    assert_eq!(
        TranscriptionSettings::format_choices().iter().map(|c| c.tag.as_str()).collect::<Vec<_>>(),
        ["jsonl", "srt", "vtt", "txt"]
    );
    assert_eq!(TranscriptionSettings::normalized(" el-GR ,, en-US,  ,"), "el-GR,en-US");
    assert_eq!(TranscriptionSettings::normalized("el-GR\t, en US"), "el-GR,en US");
    assert_eq!(TranscriptionSettings::normalized(" , "), "");

    let mut pane = TranscriptionSettings::default();
    pane.languages_changed(&TranscriptionSettings::LANGUAGES.get(&store));
    assert!(pane.save_disabled(&store));
    pane.language_draft = " el-GR , en-US ".to_string();
    assert!(!pane.save_disabled(&store));
    assert!(pane.save_languages(&mut store));
    assert_eq!(store.string(keys::TRANSCRIBE_LANGUAGE).as_deref(), Some("el-GR,en-US"));
    // The draft keeps what was typed until the setting changes; Save is off
    // because it normalises to the stored value.
    assert!(pane.save_disabled(&store));
    pane.languages_changed("el-GR,en-US");
    assert_eq!(pane.language_draft, "el-GR,en-US");
    pane.language_draft = " ".to_string();
    assert!(pane.save_languages(&mut store));
    assert_eq!(store.string(keys::TRANSCRIBE_LANGUAGE), None);
}

#[test]
fn studio_pane_strength_and_calendar_rows() {
    let home = home();
    let store = SharedSettingsStore::new(home.file.clone());
    assert_eq!(StudioSettings::STRENGTH.get(&store), "1");
    assert_eq!(StudioSettings::SUPPRESSION.get(&store), "high");
    assert_eq!(StudioSettings::ADAPTATION.get(&store), "fast");
    for (stored, value, percent) in [("1", 1.0, "100 %"), ("0.50", 0.5, "50 %"), ("0.05", 0.05, "5 %"), ("0.005", 0.005, "1 %"), ("abc", 1.0, "100 %"), ("", 1.0, "100 %"), ("0.125", 0.125, "13 %")] {
        assert_eq!(StudioSettings::strength_value(stored), value, "{stored}");
        assert_eq!(StudioSettings::strength_percent(stored), percent, "{stored}");
    }
    assert_eq!(StudioSettings::strength_text(0.5), "0.50");
    assert_eq!(StudioSettings::strength_text(1.0), "1.00");
    assert_eq!(StudioSettings::strength_text(0.05), "0.05");
    assert_eq!(StudioSettings::strength_text(0.0), "0.00");
    // Swift traps here; the port shows a number.
    assert_eq!(StudioSettings::strength_percent("nan"), "0 %");
    assert_eq!(StudioSettings::suppression_choices().iter().map(|c| c.tag.as_str()).collect::<Vec<_>>(), ["off", "low", "high"]);
    assert_eq!(StudioSettings::adaptation_choices().iter().map(|c| c.tag.as_str()).collect::<Vec<_>>(), ["stable", "fast"]);
    let rows = StudioSettings::calendar_rows(&home.file);
    let keys_of: Vec<&str> = rows.entries().iter().filter_map(|e| if let PaneItem::TextRow(r) = &e.item { Some(r.env_var_name.as_str()) } else { None }).collect();
    assert_eq!(keys_of, ["UNTYPE_STUDIO_CALENDAR_COMMAND", "UNTYPE_STUDIO_CALENDAR_IGNORED_WORDS"]);
}
