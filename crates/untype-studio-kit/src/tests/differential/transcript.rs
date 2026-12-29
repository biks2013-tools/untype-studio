//! `swiftref kit-transcript`: segment placement, the entries of a
//! transcript, cut plans, retiming, silence ranges and gains, and
//! `TranscriptDocument` on files.

use std::path::Path;

use ntakker_core::foundation::Uuid;
use ntakker_core::{RawRepresentable, SourceTag, TranscriptSegment};
use serde_json::{Value, json};

use super::{Diff, Work, arr, bits, bits32, date_bits, date_from_bits, from_bits, opt_bits, reference, s};
use crate::cutting::channel_silence::{ChannelSilence, SilenceGain};
use crate::cutting::cut_plan::{CutPlan, CutRange, TranscriptRetimer};
use crate::library::recording::{AudioTrackRole, TranscriptFile};
use crate::test_support::StudioFixtures;
use crate::transcript::transcript_document::{SegmentTiming, TranscriptDocument, TranscriptEntry};

fn opt(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

/// A segment from what `Kit1.echo` wrote.
pub(super) fn segment(v: &Value) -> TranscriptSegment {
    let mut seg = TranscriptSegment::new(
        date_from_bits(&v["ts"]),
        s(&v["text"]),
        SourceTag::from_raw_value(s(&v["source"])).expect("source"),
    );
    seg.id = Uuid::from_uuid_string(s(&v["id"])).expect("uuid");
    seg.model = opt(&v["model"]);
    seg.duration_sec = v["duration"].as_str().map(|_| from_bits(&v["duration"]));
    seg.language = opt(&v["language"]);
    seg.speaker = opt(&v["speaker"]);
    seg
}

pub(super) fn echo(seg: &TranscriptSegment) -> Value {
    json!({
        "id": seg.id.to_string(), "ts": date_bits(seg.timestamp), "text": seg.text, "source": seg.source.raw_value(),
        "model": seg.model, "duration": opt_bits(seg.duration_sec), "language": seg.language, "speaker": seg.speaker,
    })
}

fn ranges(v: &Value) -> Vec<CutRange> {
    arr(v).iter().map(|p| CutRange::new(from_bits(&p[0]), from_bits(&p[1]))).collect()
}

fn dump(ranges: &[CutRange]) -> Value {
    json!(ranges.iter().map(|r| [bits(r.start), bits(r.end)]).collect::<Vec<_>>())
}

fn plan(v: &Value) -> CutPlan {
    CutPlan::new(&ranges(&v["ranges"]), from_bits(&v["duration"]))
}

fn floats(v: &Value) -> Vec<f32> {
    s(v).split(' ').filter(|x| !x.is_empty()).map(|x| f32::from_bits(u32::from_str_radix(x, 16).unwrap())).collect()
}

fn joined(samples: &[f32]) -> String {
    samples.iter().map(|x| bits32(*x)).collect::<Vec<_>>().join(" ")
}

/// A transcript file as its lines, each one parsed (Swift writes the
/// members of a line in no fixed order).
fn lines(text: &str) -> Value {
    json!(
        text.split('\n')
            .map(|line| serde_json::from_str::<Value>(line).unwrap_or_else(|_| Value::String(line.to_string())))
            .collect::<Vec<_>>()
    )
}

fn snapshot(folder: &Path, doc: Option<&TranscriptDocument>) -> Value {
    let mut names: Vec<String> =
        std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    let files: serde_json::Map<String, Value> = names
        .iter()
        .map(|n| (n.clone(), lines(&String::from_utf8(std::fs::read(folder.join(n)).unwrap()).unwrap())))
        .collect();
    let mut out = json!({"names": names, "files": files});
    if let Some(doc) = doc {
        out["is_dirty"] = json!(doc.is_dirty());
        out["segments"] = json!(doc.segments().iter().map(echo).collect::<Vec<_>>());
    }
    out
}

/// What Swift's snapshot says, with the files as parsed lines.
fn expected_snapshot(step: &Value) -> Value {
    let files: serde_json::Map<String, Value> =
        step["files"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), lines(s(v)))).collect();
    let mut out = json!({"names": step["names"], "files": files});
    if !step["is_dirty"].is_null() {
        out["is_dirty"] = step["is_dirty"].clone();
        out["segments"] = step["segments"].clone();
    }
    out
}

