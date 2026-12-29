// swiftref kit-search — TranscriptSearchIndex on a library built from a
// description. See README.

import Foundation
import NtakkerCore
import UntypeStudioKit

let kitSearchSubcommand = Subcommand(
    name: "kit-search",
    summary: "TranscriptSearchIndex.update / search on recordings described in a JSON file",
    usage: "--dir <empty folder> <cases.json> <out.json>",
    run: runKitSearch
)

private func runKitSearch(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["dir"])
    let dir = try Kit1.emptyDirectory(try args.required("dir"))
    let files = try args.positionals(2, "cases.json out.json")
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")
    let fm = FileManager.default
    var echoed: [[String: Any]] = []
    for item in Kit1.array(cases["recordings"]) {
        let o = try Kit1.object(item, "recording")
        // `path`: the audio file, relative to the library (`a.m4a`, `session/rec.mic.m4a`).
        let path = try Kit1.string(o["path"], "recording.path")
        let audio = dir.appendingPathComponent(path)
        try fm.createDirectory(at: audio.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data().write(to: audio)
        let stem = try Kit1.string(o["stem"], "recording.stem")
        var e: [String: Any] = ["path": path, "stem": stem]
        var transcripts: [[String: Any]] = []
        for tItem in Kit1.array(o["transcripts"]) {
            let t = try Kit1.object(tItem, "recording.transcript")
            let name = try Kit1.string(t["name"], "transcript.name")
            let segs = try Kit1.array(t["segments"]).map { try Kit1.segment($0, "transcript.segment") }
            try TranscriptDocument.write(segs, to: audio.deletingLastPathComponent().appendingPathComponent(name))
            transcripts.append(["name": name, "segments": segs.map(Kit1.echo)])
        }
        e["transcripts"] = transcripts
        if let m = o["metadata"] as? String {
            try Data(m.utf8).write(to: audio.deletingLastPathComponent().appendingPathComponent("\(stem).studio.json"))
            e["metadata"] = m
        }
        let created = try Kit1.date(o["created"], "recording.created")
        try fm.setAttributes([.creationDate: created], ofItemAtPath: audio.path)
        e["created"] = Kit1.bits(created)
        echoed.append(e)
    }
    let queries = Kit1.strings(cases["queries"])
    let limits = Kit1.array(cases["limits"]).compactMap { ($0 as? NSNumber)?.intValue }
    let recordings = RecordingLibraryScanner.scan(root: dir)
    let base = dir.path
    let result: [String: Any] = try Kit1.runAsync {
        let index = TranscriptSearchIndex()
        await index.update(with: recordings)
        var out: [String: Any] = ["line_count": await index.lineCount]
        var searches: [[String: Any]] = []
        func dump(_ hits: [SearchHit]) -> [[String: Any]] {
            hits.map { h -> [String: Any] in
                [
                    "id": h.id.replacingOccurrences(of: base, with: "{dir}"),
                    "recording_id": h.recordingID.replacingOccurrences(of: base, with: "{dir}"),
                    "recording_name": h.recordingName, "recorded_at": Kit1.bits(h.recordedAt),
                    "transcript": h.transcriptURL.path.replacingOccurrences(of: base, with: "{dir}"),
                    "segment_id": h.segmentID.uuidString, "start": Kit1.bits(h.start), "speaker": h.speaker, "text": h.text,
                ]
            }
        }
        for q in queries {
            searches.append(["query": q, "hits": dump(await index.search(q))])
        }
        for limit in limits {
            for q in queries.prefix(3) {
                searches.append(["query": q, "limit": limit, "hits": dump(await index.search(q, limit: limit))])
            }
        }
        out["searches"] = searches
        await index.update(with: [])
        out["line_count_after_empty_update"] = await index.lineCount
        return out
    }
    var out = result
    out["recordings"] = echoed
    try Kit1.writeJSON(out, files[1])
}
