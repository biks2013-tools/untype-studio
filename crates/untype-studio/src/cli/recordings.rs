//! Reading recordings and changing what the studio knows about them:
//! `list`, `info`, `transcript`, `search`, `speakers`, `line`, `timing`,
//! `meeting …`, `rename`, `trash`.

use std::path::{Path, PathBuf};

use apple_av::files;
use jiff::Timestamp;
use ntakker_core::config::shared_settings::keys;
use ntakker_core::foundation::{self as nf, Uuid, date as nfdate};
use ntakker_core::{RawRepresentable, SourceTag};
use untype_studio_kit::ask::minutes_scope::MinutesScope;
use untype_studio_kit::ask::studio_ask::StudioAsk;
use untype_studio_kit::calendar::calendar_command::CalendarCommand;
use untype_studio_kit::calendar::meeting_lookup::{MeetingLookup, RecordingMeeting};
use untype_studio_kit::calendar::meeting_matcher::{MeetingMatcher, RecordingTiming};
use untype_studio_kit::foundation_ext::{Calendar, TimeZone};
use untype_studio_kit::joining::recording_joiner::JoinPart;
use untype_studio_kit::library::cloud::Cloud;
use untype_studio_kit::library::recording::{Recording, RecordingKind, TranscriptFile};
use untype_studio_kit::library::recording_file_ops::{RecordingFileOps, RenameTarget};
use untype_studio_kit::library::recording_library_scanner::RecordingLibraryScanner;
use untype_studio_kit::library::recording_naming::RecordingNaming;
use untype_studio_kit::search::transcript_search_index::TranscriptSearchIndex;
use untype_studio_kit::transcript::studio_metadata::{LinkedMeeting, StudioMetadata};
use untype_studio_kit::transcript::transcript_document::{TranscriptDocument, TranscriptEntry};

