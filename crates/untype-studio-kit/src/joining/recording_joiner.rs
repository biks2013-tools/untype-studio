//! Port of `Sources/UntypeStudioKit/Joining/RecordingJoiner.swift` — 2026-10-19.
//!
//! Joins recordings into one: typically the `.partNN` parts of a session
//! that was paused and resumed (or split), but any recordings with the
//! same track layout. The originals are never touched; the joined
//! recording is a new one.
//!
//! Order and timeline. Parts are joined in the order they were recorded
//! (their audio start), end to end: the pauses between them are not kept
//! as silence. Every track of a part is padded with silence to the part's
//! longest track, so mic and system stay aligned in the parts after it.
//!
//! Transcripts. A transcript of the joined recording exists for every
//! label any part has (main, microphone, system, re-transcriptions). Each
//! part's lines are placed as the studio shows them (its audio start,
//! sync nudge and exact-timing flags), shifted by where the part begins
//! in the joined audio, and written with exact timing.
//!
//! Metadata. The joined recording starts at the first part's start.
//! Speaker names are merged (an id named in an earlier part keeps that
//! name); the first linked meeting is kept. Minutes and notes are not
//! carried over: they describe one part.
//!
//! Where it goes:
//!   * the first part's folder holds only the joined recordings → a sibling
//!     folder `<folder>-joined-<yyyy-MM-dd-HH-mm-ss>/`;
//!   * otherwise → a subfolder `<stem>-joined-<yyyy-MM-dd-HH-mm-ss>/` of it.
//! The files are named after the parts' stem without `.partNN`.
//!
//! `now` is always given (Swift's default is `Date()`). Errors are boxed
//! (`AnyError`); a `RecordingJoinError` is found with `downcast_ref`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

use apple_av::files;
use apple_av::{AudioConverter, AudioFile, AudioFormat, ConverterInputStatus, ConverterOutputStatus, PcmBuffer};
use jiff::Timestamp;
use ntakker_core::TranscriptSegment;
use ntakker_core::foundation::{self as nf, AnyError, date as nfdate};

use crate::calendar::meeting_matcher::RecordingTiming;
use crate::cutting::cut_plan::swift_max;
use crate::cutting::recording_cut_exporter::file_date;
use crate::foundation_ext as fx;
use crate::library::recording::{AudioTrackRole, Recording, TranscriptFile};
use crate::library::recording_library_scanner::{RecordingLibraryScanner, distant_past};
use crate::transcript::studio_metadata::StudioMetadata;
use crate::transcript::transcript_document::{TranscriptDocument, TranscriptEntry};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingJoinError {
    TooFew,
    NoAudio(String),
    LayoutDiffers { first: String, first_tracks: String, part: String, part_tracks: String },
    Unreadable(String, String),
}

impl fmt::Display for RecordingJoinError {
    /// `errorDescription`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooFew => write!(f, "Choose at least two recordings to join."),
            Self::NoAudio(name) => write!(f, "{name} has no audio that can be read."),
            Self::LayoutDiffers { first, first_tracks, part, part_tracks } => write!(
                f,
                "{first} has {first_tracks} but {part} has {part_tracks}: only recordings with the same tracks can be joined. If a track's file was moved, put it back next to the others."
            ),
            Self::Unreadable(file, why) => write!(f, "Could not read {file}: {why}"),
        }
    }
}

impl std::error::Error for RecordingJoinError {}

/// One recording to join, with what the studio knows about it.
#[derive(Debug, Clone, PartialEq)]
pub struct JoinPart {
    pub recording: Recording,
    pub metadata: StudioMetadata,
    pub audio_start: Timestamp,
    /// The longest track's length, in seconds.
    pub duration: f64,
    /// Each transcript's lines, placed on the part's own timeline.
    pub entries_by_transcript: HashMap<TranscriptFile, Vec<TranscriptEntry>>,
}

impl JoinPart {
    pub fn new(
        recording: Recording,
        metadata: StudioMetadata,
        audio_start: Timestamp,
        duration: f64,
        entries_by_transcript: HashMap<TranscriptFile, Vec<TranscriptEntry>>,
    ) -> Self {
        JoinPart { recording, metadata, audio_start, duration, entries_by_transcript }
    }

