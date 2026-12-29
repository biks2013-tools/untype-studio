//! Port of `Sources/UntypeStudioKit/Library/RecordingFileOps.swift`.
//!
//! Renaming a recording and moving it to the Trash, from the studio's
//! library (no trip to Finder).
//!
//! What a recording's files are: every file of its folder whose name is
//! `<stem>.…` (tracks, transcripts and their backups, the studio's
//! metadata, minutes, Q&A, ntakker's question logs), except those of
//! another recording with a longer stem (`x.part01.…` is not `x`'s).
//!
//! Rename renames what the library shows as the recording's name:
//!   • the recording has its session folder to itself → the folder (for a
//!     split session, the folder holds every part, so all parts follow);
//!   • it shares its folder (or lies in the library folder itself) → its
//!     files, `<stem>.…` → `<new>.…`.
//!
//! Move to Trash puts the whole session folder in the Trash when no other
//! recording lives in it, otherwise only the recording's files. Nothing is
//! deleted for good: Finder's Put Back restores it. The library folder
//! itself is never renamed or trashed, and a recording whose audio was
//! written in the last few seconds (ntakker is still recording it) is
//! left alone.
//!
//! 2026-11-22 (user decision): two actions change a recording itself.
//!   • Remove a track: the mic or the system track of a split recording,
//!     with the transcript of that channel, goes to the Trash; the
//!     recording keeps the other track.
//!   • Write silence: silenced ranges are written into the track's own
//!     file; the file as it was goes to the Trash.
//!
//! The `fileManager:` parameters are not ported (always the default one);
//! `now` is always given (Swift's default is `Date()`:
//! `ntakker_core::foundation::date::now()`).
//!
//! URL equality. Swift compares `recording.folder.standardizedFileURL` with
//! `libraryRoot.standardizedFileURL` as URLs; here the two standardized
//! paths are compared, so a difference only in a trailing slash is not seen.

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};

use apple_av::files;
use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, AnyError, date as nfdate};
use unicode_segmentation::UnicodeSegmentation;

use crate::cutting::channel_silence::ChannelSilence;
use crate::cutting::cut_plan::CutPlan;
use crate::cutting::recording_cut_exporter::AudioCutter;
use crate::foundation_ext as fx;
use crate::library::recording::{AudioTrack, AudioTrackRole, Recording};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::library::trash::Trash;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingFileOpsError {
    EmptyName,
    InvalidName(String),
    AlreadyExists(String),
    StillRecording(String),
    OutsideLibrary(String),
    NoTrack(String),
    OnlyTrack(String),
    NothingSilenced,
}

impl fmt::Display for RecordingFileOpsError {
    /// `errorDescription`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => write!(f, "The name can't be empty."),
            Self::InvalidName(n) => {
                write!(f, "“{n}” can't be used as a name: no “/” or “:”, and it can't start with a dot.")
            }
            Self::AlreadyExists(n) => write!(f, "“{n}” already exists in that folder."),
            Self::StillRecording(n) => write!(f, "“{n}” is still being recorded. Stop the recording first."),
            Self::OutsideLibrary(n) => write!(f, "“{n}” is not inside the library folder."),
            Self::NoTrack(what) => write!(f, "This recording has no separate {what} track."),
            Self::OnlyTrack(what) => {
                write!(f, "The {what} track is the recording's only audio; move the recording to the Trash instead.")
            }
            Self::NothingSilenced => write!(f, "No range is silenced on a track this recording has."),
        }
    }
}

impl std::error::Error for RecordingFileOpsError {}

/// What renaming a recording renames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameTarget {
    /// The session folder (holds only this recording, or its parts).
    Folder(PathBuf),
    /// The recording's own files.
    Files,
}

pub struct RecordingFileOps;

impl RecordingFileOps {
    /// Audio written this recently means ntakker is still recording.
    pub const ACTIVE_WRITE_WINDOW: f64 = 10.0;

