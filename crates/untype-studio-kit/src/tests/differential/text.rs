//! `swiftref kit-text`: the string rules of the kit.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use ntakker_core::RawRepresentable;
use ntakker_core::foundation::{self as nf, Url};
use serde_json::{Value, json};

use super::{Diff, Work, arr, bits, from_bits, opt_bits, opt_str, reference, s, strings};
use crate::ask::minutes_scope::MinutesScope;
use crate::ask::timecode_links::TimecodeLinks;
use crate::audio::echo_processor::{Adaptation, EchoFilterSettings, Suppression};
use crate::calendar::calendar_command::{CalendarCommand, CalendarCommandError};
use crate::calendar::calendar_event::CalendarDocumentError;
use crate::calendar::meeting_lookup::MeetingLookup;
use crate::calendar::meeting_matcher::MeetingMatcher;
use crate::cutting::channel_silence::SilenceGain;
use crate::cutting::cut_plan::TranscriptRetimer;
use crate::foundation_ext as fx;
use crate::library::recording::{AudioTrackRole, TranscriptFile};
use crate::library::recording_file_ops::{RecordingFileOps, RecordingFileOpsError};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::library::recording_naming::RecordingNaming;
use crate::search::transcript_search_index::TranscriptSearchIndex;
use crate::transcript::studio_metadata::StudioMetadata;
use crate::transcript::transcript_document::SegmentTiming;
use crate::update::studio_updater::{StudioRelease, StudioUpdateError, StudioUpdateInstaller, StudioUpdatePolicy, StudioVersion};

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort_by(|a, b| fx::string_compare(a, b));
    v
}

fn string_map(v: &Value) -> HashMap<String, String> {
    v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), s(v).to_string())).collect()
}

fn file_values(settings: &EchoFilterSettings) -> Value {
    json!(settings.file_values().into_iter().collect::<BTreeMap<_, _>>())
}