    /// Read a recording from disk: its metadata, audio length and
    /// transcripts. A corrupt `studio.json` throws, so the parts' timing
    /// is never silently guessed.
    pub fn load(recording: &Recording) -> Result<JoinPart, AnyError> {
        let meta = StudioMetadata::load(&recording.metadata_url())?;
        let start = meta.audio_start.unwrap_or(recording.created_at);
        let mut by_file: HashMap<TranscriptFile, Vec<TranscriptEntry>> = HashMap::new();
        for t in &recording.transcripts {
            let name = fx::last_path_component(&t.url);
            let exact = meta.exact_timing_transcripts.iter().any(|n| nf::string_equal(n, &name));
            by_file.insert(t.clone(), TranscriptDocument::load(t.clone()).entries(start, exact, meta.sync_offset_sec));
        }
        let duration = RecordingTiming::duration(recording);
        if !(duration > 0.0) {
            return Err(RecordingJoinError::NoAudio(recording.display_name()).into());
        }
        Ok(JoinPart { recording: recording.clone(), metadata: meta, audio_start: start, duration, entries_by_transcript: by_file })
    }
}

/// One part of a [`JoinPlan`] (Swift: `JoinPlan.Item`).
#[derive(Debug, Clone, PartialEq)]
pub struct JoinPlanItem {
    pub part: JoinPart,
    /// Where the part begins in the joined audio, in seconds.
    pub offset: f64,
    /// Wall-clock time between the end of the previous part and the
    /// start of this one (`None` for the first). Negative when they
    /// overlap.
    pub pause_before: Option<f64>,
}

/// What a join would do (shown before it runs) and what it did.
#[derive(Debug, Clone, PartialEq)]
pub struct JoinPlan {
    pub items: Vec<JoinPlanItem>,
    pub stem: String,
    pub roles: Vec<AudioTrackRole>,
}

impl JoinPlan {
    pub fn duration(&self) -> f64 {
        self.items.last().map(|i| i.offset + i.part.duration).unwrap_or(0.0)
    }

    pub fn audio_start(&self) -> Timestamp {
        self.items.first().map(|i| i.part.audio_start).unwrap_or_else(distant_past)
    }

