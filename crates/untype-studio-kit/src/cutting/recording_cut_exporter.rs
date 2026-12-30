//! Port of `Sources/UntypeStudioKit/Cutting/RecordingCutExporter.swift` — plan-024 T4.
//!
//! Writes a cut copy of a recording. The original files are never
//! touched (decided with the user, 2026-10-17): every audio track is
//! re-written without the removed ranges, every transcript is re-timed,
//! and the copy gets its own studio metadata with exact timing.
//!
//! Where the copy goes:
//!   * a recording alone in its session folder `X/` → a sibling folder
//!     `X-cut-<yyyy-MM-dd-HH-mm-ss>/`;
//!   * a recording that shares its folder with others → a subfolder
//!     `<stem>-cut-<yyyy-MM-dd-HH-mm-ss>/` of that folder.
//! File names inside the copy keep the original stem, so ntakker's
//! naming rules still hold.
//!
//! 2026-11-22: a copy can hold one channel only (`onlyRole`: its track,
//! and the transcript lines of its source), and `extract` writes a new
//! recording from one range of the original (`…-part-…`), whose audio
//! start is moved to where the range begins.
//!
//! Differences in form from Swift:
//!   * `now` is always given (Swift's default is `Date()`); the
//!     `fileManager:` parameter is not ported (always the default one).
//!   * The defaulted parameters of `export` are the fields of
//!     [`CutExportOptions`], whose `Default` holds Swift's defaults.
//!   * Cancellation: Swift's `EchoCleaner` reads `Task.isCancelled` of the
//!     task the export runs in; here `export` and `clean_copy` take the
//!     `CancelFlag` the cleaner reads.
//!   * Errors are boxed (`AnyError`); the concrete error (`AudioCutError`,
//!     `EchoCleanerError`, `RecordingFileOpsError`, `CancellationError`, an
//!     `apple_av::Error`, …) is found with `downcast_ref`.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use apple_av::files::{self, FileDate};
use apple_av::{AudioFile, PcmBuffer};
use jiff::Timestamp;
use ntakker_core::CancelFlag;
use ntakker_core::foundation::{self as nf, AnyError, date as nfdate};

use crate::ask::minutes_scope::MinutesScope;
use crate::audio::echo_cleaner::{EchoCleaner, EchoCleanerError};
use crate::audio::echo_processor::EchoFilterSettings;
use crate::cutting::channel_silence::{ChannelSilence, SilenceGain};
use crate::cutting::cut_plan::{CutPlan, CutRange, TranscriptRetimer, swift_max};
use crate::foundation_ext as fx;
use crate::joining::recording_joiner::JoinPart;
use crate::library::recording::{AudioTrackRole, Recording, TranscriptFile};
use crate::library::recording_file_ops::{RecordingFileOps, RecordingFileOpsError};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::library::trash::Trash;
use crate::transcript::studio_metadata::StudioMetadata;
use crate::transcript::transcript_document::{TranscriptDocument, TranscriptEntry};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioCutError {
    Unreadable(PathBuf, String),
    NothingLeft,
    NothingToDo,
    NoTrack(String),
}

impl fmt::Display for AudioCutError {
    /// `errorDescription`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable(url, why) => write!(f, "Could not read {}: {why}", fx::last_path_component(url)),
            Self::NothingLeft => write!(f, "The cut removes the whole recording."),
            Self::NothingToDo => write!(f, "Add a cut or a silence, or choose to remove the echo."),
            Self::NoTrack(what) => write!(f, "This recording has no separate {what} track."),
        }
    }
}

impl std::error::Error for AudioCutError {}

/// A `Date` as the file system takes it.
pub(crate) fn file_date(date: Timestamp) -> FileDate {
    FileDate::from_reference_date(nfdate::time_interval_since_reference_date(date))
}

pub struct AudioCutter;

impl AudioCutter {
    pub(crate) const CHUNK_FRAMES: u32 = 65_536;

