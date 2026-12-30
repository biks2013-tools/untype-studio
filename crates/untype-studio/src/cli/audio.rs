//! Changing the sound of a recording, or making another one from it:
//! `cut`, `join-recordings`, `extract`, `split-channels`, `remove-track`. (`join` and
//! `clean-echo` are the Swift app's commands.)

use ntakker_core::CancelFlag;
use ntakker_core::foundation::{self as nf, date as nfdate};
use untype_studio_kit::audio::echo_processor::EchoFilterSettings;
use untype_studio_kit::cutting::channel_silence::ChannelSilence;
use untype_studio_kit::cutting::cut_plan::{CutPlan, CutRange};
use untype_studio_kit::cutting::recording_cut_exporter::{CutExportOptions, CutExportResult, RecordingCutExporter};
use untype_studio_kit::joining::recording_joiner::{JoinPart, RecordingJoiner};
use untype_studio_kit::library::recording::{AudioTrackRole, Recording};
use untype_studio_kit::library::recording_file_ops::RecordingFileOps;

use super::recordings::{Found, change_metadata, seconds, time};
use super::{Args, Command, Failure, Outcome, Output, object, progress, strings};
use crate::foundation_bridge::JsonAny;
use crate::join_command::JoinCommand;

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "cut",
        help: "RECORDING [--remove TIME-TIME]… [--silence TRACK:TIME-TIME]… [--remove-echo]
      [--in-place] [--dry-run] [--library DIR]
  Writes a copy without the ranges removed, its lines placed anew.
      --remove RANGE    takes a range out, e.g. 1:30-2:15; may be repeated
      --silence T:RANGE silences a range of the mic or system track, e.g.
                        mic:0:10-0:20, or mic:all; may be repeated
      --remove-echo     removes the echo of the system track from the microphone's
      --in-place        changes the recording itself instead of a copy; its files as
                        they were go to the Trash (not with --remove-echo)
      --dry-run         print what would be done, write nothing
      --library DIR     the library folder",
        values: &["--remove", "--silence", "--library"],
        flags: &["--remove-echo", "--in-place", "--dry-run"],
        words: 1..=1,
        run: cut,
    },
    Command {
        name: "join-recordings",
        help: "RECORDING RECORDING… [--dry-run] [--library DIR]
  Joins the recordings named into a new one, in the order they were recorded.
  (`join` joins all whose name contains a text.)
      --dry-run         print the plan, write nothing
      --library DIR     the library folder",
        values: &["--library"],
        flags: &["--dry-run"],
        words: 2..=usize::MAX,
        run: join,
    },
    Command {
        name: "extract",
        help: "RECORDING [--range TIME-TIME] [--track mic|system] [--silence TRACK:TIME-TIME]…
      [--dry-run] [--library DIR]
  Writes a new recording from a range of this one, from one of its tracks, or both.
      --range RANGE     the range, e.g. 10:00-25:30 (default: all of it)
      --track TRACK     only the mic or the system track, with its lines
      --silence T:RANGE silences a range of a track, as in cut
      --dry-run         print what would be done, write nothing
      --library DIR     the library folder",
        values: &["--range", "--track", "--silence", "--library"],
        flags: &["--dry-run"],
        words: 1..=1,
        run: extract,
    },
    Command {
        name: "split-channels",
        help: "RECORDING [--silence TRACK:TIME-TIME]… [--dry-run] [--library DIR]
  Writes two new recordings, one of each track with its lines.
      --silence T:RANGE silences a range of a track, as in cut
      --dry-run         print what would be done, write nothing
      --library DIR     the library folder",
        values: &["--silence", "--library"],
        flags: &["--dry-run"],
        words: 1..=1,
        run: split_channels,
    },
    Command {
        name: "remove-track",
        help: "RECORDING --track mic|system [--dry-run] [--library DIR]
  Moves a track and its transcript to the Trash; the other track stays.
      --track TRACK     the mic or the system track
      --dry-run         print what would be moved, move nothing
      --library DIR     the library folder",
        values: &["--track", "--library"],
        flags: &["--dry-run"],
        words: 1..=1,
        run: remove_track,
    },
];

fn track(text: &str) -> Result<AudioTrackRole, Failure> {
    match text {
        "mic" | "microphone" => Ok(AudioTrackRole::Microphone),
        "system" => Ok(AudioTrackRole::System),
        _ => Err(Failure::usage(format!("a track is mic or system, not {text}"))),
    }
}

/// `1:30-2:15` of a recording of `duration` seconds.
fn range(text: &str, duration: f64) -> Result<CutRange, Failure> {
    let (start, end) = text.split_once('-').ok_or_else(|| Failure::usage(format!("not a range: {text} (e.g. 1:30-2:15)")))?;
    let (start, end) = (time(start)?, time(end)?);
    if start >= duration {
        return Err(Failure::usage(format!("{text} begins after the end of the recording ({duration:.1} s)")));
    }
    let end = end.min(duration);
    if end - start <= 0.05 {
        return Err(Failure::usage(format!("{text} is too short")));
    }
    Ok(CutRange::new(start, end))
}