    /// Labels of the joined transcripts (main first).
    pub fn transcript_labels(&self) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        for item in &self.items {
            for t in &item.part.recording.transcripts {
                if !seen.iter().any(|s| nf::string_equal(s, &t.label)) {
                    seen.push(t.label.clone());
                }
            }
        }
        fx::swift_sorted_by(seen, |a, b| fx::string_less(&Self::order(a), &Self::order(b)))
    }

    fn order(label: &str) -> String {
        match label {
            "" => "0".to_string(),
            "microphone" => "1".to_string(),
            "system" => "2".to_string(),
            _ => format!("3{label}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct JoinResult {
    pub folder: PathBuf,
    pub stem: String,
    pub parts: i64,
    pub duration: f64,
    pub lines: i64,
}

pub struct RecordingJoiner;

impl RecordingJoiner {
    /// Order the parts by start and check they can be joined.
    pub fn plan(parts: &[JoinPart]) -> Result<JoinPlan, RecordingJoinError> {
        if !(parts.len() >= 2) {
            return Err(RecordingJoinError::TooFew);
        }
        let ordered = fx::swift_sorted_by(parts.to_vec(), |a, b| a.audio_start < b.audio_start);
        let roles: Vec<AudioTrackRole> = ordered[0].recording.tracks.iter().map(|t| t.role).collect();
        let role_set: HashSet<AudioTrackRole> = roles.iter().copied().collect();
        for p in ordered.iter().skip(1) {
            let its: Vec<AudioTrackRole> = p.recording.tracks.iter().map(|t| t.role).collect();
            if its.iter().copied().collect::<HashSet<_>>() != role_set {
                return Err(RecordingJoinError::LayoutDiffers {
                    first: ordered[0].recording.display_name(),
                    first_tracks: Self::describe(&roles),
                    part: p.recording.display_name(),
                    part_tracks: Self::describe(&its),
                });
            }
        }
        let mut items: Vec<JoinPlanItem> = Vec::new();
        let mut offset = 0.0;
        for (i, p) in ordered.iter().enumerate() {
            let pause = if i == 0 {
                None
            } else {
                Some(nfdate::time_interval_since(
                    p.audio_start,
                    nfdate::adding_time_interval(ordered[i - 1].audio_start, ordered[i - 1].duration),
                ))
            };
            items.push(JoinPlanItem { part: p.clone(), offset, pause_before: pause });
            offset += p.duration;
        }
        Ok(JoinPlan { items, stem: Self::base_stem(&ordered[0].recording.stem), roles })
    }

    /// Write the joined recording. `progress` gets 0…1.
    pub fn join(plan: &JoinPlan, now: Timestamp, progress: &mut dyn FnMut(f64)) -> Result<JoinResult, AnyError> {
        let dest = Self::destination_folder(plan, now);
        files::create_directory(&dest, true)?;
        let written = (|| -> Result<JoinResult, AnyError> {
            let total = plan.roles.len() as f64 * plan.duration();
            let mut done = 0.0;
            for &role in &plan.roles {
                let mut sources: Vec<(PathBuf, f64)> = Vec::new();
                for item in &plan.items {
                    let Some(track) = item.part.recording.tracks.iter().find(|t| t.role == role) else {
                        return Err(RecordingJoinError::LayoutDiffers {
                            first: plan.items[0].part.recording.display_name(),
                            first_tracks: Self::describe(&plan.roles),
                            part: item.part.recording.display_name(),
                            part_tracks: Self::describe(
                                &item.part.recording.tracks.iter().map(|t| t.role).collect::<Vec<_>>(),
                            ),
                        }
                        .into());
                    };
                    sources.push((track.url.clone(), item.part.duration));
                }
                let ext = fx::path_extension(&sources[0].0);
                let out = fx::appending_path_component(&dest, &Self::track_name(&plan.stem, role, &ext));
                AudioJoiner::concatenate(&sources, &out, &mut |seconds| {
                    progress(0.95 * (done + seconds) / swift_max(1.0, total))
                })?;
                done += plan.duration();
                let _ = files::set_creation_date(&out, file_date(plan.audio_start()));
            }

            let mut lines: i64 = 0;
            let mut exact: Vec<String> = Vec::new();
            for label in plan.transcript_labels() {
                let segments = Self::joined_segments(plan, &label);
                lines += segments.len() as i64;
                let name = if label.is_empty() {
                    format!("{}.transcript.jsonl", plan.stem)
                } else {
                    format!("{}.{label}.transcript.jsonl", plan.stem)
                };
                TranscriptDocument::write(&segments, &fx::appending_path_component(&dest, &name), false)?;
                exact.push(name);
            }

            let mut names: BTreeMap<String, String> = BTreeMap::new();
            for item in &plan.items {
                for (raw, name) in &item.part.metadata.speaker_names {
                    if !names.contains_key(raw) {
                        names.insert(raw.clone(), name.clone());
                    }
                }
            }
            let meta = StudioMetadata {
                audio_start: Some(plan.audio_start()),
                speaker_names: names,
                sync_offset_sec: 0.0,
                exact_timing_transcripts: exact,
                meeting: plan.items.iter().find_map(|i| i.part.metadata.meeting.clone()),
                ..StudioMetadata::default()
            };
            meta.save(&fx::appending_path_component(&dest, &format!("{}.studio.json", plan.stem)))?;
            progress(1.0);
            Ok(JoinResult {
                folder: dest.clone(),
                stem: plan.stem.clone(),
                parts: plan.items.len() as i64,
                duration: plan.duration(),
                lines,
            })
        })();
        if written.is_err() {
            let _ = files::remove_item(&dest);
        }
        written
    }

    /// The lines of every part's `label` transcript on the joined timeline.
    pub(crate) fn joined_segments(plan: &JoinPlan, label: &str) -> Vec<TranscriptSegment> {
        let audio_start = plan.audio_start();
        let mut out = Vec::new();
        for item in &plan.items {
            let Some(file) = item.part.recording.transcripts.iter().find(|t| nf::string_equal(&t.label, label)) else {
                continue;
            };
            let Some(entries) = item.part.entries_by_transcript.get(file) else { continue };
            for e in entries {
                let s = &e.segment;
                let timestamp = nfdate::adding_time_interval(audio_start, item.offset + e.start);
                out.push(TranscriptSegment {
                    id: s.id,
                    timestamp,
                    last_updated: timestamp,
                    text: s.text.clone(),
                    source: s.source,
                    confidence: s.confidence,
                    model: s.model.clone(),
                    duration_sec: s.duration_sec.map(|_| swift_max(0.0, e.end - e.start)),
                    language: s.language.clone(),
                    speaker: s.speaker.clone(),
                });
            }
        }
        out
    }

    /// `x.part03` → `x`.
    pub fn base_stem(stem: &str) -> String {
        if let Some(last) = nf::split_character(stem, ".", true).last()
            && RecordingLibraryScanner::is_part_token(last)
        {
            return fx::drop_last(stem, nf::character_count(last) + 1).to_string();
        }
        stem.to_string()
    }

    pub(crate) fn track_name(stem: &str, role: AudioTrackRole, ext: &str) -> String {
        match role {
            AudioTrackRole::Mixed => format!("{stem}.{ext}"),
            AudioTrackRole::Microphone => format!("{stem}.mic.{ext}"),
            AudioTrackRole::System => format!("{stem}.system.{ext}"),
        }
    }

    pub(crate) fn describe(roles: &[AudioTrackRole]) -> String {
        use AudioTrackRole::{Microphone, Mixed, System};
        let set: HashSet<AudioTrackRole> = roles.iter().copied().collect();
        if set == HashSet::from([Mixed]) {
            return "one mixed track".to_string();
        }
        if set == HashSet::from([Microphone, System]) {
            return "mic + system tracks".to_string();
        }
        if set == HashSet::from([Microphone]) {
            return "only a microphone track".to_string();
        }
        if set == HashSet::from([System]) {
            return "only a system-audio track".to_string();
        }
        roles.iter().map(|r| r.file_token()).collect::<Vec<_>>().join(" + ")
    }

    pub(crate) fn destination_folder(plan: &JoinPlan, now: Timestamp) -> PathBuf {
        let stamp = fx::posix_date_string(now, "yyyy-MM-dd-HH-mm-ss", &fx::TimeZone::current());
        let first = &plan.items[0].part.recording;
        // Swift compares the ids as `String`s (canonical equivalence).
        let joined: HashSet<String> = plan.items.iter().map(|i| nf::canonical_key(&i.part.recording.id())).collect();
        let alone = RecordingLibraryScanner::recordings_in_folder(&first.folder)
            .iter()
            .all(|r| joined.contains(&nf::canonical_key(&r.id())));
        let (base, name) = if alone {
            (
                nf::deleting_last_path_component(&first.folder),
                format!("{}-joined-{stamp}", fx::last_path_component(&first.folder)),
            )
        } else {
            (first.folder.clone(), format!("{}-joined-{stamp}", plan.stem))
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

pub struct AudioJoiner;

impl AudioJoiner {
    pub(crate) const CHUNK_FRAMES: u32 = 65_536;

    /// Write the `sources` one after the other into `destination`, in the
    /// first source's file format. Each source is padded with silence to
    /// its given length (seconds) when shorter; a source in another
    /// sample rate or channel count is converted. `progress` gets the
    /// seconds written so far.
    pub fn concatenate(
        sources: &[(PathBuf, f64)],
        destination: &Path,
        progress: &mut dyn FnMut(f64),
    ) -> Result<(), AnyError> {
        let Some((first_url, _)) = sources.first() else { return Ok(()) };
        let mut first = Self::open(first_url)?;
        let format = first.processing_format();
        let mut output = AudioFile::for_writing(
            destination,
            &first.file_format().settings(),
            format.common_format(),
            format.is_interleaved(),
        )?;
        let Some(mut buffer) = PcmBuffer::new(&format, Self::CHUNK_FRAMES) else {
            return Err(RecordingJoinError::Unreadable(
                fx::last_path_component(first_url),
                "could not allocate a buffer".to_string(),
            )
            .into());
        };
        let rate = format.sample_rate();
        let mut before = 0.0;
        for (url, length) in sources {
            // Swift's `url == firstURL` on file URLs made from paths.
            let mut other: Option<AudioFile> = if url == first_url { None } else { Some(Self::open(url)?) };
            let input: &mut AudioFile = match other.as_mut() {
                Some(file) => file,
                None => &mut first,
            };
            input.set_frame_position(0);
            // Swift traps where the product does not fit an Int64; here it saturates.
            let target = (length * rate).round() as i64;
            let mut written: i64 = 0;

            if input.processing_format() == format {
                // Reading past the end throws (eofErr) rather than
                // returning nothing: stop at the file's length.
                let readable = target.min(input.length());
                while written < readable {
                    let want = i64::from(Self::CHUNK_FRAMES).min(readable - written) as u32;
                    input.read_frames(&mut buffer, want)?;
                    if buffer.frame_length() == 0 {
                        break;
                    }
                    output.write(&buffer)?;
                    written += i64::from(buffer.frame_length());
                    progress(before + written as f64 / rate);
                }
            } else {
                written = Self::convert(input, &mut output, &format, target, &mut |w| {
                    progress(before + w as f64 / rate)
                })?;
            }
            // Silence up to the part's length.
            while written < target {
                let n = i64::from(Self::CHUNK_FRAMES).min(target - written) as u32;
                buffer.set_frame_length(n);
                for ch in 0..format.channel_count() as usize {
                    if let Some(data) = buffer.float_channel_mut(ch) {
                        data.fill(0.0);
                    } else if let Some(data) = buffer.int16_channel_mut(ch) {
                        data.fill(0);
                    } else if let Some(data) = buffer.int32_channel_mut(ch) {
                        data.fill(0);
                    }
                }
                output.write(&buffer)?;
                written += i64::from(n);
                progress(before + written as f64 / rate);
            }
            before += target as f64 / rate;
        }
        Ok(())
    }

    fn open(url: &Path) -> Result<AudioFile, RecordingJoinError> {
        AudioFile::for_reading(url).map_err(|error| {
            RecordingJoinError::Unreadable(fx::last_path_component(url), error.localized_description().to_string())
        })
    }

    /// The name of `input`'s file (`input.url.lastPathComponent`).
    fn name(input: &AudioFile) -> String {
        input.path().map(|p| fx::last_path_component(&p)).unwrap_or_default()
    }

    /// Convert `input` to `format` and append up to `limit` frames to
    /// `output`. Returns the frames written.
    fn convert(
        input: &mut AudioFile,
        output: &mut AudioFile,
        format: &AudioFormat,
        limit: i64,
        progress: &mut dyn FnMut(i64),
    ) -> Result<i64, AnyError> {
        let source = input.processing_format();
        let made = (|| {
            Some((
                AudioConverter::new(&source, format)?,
                PcmBuffer::new(&source, Self::CHUNK_FRAMES)?,
                PcmBuffer::new(format, Self::CHUNK_FRAMES)?,
            ))
        })();
        let Some((mut converter, mut in_buffer, mut out_buffer)) = made else {
            return Err(RecordingJoinError::Unreadable(
                Self::name(input),
                format!("cannot convert {} to {}", source.description(), format.description()),
            )
            .into());
        };
        let mut written: i64 = 0;
        let mut read_error: Option<apple_av::Error> = None;
        let mut finished = false;
        while written < limit {
            let outcome = converter.convert(&mut out_buffer, &mut in_buffer, |in_buffer, _| {
                let left = input.length() - input.frame_position();
                if finished || left <= 0 {
                    finished = true;
                    return ConverterInputStatus::EndOfStream;
                }
                if let Err(error) =
                    input.read_frames(in_buffer, i64::from(Self::CHUNK_FRAMES).min(left) as u32)
                {
                    read_error = Some(error);
                    finished = true;
                    return ConverterInputStatus::EndOfStream;
                }
                if in_buffer.frame_length() == 0 {
                    finished = true;
                    return ConverterInputStatus::EndOfStream;
                }
                ConverterInputStatus::HaveData
            });
            if let Some(read_error) = &read_error {
                return Err(RecordingJoinError::Unreadable(
                    Self::name(input),
                    read_error.localized_description().to_string(),
                )
                .into());
            }
            if outcome.status == ConverterOutputStatus::Error {
                return Err(RecordingJoinError::Unreadable(
                    Self::name(input),
                    outcome
                        .error
                        .as_ref()
                        .map(|e| e.localized_description().to_string())
                        .unwrap_or_else(|| "conversion failed".to_string()),
                )
                .into());
            }
            if out_buffer.frame_length() > 0 {
                let keep = i64::from(out_buffer.frame_length()).min(limit - written);
                out_buffer.set_frame_length(keep as u32);
                output.write(&out_buffer)?;
                written += keep;
                progress(written);
            }
            if outcome.status == ConverterOutputStatus::EndOfStream || (finished && out_buffer.frame_length() == 0) {
                break;
            }
        }
        Ok(written)
    }
}