use super::settings::load;
use super::{Args, Command, Failure, Outcome, Output, note, object, strings};
use crate::foundation_bridge::{self as fb, InternetDateTimeFormatter, JsonAny};
use crate::model::library_store::{LibraryStore, RenameSource};
use crate::studio_command_line::{MatchMeetingsCommand, StudioCommandLine};

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "list",
        help: "[--name TEXT] [--from DAY] [--to DAY] [--kind meeting|video] [--library DIR]
  The recordings of the library, newest first.
      --name TEXT       only those whose name contains TEXT (any case)
      --from DAY        only those that started on or after DAY (YYYY-MM-DD)
      --to DAY          only those that started on or before DAY
      --kind KIND       only meetings, or only videos
      --library DIR     the library folder",
        values: &["--name", "--from", "--to", "--kind", "--library"],
        flags: &[],
        words: 0..=0,
        run: list,
    },
    Command {
        name: "info",
        help: "RECORDING [--library DIR]
  All that is known about a recording: length, tracks, transcripts, speakers,
  meeting, timing, minutes and its files.
      --library DIR     the library folder",
        values: &["--library"],
        flags: &[],
        words: 1..=1,
        run: info,
    },
    Command {
        name: "transcript",
        help: "RECORDING [--transcript LABEL]… [--speaker KEY]… [--text] [--library DIR]
  The lines of its transcripts, in time order.
      --transcript L    only this transcript, by the label `info` prints; may be repeated
      --speaker KEY     only this speaker, by the key `speakers` prints; may be repeated
      --text            plain text, as it is given to Ask, instead of JSON
      --library DIR     the library folder",
        values: &["--transcript", "--speaker", "--library"],
        flags: &["--text"],
        words: 1..=1,
        run: transcript,
    },
    Command {
        name: "search",
        help: "TEXT [--limit N] [--library DIR]
  The lines of all transcripts that hold every word of TEXT.
      --limit N         at most N lines (default 200)
      --library DIR     the library folder",
        values: &["--limit", "--library"],
        flags: &[],
        words: 1..=1,
        run: search,
    },
    Command {
        name: "speakers",
        help: "RECORDING [--rename KEY=NAME]… [--library DIR]
  The speakers of a recording, and their names.
      --rename KEY=NAME gives speaker KEY a name; an empty NAME takes it away
      --library DIR     the library folder",
        values: &["--rename", "--library"],
        flags: &[],
        words: 1..=1,
        run: speakers,
    },
    Command {
        name: "line",
        help: "RECORDING --id LINE --text TEXT [--library DIR]
  Replaces the text of a line. The first change keeps the transcript as it was,
  in a file ending in .orig.
      --id LINE         the id `transcript` prints
      --text TEXT       the new text
      --library DIR     the library folder",
        values: &["--id", "--text", "--library"],
        flags: &[],
        words: 1..=1,
        run: line,
    },
    Command {
        name: "timing",
        help: "RECORDING [--offset SECONDS] [--echo-delay MS|auto] [--library DIR]
  Shows, or sets, how lines and echo are placed in time.
      --offset S        moves the lines written live, from -30 to 30 seconds
      --echo-delay MS   the delay of the echo, 0 to 400 ms; auto measures it
      --library DIR     the library folder",
        values: &["--offset", "--echo-delay", "--library"],
        flags: &[],
        words: 1..=1,
        run: timing,
    },
    Command {
        name: "meeting find",
        help: "RECORDING [--library DIR]
  The calendar meetings a recording may be, the most likely first.
      --library DIR     the library folder",
        values: &["--library"],
        flags: &[],
        words: 1..=1,
        run: |args| {
            let found = Found::of(args)?;
            let matched = lookup(&found.recording)?;
            report(&matched, &found.recording)
        },
    },
    Command {
        name: "meeting link",
        help: "RECORDING (--event ID | --best) [--library DIR]
  Saves a calendar meeting with the recording.
      --event ID        the meeting, by the id `meeting find` prints
      --best            the most likely one
      --library DIR     the library folder",
        values: &["--event", "--library"],
        flags: &["--best"],
        words: 1..=1,
        run: link_meeting,
    },
    Command {
        name: "meeting unlink",
        help: "RECORDING [--library DIR]
  Forgets the meeting saved with the recording.
      --library DIR     the library folder",
        values: &["--library"],
        flags: &[],
        words: 1..=1,
        run: |args| {
            let found = Found::of(args)?;
            change_metadata(&found.recording, |m| m.meeting = None)?;
            Ok(Output::Json(object(vec![("id", JsonAny::string(found.recording.id()))])))
        },
    },
    Command {
        name: "rename",
        help: "RECORDING (--to NAME | --after minutes|meeting) [--dry-run] [--library DIR]
  Renames a recording: its folder, or its files when it shares the folder.
      --to NAME         the new name
      --after SOURCE    the title of its minutes, or of its saved meeting,
                        before the recording's date and time
      --dry-run         print the names, rename nothing
      --library DIR     the library folder",
        values: &["--to", "--after", "--library"],
        flags: &["--dry-run"],
        words: 1..=1,
        run: rename,
    },
    Command {
        name: "trash",
        help: "RECORDING [--dry-run] [--library DIR]
  Moves a recording to the Trash (Put Back in Finder restores it).
      --dry-run         print what would be moved, move nothing
      --library DIR     the library folder",
        values: &["--library"],
        flags: &["--dry-run"],
        words: 1..=1,
        run: trash,
    },
];

// MARK: - Finding recordings

/// `--library`, else the folder of the settings.
fn library(args: &Args) -> Result<PathBuf, Failure> {
    let environment = load()?;
    let root = match args.value("--library") {
        Some(folder) => StudioCommandLine::folder_url(folder),
        None => environment.get(keys::RECORDINGS_DIR).filter(|v| !v.is_empty()).map(|v| StudioCommandLine::folder_url(v)).ok_or_else(
            || {
                Failure::configuration(format!(
                    "no library folder: set {} (untype-studio settings set) or pass --library",
                    keys::RECORDINGS_DIR
                ))
            },
        )?,
    };
    if root.is_dir() { Ok(root) } else { Err(Failure::configuration(format!("there is no folder {}", nf::path_string(&root)))) }
}

