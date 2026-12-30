//! `settings …`, `models …`, `update check` and `version`.

use std::collections::HashMap;

use ntakker_asking::AskConfigResolver;
use ntakker_core::foundation as nf;
use ntakker_core::{CancelFlag, EnvFileStore, NtakkerError};
use ntakker_core::config::shared_settings::{SharedSettings, keys};
use ntakker_settings_ui::catalogue::{self, SettingInfo, SettingKind};
use ntakker_settings_ui::panes::shared_core_panes::Choice;
use ntakker_settings_ui::{SettingsFile, UserDefaults};
use untype_studio_kit::calendar::calendar_command::CalendarCommand;
use untype_studio_kit::retranscribe::retranscriber::Retranscriber;
use untype_studio_kit::retranscribe::{OnDeviceModel, OnDeviceModelKind};
use untype_studio_kit::update::studio_updater::{StudioUpdateInstaller, StudioUpdatePolicy, StudioVersion};

use super::{Args, Command, Failure, Outcome, Output, note, object, strings};
use crate::foundation_bridge::{self as fb, JsonAny};
use crate::model::player_controller::PlayerController;
use crate::model::studio_appearance::StudioAppearance;
use crate::model::studio_update_model::StudioUpdateModel;
use crate::studio_command_line::StudioCommandLine;
use crate::views::inspector_pane::{MinutesPanel, RetranscribePanel};

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "settings list",
        help: "[--pane ID]
  Every setting: its name, what it may hold, its default and its value.
  Of an API key only whether it is set.
      --pane ID         only the settings of one pane of the Settings window",
        values: &["--pane"],
        flags: &[],
        words: 0..=0,
        run: |args| list(args, &SettingsFile::shared(), &UserDefaults::standard()),
    },
    Command {
        name: "settings get",
        help: "NAME
  One setting.",
        values: &[],
        flags: &[],
        words: 1..=1,
        run: |args| get(args, &SettingsFile::shared(), &UserDefaults::standard()),
    },
    Command {
        name: "settings set",
        help: "NAME (VALUE | --stdin) [--dry-run]
  Stores a value, once it is checked. A running studio takes it over.
      --stdin           read the value from standard input (for API keys: arguments
                        are seen by other programs and stay in the shell's history)
      --dry-run         check it, store nothing",
        values: &[],
        flags: &["--stdin", "--dry-run"],
        words: 1..=2,
        run: |args| {
            let value = match (args.words.get(1), args.has("--stdin")) {
                (Some(value), false) => value.clone(),
                (None, true) => standard_input()?,
                _ => return Err(Failure::usage("settings set takes a VALUE or --stdin")),
            };
            let changes = vec![(args.words[0].clone(), Some(value))];
            store(changes, args.has("--dry-run"), &SettingsFile::shared(), &UserDefaults::standard())
        },
    },
    Command {
        name: "settings unset",
        help: "NAME [--dry-run]
  Removes a setting; its default holds again, if it has one.
      --dry-run         remove nothing",
        values: &[],
        flags: &["--dry-run"],
        words: 1..=1,
        run: |args| {
            let changes = vec![(args.words[0].clone(), None)];
            store(changes, args.has("--dry-run"), &SettingsFile::shared(), &UserDefaults::standard())
        },
    },
    Command {
        name: "settings apply",
        help: "[--dry-run]
  Stores several settings, read from standard input as one JSON object:
  {\"NAME\": \"value\", \"OTHER\": true, \"THIRD\": null}; null removes a setting.
  Nothing is stored unless every value may be.
      --dry-run         check them, store nothing",
        values: &[],
        flags: &["--dry-run"],
        words: 0..=0,
        run: |args| {
            let changes = changes_in(&standard_input()?)?;
            store(changes, args.has("--dry-run"), &SettingsFile::shared(), &UserDefaults::standard())
        },
    },
    Command {
        name: "settings check",
        help: "
  Which functions have the settings they need, and what the others lack.
  Nothing is sent to a provider: a wrong key is not noticed.",
        values: &[],
        flags: &[],
        words: 0..=0,
        run: |_| check(),
    },
    Command {
        name: "models list",
        help: "
  The models that transcribe on this Mac, and whether they are downloaded.",
        values: &[],
        flags: &[],
        words: 0..=0,
        run: |_| {
            let all = OnDeviceModelKind::ALL.into_iter().map(model).collect::<Result<_, _>>()?;
            Ok(Output::Json(object(vec![("models", JsonAny::Array(all))])))
        },
    },
    Command {
        name: "models download",
        help: "ID
  Downloads a model; an interrupted download goes on where it stopped.",
        values: &[],
        flags: &[],
        words: 1..=1,
        run: |args| {
            let kind = model_kind(&args.words[0])?;
            let of_this_mac = OnDeviceModel::of_this_mac(kind).map_err(Failure::failed)?;
            of_this_mac.download(&CancelFlag::new(), &mut |doing| note(doing)).map_err(Failure::failed)?;
            Ok(Output::Json(model(kind)?))
        },
    },
    Command {
        name: "models remove",
        help: "ID [--dry-run]
  Deletes the files of a model; it can be downloaded again.
      --dry-run         delete nothing",
        values: &[],
        flags: &["--dry-run"],
        words: 1..=1,
        run: |args| {
            let kind = model_kind(&args.words[0])?;
            if !args.has("--dry-run") {
                OnDeviceModel::of_this_mac(kind).and_then(|m| m.remove()).map_err(Failure::failed)?;
            }
            Ok(Output::Json(model(kind)?))
        },
    },
    Command {
        name: "update check",
        help: "
  Asks GitHub for the newest version. It is installed by the studio itself,
  or with: brew upgrade untype-studio",
        values: &[],
        flags: &[],
        words: 0..=0,
        run: |_| {
            let current = StudioVersion::current();
            let mut out = vec![("installed", JsonAny::string(version_text()))];
            let latest = StudioUpdateInstaller::latest_release()?;
            if let Some(release) = &latest {
                out.push(("latest", JsonAny::string(release.version.to_string())));
                out.push(("changes", JsonAny::string(release.changes())));
            }
            let newer = current.is_some() && latest.is_some_and(|r| StudioUpdatePolicy::is_newer(&r, current.as_ref()));
            out.push(("updateAvailable", JsonAny::Bool(newer)));
            Ok(Output::Json(object(out)))
        },
    },
    Command {
        name: "version",
        help: "
  The version and the build of this copy.",
        values: &[],
        flags: &[],
        words: 0..=0,
        run: |_| {
            let mut out = vec![("version", JsonAny::string(version_text()))];
            if let Some(build) = fb::bundle_info("CFBundleVersion") {
                out.push(("build", JsonAny::string(build)));
            }
            Ok(Output::Json(object(out)))
        },
    },
];

fn version_text() -> String {
    StudioVersion::current().map_or_else(|| "development build".to_string(), |v| v.to_string())
}

fn standard_input() -> Result<String, Failure> {
    std::io::read_to_string(std::io::stdin()).map_err(|e| Failure::usage(format!("standard input could not be read: {e}")))
}

// MARK: - The settings

/// Choices the studio keeps in its preferences, not in the settings file.
fn app_settings() -> Vec<SettingInfo> {
    let setting = |name: &str, pane, label: &str, help: &str, kind, default: Option<&str>| SettingInfo {
        name: name.to_string(),
        pane,
        label: label.to_string(),
        help: Some(help.to_string()),
        kind,
        default: default.map(str::to_string),
    };
    let providers = Retranscriber::BATCH_PROVIDER_IDS;
    vec![
        setting(
            StudioAppearance::USER_DEFAULTS_KEY,
            "general",
            "Theme",
            "Dark or light for every studio window. A running studio takes it over when it is started again.",
            SettingKind::Choice(StudioAppearance::ALL_CASES.iter().map(|a| Choice::new(a.raw_value(), a.title())).collect()),
            Some("system"),
        ),
        setting(
            StudioUpdateModel::AUTOMATIC_KEY,
            "general",
            "Look for new versions automatically",
            "A running studio takes it over when it is started again.",
            SettingKind::Bool,
            Some("true"),
        ),
        setting(
            RetranscribePanel::PROVIDER_KEY,
            "retranscribe",
            "Provider of re-transcription",
            "Who transcribes a recording again, unless `retranscribe --provider` says another.",
            SettingKind::Choice(providers.iter().map(|id| Choice::new(*id, RetranscribePanel::provider_name(id))).collect()),
            Some(RetranscribePanel::DEFAULT_PROVIDER),
        ),
        setting(
            RetranscribePanel::LANGUAGES_KEY,
            "retranscribe",
            "Languages of re-transcription",
            "The languages spoken, the main one first, e.g. el,en. Unset: the provider decides.",
            SettingKind::List,
            None,
        ),
        setting(
            MinutesPanel::LANGUAGE_KEY,
            "minutes",
            "Language of the minutes",
            "E.g. Greek. Unset: as spoken.",
            SettingKind::Text,
            None,
        ),
        setting(
            PlayerController::ECHO_FILTER_KEY,
            "player",
            "Remove echo while listening",
            "For recordings with separate microphone and system tracks.",
            SettingKind::Bool,
            Some("false"),
        ),
    ]
}

/// The value the studio's preferences hold for `name`, one of [`app_settings`].
pub(super) fn app_value(name: &str, defaults: &UserDefaults) -> Option<String> {
    let setting = app_settings().into_iter().find(|s| s.name == name)?;
    if !defaults.has(name) {
        return None;
    }
    if setting.kind == SettingKind::Bool {
        return Some(defaults.bool(name).to_string());
    }
    // A choice of an earlier version is no choice any more.
    defaults.string(name).and_then(|value| setting.kind.normalized(&value).ok())
}

fn values_of(file: &SettingsFile) -> Result<HashMap<String, String>, Failure> {
    file.read_all().map_err(|error| unreadable(&error))
}

fn unreadable(error: &NtakkerError) -> Failure {
    Failure::configuration(format!(
        "could not read {}: {}",
        StudioCommandLine::settings_file_path(),
        error.localized_description()
    ))
}

/// Loads the settings file into the process, as the studio does at its start.
pub(super) fn load() -> Result<HashMap<String, String>, Failure> {
    EnvFileStore::load_into_process(SharedSettings::TOOL_NAME).map_err(|error| unreadable(&error))?;
    Ok(nf::process_environment())
}

enum Place {
    File,
    App,
}

fn catalogue_of(file: &SettingsFile) -> Vec<(SettingInfo, Place)> {
    let own = app_settings().into_iter().map(|s| (s, Place::App));
    own.chain(catalogue::settings(file).into_iter().map(|s| (s, Place::File))).collect()
}

fn named(name: &str, file: &SettingsFile) -> Result<(SettingInfo, Place), Failure> {
    catalogue_of(file)
        .into_iter()
        .find(|(s, _)| s.name == name)
        .ok_or_else(|| Failure::usage(format!("{name} is not a setting of untype studio (see: untype-studio settings list)")))
}

/// Whether it is set, and to what unless it is a key.
fn state(setting: &SettingInfo, value: Option<&str>) -> Vec<(&'static str, JsonAny)> {
    let value = value.filter(|v| !v.is_empty());
    let mut out = vec![("name", JsonAny::string(&setting.name)), ("isSet", JsonAny::Bool(value.is_some()))];
    if let Some(value) = value
        && setting.kind != SettingKind::Secret
    {
        out.push(("value", JsonAny::string(value)));
    }
    out
}

fn describe(setting: &SettingInfo, place: &Place, value: Option<&str>) -> JsonAny {
    let mut out = state(setting, value);
    out.push(("pane", JsonAny::string(setting.pane)));
    out.push(("label", JsonAny::string(&setting.label)));
    out.push(("type", JsonAny::string(setting.kind.name())));
    out.push((
        "storedIn",
        JsonAny::string(match place {
            Place::File => "settings file",
            Place::App => "app preferences",
        }),
    ));
    if let Some(help) = &setting.help {
        out.push(("help", JsonAny::string(help)));
    }
    if let Some(default) = &setting.default {
        out.push(("default", JsonAny::string(default)));
    }
    match &setting.kind {
        SettingKind::Choice(choices) => out.push((
            "choices",
            JsonAny::Array(
                choices
                    .iter()
                    .map(|c| object(vec![("value", JsonAny::string(&c.tag)), ("label", JsonAny::string(&c.label))]))
                    .collect(),
            ),
        )),
        SettingKind::Int(range) => {
            out.push(("minimum", JsonAny::Int(*range.start())));
            out.push(("maximum", JsonAny::Int(*range.end())));
        }
        SettingKind::Float(range) => {
            out.push(("minimum", JsonAny::Double(*range.start())));
            out.push(("maximum", JsonAny::Double(*range.end())));
        }
        _ => {}
    }
    object(out)
}

fn list(args: &Args, file: &SettingsFile, defaults: &UserDefaults) -> Outcome {
    let values = values_of(file)?;
    let all = catalogue_of(file);
    if let Some(pane) = args.value("--pane")
        && !all.iter().any(|(s, _)| s.pane == pane)
    {
        let mut panes: Vec<&str> = all.iter().map(|(s, _)| s.pane).collect();
        panes.dedup();
        return Err(Failure::usage(format!("no pane {pane} (there are: {})", panes.join(", "))));
    }
    let rows = all.iter().filter(|(s, _)| args.value("--pane").is_none_or(|pane| s.pane == pane)).map(|(s, place)| {
        let value = match place {
            Place::File => values.get(&s.name).cloned(),
            Place::App => app_value(&s.name, defaults),
        };
        describe(s, place, value.as_deref())
    });
    let mut out = vec![
        ("file", JsonAny::string(nf::path_string(&file.path()))),
        ("settings", JsonAny::Array(rows.collect())),
    ];
    // Names only: what they hold is not known, it may be a key.
    let mut others: Vec<&String> = values.keys().filter(|name| !all.iter().any(|(s, _)| s.name == **name)).collect();
    if !others.is_empty() {
        others.sort();
        out.push(("otherNamesInFile", strings(others)));
    }
    Ok(Output::Json(object(out)))
}

fn get(args: &Args, file: &SettingsFile, defaults: &UserDefaults) -> Outcome {
    let (setting, place) = named(&args.words[0], file)?;
    let value = match place {
        Place::File => values_of(file)?.remove(&setting.name),
        Place::App => app_value(&setting.name, defaults),
    };
    Ok(Output::Json(describe(&setting, &place, value.as_deref())))
}

type Changes = Vec<(String, Option<String>)>;

fn changes_in(json: &str) -> Result<Changes, Failure> {
    let value: serde_json::Value =
        // (The error names a line and a column, never the text.)
        serde_json::from_str(json).map_err(|e| Failure::usage(format!("standard input is not JSON: {e}")))?;
    let serde_json::Value::Object(members) = value else {
        return Err(Failure::usage("standard input is not a JSON object"));
    };
    members
        .into_iter()
        .map(|(name, value)| {
            let value = match value {
                serde_json::Value::Null => None,
                serde_json::Value::String(text) => Some(text),
                serde_json::Value::Bool(on) => Some(on.to_string()),
                serde_json::Value::Number(number) => Some(number.to_string()),
                _ => return Err(Failure::usage(format!("{name}: a text, a number, true, false or null"))),
            };
            Ok((name, value))
        })
        .collect()
}

/// Checks every change, then makes them.
fn store(changes: Changes, dry_run: bool, file: &SettingsFile, defaults: &UserDefaults) -> Outcome {
    // A file that cannot be read is not written over.
    let before = values_of(file)?;
    let mut wrong = Vec::new();
    let mut checked = Vec::new();
    for (name, value) in changes {
        let (setting, place) = match named(&name, file) {
            Ok(found) => found,
            Err(failure) => {
                wrong.push(failure.message);
                continue;
            }
        };
        let value = match value.map(|v| setting.kind.normalized(&v)).transpose() {
            Ok(value) => value,
            Err(expected) => {
                wrong.push(format!("{name} takes {expected}"));
                continue;
            }
        };
        if let (Place::File, Some(value)) = (&place, &value)
            && EnvFileStore::quoted(value).is_err()
        {
            wrong.push(format!("{name}: a value with both kinds of quotation marks cannot be stored"));
            continue;
        }
        checked.push((setting, place, value));
    }
    if !wrong.is_empty() {
        return Err(Failure::usage(wrong.join("\n")));
    }
    let mut rows = Vec::new();
    for (setting, place, value) in checked {
        let old = match place {
            Place::File => before.get(&setting.name).filter(|v| !v.is_empty()).cloned(),
            Place::App => app_value(&setting.name, defaults),
        };
        let changed = old != value;
        if !dry_run {
            match (&place, &value) {
                (Place::File, value) if changed => {
                    file.upsert(&setting.name, value.as_deref().unwrap_or_default()).map_err(|error| {
                        Failure::failed(format!("could not save {}: {}", setting.name, error.localized_description()))
                    })?;
                }
                (Place::File, _) => {}
                (Place::App, None) => defaults.remove(&setting.name),
                (Place::App, Some(value)) if setting.kind == SettingKind::Bool => {
                    defaults.set_bool(&setting.name, value == "true");
                }
                (Place::App, Some(value)) => defaults.set_string(&setting.name, value),
            }
        }
        let mut row = state(&setting, value.as_deref());
        row.push(("changed", JsonAny::Bool(changed)));
        rows.push(object(row));
    }
    Ok(Output::Json(object(vec![("dryRun", JsonAny::Bool(dry_run)), ("settings", JsonAny::Array(rows))])))
}

// MARK: - settings check

fn check() -> Outcome {
    let environment = load()?;
    let function = |name: &str, missing: Option<String>| {
        let mut out = vec![("function", JsonAny::string(name)), ("ready", JsonAny::Bool(missing.is_none()))];
        if let Some(missing) = missing {
            out.push(("missing", JsonAny::string(missing)));
        }
        object(out)
    };
    let library = match environment.get(keys::RECORDINGS_DIR).filter(|v| !v.is_empty()) {
        None => Some(format!("{} is not set", keys::RECORDINGS_DIR)),
        Some(path) => (!StudioCommandLine::folder_url(path).is_dir())
            .then(|| format!("{}: there is no folder {path}", keys::RECORDINGS_DIR)),
    };
    let mut rows = vec![
        function("library", library),
        function("ask and minutes", AskConfigResolver::resolve(&environment).err().map(|e| e.to_string())),
        function("calendar", CalendarCommand::configured(&environment).err().map(|e| e.to_string())),
    ];
    for id in Retranscriber::BATCH_PROVIDER_IDS {
        let made = Retranscriber::make_provider(id, &[], &CancelFlag::new());
        rows.push(function(&format!("retranscribe with {id}"), made.err().map(|e| Failure::from(e).message)));
    }
    Ok(Output::Json(object(vec![("functions", JsonAny::Array(rows))])))
}

// MARK: - models

fn model_kind(id: &str) -> Result<OnDeviceModelKind, Failure> {
    OnDeviceModelKind::from_id(id).ok_or_else(|| {
        Failure::usage(format!("no model {id} (there are: {})", OnDeviceModelKind::ALL.map(OnDeviceModelKind::id).join(", ")))
    })
}

fn model(kind: OnDeviceModelKind) -> Result<JsonAny, Failure> {
    let status = OnDeviceModel::of_this_mac(kind).map_err(Failure::failed)?.status();
    Ok(object(vec![
        ("id", JsonAny::string(kind.id())),
        ("name", JsonAny::string(kind.display_name())),
        ("downloaded", JsonAny::Bool(status.is_installed())),
        ("bytes", JsonAny::Int(status.bytes as i64)),
        ("totalBytes", JsonAny::Int(status.total as i64)),
        ("languages", strings(kind.languages().iter().copied())),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(outcome: Outcome) -> serde_json::Value {
        let Ok(Output::Json(value)) = outcome else { panic!("not JSON") };
        serde_json::from_slice(&value.pretty_sorted_data().unwrap()).unwrap()
    }

    fn set(name: &str, value: Option<&str>) -> Changes {
        vec![(name.to_string(), value.map(str::to_string))]
    }

    fn args(words: &[&str]) -> Args {
        Args { words: words.iter().map(|w| w.to_string()).collect(), ..Args::default() }
    }

    #[test]
    fn a_setting_is_stored_shown_and_removed() {
        let home = tempfile::tempdir().unwrap();
        let (file, defaults) = (SettingsFile::in_home(home.path()), UserDefaults::in_memory());
        file.ensure().unwrap();
        let name = "UNTYPE_STUDIO_ASK_PROVIDER";
        let stored = json(store(set(name, Some("anthropic")), false, &file, &defaults));
        assert_eq!(stored["settings"][0], serde_json::json!({"name": name, "isSet": true, "value": "anthropic", "changed": true}));
        assert_eq!(file.read(name).as_deref(), Some("anthropic"));
        assert_eq!(json(get(&args(&[name]), &file, &defaults))["value"], "anthropic");
        assert_eq!(json(store(set(name, Some("anthropic")), false, &file, &defaults))["settings"][0]["changed"], false);
        json(store(set(name, None), true, &file, &defaults));
        assert!(file.read(name).is_some(), "a dry run removes nothing");
        json(store(set(name, None), false, &file, &defaults));
        assert_eq!(file.read(name), None);
        let shown = json(get(&args(&["UNTYPE_STUDIO_ECHO_SUPPRESSION"]), &file, &defaults));
        assert_eq!((&shown["isSet"], &shown["default"]), (&false.into(), &"high".into()), "a default is not a value");
        assert!(shown.get("value").is_none());
    }

    #[test]
    fn a_key_is_never_shown() {
        let home = tempfile::tempdir().unwrap();
        let (file, defaults) = (SettingsFile::in_home(home.path()), UserDefaults::in_memory());
        file.ensure().unwrap();
        file.upsert("SOME_OTHER_TOKEN", "do-not-show-1").unwrap();
        let shown = [
            json(store(set("OPENAI_API_KEY", Some("do-not-show-2\n")), false, &file, &defaults)),
            json(get(&args(&["OPENAI_API_KEY"]), &file, &defaults)),
            json(list(&args(&[]), &file, &defaults)),
        ];
        assert_eq!(file.read("OPENAI_API_KEY").as_deref(), Some("do-not-show-2"));
        assert_eq!(shown[1]["isSet"], true);
        assert_eq!(shown[2]["otherNamesInFile"], serde_json::json!(["SOME_OTHER_TOKEN"]));
        assert!(!format!("{shown:?}").contains("do-not-show"));
        let Err(refused) = store(set("OPENAI_API_KEY", Some("do-not\nshow-3")), false, &file, &defaults) else { panic!() };
        assert!(!refused.message.contains("show-3"), "{}", refused.message);
    }

    #[test]
    fn several_are_stored_together_or_not_at_all() {
        let home = tempfile::tempdir().unwrap();
        let (file, defaults) = (SettingsFile::in_home(home.path()), UserDefaults::in_memory());
        file.ensure().unwrap();
        let both = r#"{"ELEVENLABS_NUM_SPEAKERS": 3, "studio.updates.automatic": false, "ELEVENLABS_DIARIZE": "maybe", "NOPE": 1}"#;
        let Err(refused) = store(changes_in(both).unwrap(), false, &file, &defaults) else { panic!() };
        assert_eq!(refused.code, 64);
        assert!(refused.message.contains("ELEVENLABS_DIARIZE takes true or false"), "{}", refused.message);
        assert!(refused.message.contains("NOPE is not a setting"), "{}", refused.message);
        assert_eq!(file.read("ELEVENLABS_NUM_SPEAKERS"), None);
        assert!(!defaults.has("studio.updates.automatic"));
        let good = r#"{"ELEVENLABS_NUM_SPEAKERS": 3, "studio.updates.automatic": false, "studio.retranscribeLanguages": "el, en"}"#;
        json(store(changes_in(good).unwrap(), false, &file, &defaults));
        assert_eq!(file.read("ELEVENLABS_NUM_SPEAKERS").as_deref(), Some("3"));
        assert!(defaults.has("studio.updates.automatic") && !defaults.bool("studio.updates.automatic"));
        assert_eq!(defaults.string("studio.retranscribeLanguages").as_deref(), Some("el,en"));
        json(store(set("studio.updates.automatic", None), false, &file, &defaults));
        assert!(!defaults.has("studio.updates.automatic"));
        assert!(changes_in("[1]").is_err() && changes_in("{").is_err() && changes_in(r#"{"A": [1]}"#).is_err());
    }

    #[test]
    fn a_provider_of_an_earlier_version_is_not_set() {
        let defaults = UserDefaults::in_memory();
        defaults.set_string(RetranscribePanel::PROVIDER_KEY, "parakeet");
        assert_eq!(app_value(RetranscribePanel::PROVIDER_KEY, &defaults), None);
    }
}