fn silence(args: &Args, recording: &Recording, duration: f64) -> Result<ChannelSilence, Failure> {
    let mut out = ChannelSilence::new();
    for text in args.all("--silence") {
        let (role, times) = text.split_once(':').ok_or_else(|| Failure::usage(format!("not a track and a range: {text}")))?;
        let role = track(role)?;
        needs_two_tracks(recording)?;
        let range = if times == "all" { CutRange::new(0.0, duration) } else { range(times, duration)? };
        out.add(range, role, duration);
    }
    Ok(out)
}

fn needs_two_tracks(recording: &Recording) -> Result<(), Failure> {
    if recording.has_echo_reference() {
        return Ok(());
    }
    Err(Failure::failed(format!("{} has no separate microphone and system tracks", recording.display_name())))
}

fn ranges(ranges: &[CutRange]) -> JsonAny {
    JsonAny::Array(ranges.iter().map(|r| object(vec![("start", seconds(r.start)), ("end", seconds(r.end))])).collect())
}

fn plan_of(plan: &CutPlan, silence: &ChannelSilence, args: &Args) -> Vec<(&'static str, JsonAny)> {
    vec![
        ("dryRun", JsonAny::Bool(args.has("--dry-run"))),
        ("removed", ranges(plan.ranges())),
        ("durationSeconds", seconds(plan.duration())),
        ("resultSeconds", seconds(plan.result_duration())),
        ("silenced", silenced(silence)),
    ]
}

fn silenced(silence: &ChannelSilence) -> JsonAny {
    let sides = [AudioTrackRole::Microphone, AudioTrackRole::System];
    let with_ranges = sides.into_iter().filter(|role| !silence.ranges(*role).is_empty());
    object(with_ranges.map(|role| (role.raw_value(), ranges(silence.ranges(role)))).collect())
}

fn copy(result: &CutExportResult) -> JsonAny {
    let mut out = vec![
        ("id", JsonAny::string(nf::path_string(&result.folder.join(&result.recording_stem)))),
        ("removedSeconds", seconds(result.removed_seconds)),
        ("droppedLines", JsonAny::Int(result.dropped_lines)),
    ];
    if let Some(delay) = result.echo_delay {
        out.push(("echoDelayMs", JsonAny::Int((delay * 1000.0).round() as i64)));
    }
    object(out)
}

/// The recording keeps its start time when a track file is replaced or
/// removed: it may be known from the files' dates only.
fn pin_audio_start(part: &JoinPart) -> Result<(), Failure> {
    if part.metadata.audio_start.is_none() {
        change_metadata(&part.recording, |m| m.audio_start = Some(part.audio_start))?;
    }
    Ok(())
}

fn cut(args: &Args) -> Outcome {
    let (in_place, remove_echo) = (args.has("--in-place"), args.has("--remove-echo"));
    if in_place && remove_echo {
        return Err(Failure::usage("--remove-echo works on a copy, not with --in-place"));
    }
    if args.all("--remove").is_empty() && args.all("--silence").is_empty() && !remove_echo {
        return Err(Failure::usage("cut needs --remove, --silence or --remove-echo"));
    }
    let found = Found::of(args)?;
    let part = found.load()?;
    let cuts = args.all("--remove").into_iter().map(|t| range(t, part.duration)).collect::<Result<Vec<_>, _>>()?;
    let plan = CutPlan::new(&cuts, part.duration);
    let silence = silence(args, &found.recording, part.duration)?;
    if remove_echo {
        needs_two_tracks(&found.recording)?;
    }
    let mut out = plan_of(&plan, &silence, args);
    out.push(("inPlace", JsonAny::Bool(in_place)));
    out.push(("removesEcho", JsonAny::Bool(remove_echo)));
    if args.has("--dry-run") {
        return Ok(Output::Json(object(out)));
    }
    let (r, now) = (&found.recording, nfdate::now());
    if !in_place {
        let options = CutExportOptions {
            remove_echo,
            echo_settings: EchoFilterSettings::load(),
            silence,
            ..CutExportOptions::default()
        };
        let result = RecordingCutExporter::export(
            r,
            &plan,
            &part.entries_by_transcript,
            part.audio_start,
            &part.metadata,
            &options,
            now,
            &CancelFlag::new(),
            &mut progress("writing the copy"),
        )?;
        out.push(("copy", copy(&result)));
    } else {
        // Refused before anything is changed.
        RecordingFileOps::ensure_not_recording(r, now).map_err(|e| Failure::failed(e.to_string()))?;
        let trashed = if plan.ranges().is_empty() {
            pin_audio_start(&part)?;
            RecordingFileOps::write_silence(&silence, r, &found.root, now, &mut progress("writing the silence"))?
        } else {
            let result = RecordingCutExporter::apply_in_place(
                r,
                &plan,
                &part.entries_by_transcript,
                part.audio_start,
                &part.metadata,
                &silence,
                &found.root,
                now,
                &mut progress("cutting"),
            )?;
            out.push(("droppedLines", JsonAny::Int(result.dropped_lines)));
            result.trashed
        };
        out.push(("id", JsonAny::string(r.id())));
        out.push(("inTrash", strings(trashed.iter().map(|f| nf::path_string(f)))));
    }
    Ok(Output::Json(object(out)))
}

