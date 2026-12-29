//! Port of `Sources/UntypeStudioKit/Library/RecordingLibraryScanner.swift`.
//!
//! Walks a library folder and groups its files into `Recording`s (see
//! `recording.rs` for the naming rules). Pure file-system read: it
//! never opens an audio file, so a library of a few hundred recordings
//! scans in milliseconds.
//!
//! The `fileManager:` parameters of the Swift functions are not ported:
//! every call site passes `FileManager.default`.
//!
//! Order. Swift groups a folder's files in dictionaries, whose order
//! changes from run to run, so the order of the recordings of one folder
//! (and of recordings with the same creation date in `scan`) is not
//! defined there. Here it is the order in which the stems first appear
//! among the folder's files.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use apple_av::files;
use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, date as nfdate, parse_int};

use crate::foundation_ext as fx;
use crate::library::recording::{AudioTrack, AudioTrackRole, Recording, RecordingKind, TranscriptFile};

pub struct RecordingLibraryScanner;

/// `Date.distantPast`.
pub(crate) fn distant_past() -> Timestamp {
    nfdate::from_time_interval_since_reference_date(-63_114_076_800.0)
}

impl RecordingLibraryScanner {
    pub const AUDIO_EXTENSIONS: [&'static str; 3] = ["m4a", "wav", "caf"];
    pub(crate) const TRANSCRIPT_SUFFIX: &'static str = ".transcript.jsonl";
    /// Session-folder files written by ntakker's Save.
    pub(crate) const SESSION_NOTES: [&'static str; 2] = ["transcript.md", "qa.md"];
    /// Folder depth searched below the library root.
    pub const MAX_DEPTH: usize = 4;

    /// All recordings under `root`, newest first.
    pub fn scan(root: &Path) -> Vec<Recording> {
        let mut out = Vec::new();
        Self::scan_directory(root, 0, &mut out);
        // Stable, as Swift's sort is.
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        out
    }

    /// The recordings of one folder (not recursive).
    pub fn recordings_in_folder(folder: &Path) -> Vec<Recording> {
        let entries = files::contents_of_directory(folder, true, false).unwrap_or_default();
        let files: Vec<PathBuf> = entries.into_iter().filter(|e| !Self::is_directory(e)).collect();
        Self::group(&files, folder)
    }

    fn scan_directory(dir: &Path, depth: usize, out: &mut Vec<Recording>) {
        let entries = Self::contents(dir);
        let mut files: Vec<PathBuf> = Vec::new();
        for entry in entries {
            if Self::is_directory(&entry) {
                if depth < Self::MAX_DEPTH && fx::path_extension(&entry) != "app" {
                    Self::scan_directory(&entry, depth + 1, out);
                }
            } else {
                files.push(entry);
            }
        }
        out.extend(Self::group(&files, dir));
    }

    /// The entries of a folder. A link to a folder cannot be listed itself
    /// (FileManager does not follow it), so its target is listed and the
    /// entries are given back through the link's path.
    pub(crate) fn contents(dir: &Path) -> Vec<PathBuf> {
        if fx::resource_values(dir).map(|v| v.is_symbolic_link) != Some(true) {
            return files::contents_of_directory(dir, true, true).unwrap_or_default();
        }
        let target = files::resolving_symlinks_in_path(dir);
        files::contents_of_directory(&target, true, true)
            .unwrap_or_default()
            .iter()
            .map(|e| fx::appending_path_component(dir, &fx::last_path_component(e)))
            .collect()
    }

    /// Group the files of one folder into recordings.
    pub(crate) fn group(files: &[PathBuf], folder: &Path) -> Vec<Recording> {
        // `[String: [AudioTrack]]`: Swift strings are equal when canonically
        // equivalent; the key that stays is the first one seen.
        let mut tracks_by_stem: Vec<(String, String, Vec<AudioTrack>)> = Vec::new();
        for file in files {
            if !Self::AUDIO_EXTENSIONS.contains(&fx::lowercased(&fx::path_extension(file)).as_str()) {
                continue;
            }
            let base = fx::last_path_component_deleting_extension(file);
            let (stem, role) = Self::split_role(&base);
            let key = nf::canonical_key(&stem);
            let track = AudioTrack { url: file.clone(), role };
            match tracks_by_stem.iter_mut().find(|e| e.0 == key) {
                Some(entry) => entry.2.push(track),
                None => tracks_by_stem.push((key, stem, vec![track])),
            }
        }
        if tracks_by_stem.is_empty() {
            return Vec::new();
        }

        // Longest stem first, so `x.part01` claims its transcripts
        // before `x` does.
        let mut stems: Vec<&str> = tracks_by_stem.iter().map(|e| e.1.as_str()).collect();
        stems.sort_by(|a, b| nf::character_count(b).cmp(&nf::character_count(a)));
        let mut transcripts_by_stem: Vec<(String, Vec<TranscriptFile>)> = Vec::new();
        let suffix_count = nf::character_count(Self::TRANSCRIPT_SUFFIX);
        for file in files {
            let name = fx::last_path_component(file);
            if !fx::has_suffix(&name, Self::TRANSCRIPT_SUFFIX) {
                continue;
            }
            let prefix = fx::drop_last(&name, suffix_count);
            let Some(stem) = stems
                .iter()
                .find(|s| nf::string_equal(prefix, s) || fx::has_prefix(prefix, &format!("{s}.")))
            else {
                continue;
            };
            let label = if nf::string_equal(prefix, stem) {
                String::new()
            } else {
                fx::drop_first(prefix, nf::character_count(stem) + 1).to_string()
            };
            // `x.part01.transcript.jsonl` with no `x.part01` audio is not `x`'s.
            if nf::split_character(&label, ".", true).first().map(|t| Self::is_part_token(t)) == Some(true) {
                continue;
            }
            let key = nf::canonical_key(stem);
            let transcript = TranscriptFile { url: file.clone(), label };
            match transcripts_by_stem.iter_mut().find(|e| e.0 == key) {
                Some(entry) => entry.1.push(transcript),
                None => transcripts_by_stem.push((key, vec![transcript])),
            }
        }

        let names: HashSet<String> = files.iter().map(|f| nf::canonical_key(&fx::last_path_component(f))).collect();
        let has_name = |name: &str| names.contains(&nf::canonical_key(name));
        let notes: Vec<PathBuf> = Self::SESSION_NOTES
            .iter()
            .filter(|n| has_name(n))
            .map(|n| fx::appending_path_component(folder, n))
            .collect();

        // Stems without their `.partNN`: one base means the folder is a
        // single recording's session folder.
        let bases: HashSet<String> = tracks_by_stem
            .iter()
            .map(|(_, stem, _)| {
                if let Some(last) = nf::split_character(stem, ".", true).last()
                    && Self::is_part_token(last)
                {
                    return nf::canonical_key(fx::drop_last(stem, nf::character_count(last) + 1));
                }
                nf::canonical_key(stem)
            })
            .collect();

        tracks_by_stem
            .iter()
            .map(|(key, stem, tracks)| {
                let mut ordered = tracks.clone();
                ordered.sort_by_key(|t| Self::order(t.role));
                let mut transcripts =
                    transcripts_by_stem.iter().find(|e| &e.0 == key).map(|e| e.1.clone()).unwrap_or_default();
                transcripts.sort_by(|a, b| fx::string_compare(&Self::transcript_order(a), &Self::transcript_order(b)));
                let mut attachments: Vec<PathBuf> = Vec::new();
                // untype's video digest (plan-080 of untype) sits beside the recording it was made from.
                for suffix in
                    ["minutes.md", "mic.minutes.md", "system.minutes.md", "studio-qa.md", "digest.html", "digest.docx"]
                {
                    let name = format!("{stem}.{suffix}");
                    if has_name(&name) {
                        attachments.push(fx::appending_path_component(folder, &name));
                    }
                }
                attachments.extend(notes.iter().cloned());
                let created = ordered
                    .iter()
                    .filter_map(|t| Self::creation_date(&t.url))
                    .min()
                    .unwrap_or_else(distant_past);
                let size = ordered.iter().fold(0i64, |acc, t| acc + Self::file_size(&t.url));
                Recording {
                    folder: folder.to_path_buf(),
                    stem: stem.clone(),
                    tracks: ordered,
                    transcripts,
                    attachments,
                    created_at: created,
                    byte_size: size,
                    shares_folder: bases.len() > 1,
                    kind: if has_name(&format!("{stem}.video.json")) { RecordingKind::Video } else { RecordingKind::Meeting },
                }
            })
            .collect()
    }

    /// `name.mic` → (`name`, .microphone); `name.system` → (`name`, .system).
    pub(crate) fn split_role(base: &str) -> (String, AudioTrackRole) {
        if fx::has_suffix(base, ".mic") {
            return (fx::drop_last(base, 4).to_string(), AudioTrackRole::Microphone);
        }
        if fx::has_suffix(base, ".system") {
            return (fx::drop_last(base, 7).to_string(), AudioTrackRole::System);
        }
        (base.to_string(), AudioTrackRole::Mixed)
    }

    pub(crate) fn is_part_token(token: &str) -> bool {
        nf::character_count(token) == 6 && fx::has_prefix(token, "part") && parse_int(fx::drop_first(token, 4)).is_some()
    }

    fn order(role: AudioTrackRole) -> i32 {
        match role {
            AudioTrackRole::Mixed => 0,
            AudioTrackRole::Microphone => 1,
            AudioTrackRole::System => 2,
        }
    }

    fn transcript_order(t: &TranscriptFile) -> String {
        match t.label.as_str() {
            "" => "0".to_string(),
            "microphone" => "1".to_string(),
            "system" => "2".to_string(),
            label => format!("3{label}"),
        }
    }

    /// A folder, or a link to one: a library can hold a link to a folder kept
    /// elsewhere (untype's video digests in iCloud Drive, linked as
    /// `<library>/Videos`). The path through the link is kept, so the
    /// recordings in it stay inside the library for renaming and the Trash.
    fn is_directory(url: &Path) -> bool {
        let Some(values) = fx::resource_values(url) else { return false };
        if values.is_directory {
            return true;
        }
        if !values.is_symbolic_link {
            return false;
        }
        fx::resource_values(&files::resolving_symlinks_in_path(url)).map(|v| v.is_directory) == Some(true)
    }

    pub(crate) fn creation_date(url: &Path) -> Option<Timestamp> {
        files::creation_date(url).map(|d| nfdate::from_time_interval_since_reference_date(d.since_reference_date))
    }

    fn file_size(url: &Path) -> i64 {
        fx::resource_values(url).and_then(|v| v.file_size).unwrap_or(0)
    }
}
