//! Port of `Sources/UntypeStudioKit/Transcript/TranscriptDocument.swift`.
//!
//! One JSONL transcript, loaded into memory, with its lines placed on the
//! audio timeline.
//!
//! Timing. ntakker stamps segments with wall-clock time, not audio
//! position, so a line's place in the audio is
//!
//! ```text
//! offset = timestamp − audioStart (+ the recording's sync nudge)
//! ```
//!
//! where `audioStart` is when the first sample was recorded. Streaming
//! providers stamp a final with the start of the utterance, so that is
//! exact up to the start estimate. The batch pipeline stamps a segment
//! when the provider's answer arrives, after the whole chunk was heard,
//! so the chunk's duration is subtracted as well. Transcripts the studio
//! writes itself use exact audio positions.

use std::path::{Path, PathBuf};

use apple_av::files;
use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, AnyError, Uuid, date as nfdate};
use ntakker_core::{JSONLTranscriptReader, JSONLTranscriptWriter, TranscriptFormatWriter, TranscriptSegment};

use crate::foundation_ext as fx;
use crate::library::recording::TranscriptFile;

/// A transcript line placed on the audio timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptEntry {
    pub segment: TranscriptSegment,
    /// Seconds from the start of the audio.
    pub start: f64,
    pub end: f64,
    /// The transcript file the line came from.
    pub transcript_url: PathBuf,
}

impl TranscriptEntry {
    pub fn new(segment: TranscriptSegment, start: f64, end: f64, transcript_url: impl Into<PathBuf>) -> Self {
        TranscriptEntry { segment, start, end, transcript_url: transcript_url.into() }
    }

    pub fn id(&self) -> Uuid {
        self.segment.id
    }
}

pub struct SegmentTiming;

impl SegmentTiming {
    /// Provider ids whose segment timestamps mark the start of speech.
    pub const STREAMING_PROVIDER_IDS: [&'static str; 5] =
        ["soniox", "apple", "apple-cloud", "azure-openai-realtime", "gemini-live"];

    /// Where `segment` starts and ends in the audio, in seconds.
    pub fn placement(segment: &TranscriptSegment, audio_start: Timestamp, exact: bool, sync_offset_sec: f64) -> (f64, f64) {
        let duration = f64::max(0.0, segment.duration_sec.unwrap_or(0.0));
        let mut start = nfdate::time_interval_since(segment.timestamp, audio_start);
        if !exact {
            if !Self::STREAMING_PROVIDER_IDS.contains(&segment.model.as_deref().unwrap_or("")) {
                start -= duration;
            }
            start += sync_offset_sec;
        }
        start = f64::max(0.0, start);
        (start, start + duration)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptDocument {
    file: TranscriptFile,
    segments: Vec<TranscriptSegment>,
    is_dirty: bool,
}

impl TranscriptDocument {
    pub fn new(file: TranscriptFile, segments: Vec<TranscriptSegment>) -> Self {
        TranscriptDocument { file, segments, is_dirty: false }
    }

    pub fn file(&self) -> &TranscriptFile {
        &self.file
    }

    pub fn segments(&self) -> &[TranscriptSegment] {
        &self.segments
    }

    pub fn is_dirty(&self) -> bool {
        self.is_dirty
    }

    /// Load the JSONL at `file.url` (tombstones and rewrites resolved).
    pub fn load(file: TranscriptFile) -> TranscriptDocument {
        let segments = JSONLTranscriptReader::read(&file.url);
        TranscriptDocument::new(file, segments)
    }

    /// The lines placed on the timeline, in time order. Empty lines are
    /// dropped.
    pub fn entries(&self, audio_start: Timestamp, exact: bool, sync_offset_sec: f64) -> Vec<TranscriptEntry> {
        let mut entries: Vec<TranscriptEntry> = self
            .segments
            .iter()
            .filter(|s| !nf::trimming_whitespaces_and_newlines(&s.text).is_empty())
            .map(|seg| {
                let (start, end) = SegmentTiming::placement(seg, audio_start, exact, sync_offset_sec);
                TranscriptEntry { segment: seg.clone(), start, end, transcript_url: self.file.url.clone() }
            })
            .collect();
        // Stable, as Swift's sort is.
        entries.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        entries
    }

    /// Replace a line's text. Returns false when the id is unknown.
    pub fn update_text(&mut self, id: Uuid, text: &str) -> bool {
        let Some(i) = self.segments.iter().position(|s| s.id == id) else { return false };
        // Swift `String` `!=`: canonically equivalent texts are the same.
        if nf::string_equal(&self.segments[i].text, text) {
            return true;
        }
        self.segments[i].text = text.to_string();
        self.is_dirty = true;
        true
    }

    /// Write the segments back to `file.url`. The first save keeps the
    /// untouched original as `<file>.orig`.
    pub fn save(&mut self) -> Result<(), AnyError> {
        Self::write(&self.segments, &self.file.url, true)?;
        self.is_dirty = false;
        Ok(())
    }

    /// Write `segments` as a JSONL transcript at `url`, replacing any
    /// file there atomically.
    pub fn write(segments: &[TranscriptSegment], url: &Path, keeping_backup: bool) -> Result<(), AnyError> {
        let dir = nf::deleting_last_path_component(url);
        let temp = fx::appending_path_component(
            &dir,
            &format!(".{}.{}.tmp", fx::last_path_component(url), Uuid::new().uuid_string()),
        );
        let mut writer = JSONLTranscriptWriter::new(&temp)?;
        let written = (|| -> Result<(), AnyError> {
            for seg in segments {
                writer.append_segment(seg)?;
            }
            writer.close()
        })();
        if let Err(error) = written {
            let _ = files::remove_item(&temp);
            return Err(error);
        }
        if files::file_exists(url) {
            let backup = fx::appending_path_extension(url, "orig");
            if keeping_backup && !files::file_exists(&backup) {
                files::copy_item(url, &backup)?;
            }
            files::replace_item_at(url, &temp)?;
        } else {
            files::move_item(&temp, url)?;
        }
        Ok(())
    }
}
