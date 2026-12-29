// swiftref kit2a-ops — the studio's audio file operations on files and
// recordings that are already on disk (the caller made them, in a
// temporary folder): waveform peaks, echo delay, cutting, joining,
// echo cleaning, the cut exporter and writing silence. See README.
//
// The requests file is an array; each request is run in order and gives
// one result. An error the Swift code threw is a result.

import AVFoundation
import Foundation
import NtakkerCore
import UntypeStudioKit

let kit2aOpsSubcommand = Subcommand(
    name: "kit2a-ops",
    summary: "WaveformPeaks, EchoDelayEstimator, AudioCutter, AudioJoiner, EchoCleaner, RecordingCutExporter, RecordingJoiner, writeSilence on files",
    usage: "<requests.json> <out.json>",
    run: runKit2aOps
)

private func url(_ any: Any?, _ what: String) throws -> URL {
    URL(fileURLWithPath: try Kit1.string(any, what))
}

private func recording(_ o: [String: Any]) throws -> Recording {
    let folder = try url(o["folder"], "folder")
    let stem = try Kit1.string(o["stem"], "stem")
    guard let r = RecordingLibraryScanner.recordings(inFolder: folder).first(where: { $0.stem == stem }) else {
        throw UsageError("no recording '\(stem)' in \(folder.path)")
    }
    return r
}

private func entries(_ o: [String: Any], _ part: JoinPart) throws -> [TranscriptFile: [TranscriptEntry]] {
    switch try Kit1.string(o["entries"], "entries") {
    case "loaded": return part.entriesByTranscript
    case "none": return [:]
    default: throw UsageError("entries: not one of loaded, none")
    }
}

private func optionalRole(_ any: Any?, _ what: String) throws -> AudioTrackRole? {
    if Kit2a.isNull(any) { return nil }
    return try Kit2a.role(any, what)
}

private func optionalDouble(_ any: Any?, _ what: String) throws -> Double? {
    if Kit2a.isNull(any) { return nil }
    return try Kit1.double(any, what)
}

private func optionalDate(_ any: Any?, _ what: String) throws -> Date? {
    if Kit2a.isNull(any) { return nil }
    return try Kit1.date(any, what)
}

private func optionalURL(_ any: Any?, _ what: String) throws -> URL? {
    if Kit2a.isNull(any) { return nil }
    return try url(any, what)
}

private func settingsOrStandard(_ any: Any?) throws -> EchoFilterSettings {
    if Kit2a.isNull(any) { return .standard }
    return try Kit2a.echoSettings(any, "settings")
}

private func peaks(_ w: WaveformPeaks) -> [String: Any] {
    ["peaks": w.peaks.map { Kit1.bits($0) }, "duration": Kit1.bits(w.duration)]
}

private func exportResult(_ r: CutExportResult, _ progress: Kit2a.Progress) -> [String: Any] {
    var silenced: [String: Any] = [:]
    for (role, seconds) in r.silencedSeconds { silenced[role.rawValue] = Kit1.bits(seconds) }
    return [
        "folder": r.folder.path, "recordingStem": r.recordingStem,
        "removedSeconds": Kit1.bits(r.removedSeconds), "droppedLines": r.droppedLines,
        "echoDelay": r.echoDelay.map { Kit1.bits($0) as Any } ?? NSNull(),
        "silencedSeconds": silenced, "onlyRole": Kit1.orNull(r.onlyRole?.rawValue), "isExtract": r.isExtract,
        "progress": progress.values,
    ]
}