/// The recording a command is about, and its library.
pub(super) struct Found {
    pub recording: Recording,
    pub root: PathBuf,
}

impl Found {
    pub fn of(args: &Args) -> Result<Found, Failure> {
        let root = library(args)?;
        let recording = Self::recording(&args.words[0], &root)?;
        Ok(Found { recording, root })
    }

    /// One recording for each of `args`' words.
    pub fn each(args: &Args) -> Result<Vec<Found>, Failure> {
        let root = library(args)?;
        args.words.iter().map(|w| Ok(Found { recording: Self::recording(w, &root)?, root: root.clone() })).collect()
    }

    fn recording(text: &str, root: &Path) -> Result<Recording, Failure> {
        let several = |of: Vec<Recording>, what: String| {
            let ids: Vec<String> = of.iter().map(|r| format!("  {}", r.id())).collect();
            Failure::usage(format!("{what}; give one of:\n{}", ids.join("\n")))
        };
        if text.contains('/') || text.starts_with(['~', '.']) {
            // As it is written, so that the id is the one `list` prints:
            // Foundation's standard form turns /private/var into /var.
            let path = StudioCommandLine::folder_url(text);
            let has_dots = path.components().any(|c| c == std::path::Component::ParentDir);
            let path = if has_dots { files::standardized_file_url(path) } else { path.components().collect() };
            if let (Some(folder), Some(stem)) = (path.parent(), path.file_name()) {
                let stem = stem.to_string_lossy();
                let here = RecordingLibraryScanner::recordings_in_folder(folder);
                if let Some(found) = here.into_iter().find(|r| nf::string_equal(&r.stem, &stem)) {
                    return Ok(found);
                }
            }
            let mut inside = RecordingLibraryScanner::recordings_in_folder(&path);
            return match inside.len() {
                0 => Err(Failure::failed(format!("no recording found at {text}"))),
                1 => Ok(inside.remove(0)),
                n => Err(several(inside, format!("{text} holds {n} recordings"))),
            };
        }
        let mut named: Vec<Recording> = RecordingLibraryScanner::scan(root)
            .into_iter()
            .filter(|r| nf::string_equal(&r.display_name(), text) || nf::string_equal(&r.stem, text))
            .collect();
        match named.len() {
            0 => Err(Failure::failed(format!(
                "no recording is named {text} (untype-studio list --name TEXT finds names that contain TEXT)"
            ))),
            1 => Ok(named.remove(0)),
            n => Err(several(named, format!("{n} recordings are named {text}"))),
        }
    }

    /// The recording read from disk: length, lines, and the rest.
    pub fn load(&self) -> Result<JoinPart, Failure> {
        let cloud = Cloud::system();
        if self.recording.tracks.iter().any(|t| cloud.is_missing(&t.url)) {
            note(&format!("{} is in iCloud only: downloading it", self.recording.display_name()));
        }
        Ok(JoinPart::load(&self.recording)?)
    }
}

/// "main" for the transcript without a label.
fn label(file: &TranscriptFile) -> &str {
    if file.label.is_empty() { "main" } else { &file.label }
}

/// The transcripts `--transcript` names; all of them without it, as the
/// window shows a recording that was just opened.
pub(super) fn chosen_transcripts(args: &Args, recording: &Recording) -> Result<Vec<TranscriptFile>, Failure> {
    let wanted = args.all("--transcript");
    for want in &wanted {
        if !recording.transcripts.iter().any(|t| label(t) == *want) {
            let there: Vec<&str> = recording.transcripts.iter().map(label).collect();
            return Err(Failure::usage(format!("no transcript {want} (there are: {})", there.join(", "))));
        }
    }
    Ok(recording.transcripts.iter().filter(|t| wanted.is_empty() || wanted.contains(&label(t))).cloned().collect())
}

pub(super) fn labels(transcripts: &[TranscriptFile]) -> JsonAny {
    strings(transcripts.iter().map(label))
}