#[test]
fn text() {
    let swift = reference("kit-text", "text", "text", Work::None, &[]);
    let mut d = Diff::default();

    for c in arr(&swift["fold"]) {
        let input = s(&c["in"]);
        d.eq(|| format!("fold {input:?}"), TranscriptSearchIndex::fold(input).as_str(), s(&c["out"]));
    }
    for c in arr(&swift["query_words"]) {
        let input = s(&c["in"]);
        let folded = TranscriptSearchIndex::fold(input);
        let words: Vec<String> =
            fx::split_where(&folded, fx::character_is_whitespace).into_iter().map(str::to_string).collect();
        d.eq(|| format!("query words {input:?}"), words, strings(&c["out"]));
    }
    for c in arr(&swift["contains"]) {
        let (hay, needle) = (s(&c["hay"]), s(&c["needle"]));
        d.eq(|| format!("contains {hay:?} {needle:?}"), fx::contains(hay, needle), c["out"].as_bool().unwrap());
    }
    for c in arr(&swift["compare"]) {
        let (a, b) = (s(&c["a"]), s(&c["b"]));
        d.eq(|| format!("hasPrefix {a:?} {b:?}"), fx::has_prefix(a, b), c["has_prefix"].as_bool().unwrap());
        d.eq(|| format!("hasSuffix {a:?} {b:?}"), fx::has_suffix(a, b), c["has_suffix"].as_bool().unwrap());
        d.eq(|| format!("== {a:?} {b:?}"), nf::string_equal(a, b), c["equal"].as_bool().unwrap());
        d.eq(|| format!("< {a:?} {b:?}"), fx::string_less(a, b), c["less"].as_bool().unwrap());
    }
    for c in arr(&swift["sort"]) {
        let list = strings(&c["in"]);
        d.eq(|| format!("sorted {list:?}"), sorted(list.clone()), strings(&c["out"]));
        // The sort the kit uses where Swift's comparison is not a strict order.
        d.eq(
            || format!("swift_sorted_by {list:?}"),
            fx::swift_sorted_by(list.clone(), |a, b| fx::string_less(a, b)),
            strings(&c["out"]),
        );
    }
    for c in arr(&swift["paths"]) {
        let name = s(&c["in"]);
        let url = fx::appending_path_component(Path::new("/d"), name);
        d.eq(|| format!("pathExtension {name:?}"), fx::path_extension(&url).as_str(), s(&c["ext"]));
        d.eq(
            || format!("deletingPathExtension().lastPathComponent {name:?}"),
            fx::last_path_component_deleting_extension(&url).as_str(),
            s(&c["base"]),
        );
        d.eq(|| format!("lastPathComponent {name:?}"), fx::last_path_component(&url).as_str(), s(&c["last"]));
    }
    for c in arr(&swift["lower"]) {
        let input = s(&c["in"]);
        d.eq(|| format!("lowercased {input:?}"), fx::lowercased(input).as_str(), s(&c["out"]));
        d.eq(|| format!("count {input:?}"), nf::character_count(input) as u64, c["count"].as_u64().unwrap());
    }
    for c in arr(&swift["sanitized"]) {
        let input = s(&c["in"]);
        d.eq(|| format!("sanitized {input:?}"), RecordingNaming::sanitized(input).as_str(), s(&c["out"]));
    }
    for c in arr(&swift["minutes_title"]) {
        let input = s(&c["in"]);
        d.eq(|| format!("minutesTitle {input:?}"), opt_str(RecordingNaming::minutes_title(input)), c["out"].clone());
    }
    for c in arr(&swift["tail_of"]) {
        let input = s(&c["in"]);
        d.eq(|| format!("timestampTail(of:) {input:?}"), opt_str(RecordingNaming::timestamp_tail_of(input)), c["out"].clone());
    }
    for c in arr(&swift["ignored_words"]) {
        let input = s(&c["in"]);
        d.eq(
            || format!("ignoredWords {input:?}"),
            sorted(MeetingMatcher::ignored_words(Some(input)).into_iter().collect()),
            strings(&c["out"]),
        );
    }
    for c in arr(&swift["linkify"]) {
        let input = s(&c["in"]);
        d.eq(|| format!("linkify {input:?}"), TimecodeLinks::linkify(input).as_str(), s(&c["out"]));
    }
    for c in arr(&swift["timecode_seconds"]) {
        let input = s(&c["in"]);
        d.eq(|| format!("seconds(from: code) {input:?}"), opt_bits(TimecodeLinks::seconds_from_code(input)), c["out"].clone());
    }
    for c in arr(&swift["seek_urls"]) {
        let input = s(&c["in"]);
        let url = Url::from_string(input);
        d.eq(|| format!("URL(string:) {input:?}"), opt_str(url.as_ref().map(|u| u.absolute_string())), c["url"].clone());
        d.eq(
            || format!("seconds(from: url) {input:?}"),
            opt_bits(url.as_ref().and_then(TimecodeLinks::seconds_from_url)),
            c["out"].clone(),
        );
    }
    for c in arr(&swift["url_for_seconds"]) {
        let seconds = from_bits(&c["in"]);
        d.eq(|| format!("url(seconds: {seconds})"), TimecodeLinks::url(seconds).absolute_string(), s(&c["out"]));
    }

    for c in arr(&swift["versions_bridged"]) {
        let input = s(&c["in"]);
        let v = StudioVersion::from_bridged(input);
        d.eq(|| format!("bridged StudioVersion({input:?}).parts"), json!(v.as_ref().map(|v| v.parts.clone())), c["parts"].clone());
        d.eq(|| format!("bridged StudioVersion({input:?}).description"), opt_str(v.as_ref().map(|v| v.to_string())), c["description"].clone());
    }
    let mut parsed = Vec::new();
    for c in arr(&swift["versions"]) {
        let input = s(&c["in"]);
        let v = StudioVersion::new(input);
        d.eq(|| format!("StudioVersion({input:?}).parts"), json!(v.as_ref().map(|v| v.parts.clone())), c["parts"].clone());
        d.eq(|| format!("StudioVersion({input:?}).description"), opt_str(v.as_ref().map(|v| v.to_string())), c["description"].clone());
        parsed.extend(v);
    }
    let order: Vec<String> = parsed
        .iter()
        .map(|a| parsed.iter().map(|b| if a < b { '<' } else if a == b { '=' } else { '>' }).collect())
        .collect();
    d.eq(|| "version order".to_string(), order, strings(&swift["version_order"]));

    for c in arr(&swift["checksums"]) {
        let (name, sums) = (s(&c["name"]), s(&c["sums"]));
        d.eq(|| format!("checksum {name:?} in {sums:?}"), opt_str(StudioRelease::checksum(name, sums)), c["out"].clone());
    }

    for c in arr(&swift["echo_from"]) {
        let values = string_map(&c["in"]);
        let e = EchoFilterSettings::from(&values);
        d.eq(|| format!("echo from {values:?} strength"), bits(e.strength).as_str(), s(&c["strength"]));
        d.eq(|| format!("echo from {values:?} suppression"), e.suppression.raw_value(), s(&c["suppression"]));
        d.eq(|| format!("echo from {values:?} adaptation"), e.adaptation.raw_value(), s(&c["adaptation"]));
        d.eq(|| format!("echo from {values:?} fileValues"), file_values(&e), c["file_values"].clone());
    }
    for c in arr(&swift["echo_init"]) {
        let strength = from_bits(&c["in"]);
        let e = EchoFilterSettings::new(strength, Suppression::Low, Adaptation::Stable);
        d.eq(|| format!("echo init {strength} strength"), bits(e.strength).as_str(), s(&c["strength"]));
        d.eq(|| format!("echo init {strength} fileValues"), file_values(&e), c["file_values"].clone());
    }
    let std = EchoFilterSettings::STANDARD;
    d.eq(
        || "echo standard".to_string(),
        json!({"strength": bits(std.strength), "suppression": std.suppression.raw_value(), "adaptation": std.adaptation.raw_value()}),
        swift["echo_standard"].clone(),
    );

    for c in arr(&swift["speaker_names"]) {
        let names: BTreeMap<String, String> = string_map(&c["names"]).into_iter().collect();
        let meta = StudioMetadata { speaker_names: names, ..StudioMetadata::default() };
        let out: Vec<Value> = arr(&c["raw"]).iter().map(|raw| opt_str(meta.speaker_name(raw.as_str()))).collect();
        d.eq(|| format!("speakerName {}", c["raw"]), json!(out), c["out"].clone());
    }

    // Texts the user sees.
    let n = || "NAME".to_string();
    let mut errors: Vec<(String, String)> = Vec::new();
    for (k, e) in [
        ("emptyName", RecordingFileOpsError::EmptyName),
        ("invalidName", RecordingFileOpsError::InvalidName(n())),
        ("alreadyExists", RecordingFileOpsError::AlreadyExists(n())),
        ("stillRecording", RecordingFileOpsError::StillRecording(n())),
        ("outsideLibrary", RecordingFileOpsError::OutsideLibrary(n())),
        ("noTrack", RecordingFileOpsError::NoTrack(n())),
        ("onlyTrack", RecordingFileOpsError::OnlyTrack(n())),
        ("nothingSilenced", RecordingFileOpsError::NothingSilenced),
    ] {
        errors.push((format!("RecordingFileOpsError.{k}"), e.to_string()));
    }
    for (k, e) in [
        ("notConfigured", CalendarCommandError::NotConfigured),
        ("missingPlaceholders", CalendarCommandError::MissingPlaceholders),
        ("failed-empty", CalendarCommandError::Failed { status: 3, stderr: " \n".into() }),
        ("failed", CalendarCommandError::Failed { status: 3, stderr: "Not signed in\n".into() }),
        ("failed-long", CalendarCommandError::Failed { status: -1, stderr: "αβγδε ".repeat(100) }),
        ("timedOut", CalendarCommandError::TimedOut { seconds: 120 }),
        ("launch", CalendarCommandError::Launch(n())),
    ] {
        errors.push((format!("CalendarCommandError.{k}"), e.to_string()));
    }
    for (k, e) in [
        ("notJSON", CalendarDocumentError::NotJSON(n())),
        ("noEventList", CalendarDocumentError::NoEventList),
        ("badEvent", CalendarDocumentError::BadEvent { index: 4, reason: n() }),
    ] {
        errors.push((format!("CalendarDocumentError.{k}"), e.to_string()));
    }
    for (k, e) in [
        ("notAnApp", StudioUpdateError::NotAnApp),
        ("notWritable", StudioUpdateError::NotWritable(n())),
        ("network", StudioUpdateError::Network(n())),
        ("checksum", StudioUpdateError::Checksum),
        ("unpack", StudioUpdateError::Unpack(n())),
        ("signature", StudioUpdateError::Signature(n())),
        ("notNewer", StudioUpdateError::NotNewer),
        ("busy", StudioUpdateError::Busy(n())),
    ] {
        errors.push((format!("StudioUpdateError.{k}"), e.to_string()));
    }
    let swift_errors = swift["errors"].as_object().unwrap();
    d.eq(|| "number of error texts".to_string(), errors.len(), swift_errors.len());
    for (key, text) in errors {
        d.eq(|| format!("{key} errorDescription"), json!(text), swift_errors[&key]["description"].clone());
        d.eq(|| format!("{key} localizedDescription"), json!(text), swift_errors[&key]["localized"].clone());
    }

    let scopes: Vec<Value> = MinutesScope::ALL_CASES
        .iter()
        .map(|scope| {
            json!({
                "raw": scope.raw_value(), "id": scope.id(), "label": scope.label(),
                "source": scope.source().map(|t| t.raw_value()),
                "file_suffix": scope.file_suffix(), "job_id": scope.job_id("/lib/rec"),
                "prompt_note": scope.prompt_note(),
            })
        })
        .collect();
    d.eq(|| "MinutesScope".to_string(), json!(scopes), swift["minutes_scope"].clone());
    let roles: Vec<Value> = AudioTrackRole::ALL_CASES
        .iter()
        .map(|r| json!({"raw": r.raw_value(), "file_token": r.file_token(), "source_tag": r.source_tag().raw_value()}))
        .collect();
    d.eq(|| "AudioTrackRole".to_string(), json!(roles), swift["roles"].clone());
    let display: Vec<Value> = ["", "microphone", "system", "parakeet-1"]
        .iter()
        .map(|label| json!({"label": label, "out": TranscriptFile::new("/x", *label).display_name()}))
        .collect();
    d.eq(|| "TranscriptFile.displayName".to_string(), json!(display), swift["transcript_display_names"].clone());

    let constants = json!({
        "audio_extensions": sorted(RecordingLibraryScanner::AUDIO_EXTENSIONS.iter().map(|s| s.to_string()).collect()),
        "max_depth": RecordingLibraryScanner::MAX_DEPTH,
        "max_title_length": RecordingNaming::MAX_TITLE_LENGTH,
        "active_write_window": bits(RecordingFileOps::ACTIVE_WRITE_WINDOW),
        "streaming_provider_ids": sorted(SegmentTiming::STREAMING_PROVIDER_IDS.iter().map(|s| s.to_string()).collect()),
        "minimum_kept_fraction": bits(TranscriptRetimer::MINIMUM_KEPT_FRACTION),
        "fade_seconds": bits(SilenceGain::FADE_SECONDS),
        "calendar_timeout": CalendarCommand::TIMEOUT_SECONDS,
        "max_range_days": MeetingLookup::MAX_RANGE_DAYS,
        "built_in_ignored_words": sorted(MeetingMatcher::BUILT_IN_IGNORED_WORDS.iter().map(|s| s.to_string()).collect()),
        "timecode_scheme": TimecodeLinks::SCHEME,
        "latest_release_url": StudioUpdateInstaller::LATEST_RELEASE_URL,
        "check_interval": bits(StudioUpdatePolicy::CHECK_INTERVAL),
        "metadata_version": StudioMetadata::CURRENT_VERSION,
    });
    d.eq(|| "constants".to_string(), constants, swift["constants"].clone());

    d.finish(400);
}
