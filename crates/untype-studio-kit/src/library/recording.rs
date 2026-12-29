//! Port of `Sources/UntypeStudioKit/Library/Recording.swift`.
//!
//! One recording made by ntakker, as it sits on disk.
//!
//! ntakker writes a recording as files that share a stem, next to each
//! other in one folder:
//!
//!   <stem>.m4a                         audio, one mixed file
//!   <stem>.mic.m4a / <stem>.system.m4a audio, split per source
//!   <stem>.transcript.jsonl            transcript, combined
//!   <stem>.microphone.transcript.jsonl transcript, split per source
//!   <stem>.<label>.transcript.jsonl    transcript made later (studio)
//!   <stem>.studio.json                 studio sidecar (speaker names, …)
//!
//! A long recording is cut into parts: `<stem>.part01.m4a`, each with its
//! own transcript. Each part is its own `Recording` here.
//!
//! File URLs are paths (`PathBuf`); dates are `jiff::Timestamp`.

use std::path::PathBuf;

use jiff::Timestamp;
use ntakker_core::SourceTag;
use ntakker_core::foundation::{self as nf, parse_int};

use crate::foundation_ext as fx;

/// Which side of the conversation an audio file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioTrackRole {
    /// Mic and system audio in one file (stereo: left = mic, right = system).
    Mixed,
    Microphone,
    System,
}

impl AudioTrackRole {
    /// `AudioTrackRole.allCases`.
    pub const ALL_CASES: [AudioTrackRole; 3] =
        [AudioTrackRole::Mixed, AudioTrackRole::Microphone, AudioTrackRole::System];

    /// `rawValue`.
    pub fn raw_value(self) -> &'static str {
        match self {
            AudioTrackRole::Mixed => "mixed",
            AudioTrackRole::Microphone => "microphone",
            AudioTrackRole::System => "system",
        }
    }

    /// `AudioTrackRole(rawValue:)`.
    pub fn from_raw_value(raw: &str) -> Option<AudioTrackRole> {
        Self::ALL_CASES.into_iter().find(|r| r.raw_value() == raw)
    }

    /// The transcript source of lines made from this track.
    pub fn source_tag(self) -> SourceTag {
        match self {
            AudioTrackRole::Microphone => SourceTag::Microphone,
            AudioTrackRole::Mixed | AudioTrackRole::System => SourceTag::System,
        }
    }

    /// The token in the transcript file name of this channel.
    pub fn file_token(self) -> &'static str {
        match self {
            AudioTrackRole::Mixed => "mixed",
            AudioTrackRole::Microphone => "microphone",
            AudioTrackRole::System => "system",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AudioTrack {
    pub url: PathBuf,
    pub role: AudioTrackRole,
}

impl AudioTrack {
    pub fn new(url: impl Into<PathBuf>, role: AudioTrackRole) -> Self {
        AudioTrack { url: url.into(), role }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TranscriptFile {
    pub url: PathBuf,
    /// What sits between the stem and `.transcript.jsonl`: "" for the
    /// combined transcript, `microphone` / `system` for split ones, or a
    /// studio label such as `parakeet-20261016-1830`.
    pub label: String,
}

impl TranscriptFile {
    pub fn new(url: impl Into<PathBuf>, label: impl Into<String>) -> Self {
        TranscriptFile { url: url.into(), label: label.into() }
    }

    /// `id`: the URL.
    pub fn id(&self) -> &PathBuf {
        &self.url
    }

    pub fn display_name(&self) -> String {
        match self.label.as_str() {
            "" => "Transcript".to_string(),
            "microphone" => "Microphone".to_string(),
            "system" => "System audio".to_string(),
            label => label.to_string(),
        }
    }
}

/// What a recording is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordingKind {
    /// A conversation recorded by ntakker.
    Meeting,
    /// A video untype digested: its `<stem>.video.json` sits beside it.
    Video,
}

impl RecordingKind {
    pub const ALL_CASES: [RecordingKind; 2] = [RecordingKind::Meeting, RecordingKind::Video];

    pub fn raw_value(self) -> &'static str {
        match self {
            RecordingKind::Meeting => "meeting",
            RecordingKind::Video => "video",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Recording {
    pub folder: PathBuf,
    pub stem: String,
    /// Mixed first, else microphone then system.
    pub tracks: Vec<AudioTrack>,
    /// Combined first, then microphone, system, then studio labels.
    pub transcripts: Vec<TranscriptFile>,
    /// Session notes next to the recording (`transcript.md`, `qa.md`, minutes).
    pub attachments: Vec<PathBuf>,
    pub created_at: Timestamp,
    pub byte_size: i64,
    /// True when the folder also holds other recordings (a flat library
    /// folder), so the folder name does not identify this one.
    pub shares_folder: bool,
    pub kind: RecordingKind,
}

impl Recording {
    /// `Recording(folder:stem:tracks:transcripts:attachments:createdAt:byteSize:)`
    /// with the defaults of the Swift initializer (`sharesFolder: false`,
    /// `kind: .meeting`); set the public fields for the others.
    pub fn new(
        folder: impl Into<PathBuf>,
        stem: impl Into<String>,
        tracks: Vec<AudioTrack>,
        transcripts: Vec<TranscriptFile>,
        attachments: Vec<PathBuf>,
        created_at: Timestamp,
        byte_size: i64,
    ) -> Self {
        Recording {
            folder: folder.into(),
            stem: stem.into(),
            tracks,
            transcripts,
            attachments,
            created_at,
            byte_size,
            shares_folder: false,
            kind: RecordingKind::Meeting,
        }
    }

    /// Folder path plus stem: unique and stable across launches.
    pub fn id(&self) -> String {
        nf::path_string(&fx::appending_path_component(&self.folder, &self.stem))
    }

    /// The session folder's name when the recording has the folder to
    /// itself (with the part number for split recordings), else the stem.
    pub fn display_name(&self) -> String {
        if self.shares_folder {
            return self.stem.clone();
        }
        let folder_name = fx::last_path_component(&self.folder);
        if let Some(part) = self.part_number() {
            return format!("{folder_name} · part {part}");
        }
        folder_name
    }

    /// `3` for `recording-….part03`, nil otherwise.
    pub fn part_number(&self) -> Option<i64> {
        let last = *nf::split_character(&self.stem, ".", true).last()?;
        if !fx::has_prefix(last, "part") || nf::character_count(last) != 6 {
            return None;
        }
        parse_int(fx::drop_first(last, 4))
    }

    pub fn metadata_url(&self) -> PathBuf {
        fx::appending_path_component(&self.folder, &format!("{}.studio.json", self.stem))
    }

    pub fn minutes_url(&self) -> PathBuf {
        fx::appending_path_component(&self.folder, &format!("{}.minutes.md", self.stem))
    }

    pub fn studio_qa_url(&self) -> PathBuf {
        fx::appending_path_component(&self.folder, &format!("{}.studio-qa.md", self.stem))
    }

    /// Where a transcript with `label` lives (or would be written).
    pub fn transcript_url(&self, label: &str) -> PathBuf {
        if label.is_empty() {
            fx::appending_path_component(&self.folder, &format!("{}.transcript.jsonl", self.stem))
        } else {
            fx::appending_path_component(&self.folder, &format!("{}.{label}.transcript.jsonl", self.stem))
        }
    }
}