fn join(args: &Args) -> Outcome {
    let found = Found::each(args)?;
    let mut ids: Vec<String> = found.iter().map(|f| f.recording.id()).collect();
    ids.sort();
    ids.dedup();
    if ids.len() < found.len() {
        return Err(Failure::usage("a recording is named twice"));
    }
    let parts = found.iter().map(Found::load).collect::<Result<Vec<_>, _>>()?;
    let plan = RecordingJoiner::plan(&parts).map_err(|e| Failure::failed(e.to_string()))?;
    let mut out = vec![("dryRun", JsonAny::Bool(args.has("--dry-run"))), ("plan", JoinCommand::describe(&plan))];
    if !args.has("--dry-run") {
        let joined = RecordingJoiner::join(&plan, nfdate::now(), &mut progress("joining"))?;
        out.push((
            "joined",
            object(vec![
                ("id", JsonAny::string(nf::path_string(&joined.folder.join(&joined.stem)))),
                ("durationSeconds", seconds(joined.duration)),
                ("lines", JsonAny::Int(joined.lines)),
            ]),
        ));
    }
    Ok(Output::Json(object(out)))
}

fn extract(args: &Args) -> Outcome {
    if args.value("--range").is_none() && args.value("--track").is_none() {
        return Err(Failure::usage("extract needs --range or --track"));
    }
    let role = args.value("--track").map(track).transpose()?;
    let found = Found::of(args)?;
    if role.is_some() {
        needs_two_tracks(&found.recording)?;
    }
    let part = found.load()?;
    let chosen = args.value("--range").map(|t| range(t, part.duration)).transpose()?;
    let silence = silence(args, &found.recording, part.duration)?;
    let whole = chosen.unwrap_or_else(|| CutRange::new(0.0, part.duration));
    let mut out = vec![
        ("dryRun", JsonAny::Bool(args.has("--dry-run"))),
        ("start", seconds(whole.start)),
        ("end", seconds(whole.end)),
        ("tracks", match role {
            Some(role) => strings([role.raw_value()]),
            None => strings(found.recording.tracks.iter().map(|t| t.role.raw_value())),
        }),
        ("silenced", silenced(&silence)),
    ];
    if !args.has("--dry-run") {
        let result = RecordingCutExporter::extract(
            &found.recording,
            chosen,
            role,
            part.duration,
            &part.entries_by_transcript,
            part.audio_start,
            &part.metadata,
            &silence,
            nfdate::now(),
            &mut progress("writing the new recording"),
        )?;
        out.push(("copy", copy(&result)));
    }
    Ok(Output::Json(object(out)))
}

fn split_channels(args: &Args) -> Outcome {
    let found = Found::of(args)?;
    needs_two_tracks(&found.recording)?;
    let part = found.load()?;
    let silence = silence(args, &found.recording, part.duration)?;
    let mut out = vec![("dryRun", JsonAny::Bool(args.has("--dry-run"))), ("silenced", silenced(&silence))];
    if !args.has("--dry-run") {
        let results = RecordingCutExporter::split_channels(
            &found.recording,
            part.duration,
            &part.entries_by_transcript,
            part.audio_start,
            &part.metadata,
            &silence,
            nfdate::now(),
            &mut progress("writing the two recordings"),
        )?;
        for (key, result) in ["microphone", "system"].into_iter().zip(&results) {
            out.push((key, copy(result)));
        }
    }
    Ok(Output::Json(object(out)))
}

fn remove_track(args: &Args) -> Outcome {
    let role = track(args.value("--track").ok_or_else(|| Failure::usage("remove-track needs --track"))?)?;
    let found = Found::of(args)?;
    needs_two_tracks(&found.recording)?;
    let items = RecordingFileOps::track_items(role, &found.recording);
    let mut out = vec![
        ("id", JsonAny::string(found.recording.id())),
        ("items", strings(items.iter().map(|f| nf::path_string(f)))),
        ("dryRun", JsonAny::Bool(args.has("--dry-run"))),
    ];
    if !args.has("--dry-run") {
        let now = nfdate::now();
        RecordingFileOps::ensure_not_recording(&found.recording, now).map_err(|e| Failure::failed(e.to_string()))?;
        pin_audio_start(&found.load()?)?;
        let trashed = RecordingFileOps::remove_track(role, &found.recording, &found.root, now)?;
        out.push(("inTrash", strings(trashed.iter().map(|f| nf::path_string(f)))));
    }
    Ok(Output::Json(object(out)))
}