pub(super) fn entries(part: &JoinPart, transcripts: &[TranscriptFile]) -> Vec<TranscriptEntry> {
    let mut all: Vec<TranscriptEntry> =
        transcripts.iter().filter_map(|t| part.entries_by_transcript.get(t)).flatten().cloned().collect();
    all.sort_by(|a, b| a.start.total_cmp(&b.start));
    all
}

fn speaker_key(entry: &TranscriptEntry) -> String {
    match entry.segment.speaker.as_deref() {
        Some(speaker) if !speaker.is_empty() => speaker.to_string(),
        _ => format!("source:{}", entry.segment.source.raw_value()),
    }
}

pub(super) fn seconds(x: f64) -> JsonAny {
    JsonAny::Double((x * 100.0).round() / 100.0)
}

fn date(t: Timestamp) -> JsonAny {
    JsonAny::String(InternetDateTimeFormatter::new().string(t))
}

/// Seconds, or a timecode.
pub(super) fn time(text: &str) -> Result<f64, Failure> {
    let wrong = || Failure::usage(format!("not a time: {text} (seconds, or 1:30, or 1:02:03)"));
    let parts: Vec<&str> = text.split(':').collect();
    let plain = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    if parts.len() > 3 || !parts.iter().all(|p| plain(p)) {
        return Err(wrong());
    }
    let mut total = 0.0;
    for (i, part) in parts.iter().enumerate() {
        let x: f64 = part.parse().map_err(|_| wrong())?;
        if i > 0 && x >= 60.0 {
            return Err(wrong());
        }
        total = total * 60.0 + x;
    }
    Ok(total)
}

/// Changes `studio.json`. One that cannot be read is left as it is.
pub(super) fn change_metadata(recording: &Recording, change: impl FnOnce(&mut StudioMetadata)) -> Result<StudioMetadata, Failure> {
    let url = recording.metadata_url();
    let failed = |what: &str, error: String| Failure::failed(format!("could not {what} {}: {error}", nf::path_string(&url)));
    let mut metadata = StudioMetadata::load(&url).map_err(|e| failed("read", e.to_string()))?;
    change(&mut metadata);
    metadata.save(&url).map_err(|e| failed("save", e.to_string()))?;
    Ok(metadata)
}

fn minutes_written(recording: &Recording) -> JsonAny {
    strings(MinutesScope::ALL_CASES.iter().filter(|s| nf::file_exists(&s.url(recording))).map(|s| s.raw_value()))
}

// MARK: - Reading

fn list(args: &Args) -> Outcome {
    let day = |option: &str| match args.value(option) {
        None => Ok(None),
        Some(text) => fb::day_from_string(text)
            .map(Some)
            .ok_or_else(|| Failure::usage(format!("not a day (YYYY-MM-DD): {text}"))),
    };
    let (from, to) = (day("--from")?, day("--to")?);
    let kind = match args.value("--kind") {
        None => None,
        Some(raw) => Some(
            RecordingKind::ALL_CASES
                .into_iter()
                .find(|k| k.raw_value() == raw)
                .ok_or_else(|| Failure::usage(format!("--kind is meeting or video, not {raw}")))?,
        ),
    };
    let root = library(args)?;
    let (calendar, cloud) = (Calendar::current(), Cloud::system());
    let rows = RecordingLibraryScanner::scan(&root).into_iter().filter_map(|r| {
        let named = args.value("--name").is_none_or(|name| {
            fb::localized_case_insensitive_contains(&r.display_name(), name)
                || fb::localized_case_insensitive_contains(&r.stem, name)
        });
        if !named || kind.is_some_and(|k| k != r.kind) {
            return None;
        }
        // Nothing is downloaded for a list.
        let start = if cloud.is_missing(&r.metadata_url()) { r.created_at } else { RecordingTiming::start(&r) };
        let day = calendar.start_of_day(start);
        if from.is_some_and(|from| day < from) || to.is_some_and(|to| day > to) {
            return None;
        }
        Some(object(vec![
            ("id", JsonAny::string(r.id())),
            ("name", JsonAny::string(r.display_name())),
            ("kind", JsonAny::string(r.kind.raw_value())),
            ("start", date(start)),
            ("bytes", JsonAny::Int(r.byte_size)),
            ("tracks", strings(r.tracks.iter().map(|t| t.role.raw_value()))),
            ("transcripts", labels(&r.transcripts)),
            ("minutes", minutes_written(&r)),
            ("inCloudOnly", JsonAny::Bool(r.tracks.iter().any(|t| cloud.is_missing(&t.url)))),
        ]))
    });
    let rows: Vec<JsonAny> = rows.collect();
    Ok(Output::Json(object(vec![
        ("library", JsonAny::string(nf::path_string(&root))),
        ("recordings", JsonAny::Array(rows)),
    ])))
}