    /// Duration of an audio file, in seconds.
    pub fn duration(url: &Path) -> Result<f64, AnyError> {
        let file = AudioFile::for_reading(url)?;
        Ok(file.length() as f64 / file.file_format().sample_rate())
    }

    /// Copy `source` to `destination` keeping only `plan.keptRanges`, in
    /// the source's own format, with `silence` (ranges on the original
    /// timeline) replaced by silence. `progress` gets 0…1.
    pub fn cut(
        source: &Path,
        destination: &Path,
        plan: &CutPlan,
        silence: &[CutRange],
        progress: &mut dyn FnMut(f64),
    ) -> Result<(), AnyError> {
        let mut input = match AudioFile::for_reading(source) {
            Ok(input) => input,
            Err(error) => {
                return Err(
                    AudioCutError::Unreadable(source.to_path_buf(), error.localized_description().to_string()).into()
                );
            }
        };
        let rate = input.file_format().sample_rate();
        let processing = input.processing_format();
        let mut output = AudioFile::for_writing(
            destination,
            &input.file_format().settings(),
            processing.common_format(),
            processing.is_interleaved(),
        )?;
        let Some(mut buffer) = PcmBuffer::new(&processing, Self::CHUNK_FRAMES) else {
            return Err(
                AudioCutError::Unreadable(source.to_path_buf(), "could not allocate a buffer".to_string()).into()
            );
        };
        let length = input.length();
        // Swift traps where a product does not fit an Int64; here it saturates.
        let kept: Vec<(i64, i64)> = plan
            .kept_ranges()
            .iter()
            .map(|r| ((r.start * rate).round() as i64, length.min((r.end * rate).round() as i64)))
            .collect();
        let total = 1.max(kept.iter().fold(0i64, |acc, k| acc + (k.1 - k.0)));
        let mut done: i64 = 0;
        for &(from, to) in kept.iter().filter(|k| k.1 > k.0) {
            input.set_frame_position(from);
            let mut remaining = to - from;
            while remaining > 0 {
                let want = i64::from(Self::CHUNK_FRAMES).min(remaining) as u32;
                let at = input.frame_position();
                input.read_frames(&mut buffer, want)?;
                if buffer.frame_length() == 0 {
                    break;
                }
                if !silence.is_empty() && buffer.float_channel(0).is_some() {
                    for c in 0..processing.channel_count() as usize {
                        let data = buffer.float_channel_mut(c).expect("a channel of a Float32 buffer");
                        SilenceGain::apply(silence, data, at, rate);
                    }
                }
                output.write(&buffer)?;
                remaining -= i64::from(buffer.frame_length());
                done += i64::from(buffer.frame_length());
                progress(done as f64 / total as f64);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CutExportResult {
    pub folder: PathBuf,
    pub recording_stem: String,
    pub removed_seconds: f64,
    pub dropped_lines: i64,
    /// The echo delay used, when the echo was removed from the mic.
    pub echo_delay: Option<f64>,
    /// Seconds replaced with silence, per channel.
    pub silenced_seconds: HashMap<AudioTrackRole, f64>,
    /// The one channel the copy holds (`None`: every track).
    pub only_role: Option<AudioTrackRole>,
    /// Whether the copy is one range of the original (`extract`).
    pub is_extract: bool,
}

/// What `RecordingCutExporter.applyInPlace` did.
#[derive(Debug, Clone, PartialEq)]
pub struct InPlaceCutResult {
    pub removed_seconds: f64,
    pub dropped_lines: i64,
    /// Where the files as they were went (the Trash).
    pub trashed: Vec<PathBuf>,
}

/// The parameters of `RecordingCutExporter.export` that have a default in
/// Swift; `CutExportOptions::default()` holds those defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct CutExportOptions {
    /// Also clean the microphone track of the system track's echo
    /// (`EchoCleaner`) — split recordings only. The cleaning runs on the
    /// original timeline, before the cut.
    pub remove_echo: bool,
    pub echo_settings: EchoFilterSettings,
    /// Ranges of the mic / system track (original timeline) to replace
    /// with silence in the copy (2026-10-21).
    pub silence: ChannelSilence,
    /// Write this channel only — its track, and of every transcript the
    /// lines of its source; a transcript left with no lines is not
    /// written (2026-11-22).
    pub only_role: Option<AudioTrackRole>,
    /// The plan keeps one range (see `extract`): the folder is named
    /// `…-part-…` instead of `…-cut-…`.
    pub is_extract: bool,
    /// The copy's audio start, when it is not the original's (an extract
    /// starts where its range begins).
    pub copy_audio_start: Option<Timestamp>,
    pub destination: Option<PathBuf>,
}

impl Default for CutExportOptions {
    fn default() -> Self {
        CutExportOptions {
            remove_echo: false,
            echo_settings: EchoFilterSettings::STANDARD,
            silence: ChannelSilence::new(),
            only_role: None,
            is_extract: false,
            copy_audio_start: None,
            destination: None,
        }
    }
}

pub struct RecordingCutExporter;

impl RecordingCutExporter {
    /// Remove the cuts from the recording itself, without a copy
    /// (user request, 2026-11-26): every track is rewritten without the
    /// removed ranges (and with `silence` written silent), every
    /// transcript is re-timed, and `studio.json` keeps the speaker names,
    /// the linked meeting and the echo delay, with exact timing.
    ///
    /// Everything is first written to a temporary folder, so a failure
    /// while cutting leaves the recording as it was. That folder is the
    /// system's item-replacement folder for the recording's volume, not
    /// one inside the recording's folder: in a library kept in iCloud
    /// Drive, iCloud saw a hidden folder there, and when the folder was
    /// removed it also deleted files that had already been moved out of
    /// it into the recording (2026-12-15). Only then do the files as they were go to
    /// the Trash (Finder's Put Back restores them, once the new files
    /// are moved away) and the new ones take their names. Other files of
    /// the recording (minutes, Q&A, text exports) are left alone: the
    /// timecodes in them still refer to the recording before the cut.
    ///
    /// Swift's default for `silence` is `ChannelSilence()`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_in_place(
        recording: &Recording,
        plan: &CutPlan,
        entries_by_transcript: &HashMap<TranscriptFile, Vec<TranscriptEntry>>,
        audio_start: Timestamp,
        metadata: &StudioMetadata,
        silence: &ChannelSilence,
        library_root: &Path,
        now: Timestamp,
        progress: &mut dyn FnMut(f64),
    ) -> Result<InPlaceCutResult, AnyError> {
        if plan.ranges().is_empty() {
            return Err(AudioCutError::NothingToDo.into());
        }
        if !RecordingFileOps::is_inside(&recording.folder, library_root) {
            return Err(RecordingFileOpsError::OutsideLibrary(recording.display_name()).into());
        }
        RecordingFileOps::ensure_not_recording(recording, now)?;
        // A transcript whose lines were not handed over would be
        // replaced by an empty one.
        if let Some(missing) = recording.transcripts.iter().find(|t| !entries_by_transcript.contains_key(*t)) {
            return Err(AudioCutError::Unreadable(missing.url.clone(), "its lines are not loaded".to_string()).into());
        }

        // Outside the recording's folder (see above), on the same volume,
        // so the new files move into place without being copied.
        let work_area = files::item_replacement_directory(&recording.folder, true)?;
        let result = Self::apply_in_place_staged(
            recording,
            plan,
            entries_by_transcript,
            audio_start,
            metadata,
            silence,
            now,
            &work_area,
            progress,
        );
        // `defer { try? fm.removeItem(at: workArea) }`.
        let _ = files::remove_item(&work_area);
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_in_place_staged(
        recording: &Recording,
        plan: &CutPlan,
        entries_by_transcript: &HashMap<TranscriptFile, Vec<TranscriptEntry>>,
        audio_start: Timestamp,
        metadata: &StudioMetadata,
        silence: &ChannelSilence,
        now: Timestamp,
        work_area: &Path,
        progress: &mut dyn FnMut(f64),
    ) -> Result<InPlaceCutResult, AnyError> {
        let staging = fx::appending_path_component(work_area, &format!("cutting-{}", recording.stem));
        let options = CutExportOptions {
            silence: silence.clone(),
            destination: Some(staging.clone()),
            ..CutExportOptions::default()
        };
        let result = Self::export(
            recording,
            plan,
            entries_by_transcript,
            audio_start,
            metadata,
            &options,
            now,
            // Nothing in this export reads it: the echo is not removed.
            &CancelFlag::new(),
            &mut |p| progress(p * 0.95),
        )?;

        // The copy's metadata knows the exact-timing transcripts; the
        // rest is the recording's own.
        let meta_name = format!("{}.studio.json", recording.stem);
        let staged = StudioMetadata::load(&fx::appending_path_component(&staging, &meta_name))?;
        let mut meta = metadata.clone();
        meta.audio_start = Some(audio_start);
        meta.sync_offset_sec = 0.0;
        meta.exact_timing_transcripts = staged.exact_timing_transcripts;
        meta.save(&fx::appending_path_component(&staging, &meta_name))?;

        let mut names: Vec<String> = files::contents_of_directory_names(&staging)?
            .into_iter()
            .filter(|n| !fx::has_prefix(n, "."))
            .collect();
        names.sort_by(|a, b| fx::string_compare(a, b));
        let mut trashed: Vec<PathBuf> = Vec::new();
        let mut swapped: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
        let swap = (|| -> Result<(), AnyError> {
            for name in &names {
                let original = fx::appending_path_component(&recording.folder, name);
                let mut in_trash: Option<PathBuf> = None;
                if files::file_exists(&original) {
                    let moved = Trash::move_(&original)?;
                    in_trash = Some(moved.clone());
                    trashed.push(moved);
                }
                swapped.push((original.clone(), in_trash));
                files::move_item(fx::appending_path_component(&staging, name), &original)?;
            }
            Ok(())
        })();
        if let Err(error) = swap {
            // Put back what was replaced so far: the recording must not
            // be left half cut. A new file with no original (a first
            // studio.json) goes too: it would mark the restored
            // transcripts as exactly timed.
            for (original, trash) in swapped.iter().rev() {
                let _ = files::remove_item(original);
                if let Some(trash) = trash {
                    let _ = files::move_item(trash, original);
                }
            }
            return Err(error);
        }
        // The backup a text edit kept of a transcript (`<file>.orig`) has
        // the times before the cut; it goes with the transcript, so the
        // next edit keeps a backup of the re-timed one.
        for transcript in &recording.transcripts {
            let backup = fx::appending_path_component(
                &recording.folder,
                &format!("{}.orig", fx::last_path_component(&transcript.url)),
            );
            if !files::file_exists(&backup) {
                continue;
            }
            if let Ok(url) = Trash::move_(&backup) {
                trashed.push(url);
            }
        }
        progress(1.0);
        Ok(InPlaceCutResult { removed_seconds: result.removed_seconds, dropped_lines: result.dropped_lines, trashed })
    }

    /// Export a cut copy.
    ///
    /// - `entries_by_transcript`: the placed lines of each transcript, as
    ///   the user sees them (current sync nudge applied).
    /// - `audio_start`: the recording's audio start.
    /// - `metadata`: the recording's studio metadata (speaker names are
    ///   carried over).
    /// - `options`: see [`CutExportOptions`].
    /// - `cancel`: read by the echo cleaning (see the module's notes).
    #[allow(clippy::too_many_arguments)]
    pub fn export(
        recording: &Recording,
        plan: &CutPlan,
        entries_by_transcript: &HashMap<TranscriptFile, Vec<TranscriptEntry>>,
        audio_start: Timestamp,
        metadata: &StudioMetadata,
        options: &CutExportOptions,
        now: Timestamp,
        cancel: &CancelFlag,
        progress: &mut dyn FnMut(f64),
    ) -> Result<CutExportResult, AnyError> {
        let silence = &options.silence;
        let only_role = options.only_role;
        let is_extract = options.is_extract;
        if !(!plan.ranges().is_empty() || options.remove_echo || !silence.is_empty() || only_role.is_some()) {
            return Err(AudioCutError::NothingToDo.into());
        }
        if !(plan.result_duration() > 0.05) {
            return Err(AudioCutError::NothingLeft.into());
        }
        let out_start = options.copy_audio_start.unwrap_or(audio_start);
        let mic_track = recording.tracks.iter().find(|t| t.role == AudioTrackRole::Microphone);
        let sys_track = recording.tracks.iter().find(|t| t.role == AudioTrackRole::System);
        if options.remove_echo && (mic_track.is_none() || sys_track.is_none()) {
            return Err(EchoCleanerError::NotSplit.into());
        }
        if let Some(only_role) = only_role
            && !recording.tracks.iter().any(|t| t.role == only_role)
        {
            return Err(AudioCutError::NoTrack(only_role.file_token().to_string()).into());
        }
        // Cleaning the mic is pointless in a copy that holds the system track only.
        let remove_echo = options.remove_echo && only_role != Some(AudioTrackRole::System);
        let tracks: Vec<_> = recording.tracks.iter().filter(|t| only_role.is_none() || Some(t.role) == only_role).collect();
        let role_token: Option<&str> =
            only_role.map(|r| if r == AudioTrackRole::Microphone { "mic" } else { r.file_token() });
        let suffix = [
            if plan.ranges().is_empty() { None } else { Some(if is_extract { "part" } else { "cut" }) },
            role_token,
            if remove_echo { Some("clean") } else { None },
            if silence.is_empty() { None } else { Some("silenced") },
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("-");
        let dest = match &options.destination {
            Some(destination) => destination.clone(),
            None => Self::destination_folder(recording, &suffix, now),
        };
        files::create_directory(&dest, true)?;

        let written = (|| -> Result<CutExportResult, AnyError> {
            // Cleaning is the slow part: it gets most of the progress bar.
            let clean_share = if remove_echo { 0.7 } else { 0.0 };
            let mut echo_delay: Option<f64> = None;
            let mut cleaned_mic: Option<PathBuf> = None;
            if remove_echo
                && let Some(mic_track) = mic_track
                && let Some(sys_track) = sys_track
            {
                let tmp =
                    fx::appending_path_component(&dest, &format!(".cleaning-{}", fx::last_path_component(&mic_track.url)));
                echo_delay = Some(EchoCleaner::clean(
                    &mic_track.url,
                    &sys_track.url,
                    &tmp,
                    options.echo_settings,
                    metadata.echo_delay_ms.map(|ms| ms / 1000.0),
                    cancel,
                    &mut |p| progress(p * clean_share),
                )?);
                cleaned_mic = Some(tmp);
            }
            let track_count = 1.max(tracks.len()) as f64;
            for (i, track) in tracks.iter().enumerate() {
                let out = fx::appending_path_component(&dest, &fx::last_path_component(&track.url));
                let source: &Path = if track.role == AudioTrackRole::Microphone {
                    cleaned_mic.as_deref().unwrap_or(&track.url)
                } else {
                    &track.url
                };
                AudioCutter::cut(source, &out, plan, silence.ranges(track.role), &mut |p| {
                    progress(clean_share + (i as f64 + p) / track_count * (0.95 - clean_share))
                })?;
                let _ = files::set_creation_date(&out, file_date(out_start));
            }
            if let Some(cleaned_mic) = &cleaned_mic {
                let _ = files::remove_item(cleaned_mic);
            }

            let mut dropped: i64 = 0;
            let mut exact: Vec<String> = Vec::new();
            for transcript in &recording.transcripts {
                let mut entries: Vec<TranscriptEntry> = entries_by_transcript.get(transcript).cloned().unwrap_or_default();
                if let Some(only_role) = only_role {
                    let had = !entries.is_empty();
                    entries.retain(|e| e.segment.source == only_role.source_tag());
                    // The other channel's transcript: nothing of it belongs in the copy.
                    if had && entries.is_empty() {
                        continue;
                    }
                    if let Some(other) = Self::other_channel(only_role)
                        && nf::string_equal(&transcript.label, other.file_token())
                    {
                        continue;
                    }
                }
                let segments = TranscriptRetimer::retime(&entries, plan, out_start);
                dropped += entries.len() as i64 - segments.len() as i64;
                let out = fx::appending_path_component(&dest, &fx::last_path_component(&transcript.url));
                TranscriptDocument::write(&segments, &out, false)?;
                exact.push(fx::last_path_component(&out));
            }

            let meta = StudioMetadata {
                audio_start: Some(out_start),
                speaker_names: metadata.speaker_names.clone(),
                sync_offset_sec: 0.0,
                exact_timing_transcripts: exact,
                ..StudioMetadata::default()
            };
            meta.save(&fx::appending_path_component(&dest, &format!("{}.studio.json", recording.stem)))?;
            progress(1.0);
            Ok(CutExportResult {
                folder: dest.clone(),
                recording_stem: recording.stem.clone(),
                removed_seconds: plan.removed_duration(),
                dropped_lines: dropped,
                echo_delay,
                silenced_seconds: silence
                    .all_ranges()
                    .iter()
                    .filter(|(_, r)| !r.is_empty())
                    .map(|(role, r)| (*role, r.iter().fold(0.0, |acc, x| acc + x.duration())))
                    .collect(),
                only_role,
                is_extract,
            })
        })();
        if written.is_err() {
            let _ = files::remove_item(&dest);
        }
        written
    }

    /// A copy of `recording` with the echo of the system track removed
    /// from the microphone track and nothing else changed (2026-11-21):
    /// the recording is read from disk and exported with no cuts. The
    /// transcripts are copied as they are — the microphone transcript
    /// still holds what was heard through the echo until the copy is
    /// re-transcribed.
    pub fn clean_copy(
        recording: &Recording,
        echo_settings: EchoFilterSettings,
        now: Timestamp,
        cancel: &CancelFlag,
        progress: &mut dyn FnMut(f64),
    ) -> Result<CutExportResult, AnyError> {
        if !recording.has_echo_reference() {
            return Err(EchoCleanerError::NotSplit.into());
        }
        let part = JoinPart::load(recording)?;
        Self::export(
            recording,
            &CutPlan::new(&[], part.duration),
            &part.entries_by_transcript,
            part.audio_start,
            &part.metadata,
            &CutExportOptions { remove_echo: true, echo_settings, ..CutExportOptions::default() },
            now,
            cancel,
            progress,
        )
    }

    pub(crate) fn other_channel(role: AudioTrackRole) -> Option<AudioTrackRole> {
        match role {
            AudioTrackRole::Microphone => Some(AudioTrackRole::System),
            AudioTrackRole::System => Some(AudioTrackRole::Microphone),
            AudioTrackRole::Mixed => None,
        }
    }

    /// A new recording from `range` of `recording` (the whole of it when
    /// `None`), with every track or `only_role`'s only (2026-11-22). The
    /// new recording's audio start is where the range begins, so its
    /// lines keep their wall-clock times. Silenced ranges that fall in
    /// the range are written silent. The original is not changed.
    ///
    /// Swift's default for `silence` is `ChannelSilence()`.
    #[allow(clippy::too_many_arguments)]
    pub fn extract(
        recording: &Recording,
        range: Option<CutRange>,
        only_role: Option<AudioTrackRole>,
        duration: f64,
        entries_by_transcript: &HashMap<TranscriptFile, Vec<TranscriptEntry>>,
        audio_start: Timestamp,
        metadata: &StudioMetadata,
        silence: &ChannelSilence,
        now: Timestamp,
        progress: &mut dyn FnMut(f64),
    ) -> Result<CutExportResult, AnyError> {
        if !(range.is_some() || only_role.is_some()) {
            return Err(AudioCutError::NothingToDo.into());
        }
        let mut cuts: Vec<CutRange> = Vec::new();
        let mut start: Option<Timestamp> = None;
        if let Some(range) = range {
            cuts = vec![CutRange::new(0.0, range.start), CutRange::new(range.end, duration)];
            start = Some(nfdate::adding_time_interval(audio_start, swift_max(0.0, range.start)));
        }
        Self::export(
            recording,
            &CutPlan::new(&cuts, duration),
            entries_by_transcript,
            audio_start,
            metadata,
            &CutExportOptions {
                silence: silence.clone(),
                only_role,
                is_extract: range.is_some(),
                copy_audio_start: start,
                ..CutExportOptions::default()
            },
            now,
            // Nothing in this export reads it: the echo is not removed.
            &CancelFlag::new(),
            progress,
        )
    }

    /// Two new recordings: the microphone track with its lines, then the
    /// system track with its lines. Each takes that channel's minutes, when
    /// they were written, as its own. The original is not changed.
    #[allow(clippy::too_many_arguments)]
    pub fn split_channels(
        recording: &Recording,
        duration: f64,
        entries_by_transcript: &HashMap<TranscriptFile, Vec<TranscriptEntry>>,
        audio_start: Timestamp,
        metadata: &StudioMetadata,
        silence: &ChannelSilence,
        now: Timestamp,
        progress: &mut dyn FnMut(f64),
    ) -> Result<Vec<CutExportResult>, AnyError> {
        let sides =
            [(AudioTrackRole::Microphone, MinutesScope::Microphone), (AudioTrackRole::System, MinutesScope::System)];
        let mut out = Vec::new();
        for (i, (role, scope)) in sides.into_iter().enumerate() {
            let result = Self::extract(
                recording,
                None,
                Some(role),
                duration,
                entries_by_transcript,
                audio_start,
                metadata,
                silence,
                now,
                &mut |p| progress((i as f64 + p) / 2.0),
            )?;
            // The channel's minutes describe exactly the copy.
            let from = scope.url(recording);
            let to = fx::appending_path_component(&result.folder, &format!("{}.minutes.md", result.recording_stem));
            if nf::file_exists(&from) && !nf::file_exists(&to) {
                let _ = files::copy_item(&from, &to);
            }
            out.push(result);
        }
        Ok(out)
    }

    /// Swift's default for `suffix` is `"cut"`.
    pub(crate) fn destination_folder(recording: &Recording, suffix: &str, now: Timestamp) -> PathBuf {
        let stamp = fx::posix_date_string(now, "yyyy-MM-dd-HH-mm-ss", &fx::TimeZone::current());
        let alone = RecordingLibraryScanner::recordings_in_folder(&recording.folder).len() <= 1;
        let (base, name) = if alone {
            (
                nf::deleting_last_path_component(&recording.folder),
                format!("{}-{suffix}-{stamp}", fx::last_path_component(&recording.folder)),
            )
        } else {
            (recording.folder.clone(), format!("{}-{suffix}-{stamp}", recording.stem))
        };
        let mut candidate = fx::appending_path_component(&base, &name);
        let mut n = 2;
        while files::file_exists(&candidate) {
            candidate = fx::appending_path_component(&base, &format!("{name}-{n}"));
            n += 1;
        }
        candidate
    }
}

impl Recording {
    /// Separate microphone and system tracks: the echo of the system
    /// track can be removed from the microphone track.
    pub fn has_echo_reference(&self) -> bool {
        self.tracks.iter().any(|t| t.role == AudioTrackRole::Microphone)
            && self.tracks.iter().any(|t| t.role == AudioTrackRole::System)
    }
}
