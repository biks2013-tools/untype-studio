//! Port of `Sources/UntypeStudioKit/Search/TranscriptSearchIndex.swift`.
//!
//! Full-text search over every transcript in the library. Lines are
//! folded (case and diacritics, so "συμφωνία" finds "Συμφωνια") once at
//! index time; a query matches a line that contains every query word.
//! Transcripts are re-read only when their modification date changes.
//!
//! Swift's `actor` is a struct with its state behind a `Mutex`; the
//! `async` methods are blocking calls. Folding and "contains" are done by
//! Foundation itself (`NSString`), as in Swift.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, Uuid};

use crate::ask::studio_ask::StudioAsk;
use crate::foundation_ext as fx;
use crate::library::cloud::Cloud;
use crate::library::recording::{Recording, TranscriptFile};
use crate::library::recording_library_scanner::distant_past;
use crate::transcript::studio_metadata::StudioMetadata;
use crate::transcript::transcript_document::TranscriptDocument;

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub recording_id: String,
    pub recording_name: String,
    pub recorded_at: Timestamp,
    pub transcript_url: PathBuf,
    pub segment_id: Uuid,
    /// Seconds from the start of the audio.
    pub start: f64,
    pub speaker: String,
    pub text: String,
}

impl SearchHit {
    /// `"\(transcriptURL.path)#\(segmentID)"`.
    pub fn id(&self) -> String {
        format!("{}#{}", nf::path_string(&self.transcript_url), self.segment_id.uuid_string())
    }
}

#[derive(Debug, Clone)]
struct Line {
    segment_id: Uuid,
    start: f64,
    speaker: String,
    text: String,
    folded: String,
}

#[derive(Debug, Clone)]
struct Indexed {
    modified: Timestamp,
    recording_id: String,
    recording_name: String,
    recorded_at: Timestamp,
    lines: Vec<Line>,
}

#[derive(Debug, Default)]
pub struct TranscriptSearchIndex {
    by_transcript: Mutex<HashMap<PathBuf, Indexed>>,
    /// One pass over the library at a time. (Not the lock above: a search
    /// does not wait while files are read.)
    updating: Mutex<()>,
}

/// A transcript that is not indexed yet because it, or its recording's
/// `studio.json`, is in iCloud only.
#[derive(Debug, Clone)]
pub struct NotIndexed {
    pub recording: Recording,
    pub transcript: TranscriptFile,
}

impl TranscriptSearchIndex {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, Indexed>> {
        self.by_transcript.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn line_count(&self) -> usize {
        self.state().values().fold(0, |acc, i| acc + i.lines.len())
    }

    /// Bring the index in line with `recordings`: new and changed
    /// transcripts are read, removed ones dropped. Files in iCloud are
    /// waited for.
    pub fn update(&self, recordings: &[Recording]) {
        self.update_present(recordings, |_| false);
    }

    /// [`update`](Self::update) with the files that are on this Mac. Gives
    /// back the transcripts that are not: [`index`](Self::index) reads one
    /// when it has come.
    pub fn update_local(&self, recordings: &[Recording], cloud: &Cloud) -> Vec<NotIndexed> {
        self.update_present(recordings, |path| cloud.is_missing(path))
    }

    fn update_present(&self, recordings: &[Recording], is_missing: impl Fn(&Path) -> bool) -> Vec<NotIndexed> {
        let _one = self.updating.lock().unwrap_or_else(|e| e.into_inner());
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut missing = Vec::new();
        for rec in recordings {
            let metadata_url = rec.metadata_url();
            let meta = (!is_missing(&metadata_url)).then(|| StudioMetadata::load(&metadata_url).unwrap_or_default());
            for t in &rec.transcripts {
                seen.insert(t.url.clone());
                let modified = Self::modified(t);
                if self.state().get(&t.url).is_some_and(|existing| existing.modified == modified) {
                    continue;
                }
                match &meta {
                    Some(meta) if !is_missing(&t.url) => self.read(rec, t, meta, modified),
                    _ => missing.push(NotIndexed { recording: rec.clone(), transcript: t.clone() }),
                }
            }
        }
        self.state().retain(|url, _| seen.contains(url));
        missing
    }

    /// Read one transcript that has come since. (One that was removed
    /// meanwhile is left out.)
    pub fn index(&self, item: &NotIndexed) {
        if !nf::file_exists(&item.transcript.url) {
            return;
        }
        let meta = StudioMetadata::load(&item.recording.metadata_url()).unwrap_or_default();
        self.read(&item.recording, &item.transcript, &meta, Self::modified(&item.transcript));
    }

    fn modified(t: &TranscriptFile) -> Timestamp {
        fx::resource_values(&t.url).map(|v| v.content_modification_date).unwrap_or_else(distant_past)
    }

    fn read(&self, rec: &Recording, t: &TranscriptFile, meta: &StudioMetadata, modified: Timestamp) {
        let audio_start = meta.audio_start.unwrap_or(rec.created_at);
        let name = fx::last_path_component(&t.url);
        let exact = meta.exact_timing_transcripts.iter().any(|n| nf::string_equal(n, &name));
        let entries = TranscriptDocument::load(t.clone()).entries(audio_start, exact, meta.sync_offset_sec);
        let lines = entries
            .iter()
            .map(|e| Line {
                segment_id: e.segment.id,
                start: e.start,
                speaker: StudioAsk::speaker_label(&e.segment, meta),
                text: e.segment.text.clone(),
                folded: Self::fold(&e.segment.text),
            })
            .collect();
        let indexed = Indexed {
            modified,
            recording_id: rec.id(),
            recording_name: rec.display_name(),
            recorded_at: rec.created_at,
            lines,
        };
        self.state().insert(t.url.clone(), indexed);
    }

    /// `search(_:limit:)` with Swift's default limit.
    pub const DEFAULT_LIMIT: i64 = 500;

    /// Lines containing every word of `query`, newest recording first,
    /// in time order within a recording.
    pub fn search(&self, query: &str, limit: i64) -> Vec<SearchHit> {
        let folded = Self::fold(query);
        let words = fx::split_where(&folded, fx::character_is_whitespace);
        if words.is_empty() {
            return Vec::new();
        }
        let by_transcript = self.state();
        let mut hits: Vec<SearchHit> = Vec::new();
        let mut sorted: Vec<(&PathBuf, &Indexed)> = by_transcript.iter().collect();
        sorted.sort_by(|a, b| {
            if a.1.recorded_at != b.1.recorded_at {
                b.1.recorded_at.cmp(&a.1.recorded_at)
            } else {
                fx::string_compare(&nf::path_string(a.0), &nf::path_string(b.0))
            }
        });
        for (url, idx) in sorted {
            for line in idx.lines.iter().filter(|l| words.iter().all(|w| fx::contains(&l.folded, w))) {
                hits.push(SearchHit {
                    recording_id: idx.recording_id.clone(),
                    recording_name: idx.recording_name.clone(),
                    recorded_at: idx.recorded_at,
                    transcript_url: url.clone(),
                    segment_id: line.segment_id,
                    start: line.start,
                    speaker: line.speaker.clone(),
                    text: line.text.clone(),
                });
                if hits.len() as i64 >= limit {
                    return hits;
                }
            }
        }
        hits
    }

    /// Case- and diacritic-insensitive form used for matching.
    pub fn fold(s: &str) -> String {
        fx::folding_case_diacritic_width(s)
    }
}
