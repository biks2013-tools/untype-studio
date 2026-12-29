// swiftref kit-metadata — StudioMetadata: load and save of `<stem>.studio.json`.
// See README.

import Foundation
import NtakkerCore
import UntypeStudioKit

let kitMetadataSubcommand = Subcommand(
    name: "kit-metadata",
    summary: "StudioMetadata.load / save on given file contents, and LinkedMeeting from calendar events",
    usage: "--dir <empty folder> <cases.json> <out.json>",
    run: runKitMetadata
)

private func mode(_ url: URL) throws -> Int {
    ((try FileManager.default.attributesOfItem(atPath: url.path))[.posixPermissions] as? NSNumber)?.intValue ?? -1
}

private func echo(_ m: StudioMetadata) -> [String: Any] {
    var meeting: Any = NSNull()
    if let x = m.meeting {
        meeting = [
            "id": x.id, "subject": x.subject, "start": Kit1.bits(x.start), "end": Kit1.bits(x.end),
            "organizer": Kit1.orNull(x.organizer), "attendees": x.attendees, "location": Kit1.orNull(x.location),
            "web_link": Kit1.orNull(x.webLink),
        ] as [String: Any]
    }
    return [
        "version": m.version,
        "audio_start": m.audioStart.map { Kit1.bits($0) as Any } ?? NSNull(),
        "speaker_names": m.speakerNames,
        "sync_offset_sec": Kit1.bits(m.syncOffsetSec),
        "exact_timing_transcripts": m.exactTimingTranscripts,
        "echo_delay_ms": m.echoDelayMs.map { Kit1.bits($0) as Any } ?? NSNull(),
        "meeting": meeting,
    ]
}

private func kind(_ error: Error) -> String {
    if let e = error as? DecodingError {
        switch e {
        case .typeMismatch: return "DecodingError.typeMismatch"
        case .valueNotFound: return "DecodingError.valueNotFound"
        case .keyNotFound: return "DecodingError.keyNotFound"
        case .dataCorrupted: return "DecodingError.dataCorrupted"
        @unknown default: return "DecodingError.other"
        }
    }
    let ns = error as NSError
    return "\(ns.domain) \(ns.code)"
}

private func runKitMetadata(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["dir"])
    let dir = try Kit1.emptyDirectory(try args.required("dir"))
    let files = try args.positionals(2, "cases.json out.json")
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")
    var out: [String: Any] = [:]

    // Each file's contents: load, then save what was loaded.
    var loads: [[String: Any]] = []
    var contents: [(String, Data)] = Kit1.strings(cases["files"]).map { ($0, Data($0.utf8)) }
    for b64 in Kit1.strings(cases["files_base64"]) {
        guard let data = Data(base64Encoded: b64) else { throw UsageError("files_base64: not base64") }
        contents.append(("base64:" + b64, data))
    }
    for (i, (label, data)) in contents.enumerated() {
        let url = dir.appendingPathComponent("load-\(i).studio.json")
        try data.write(to: url)
        var r: [String: Any] = ["in": label]
        do {
            let m = try StudioMetadata.load(from: url)
            r["fields"] = echo(m)
            let saved = dir.appendingPathComponent("saved-\(i).studio.json")
            try m.save(to: saved)
            r["saved"] = String(decoding: try Data(contentsOf: saved), as: UTF8.self)
        } catch {
            r["error"] = kind(error)
            r["localized"] = error.localizedDescription
        }
        loads.append(r)
    }
    out["loads"] = loads

    // A missing file is an empty metadata.
    let missing = try StudioMetadata.load(from: dir.appendingPathComponent("missing.studio.json"))
    let missingSaved = dir.appendingPathComponent("missing-saved.studio.json")
    try missing.save(to: missingSaved)
    out["missing"] = [
        "fields": echo(missing), "saved": String(decoding: try Data(contentsOf: missingSaved), as: UTF8.self),
        "equals_default": missing == StudioMetadata(),
    ]

    // File modes: a new file; over a file with mode 0600; through a link.
    let fm = FileManager.default
    let fresh = dir.appendingPathComponent("mode-fresh.studio.json")
    try StudioMetadata().save(to: fresh)
    let tight = dir.appendingPathComponent("mode-tight.studio.json")
    try Data("{}".utf8).write(to: tight)
    try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: tight.path)
    try StudioMetadata().save(to: tight)
    let target = dir.appendingPathComponent("mode-target.studio.json")
    try Data("{}".utf8).write(to: target)
    let link = dir.appendingPathComponent("mode-link.studio.json")
    try fm.createSymbolicLink(atPath: link.path, withDestinationPath: target.path)
    try StudioMetadata(syncOffsetSec: 2).save(to: link)
    let linkIsLink = (try? fm.destinationOfSymbolicLink(atPath: link.path)) != nil
    out["modes"] = [
        "fresh": try mode(fresh), "over_0600": try mode(tight), "link_is_still_link": linkIsLink,
        "link_target_text": String(decoding: try Data(contentsOf: target), as: UTF8.self),
        "leftovers": try fm.contentsOfDirectory(atPath: dir.path).filter { $0.hasPrefix(".") }.sorted(),
    ] as [String: Any]

    // LinkedMeeting(CalendarEvent), from calendar documents.
    var linked: [[String: Any]] = []
    for doc in Kit1.strings(cases["linked_from_documents"]) {
        let events = try CalendarDocument.events(from: Data(doc.utf8))
        for (i, e) in events.enumerated() {
            let m = StudioMetadata(speakerNames: ["1": "Anna"], meeting: LinkedMeeting(e))
            let url = dir.appendingPathComponent("linked-\(linked.count)-\(i).studio.json")
            try m.save(to: url)
            let back = try StudioMetadata.load(from: url)
            linked.append([
                "document": doc, "index": i, "fields": echo(m),
                "saved": String(decoding: try Data(contentsOf: url), as: UTF8.self),
                "round_trips": back == m,
            ])
        }
    }
    out["linked"] = linked
    try Kit1.writeJSON(out, files[1])
}