fn info(args: &Args) -> Outcome {
    let found = Found::of(args)?;
    let part = found.load()?;
    let r = &found.recording;
    let transcripts = r.transcripts.iter().map(|t| {
        object(vec![
            ("label", JsonAny::string(label(t))),
            ("name", JsonAny::string(t.display_name())),
            ("file", JsonAny::string(nf::path_string(&t.url))),
            ("lines", JsonAny::Int(part.entries_by_transcript.get(t).map_or(0, |e| e.len() as i64))),
        ])
    });
    let mut out = vec![
        ("id", JsonAny::string(r.id())),
        ("name", JsonAny::string(r.display_name())),
        ("folder", JsonAny::string(nf::path_string(&r.folder))),
        ("stem", JsonAny::string(&r.stem)),
        ("kind", JsonAny::string(r.kind.raw_value())),
        ("start", date(part.audio_start)),
        ("durationSeconds", seconds(part.duration)),
        ("bytes", JsonAny::Int(r.byte_size)),
        (
            "tracks",
            JsonAny::Array(
                r.tracks
                    .iter()
                    .map(|t| {
                        object(vec![
                            ("role", JsonAny::string(t.role.raw_value())),
                            ("file", JsonAny::string(nf::path_string(&t.url))),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("transcripts", JsonAny::Array(transcripts.collect())),
        ("speakers", speaker_rows(&part)),
        ("minutes", minutes_written(r)),
        ("files", strings(RecordingFileOps::files(r).iter().map(|f| nf::path_string(f)))),
        ("timing", timing_of(&part.metadata)),
    ];
    if let Some(meeting) = &part.metadata.meeting {
        out.push(("meeting", linked(meeting)));
    }
    Ok(Output::Json(object(out)))
}

fn transcript(args: &Args) -> Outcome {
    let found = Found::of(args)?;
    let transcripts = chosen_transcripts(args, &found.recording)?;
    let part = found.load()?;
    let mut lines = entries(&part, &transcripts);
    let wanted = args.all("--speaker");
    if let Some(unknown) = wanted.iter().find(|w| !lines.iter().any(|e| speaker_key(e) == **w)) {
        return Err(Failure::usage(format!("no speaker {unknown} (untype-studio speakers prints their keys)")));
    }
    lines.retain(|e| wanted.is_empty() || wanted.contains(&speaker_key(e).as_str()));
    if args.has("--text") {
        return Ok(Output::Text(StudioAsk::transcript_text(&lines, &part.metadata, part.duration)));
    }
    let rows = lines.iter().map(|e| {
        let file = transcripts.iter().find(|t| t.url == e.transcript_url);
        object(vec![
            ("id", JsonAny::string(e.id().uuid_string())),
            ("transcript", JsonAny::string(file.map_or("", label))),
            ("start", seconds(e.start)),
            ("end", seconds(e.end)),
            ("speaker", JsonAny::string(speaker_key(e))),
            ("speakerName", JsonAny::string(StudioAsk::speaker_label(&e.segment, &part.metadata))),
            ("text", JsonAny::string(&e.segment.text)),
        ])
    });
    Ok(Output::Json(object(vec![
        ("id", JsonAny::string(found.recording.id())),
        ("transcripts", labels(&transcripts)),
        ("lines", JsonAny::Array(rows.collect())),
    ])))
}

fn search(args: &Args) -> Outcome {
    let limit = match args.value("--limit") {
        None => 200,
        Some(text) => text
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| Failure::usage(format!("--limit is a number above 0, not {text}")))?,
    };
    let root = library(args)?;
    let index = TranscriptSearchIndex::new();
    // As in the window, files that are in iCloud only are not waited for.
    let missing = index.update_local(&RecordingLibraryScanner::scan(&root), &Cloud::system());
    let hits = index.search(&args.words[0], limit).into_iter().map(|h| {
        object(vec![
            ("recording", JsonAny::string(h.recording_id)),
            ("name", JsonAny::string(h.recording_name)),
            ("recordedAt", date(h.recorded_at)),
            ("line", JsonAny::string(h.segment_id.uuid_string())),
            ("start", seconds(h.start)),
            ("speakerName", JsonAny::string(h.speaker)),
            ("text", JsonAny::string(h.text)),
        ])
    });
    Ok(Output::Json(object(vec![
        ("hits", JsonAny::Array(hits.collect())),
        ("transcriptsInCloudOnlyNotSearched", JsonAny::Int(missing.len() as i64)),
    ])))
}

// MARK: - Speakers, lines, timing

fn speaker_rows(part: &JoinPart) -> JsonAny {
    let mut seen: Vec<(String, String, i64, f64)> = Vec::new();
    for e in entries(part, &part.recording.transcripts) {
        let key = speaker_key(&e);
        match seen.iter_mut().find(|s| s.0 == key) {
            Some(s) => s.2 += 1,
            None => seen.push((key, StudioAsk::speaker_label(&e.segment, &part.metadata), 1, e.start)),
        }
    }
    let rows = seen.into_iter().map(|(key, name, lines, first)| {
        object(vec![
            ("canBeRenamed", JsonAny::Bool(!key.starts_with("source:"))),
            ("key", JsonAny::string(key)),
            ("name", JsonAny::string(name)),
            ("lines", JsonAny::Int(lines)),
            ("firstLineAt", seconds(first)),
        ])
    });
    JsonAny::Array(rows.collect())
}

fn speakers(args: &Args) -> Outcome {
    let found = Found::of(args)?;
    let mut part = found.load()?;
    let there: Vec<String> = part.entries_by_transcript.values().flatten().filter_map(|e| e.segment.speaker.clone()).collect();
    let mut names = Vec::new();
    for rename in args.all("--rename") {
        let (key, name) = rename.split_once('=').ok_or_else(|| Failure::usage("--rename takes KEY=NAME"))?;
        if key.is_empty() || !there.iter().any(|s| s == key) {
            return Err(Failure::usage(format!("no speaker {key} that can be renamed (untype-studio speakers prints their keys)")));
        }
        names.push((key.to_string(), nf::trimming_whitespaces_and_newlines(name).to_string()));
    }
    if !names.is_empty() {
        part.metadata = change_metadata(&found.recording, |m| {
            for (key, name) in names {
                if name.is_empty() {
                    m.speaker_names.remove(&key);
                } else {
                    m.speaker_names.insert(key, name);
                }
            }
        })?;
    }
    Ok(Output::Json(object(vec![("id", JsonAny::string(found.recording.id())), ("speakers", speaker_rows(&part))])))
}

fn line(args: &Args) -> Outcome {
    let (Some(id), Some(text)) = (args.value("--id"), args.value("--text")) else {
        return Err(Failure::usage("line needs --id and --text"));
    };
    let uuid = Uuid::from_uuid_string(id).ok_or_else(|| Failure::usage(format!("not the id of a line: {id}")))?;
    let text = nf::trimming_whitespaces_and_newlines(text);
    if text.is_empty() {
        return Err(Failure::usage("a line cannot be made empty"));
    }
    let found = Found::of(args)?;
    for file in &found.recording.transcripts {
        let mut document = TranscriptDocument::load(file.clone());
        let Some(before) = document.segments().iter().find(|s| s.id == uuid).map(|s| s.text.clone()) else { continue };
        document.update_text(uuid, text);
        if document.is_dirty() {
            document.save()?;
        }
        return Ok(Output::Json(object(vec![
            ("transcript", JsonAny::string(label(file))),
            ("line", JsonAny::string(id)),
            ("before", JsonAny::string(before)),
            ("text", JsonAny::string(text)),
        ])));
    }
    Err(Failure::failed(format!("no line {id} in the transcripts of {}", found.recording.display_name())))
}

fn timing_of(metadata: &StudioMetadata) -> JsonAny {
    object(vec![
        ("offsetSeconds", JsonAny::Double(metadata.sync_offset_sec)),
        ("echoDelay", metadata.echo_delay_ms.map_or_else(|| JsonAny::string("auto"), JsonAny::Double)),
    ])
}

fn timing(args: &Args) -> Outcome {
    let number = |text: &str, from: f64, to: f64| {
        text.parse::<f64>()
            .ok()
            .filter(|x| (from..=to).contains(x))
            .ok_or_else(|| Failure::usage(format!("{text} is not a number from {from} to {to}")))
    };
    let offset = args.value("--offset").map(|text| number(text, -30.0, 30.0)).transpose()?;
    let delay = match args.value("--echo-delay") {
        None => None,
        Some("auto") => Some(None),
        Some(text) => Some(Some(number(text, 0.0, 400.0)?)),
    };
    let found = Found::of(args)?;
    let metadata = if offset.is_some() || delay.is_some() {
        change_metadata(&found.recording, |m| {
            // Rounded as the window rounds them.
            if let Some(offset) = offset {
                m.sync_offset_sec = (offset * 100.0).round() / 100.0;
            }
            if let Some(delay) = delay {
                m.echo_delay_ms = delay.map(|ms| (ms / 5.0).round() * 5.0);
            }
        })?
    } else {
        found.load()?.metadata
    };
    Ok(Output::Json(object(vec![("id", JsonAny::string(found.recording.id())), ("timing", timing_of(&metadata))])))
}

// MARK: - Meetings

fn lookup(recording: &Recording) -> Result<RecordingMeeting, Failure> {
    let environment = load()?;
    let command = CalendarCommand::configured(&environment).map_err(|e| Failure::configuration(e.to_string()))?;
    let ignoring = MeetingMatcher::ignored_words(environment.get(keys::CALENDAR_IGNORED_WORDS).map(String::as_str));
    let mut matched = MeetingLookup::r#match(std::slice::from_ref(recording), &command, &ignoring, &Calendar::current())?;
    Ok(matched.remove(0))
}

fn report(matched: &RecordingMeeting, recording: &Recording) -> Outcome {
    let confidence = matched.result.confidence.map_or("none", |c| c.raw_value());
    let meetings = matched.result.matches.iter().map(|m| MatchMeetingsCommand::meeting(m, true)).collect();
    Ok(Output::Json(object(vec![
        ("id", JsonAny::string(recording.id())),
        ("confidence", JsonAny::string(confidence)),
        ("spansSeveralMeetings", JsonAny::Bool(matched.result.spans_several_meetings())),
        ("meetings", JsonAny::Array(meetings)),
    ])))
}

fn linked(meeting: &LinkedMeeting) -> JsonAny {
    let mut out = vec![
        ("id", JsonAny::string(&meeting.id)),
        ("subject", JsonAny::string(&meeting.subject)),
        ("start", date(meeting.start)),
        ("end", date(meeting.end)),
        ("attendees", strings(&meeting.attendees)),
    ];
    for (key, value) in
        [("organizer", &meeting.organizer), ("location", &meeting.location), ("webLink", &meeting.web_link)]
    {
        if let Some(value) = value {
            out.push((key, JsonAny::string(value)));
        }
    }
    object(out)
}

fn link_meeting(args: &Args) -> Outcome {
    let wanted = args.value("--event");
    if wanted.is_some() == args.has("--best") {
        return Err(Failure::usage("meeting link takes --event or --best"));
    }
    let found = Found::of(args)?;
    let matched = lookup(&found.recording)?;
    let event = match wanted {
        Some(id) => matched.result.matches.iter().find(|m| m.event.id == id).map(|m| &m.event).ok_or_else(|| {
            Failure::failed(format!("no meeting {id} at the time of the recording (untype-studio meeting find lists them)"))
        })?,
        None => &matched
            .result
            .best()
            .ok_or_else(|| Failure::failed("the calendar has no meeting at the time of the recording"))?
            .event,
    };
    let meeting = LinkedMeeting::from_event(event);
    let shown = linked(&meeting);
    change_metadata(&found.recording, |m| m.meeting = Some(meeting))?;
    Ok(Output::Json(object(vec![("id", JsonAny::string(found.recording.id())), ("meeting", shown)])))
}

// MARK: - Rename and Trash

fn rename(args: &Args) -> Outcome {
    let source = match (args.value("--to"), args.value("--after")) {
        (Some(_), None) => None,
        (None, Some(raw)) => Some(
            RenameSource::ALL_CASES
                .into_iter()
                .find(|s| s.raw_value() == raw)
                .ok_or_else(|| Failure::usage(format!("--after is minutes or meeting, not {raw}")))?,
        ),
        _ => return Err(Failure::usage("rename takes --to or --after")),
    };
    let found = Found::of(args)?;
    let r = &found.recording;
    let before = RecordingFileOps::current_name(r, &found.root);
    let name = match source {
        None => args.value("--to").unwrap_or_default().to_string(),
        Some(source) => {
            // Its files are waited for, wherever they are.
            for file in MinutesScope::ALL_CASES.iter().map(|s| s.url(r)).chain([r.metadata_url()]) {
                let _ = Cloud::system().bring(&file);
            }
            let title = LibraryStore::title_from(r, source, &Cloud::system())
                .ok_or_else(|| Failure::failed(format!("{} has no {} to be named after", r.display_name(), source.raw_value())))?;
            RecordingNaming::name(&title, &before, RecordingTiming::start(r), &TimeZone::current())
                .ok_or_else(|| Failure::failed(format!("“{title}” leaves nothing to name the recording with")))?
        }
    };
    let moves_folder = matches!(RecordingFileOps::rename_target(r, &found.root), RenameTarget::Folder(_));
    let parts = RecordingLibraryScanner::recordings_in_folder(&r.folder).len();
    let mut out = vec![
        ("before", JsonAny::string(&before)),
        ("name", JsonAny::string(nf::trimming_whitespaces_and_newlines(&name))),
        ("renamesWholeSession", JsonAny::Bool(moves_folder && parts > 1)),
        ("dryRun", JsonAny::Bool(args.has("--dry-run"))),
    ];
    if !args.has("--dry-run") {
        let (folder, stem) = RecordingFileOps::rename(r, &name, &found.root, nfdate::now())?;
        out.push(("id", JsonAny::string(nf::path_string(&folder.join(stem)))));
    }
    Ok(Output::Json(object(out)))
}

fn trash(args: &Args) -> Outcome {
    let found = Found::of(args)?;
    let items = RecordingFileOps::trash_items(&found.recording, &found.root);
    let mut out = vec![
        ("id", JsonAny::string(found.recording.id())),
        ("items", strings(items.iter().map(|f| nf::path_string(f)))),
        ("dryRun", JsonAny::Bool(args.has("--dry-run"))),
    ];
    if !args.has("--dry-run") {
        let trashed = RecordingFileOps::move_to_trash(&found.recording, &found.root, nfdate::now())?;
        out.push(("inTrash", strings(trashed.iter().map(|f| nf::path_string(f)))));
    }
    Ok(Output::Json(object(out)))
}

/// The sides of the conversation that have lines.
pub(super) fn has_both_sides(lines: &[TranscriptEntry]) -> bool {
    let has = |source| lines.iter().any(|e| e.segment.source == source);
    has(SourceTag::Microphone) && has(SourceTag::System)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(time("90.5"), Ok(90.5));
        assert_eq!(time("1:30"), Ok(90.0));
        assert_eq!(time("1:02:03.5"), Ok(3723.5));
        for wrong in ["", "x", "1:60", "-1", "1:2:3:4", "1::2", "inf", "1e3", "1.2.3"] {
            assert!(time(wrong).is_err(), "{wrong}");
        }
    }
}