    /// What renaming `recording` renames.
    pub fn rename_target(recording: &Recording, library_root: &Path) -> RenameTarget {
        let folder = files::standardized_file_url(&recording.folder);
        if !recording.shares_folder
            && folder != files::standardized_file_url(library_root)
            && Self::is_inside(&folder, library_root)
        {
            return RenameTarget::Folder(recording.folder.clone());
        }
        RenameTarget::Files
    }

    /// The name the rename starts from (and replaces).
    pub fn current_name(recording: &Recording, library_root: &Path) -> String {
        match Self::rename_target(recording, library_root) {
            RenameTarget::Folder(url) => fx::last_path_component(&url),
            RenameTarget::Files => recording.stem.clone(),
        }
    }

    /// The files that belong to `recording` (see the header).
    pub fn files(recording: &Recording) -> Vec<PathBuf> {
        let own = format!("{}.", recording.stem);
        let others: Vec<String> = RecordingLibraryScanner::recordings_in_folder(&recording.folder)
            .into_iter()
            .map(|r| r.stem)
            .filter(|s| !nf::string_equal(s, &recording.stem) && fx::has_prefix(s, &own))
            .collect();
        let names = files::contents_of_directory_names(&recording.folder).unwrap_or_default();
        let mut mine: Vec<String> = names
            .into_iter()
            .filter(|n| fx::has_prefix(n, &own))
            .filter(|n| !others.iter().any(|o| fx::has_prefix(n, &format!("{o}."))))
            .collect();
        mine.sort_by(|a, b| fx::string_compare(a, b));
        mine.iter().map(|n| fx::appending_path_component(&recording.folder, n)).collect()
    }

    /// Rename `recording` to `newName`. Returns the folder and stem it
    /// has afterwards (unchanged when the name is unchanged).
    pub fn rename(
        recording: &Recording,
        new_name: &str,
        library_root: &Path,
        now: Timestamp,
    ) -> Result<(PathBuf, String), AnyError> {
        let name = nf::trimming_whitespaces_and_newlines(new_name);
        if name.is_empty() {
            return Err(RecordingFileOpsError::EmptyName.into());
        }
        if name.graphemes(true).any(|g| g == "/" || g == ":") || fx::has_prefix(name, ".") {
            return Err(RecordingFileOpsError::InvalidName(name.to_string()).into());
        }
        if !Self::is_inside(&recording.folder, library_root) {
            return Err(RecordingFileOpsError::OutsideLibrary(recording.display_name()).into());
        }
        Self::ensure_not_recording(recording, now)?;

        match Self::rename_target(recording, library_root) {
            RenameTarget::Folder(folder) => {
                let folder_name = fx::last_path_component(&folder);
                if nf::string_equal(name, &folder_name) {
                    return Ok((recording.folder.clone(), recording.stem.clone()));
                }
                let dest = fx::appending_path_component(&nf::deleting_last_path_component(&folder), name);
                // A case-only change ("meeting" → "Meeting") is the same
                // path on a case-insensitive volume, not a clash.
                if files::file_exists(&dest)
                    && !nf::string_equal(&fx::lowercased(name), &fx::lowercased(&folder_name))
                {
                    return Err(RecordingFileOpsError::AlreadyExists(name.to_string()).into());
                }
                files::move_item(&folder, &dest)?;
                Ok((dest, recording.stem.clone()))
            }
            RenameTarget::Files => {
                if nf::string_equal(name, &recording.stem) {
                    return Ok((recording.folder.clone(), recording.stem.clone()));
                }
                let stem_count = nf::character_count(&recording.stem);
                let moves: Vec<(PathBuf, PathBuf)> = Self::files(recording)
                    .into_iter()
                    .map(|src| {
                        let last = fx::last_path_component(&src);
                        let rest = fx::drop_first(&last, stem_count);
                        let dest = fx::appending_path_component(&recording.folder, &format!("{name}{rest}"));
                        (src, dest)
                    })
                    .collect();
                let key = |p: &Path| nf::canonical_key(&fx::lowercased(&fx::last_path_component(p)));
                let sources: HashSet<String> = moves.iter().map(|m| key(&m.0)).collect();
                if let Some(clash) = moves.iter().find(|m| files::file_exists(&m.1) && !sources.contains(&key(&m.1))) {
                    return Err(RecordingFileOpsError::AlreadyExists(fx::last_path_component(&clash.1)).into());
                }
                // All or nothing: undo the moves made so far on a failure.
                let mut done: Vec<&(PathBuf, PathBuf)> = Vec::new();
                for m in &moves {
                    if let Err(error) = files::move_item(&m.0, &m.1) {
                        for d in done.iter().rev() {
                            let _ = files::move_item(&d.1, &d.0);
                        }
                        return Err(error.into());
                    }
                    done.push(m);
                }
                Ok((recording.folder.clone(), name.to_string()))
            }
        }
    }

