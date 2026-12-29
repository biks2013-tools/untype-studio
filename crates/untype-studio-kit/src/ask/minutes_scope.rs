//! Port of `Sources/UntypeStudioKit/Ask/MinutesScope.swift`.
//!
//! Which side of a recording minutes are written from (user request): the
//! whole conversation, only what the microphone recorded, or only the
//! system audio. The two sides can be different conversations — a call on
//! the computer while the user talks to someone in the room — and minutes
//! of each side alone show whether they are.
//!
//! Each scope has its own file next to the recording, so the three can
//! exist together: `<stem>.minutes.md`, `<stem>.mic.minutes.md`,
//! `<stem>.system.minutes.md`.

use std::path::PathBuf;

use ntakker_core::SourceTag;

use crate::foundation_ext as fx;
use crate::library::recording::Recording;
use crate::transcript::transcript_document::TranscriptEntry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MinutesScope {
    Whole,
    Microphone,
    System,
}

impl MinutesScope {
    /// `MinutesScope.allCases`.
    pub const ALL_CASES: [MinutesScope; 3] = [MinutesScope::Whole, MinutesScope::Microphone, MinutesScope::System];

    pub fn raw_value(self) -> &'static str {
        match self {
            MinutesScope::Whole => "whole",
            MinutesScope::Microphone => "microphone",
            MinutesScope::System => "system",
        }
    }

    /// `MinutesScope(rawValue:)`.
    pub fn from_raw_value(raw: &str) -> Option<MinutesScope> {
        Self::ALL_CASES.into_iter().find(|s| s.raw_value() == raw)
    }

    pub fn id(self) -> &'static str {
        self.raw_value()
    }

    pub fn label(self) -> &'static str {
        match self {
            MinutesScope::Whole => "Both",
            MinutesScope::Microphone => "Mic",
            MinutesScope::System => "System",
        }
    }

    /// The transcript lines of this scope (`nil`: every line).
    pub fn source(self) -> Option<SourceTag> {
        match self {
            MinutesScope::Whole => None,
            MinutesScope::Microphone => Some(SourceTag::Microphone),
            MinutesScope::System => Some(SourceTag::System),
        }
    }

    /// File name after `<stem>.`.
    pub fn file_suffix(self) -> &'static str {
        match self {
            MinutesScope::Whole => "minutes.md",
            MinutesScope::Microphone => "mic.minutes.md",
            MinutesScope::System => "system.minutes.md",
        }
    }

    pub fn url(self, recording: &Recording) -> PathBuf {
        fx::appending_path_component(&recording.folder, &format!("{}.{}", recording.stem, self.file_suffix()))
    }

    /// The id of this scope's job for a recording (jobs are per file).
    pub fn job_id(self, recording_id: &str) -> String {
        if self == MinutesScope::Whole {
            recording_id.to_string()
        } else {
            format!("{recording_id}\u{1F}{}", self.raw_value())
        }
    }

    /// The lines of `entries` that belong to this scope.
    pub fn entries(self, entries: &[TranscriptEntry]) -> Vec<TranscriptEntry> {
        match self.source() {
            None => entries.to_vec(),
            Some(source) => entries.iter().filter(|e| e.segment.source == source).cloned().collect(),
        }
    }

    /// What the model is told about a one-sided transcript.
    pub fn prompt_note(self) -> Option<&'static str> {
        match self {
            MinutesScope::Whole => None,
            MinutesScope::Microphone => Some(
                "This transcript holds only what the microphone recorded: the person who made the recording and anyone \
                 in the room with them. What came through the computer (the other side of a call) is left out, though \
                 some of it may have leaked into the microphone. Write the minutes of this side alone, and say in the \
                 summary what kind of conversation it is: one side of a call, or people talking in the room.",
            ),
            MinutesScope::System => Some(
                "This transcript holds only the system audio: what came through the computer (the remote participants \
                 of a call or meeting, or anything else that was played). What was said into the microphone is left out. \
                 Write the minutes of this side alone.",
            ),
        }
    }
}
