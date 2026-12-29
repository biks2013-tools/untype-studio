// swiftref kit-transcript — SegmentTiming, TranscriptDocument, CutPlan,
// TranscriptRetimer, ChannelSilence and SilenceGain. See README.

import Foundation
import NtakkerCore
import UntypeStudioKit

let kitTranscriptSubcommand = Subcommand(
    name: "kit-transcript",
    summary: "segment placement, transcript documents, cut plans, retiming and silence gain on a JSON file of cases",
    usage: "--dir <empty folder> <cases.json> <out.json>",
    run: runKitTranscript
)

private func plan(_ any: Any?, _ what: String) throws -> (CutPlan, [String: Any]) {
    let o = try Kit1.object(any, what)
    let ranges = try Kit1.ranges(o["ranges"], "\(what).ranges")
    let duration = try Kit1.double(o["duration"], "\(what).duration")
    let p = CutPlan(ranges: ranges, duration: duration)
    return (p, ["ranges": Kit1.dump(ranges), "duration": Kit1.bits(duration)])
}

private func runKitTranscript(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["dir"])
    let dir = try Kit1.emptyDirectory(try args.required("dir"))
    let files = try args.positionals(2, "cases.json out.json")
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")
    var out: [String: Any] = [:]
    let fm = FileManager.default

    out["placements"] = try Kit1.array(cases["placements"]).map { item -> [String: Any] in
        let o = try Kit1.object(item, "placement")
        let seg = try Kit1.segment(o["segment"] as Any, "placement.segment")
        let audioStart = try Kit1.date(o["audio_start"], "placement.audio_start")
        let exact = o["exact"] as? Bool ?? false
        let sync = try Kit1.double(o["sync"], "placement.sync")
        let p = SegmentTiming.placement(of: seg, audioStart: audioStart, exact: exact, syncOffsetSec: sync)
        return [
            "segment": Kit1.echo(seg), "audio_start": Kit1.bits(audioStart), "exact": exact, "sync": Kit1.bits(sync),
            "start": Kit1.bits(p.start), "end": Kit1.bits(p.end),
        ]
    }

    out["entries"] = try Kit1.array(cases["entries"]).map { item -> [String: Any] in
        let o = try Kit1.object(item, "entries")
        let segs = try Kit1.array(o["segments"]).map { try Kit1.segment($0, "entries.segment") }
        let audioStart = try Kit1.date(o["audio_start"], "entries.audio_start")
        let exact = o["exact"] as? Bool ?? false
        let sync = try Kit1.double(o["sync"], "entries.sync")
        let doc = TranscriptDocument(file: TranscriptFile(url: URL(fileURLWithPath: "/x/r.transcript.jsonl"), label: ""), segments: segs)
        let entries = doc.entries(audioStart: audioStart, exact: exact, syncOffsetSec: sync)
        return [
            "segments": segs.map(Kit1.echo), "audio_start": Kit1.bits(audioStart), "exact": exact, "sync": Kit1.bits(sync),
            "out": entries.map { ["id": $0.id.uuidString, "start": Kit1.bits($0.start), "end": Kit1.bits($0.end)] },
        ]
    }

    out["plans"] = try Kit1.array(cases["plans"]).map { item -> [String: Any] in
        let o = try Kit1.object(item, "plan")
        let (p, echoed) = try plan(o, "plan")
        let probes = try Kit1.array(o["probes"]).map { try Kit1.double($0, "plan.probes") }
        return [
            "in": echoed, "probes": probes.map { Kit1.bits($0) },
            "duration": Kit1.bits(p.duration), "ranges": Kit1.dump(p.ranges), "ids": p.ranges.map(\.id),
            "kept": Kit1.dump(p.keptRanges), "removed_duration": Kit1.bits(p.removedDuration),
            "result_duration": Kit1.bits(p.resultDuration),
            "map": probes.map { Kit1.bits(p.map($0)) }, "is_removed": probes.map { p.isRemoved($0) },
        ]
    }

    out["retime"] = try Kit1.array(cases["retime"]).map { item -> [String: Any] in
        let o = try Kit1.object(item, "retime")
        let (p, echoed) = try plan(o["plan"], "retime.plan")
        let audioStart = try Kit1.date(o["audio_start"], "retime.audio_start")
        let url = URL(fileURLWithPath: "/x/r.transcript.jsonl")
        var echoedEntries: [[String: Any]] = []
        let entries = try Kit1.array(o["entries"]).map { e -> TranscriptEntry in
            let eo = try Kit1.object(e, "retime.entry")
            let seg = try Kit1.segment(eo["segment"] as Any, "retime.entry.segment")
            let start = try Kit1.double(eo["start"], "retime.entry.start"), end = try Kit1.double(eo["end"], "retime.entry.end")
            echoedEntries.append(["segment": Kit1.echo(seg), "start": Kit1.bits(start), "end": Kit1.bits(end)])
            return TranscriptEntry(segment: seg, start: start, end: end, transcriptURL: url)
        }
        let segs = TranscriptRetimer.retime(entries, plan: p, audioStart: audioStart)
        return [
            "plan": echoed, "audio_start": Kit1.bits(audioStart), "entries": echoedEntries,
            "out": segs.map { s -> [String: Any] in
                var e = Kit1.echo(s)
                e["last_updated"] = Kit1.bits(s.lastUpdated)
                return e
            },
        ]
    }

    out["gain"] = try Kit1.array(cases["gain"]).map { item -> [String: Any] in
        let o = try Kit1.object(item, "gain")
        let ranges = try Kit1.ranges(o["ranges"], "gain.ranges")
        let rate = try Kit1.double(o["rate"], "gain.rate")
        let frames = Kit1.array(o["frames"]).compactMap { ($0 as? NSNumber)?.int64Value }
        return [
            "ranges": Kit1.dump(ranges), "rate": Kit1.bits(rate), "frames": frames,
            "out": frames.map { Kit1.bits(SilenceGain.gain(at: $0, ranges: ranges, rate: rate)) },
        ]
    }

    out["apply"] = try Kit1.array(cases["apply"]).map { item -> [String: Any] in
        let o = try Kit1.object(item, "apply")
        let ranges = try Kit1.ranges(o["ranges"], "apply.ranges")
        let rate = try Kit1.double(o["rate"], "apply.rate")
        let start = (o["start_frame"] as? NSNumber)?.int64Value ?? 0
        let count = (o["count"] as? NSNumber)?.intValue ?? 0
        let channelCount = (o["channels"] as? NSNumber)?.intValue ?? 1
        var g = Kit1.Generator(state: UInt64(count) &+ 17)
        var channels: [[Float]] = (0..<channelCount).map { _ in
            (0..<count).map { _ in Float(g.next() >> 7) / Float(1 << 24) * 2 - 1 }
        }
        let input = channels
        SilenceGain.apply(ranges, to: &channels, startFrame: start, rate: rate)
        return [
            "ranges": Kit1.dump(ranges), "rate": Kit1.bits(rate), "start_frame": start,
            "in": input.map { $0.map { Kit1.bits($0) }.joined(separator: " ") },
            "out": channels.map { $0.map { Kit1.bits($0) }.joined(separator: " ") },
        ]
    }

    out["silence"] = try Kit1.array(cases["silence"]).map { item -> [String: Any] in
        let o = try Kit1.object(item, "silence")
        let duration = try Kit1.double(o["duration"], "silence.duration")
        var s = ChannelSilence()
        func state() -> [String: Any] {
            var d: [String: Any] = ["is_empty": s.isEmpty]
            for role in AudioTrackRole.allCases {
                d[role.rawValue] = Kit1.dump(s.ranges(for: role))
                d[role.rawValue + "_silenced"] = Kit1.bits(s.silencedDuration(for: role))
            }
            return d
        }
        var steps: [[String: Any]] = [["op": ["start"], "state": state()]]
        for opItem in Kit1.array(o["ops"]) {
            guard let op = opItem as? [Any], let name = op.first as? String else { throw UsageError("silence.ops") }
            var echoed: [Any] = [name]
            switch name {
            case "add", "remove":
                guard op.count == 4, let role = (op[1] as? String).flatMap(AudioTrackRole.init(rawValue:)) else {
                    throw UsageError("silence.ops: [add|remove, role, start, end]")
                }
                let r = CutRange(start: try Kit1.double(op[2], "silence.ops"), end: try Kit1.double(op[3], "silence.ops"))
                // The range as given (start and end as passed to CutRange.init).
                echoed += [role.rawValue, Kit1.bits(try Kit1.double(op[2], "silence.ops")), Kit1.bits(try Kit1.double(op[3], "silence.ops"))]
                if name == "add" { s.add(r, to: role, duration: duration) } else { s.remove(r, from: role) }
            case "clear":
                s.clear()
            default:
                throw UsageError("silence.ops: add, remove or clear")
            }
            steps.append(["op": echoed, "state": state()])
        }
        return ["duration": Kit1.bits(duration), "steps": steps]
    }

    // TranscriptDocument: write, load, edit, save. The files' lines are
    // given as text; the members of a line come in no fixed order.
    var documents: [[String: Any]] = []
    for (i, item) in Kit1.array(cases["documents"]).enumerated() {
        let o = try Kit1.object(item, "document")
        let folder = dir.appendingPathComponent("doc-\(i)")
        try fm.createDirectory(at: folder, withIntermediateDirectories: true)
        let url = folder.appendingPathComponent("r.transcript.jsonl")
        var steps: [[String: Any]] = []
        var doc: TranscriptDocument?
        func snapshot(_ op: [String: Any]) throws -> [String: Any] {
            var files: [String: Any] = [:]
            let names = try fm.contentsOfDirectory(atPath: folder.path).sorted()
            for n in names {
                files[n] = String(decoding: try Data(contentsOf: folder.appendingPathComponent(n)), as: UTF8.self)
            }
            var r: [String: Any] = ["op": op, "names": names, "files": files]
            if let doc {
                r["is_dirty"] = doc.isDirty
                r["segments"] = doc.segments.map(Kit1.echo)
            }
            return r
        }
        for stepItem in Kit1.array(o["steps"]) {
            let step = try Kit1.object(stepItem, "document.step")
            var echoed: [String: Any] = ["op": try Kit1.string(step["op"], "step.op")]
            switch try Kit1.string(step["op"], "step.op") {
            case "write":
                let segs = try Kit1.array(step["segments"]).map { try Kit1.segment($0, "step.segment") }
                let keep = step["keeping_backup"] as? Bool ?? false
                echoed["segments"] = segs.map(Kit1.echo)
                echoed["keeping_backup"] = keep
                try TranscriptDocument.write(segs, to: url, keepingBackup: keep)
            case "raw":
                // Put text in the file as it is (a transcript written by something else).
                let text = try Kit1.string(step["text"], "step.text")
                echoed["text"] = text
                try Data(text.utf8).write(to: url)
            case "load":
                doc = TranscriptDocument.load(TranscriptFile(url: url, label: ""))
            case "update":
                guard let doc, let id = UUID(uuidString: try Kit1.string(step["id"], "step.id")) else {
                    throw UsageError("step update: load first; id must be a UUID")
                }
                let text = try Kit1.string(step["text"], "step.text")
                echoed["id"] = id.uuidString
                echoed["text"] = text
                echoed["result"] = doc.updateText(id: id, to: text)
            case "save":
                guard let doc else { throw UsageError("step save: load first") }
                try doc.save()
            default:
                throw UsageError("step.op: write, raw, load, update or save")
            }
            steps.append(try snapshot(echoed))
        }
        documents.append(["steps": steps])
    }
    out["documents"] = documents
    try Kit1.writeJSON(out, files[1])
}