    /// What moving `recording` to the Trash moves: its session folder
    /// when nothing else lives there, otherwise its files.
    pub fn trash_items(recording: &Recording, library_root: &Path) -> Vec<PathBuf> {
        let folder = files::standardized_file_url(&recording.folder);
        let mine = Self::files(recording);
        let others_is_empty = !RecordingLibraryScanner::recordings_in_folder(&recording.folder)
            .iter()
            .any(|r| !nf::string_equal(&r.stem, &recording.stem));
        if others_is_empty
            && folder != files::standardized_file_url(library_root)
            && Self::is_inside(&folder, library_root)
        {
            return vec![recording.folder.clone()];
        }
        mine
    }

    /// Move `recording` to the Trash. Returns where each item went.
    pub fn move_to_trash(recording: &Recording, library_root: &Path, now: Timestamp) -> Result<Vec<PathBuf>, AnyError> {
        if !Self::is_inside(&recording.folder, library_root) {
            return Err(RecordingFileOpsError::OutsideLibrary(recording.display_name()).into());
        }
        Self::ensure_not_recording(recording, now)?;
        let mut trashed = Vec::new();
        for item in Self::trash_items(recording, library_root) {
            trashed.push(Trash::move_(&item)?);
        }
        Ok(trashed)
    }

    /// What removing the `role` track removes: its audio file and the
    /// transcript of that channel (`<stem>.<role>.transcript.jsonl`, with
    /// its `.orig` backup). Lines of that channel in other transcripts stay.
    pub fn track_items(role: AudioTrackRole, recording: &Recording) -> Vec<PathBuf> {
        let mut items: Vec<PathBuf> =
            recording.tracks.iter().filter(|t| t.role == role).map(|t| t.url.clone()).collect();
        let transcript = format!("{}.{}.transcript.jsonl", recording.stem, role.file_token());
        let backup = format!("{transcript}.orig");
        items.extend(Self::files(recording).into_iter().filter(|f| {
            let last = fx::last_path_component(f);
            nf::string_equal(&last, &transcript) || nf::string_equal(&last, &backup)
        }));
        items
    }

    /// Move the `role` track of `recording` (and that channel's
    /// transcript) to the Trash. The recording must keep another track.
    /// Returns where each item went.
    pub fn remove_track(
        role: AudioTrackRole,
        recording: &Recording,
        library_root: &Path,
        now: Timestamp,
    ) -> Result<Vec<PathBuf>, AnyError> {
        if !Self::is_inside(&recording.folder, library_root) {
            return Err(RecordingFileOpsError::OutsideLibrary(recording.display_name()).into());
        }
        if !recording.tracks.iter().any(|t| t.role == role) {
            return Err(RecordingFileOpsError::NoTrack(role.file_token().to_string()).into());
        }
        if !recording.tracks.iter().any(|t| t.role != role) {
            return Err(RecordingFileOpsError::OnlyTrack(role.file_token().to_string()).into());
        }
        Self::ensure_not_recording(recording, now)?;
        let mut trashed = Vec::new();
        for item in Self::track_items(role, recording) {
            trashed.push(Trash::move_(&item)?);
        }
        Ok(trashed)
    }