#[test]
fn transcript() {
    let swift = reference("kit-transcript", "transcript", "transcript", Work::Dir, &[]);
    let dir = StudioFixtures::temp_dir("differential-transcript");
    let mut d = Diff::default();

    for (i, c) in arr(&swift["placements"]).iter().enumerate() {
        let (start, end) = SegmentTiming::placement(
            &segment(&c["segment"]),
            date_from_bits(&c["audio_start"]),
            c["exact"].as_bool().unwrap(),
            from_bits(&c["sync"]),
        );
        d.eq(|| format!("placement {i}"), json!([bits(start), bits(end)]), json!([c["start"], c["end"]]));
    }

    for (i, c) in arr(&swift["entries"]).iter().enumerate() {
        let doc = TranscriptDocument::new(
            TranscriptFile::new("/x/r.transcript.jsonl", ""),
            arr(&c["segments"]).iter().map(segment).collect(),
        );
        let entries = doc.entries(date_from_bits(&c["audio_start"]), c["exact"].as_bool().unwrap(), from_bits(&c["sync"]));
        let out: Vec<Value> = entries
            .iter()
            .map(|e| json!({"id": e.id().to_string(), "start": bits(e.start), "end": bits(e.end)}))
            .collect();
        d.eq(|| format!("entries {i}"), json!(out), c["out"].clone());
    }

    for (i, c) in arr(&swift["plans"]).iter().enumerate() {
        let p = plan(&c["in"]);
        let probes: Vec<f64> = arr(&c["probes"]).iter().map(from_bits).collect();
        d.eq(|| format!("plan {i} duration"), json!(bits(p.duration())), c["duration"].clone());
        d.eq(|| format!("plan {i} ranges"), dump(p.ranges()), c["ranges"].clone());
        d.eq(|| format!("plan {i} ids"), json!(p.ranges().iter().map(CutRange::id).collect::<Vec<_>>()), c["ids"].clone());
        d.eq(|| format!("plan {i} kept"), dump(&p.kept_ranges()), c["kept"].clone());
        d.eq(|| format!("plan {i} removed"), json!(bits(p.removed_duration())), c["removed_duration"].clone());
        d.eq(|| format!("plan {i} result"), json!(bits(p.result_duration())), c["result_duration"].clone());
        d.eq(|| format!("plan {i} map"), json!(probes.iter().map(|t| bits(p.map(*t))).collect::<Vec<_>>()), c["map"].clone());
        d.eq(
            || format!("plan {i} is_removed"),
            json!(probes.iter().map(|t| p.is_removed(*t)).collect::<Vec<_>>()),
            c["is_removed"].clone(),
        );
    }

    for (i, c) in arr(&swift["retime"]).iter().enumerate() {
        let entries: Vec<TranscriptEntry> = arr(&c["entries"])
            .iter()
            .map(|e| TranscriptEntry::new(segment(&e["segment"]), from_bits(&e["start"]), from_bits(&e["end"]), "/x/r.transcript.jsonl"))
            .collect();
        let out: Vec<Value> = TranscriptRetimer::retime(&entries, &plan(&c["plan"]), date_from_bits(&c["audio_start"]))
            .iter()
            .map(|seg| {
                let mut e = echo(seg);
                e["last_updated"] = json!(date_bits(seg.last_updated));
                e
            })
            .collect();
        d.eq(|| format!("retime {i}"), json!(out), c["out"].clone());
    }

    for (i, c) in arr(&swift["gain"]).iter().enumerate() {
        let (r, rate) = (ranges(&c["ranges"]), from_bits(&c["rate"]));
        let out: Vec<String> =
            arr(&c["frames"]).iter().map(|f| bits32(SilenceGain::gain(f.as_i64().unwrap(), &r, rate))).collect();
        d.eq(|| format!("gain {i}"), json!(out), c["out"].clone());
    }

    for (i, c) in arr(&swift["apply"]).iter().enumerate() {
        let (r, rate, start) = (ranges(&c["ranges"]), from_bits(&c["rate"]), c["start_frame"].as_i64().unwrap());
        let mut channels: Vec<Vec<f32>> = arr(&c["in"]).iter().map(floats).collect();
        // One channel at a time, on a slice…
        let mut single = channels.clone();
        for channel in &mut single {
            SilenceGain::apply(&r, channel, start, rate);
        }
        // …and all of them at once.
        SilenceGain::apply_channels(&r, &mut channels, start, rate);
        d.eq(|| format!("apply {i}"), json!(channels.iter().map(|c| joined(c)).collect::<Vec<_>>()), c["out"].clone());
        d.eq(|| format!("apply {i}, by channel"), json!(single.iter().map(|c| joined(c)).collect::<Vec<_>>()), c["out"].clone());
    }

    for (i, c) in arr(&swift["silence"]).iter().enumerate() {
        let duration = from_bits(&c["duration"]);
        let mut silence = ChannelSilence::new();
        for (n, step) in arr(&c["steps"]).iter().enumerate() {
            let op = arr(&step["op"]);
            let role = || AudioTrackRole::from_raw_value(s(&op[1])).expect("role");
            let range = || CutRange::new(from_bits(&op[2]), from_bits(&op[3]));
            match s(&op[0]) {
                "start" => {}
                "add" => silence.add(range(), role(), duration),
                "remove" => silence.remove(range(), role()),
                "clear" => silence.clear(),
                other => panic!("silence op {other}"),
            }
            let mut state = json!({"is_empty": silence.is_empty()});
            for role in AudioTrackRole::ALL_CASES {
                state[role.raw_value()] = dump(silence.ranges(role));
                state[format!("{}_silenced", role.raw_value())] = json!(bits(silence.silenced_duration(role)));
            }
            d.eq(|| format!("silence {i} step {n} {:?}", step["op"]), state, step["state"].clone());
        }
    }

    for (i, c) in arr(&swift["documents"]).iter().enumerate() {
        let folder = dir.join(format!("doc-{i}"));
        std::fs::create_dir_all(&folder).unwrap();
        let url = folder.join("r.transcript.jsonl");
        let mut doc: Option<TranscriptDocument> = None;
        for (n, step) in arr(&c["steps"]).iter().enumerate() {
            let op = &step["op"];
            match s(&op["op"]) {
                "write" => {
                    let segs: Vec<TranscriptSegment> = arr(&op["segments"]).iter().map(segment).collect();
                    TranscriptDocument::write(&segs, &url, op["keeping_backup"].as_bool().unwrap()).unwrap();
                }
                "raw" => std::fs::write(&url, s(&op["text"])).unwrap(),
                "load" => doc = Some(TranscriptDocument::load(TranscriptFile::new(&url, ""))),
                "update" => {
                    let id = Uuid::from_uuid_string(s(&op["id"])).unwrap();
                    let result = doc.as_mut().unwrap().update_text(id, s(&op["text"]));
                    d.eq(|| format!("document {i} step {n} update"), json!(result), op["result"].clone());
                }
                "save" => doc.as_mut().unwrap().save().unwrap(),
                other => panic!("document op {other}"),
            }
            d.eq(|| format!("document {i} step {n} {}", op["op"]), snapshot(&folder, doc.as_ref()), expected_snapshot(step));
        }
    }
    d.finish(150);
}
