//! `swiftref kit-search`: `TranscriptSearchIndex` on a library built from
//! the description the Swift side built its own from (scanned, indexed and
//! searched).

use apple_av::files::{self, FileDate};
use ntakker_core::TranscriptSegment;
use ntakker_core::foundation as nf;
use serde_json::{Value, json};

use super::transcript::segment;
use super::{Diff, Work, arr, bits, date_bits, from_bits, reference, s};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::search::transcript_search_index::{SearchHit, TranscriptSearchIndex};
use crate::test_support::StudioFixtures;
use crate::transcript::transcript_document::TranscriptDocument;

#[test]
fn search() {
    let swift = reference("kit-search", "search", "search", Work::Dir, &[]);
    // The folder by its real path, as the Swift side was given it (`/var` is a link).
    let dir = std::fs::canonicalize(StudioFixtures::temp_dir("differential-search")).unwrap();
    let mut d = Diff::default();

    for c in arr(&swift["recordings"]) {
        let audio = dir.join(s(&c["path"]));
        let folder = audio.parent().unwrap();
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(&audio, b"").unwrap();
        for t in arr(&c["transcripts"]) {
            let segs: Vec<TranscriptSegment> = arr(&t["segments"]).iter().map(segment).collect();
            TranscriptDocument::write(&segs, &folder.join(s(&t["name"])), false).unwrap();
        }
        if let Some(metadata) = c["metadata"].as_str() {
            std::fs::write(folder.join(format!("{}.studio.json", s(&c["stem"]))), metadata).unwrap();
        }
        files::set_creation_date(&audio, FileDate::from_reference_date(from_bits(&c["created"]))).unwrap();
    }

    let base = nf::path_string(&dir);
    let dump = |hits: Vec<SearchHit>| -> Value {
        json!(
            hits.iter()
                .map(|h| json!({
                    "id": h.id().replace(&base, "{dir}"),
                    "recording_id": h.recording_id.replace(&base, "{dir}"),
                    "recording_name": h.recording_name, "recorded_at": date_bits(h.recorded_at),
                    "transcript": nf::path_string(&h.transcript_url).replace(&base, "{dir}"),
                    "segment_id": h.segment_id.to_string(), "start": bits(h.start), "speaker": h.speaker, "text": h.text,
                }))
                .collect::<Vec<_>>()
        )
    };

    let index = TranscriptSearchIndex::new();
    index.update(&RecordingLibraryScanner::scan(&dir));
    d.eq(|| "line count".to_string(), json!(index.line_count()), swift["line_count"].clone());
    for c in arr(&swift["searches"]) {
        let query = s(&c["query"]);
        let limit = c["limit"].as_i64().unwrap_or(TranscriptSearchIndex::DEFAULT_LIMIT);
        d.eq(|| format!("search {query:?} limit {limit}"), dump(index.search(query, limit)), c["hits"].clone());
    }
    index.update(&[]);
    d.eq(|| "line count after an empty update".to_string(), json!(index.line_count()), swift["line_count_after_empty_update"].clone());
    d.finish(40);
}