private func run(_ o: [String: Any]) throws -> [String: Any] {
    let op = try Kit1.string(o["op"], "op")
    let progress = Kit2a.Progress()
    switch op {
    case "peaks":
        let tracks = try Kit1.array(o["tracks"]).map { try url($0, "tracks") }
        let fixed = try optionalDouble(o["duration"], "duration")
        return peaks(try WaveformPeaks.load(tracks: tracks, bucketCount: try Kit2a.int(o["buckets"], "buckets"), duration: fixed))

    case "per-track":
        let rec = try recording(o)
        let all = try WaveformPeaks.loadPerTrack(rec.tracks, bucketCount: try Kit2a.int(o["buckets"], "buckets"))
        var out: [String: Any] = [:]
        for (role, w) in all { out[role.rawValue] = peaks(w) }
        return ["tracks": out]

    case "envelope":
        let e = try EchoDelayEstimator.envelope(
            of: try url(o["file"], "file"), start: try Kit1.double(o["start"], "start"),
            seconds: try Kit1.double(o["seconds"], "seconds"))
        return ["envelope": Kit2a.summary(e)]

    case "estimate":
        let lag = try EchoDelayEstimator.estimate(
            micURL: try url(o["mic"], "mic"), systemURL: try url(o["system"], "system"),
            duration: try Kit1.double(o["duration"], "duration"))
        return ["lag": lag.map { Kit1.bits($0) as Any } ?? NSNull()]

    case "cut":
        let source = try url(o["source"], "source")
        let plan = CutPlan(ranges: try Kit1.ranges(o["ranges"], "ranges"), duration: try Kit1.double(o["duration"], "duration"))
        try AudioCutter.cut(source, to: try url(o["destination"], "destination"), plan: plan,
                            silence: try Kit1.ranges(o["silence"], "silence")) { progress.note($0) }
        return ["sourceDuration": Kit1.bits(try AudioCutter.duration(of: source)), "progress": progress.values]

    case "concatenate":
        let sources = try Kit1.array(o["sources"]).map { item -> (url: URL, length: Double) in
            let s = try Kit1.object(item, "source")
            return (try url(s["file"], "source.file"), try Kit1.double(s["length"], "source.length"))
        }
        try AudioJoiner.concatenate(sources, to: try url(o["destination"], "destination")) { progress.note($0) }
        return ["progress": progress.values]

    case "clean":
        let settings = try settingsOrStandard(o["settings"])
        let delay = try optionalDouble(o["delay"], "delay")
        let lag = try EchoCleaner.clean(
            micURL: try url(o["mic"], "mic"), systemURL: try url(o["system"], "system"),
            to: try url(o["destination"], "destination"), settings: settings, delayOverride: delay
        ) { progress.note($0) }
        return ["lag": Kit1.bits(lag), "progress": progress.values]

    case "export":
        let rec = try recording(o)
        let part = try JoinPart.load(rec)
        let duration = try optionalDouble(o["duration"], "duration") ?? part.duration
        let settings = try settingsOrStandard(o["settings"])
        let copyStart = try optionalDate(o["copy_audio_start"], "copy_audio_start")
        let destination = try optionalURL(o["destination"], "destination")
        let r = try RecordingCutExporter.export(
            recording: rec, plan: CutPlan(ranges: try Kit1.ranges(o["ranges"], "ranges"), duration: duration),
            entriesByTranscript: try entries(o, part), audioStart: part.audioStart, metadata: part.metadata,
            removeEcho: try Kit2a.bool(o["remove_echo"], "remove_echo"), echoSettings: settings,
            silence: try Kit2a.silence(o["silence"], duration: duration, "silence"),
            onlyRole: try optionalRole(o["only_role"], "only_role"),
            isExtract: try Kit2a.bool(o["is_extract"], "is_extract"), copyAudioStart: copyStart,
            destination: destination, now: try Kit1.date(o["now"], "now")
        ) { progress.note($0) }
        return exportResult(r, progress)

    case "extract":
        let rec = try recording(o)
        let part = try JoinPart.load(rec)
        let duration = try optionalDouble(o["duration"], "duration") ?? part.duration
        var range: CutRange?
        if let pair = o["range"], !(pair is NSNull) { range = try Kit1.ranges([pair], "range")[0] }
        let r = try RecordingCutExporter.extract(
            recording: rec, range: range, onlyRole: try optionalRole(o["only_role"], "only_role"), duration: duration,
            entriesByTranscript: try entries(o, part), audioStart: part.audioStart, metadata: part.metadata,
            silence: try Kit2a.silence(o["silence"], duration: duration, "silence"), now: try Kit1.date(o["now"], "now")
        ) { progress.note($0) }
        return exportResult(r, progress)

    case "clean-copy":
        let settings = try settingsOrStandard(o["settings"])
        let r = try RecordingCutExporter.cleanCopy(of: try recording(o), echoSettings: settings, now: try Kit1.date(o["now"], "now")) {
            progress.note($0)
        }
        return exportResult(r, progress)

    case "apply-in-place":
        let rec = try recording(o)
        let part = try JoinPart.load(rec)
        let duration = try optionalDouble(o["duration"], "duration") ?? part.duration
        let r = try RecordingCutExporter.applyInPlace(
            recording: rec, plan: CutPlan(ranges: try Kit1.ranges(o["ranges"], "ranges"), duration: duration),
            entriesByTranscript: try entries(o, part), audioStart: part.audioStart, metadata: part.metadata,
            silence: try Kit2a.silence(o["silence"], duration: duration, "silence"),
            libraryRoot: try url(o["library_root"], "library_root"), now: try Kit1.date(o["now"], "now")
        ) { progress.note($0) }
        return [
            "removedSeconds": Kit1.bits(r.removedSeconds), "droppedLines": r.droppedLines,
            "trashed": r.trashed.map(\.path), "progress": progress.values,
        ]

    case "write-silence":
        let rec = try recording(o)
        let silence = try Kit2a.silence(o["silence"], duration: try Kit1.double(o["duration"], "duration"), "silence")
        let trashed = try RecordingFileOps.writeSilence(
            silence, into: rec, libraryRoot: try url(o["library_root"], "library_root"), now: try Kit1.date(o["now"], "now")
        ) { progress.note($0) }
        return ["trashed": trashed.map(\.path), "progress": progress.values]

    case "join":
        let folder = try url(o["folder"], "folder")
        let stems: [String]? = Kit2a.isNull(o["stems"]) ? nil : Kit1.strings(o["stems"])
        let parts = try RecordingLibraryScanner.recordings(inFolder: folder)
            .filter { stems == nil || stems!.contains($0.stem) }
            .map(JoinPart.load)
        let plan = try RecordingJoiner.plan(parts)
        var out: [String: Any] = ["plan": [
            "stem": plan.stem, "roles": plan.roles.map(\.rawValue), "duration": Kit1.bits(plan.duration),
            "audioStart": Kit1.bits(plan.audioStart), "labels": plan.transcriptLabels,
            "items": plan.items.map { item -> [String: Any] in
                ["stem": item.part.recording.stem, "offset": Kit1.bits(item.offset),
                 "duration": Kit1.bits(item.part.duration),
                 "pause": item.pauseBefore.map { Kit1.bits($0) as Any } ?? NSNull()]
            },
        ] as [String: Any]]
        if try Kit2a.bool(o["run"], "run") {
            let r = try RecordingJoiner.join(plan, now: try Kit1.date(o["now"], "now")) { progress.note($0) }
            out["result"] = [
                "folder": r.folder.path, "stem": r.stem, "parts": r.parts, "duration": Kit1.bits(r.duration), "lines": r.lines,
            ] as [String: Any]
            out["progress"] = progress.values
        }
        return out

    default:
        throw UsageError("op: unknown operation '\(op)'")
    }
}

private func runKit2aOps(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow([])
    let files = try args.positionals(2, "requests.json out.json")
    var results: [[String: Any]] = []
    for item in Kit1.array(try Kit1.readJSON(files[0])) {
        let o = try Kit1.object(item, "request")
        do {
            results.append(try run(o))
        } catch let error as UsageError {
            throw error
        } catch {
            results.append(Kit2a.failure(error))
        }
    }
    try Kit1.writeJSON(results, files[1])
}