    /// Write `silence` into the recording's own track files: each track
    /// with silenced ranges is rewritten (same format, same length, same
    /// creation date) and the file as it was goes to the Trash. Every
    /// track is rewritten before any is replaced, so a failure leaves the
    /// recording as it was. Returns where the old files went.
    pub fn write_silence(
        silence: &ChannelSilence,
        recording: &Recording,
        library_root: &Path,
        now: Timestamp,
        progress: &mut dyn FnMut(f64),
    ) -> Result<Vec<PathBuf>, AnyError> {
        if !Self::is_inside(&recording.folder, library_root) {
            return Err(RecordingFileOpsError::OutsideLibrary(recording.display_name()).into());
        }
        let work: Vec<&AudioTrack> = recording.tracks.iter().filter(|t| !silence.ranges(t.role).is_empty()).collect();
        if work.is_empty() {
            return Err(RecordingFileOpsError::NothingSilenced.into());
        }
        Self::ensure_not_recording(recording, now)?;

        let mut rewritten: Vec<(&AudioTrack, PathBuf)> = Vec::new();
        let rewrite = (|| -> Result<(), AnyError> {
            for (i, track) in work.iter().enumerate() {
                // Hidden, so a scan in between does not see a new recording.
                let temp = fx::appending_path_component(
                    &recording.folder,
                    &format!(".silencing-{}", fx::last_path_component(&track.url)),
                );
                let _ = files::remove_item(&temp);
                rewritten.push((track, temp.clone()));
                let length = AudioCutter::duration(&track.url)?;
                AudioCutter::cut(&track.url, &temp, &CutPlan::new(&[], length + 1.0), silence.ranges(track.role), &mut |p| {
                    progress((i as f64 + p) / work.len() as f64)
                })?;
                // `RecordingLibraryScanner.creationDate(track.url)`, kept as the `Date` it is.
                if let Some(created) = files::creation_date(&track.url) {
                    let _ = files::set_creation_date(&temp, created);
                }
            }
            Ok(())
        })();
        if let Err(error) = rewrite {
            for (_, temp) in &rewritten {
                let _ = files::remove_item(temp);
            }
            return Err(error);
        }
        let mut trashed: Vec<PathBuf> = Vec::new();
        for (track, temp) in &rewritten {
            trashed.push(Trash::move_(&track.url)?);
            files::move_item(temp, &track.url)?;
        }
        progress(1.0);
        Ok(trashed)
    }

    /// Throws when an audio file of `recording` was written in the last
    /// `activeWriteWindow` seconds.
    pub fn ensure_not_recording(recording: &Recording, now: Timestamp) -> Result<(), RecordingFileOpsError> {
        let now = nfdate::time_interval_since_reference_date(now);
        for track in &recording.tracks {
            if let Some(modified) = files::modification_date(&track.url)
                && now - modified.since_reference_date < Self::ACTIVE_WRITE_WINDOW
            {
                return Err(RecordingFileOpsError::StillRecording(recording.display_name()));
            }
        }
        Ok(())
    }

    pub fn is_inside(url: &Path, root: &Path) -> bool {
        let path = nf::path_string(&files::resolving_symlinks_in_path(files::standardized_file_url(url)));
        let root_path = nf::path_string(&files::resolving_symlinks_in_path(files::standardized_file_url(root)));
        let with_slash = if fx::has_suffix(&root_path, "/") { root_path.clone() } else { format!("{root_path}/") };
        nf::string_equal(&path, &root_path) || fx::has_prefix(&path, &with_slash)
    }
}
