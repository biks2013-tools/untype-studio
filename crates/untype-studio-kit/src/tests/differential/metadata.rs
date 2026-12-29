//! `swiftref kit-metadata`: `StudioMetadata.load` and `save` on given file
//! contents (what is read, what is thrown, the bytes written), the modes of
//! the files written, and `LinkedMeeting` from calendar events.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::{Value, json};

use super::{Diff, Work, arr, bits, date_bits, opt_bits, reference, s};
use crate::calendar::calendar_event::CalendarDocument;
use crate::test_support::StudioFixtures;
use crate::transcript::studio_metadata::{DecodingErrorKind, LinkedMeeting, StudioMetadata, StudioMetadataError};

/// The fields of a metadata, as `echo` of the Swift command writes them.
fn echo(m: &StudioMetadata) -> Value {
    let meeting = match &m.meeting {
        None => Value::Null,
        Some(x) => json!({
            "id": x.id, "subject": x.subject, "start": date_bits(x.start), "end": date_bits(x.end),
            "organizer": x.organizer, "attendees": x.attendees, "location": x.location, "web_link": x.web_link,
        }),
    };
    json!({
        "version": m.version,
        "audio_start": m.audio_start.map(date_bits),
        "speaker_names": m.speaker_names,
        "sync_offset_sec": bits(m.sync_offset_sec),
        "exact_timing_transcripts": m.exact_timing_transcripts,
        "echo_delay_ms": opt_bits(m.echo_delay_ms),
        "meeting": meeting,
    })
}

fn kind(error: &StudioMetadataError) -> String {
    match error {
        StudioMetadataError::Decoding(DecodingErrorKind::TypeMismatch) => "DecodingError.typeMismatch".into(),
        StudioMetadataError::Decoding(DecodingErrorKind::ValueNotFound) => "DecodingError.valueNotFound".into(),
        StudioMetadataError::Decoding(DecodingErrorKind::KeyNotFound) => "DecodingError.keyNotFound".into(),
        StudioMetadataError::Decoding(DecodingErrorKind::DataCorrupted) => "DecodingError.dataCorrupted".into(),
        other => format!("{other:?}"),
    }
}

fn mode(url: &Path) -> u32 {
    std::fs::metadata(url).unwrap().permissions().mode() & 0o7777
}

fn text(url: &Path) -> String {
    String::from_utf8(std::fs::read(url).unwrap()).unwrap()
}

/// The bytes of a case: its text, or what `base64:` holds.
pub(super) fn contents(label: &str) -> Vec<u8> {
    match label.strip_prefix("base64:") {
        None => label.as_bytes().to_vec(),
        Some(b64) => {
            let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = Vec::new();
            let (mut acc, mut n) = (0u32, 0);
            for c in b64.bytes().filter(|c| *c != b'=') {
                acc = acc << 6 | table.iter().position(|t| *t == c).expect("base64") as u32;
                n += 6;
                if n >= 8 {
                    n -= 8;
                    out.push((acc >> n) as u8);
                }
            }
            out
        }
    }
}

#[test]
fn metadata() {
    let swift = reference("kit-metadata", "metadata", "metadata", Work::Dir, &[]);
    let dir = StudioFixtures::temp_dir("differential-metadata");
    let mut d = Diff::default();

    for (i, c) in arr(&swift["loads"]).iter().enumerate() {
        let label = s(&c["in"]);
        let url = dir.join(format!("load-{i}.studio.json"));
        std::fs::write(&url, contents(label)).unwrap();
        match StudioMetadata::load(&url) {
            Ok(m) => {
                d.eq(|| format!("load {label:?} fields"), echo(&m), c["fields"].clone());
                let saved = dir.join(format!("saved-{i}.studio.json"));
                m.save(&saved).unwrap();
                d.eq(|| format!("load {label:?} saved"), json!(text(&saved)), c["saved"].clone());
            }
            Err(error) => {
                d.eq(|| format!("load {label:?} error"), json!(kind(&error)), c["error"].clone());
                d.eq(|| format!("load {label:?} localized"), json!(error.to_string()), c["localized"].clone());
            }
        }
    }

    let missing = StudioMetadata::load(&dir.join("missing.studio.json")).unwrap();
    let missing_saved = dir.join("missing-saved.studio.json");
    missing.save(&missing_saved).unwrap();
    d.eq(
        || "missing".to_string(),
        json!({"fields": echo(&missing), "saved": text(&missing_saved), "equals_default": missing == StudioMetadata::default()}),
        swift["missing"].clone(),
    );

    // File modes: a new file; over a file with mode 0600; through a link.
    let fresh = dir.join("mode-fresh.studio.json");
    StudioMetadata::default().save(&fresh).unwrap();
    let tight = dir.join("mode-tight.studio.json");
    std::fs::write(&tight, "{}").unwrap();
    std::fs::set_permissions(&tight, std::fs::Permissions::from_mode(0o600)).unwrap();
    StudioMetadata::default().save(&tight).unwrap();
    let target = dir.join("mode-target.studio.json");
    std::fs::write(&target, "{}").unwrap();
    let link = dir.join("mode-link.studio.json");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    StudioMetadata { sync_offset_sec: 2.0, ..StudioMetadata::default() }.save(&link).unwrap();
    let mut leftovers: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('.'))
        .collect();
    leftovers.sort();
    d.eq(
        || "modes".to_string(),
        json!({
            "fresh": mode(&fresh), "over_0600": mode(&tight), "link_is_still_link": std::fs::read_link(&link).is_ok(),
            "link_target_text": text(&target), "leftovers": leftovers,
        }),
        swift["modes"].clone(),
    );

    // LinkedMeeting(CalendarEvent), from calendar documents.
    let mut by_document: Vec<(String, usize)> = Vec::new();
    for c in arr(&swift["linked"]) {
        let document = s(&c["document"]);
        let index = c["index"].as_u64().unwrap() as usize;
        let events = CalendarDocument::events(document.as_bytes()).unwrap();
        if index == 0 {
            by_document.push((document.to_string(), events.len()));
        }
        let mut m = StudioMetadata::default();
        m.speaker_names.insert("1".into(), "Anna".into());
        m.meeting = Some(LinkedMeeting::from_event(&events[index]));
        let url = dir.join(format!("linked-{}-{index}.studio.json", by_document.len()));
        m.save(&url).unwrap();
        let back = StudioMetadata::load(&url).unwrap();
        d.eq(|| format!("linked {index} of {document:?} fields"), echo(&m), c["fields"].clone());
        d.eq(|| format!("linked {index} of {document:?} saved"), json!(text(&url)), c["saved"].clone());
        d.eq(|| format!("linked {index} of {document:?} round trips"), json!(back == m), c["round_trips"].clone());
    }
    // Every event of a document made a row.
    for (document, count) in &by_document {
        let rows = arr(&swift["linked"]).iter().filter(|c| s(&c["document"]) == document).count();
        d.eq(|| format!("events of {document:?}"), *count, rows);
    }
    d.finish(150);
}
