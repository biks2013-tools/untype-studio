// swiftref kit-calendar — CalendarDocument, MeetingMatcher and
// MeetingLookup. See README.
//
// Bare days in a calendar document (`2026-06-02`) are read in the
// process's time zone: run with `TZ=<zone>` to choose it. The result
// names the zone that was in effect.

import Foundation
import NtakkerCore
import UntypeStudioKit

let kitCalendarSubcommand = Subcommand(
    name: "kit-calendar",
    summary: "CalendarDocument.events, MeetingMatcher.match and MeetingLookup.match on a JSON file of cases",
    usage: "--dir <empty folder> <cases.json> <out.json>",
    run: runKitCalendar
)

private func dumpPerson(_ p: CalendarPerson?) -> Any {
    guard let p else { return NSNull() }
    return ["name": Kit1.orNull(p.name), "address": Kit1.orNull(p.address), "display": p.display] as [String: Any]
}

private func dumpEvent(_ e: CalendarEvent) -> [String: Any] {
    [
        "id": e.id, "subject": e.subject, "start": Kit1.bits(e.start), "end": Kit1.bits(e.end), "all_day": e.allDay,
        "location": Kit1.orNull(e.location), "organizer": dumpPerson(e.organizer), "attendees": e.attendees.map { dumpPerson($0) },
        "my_response": Kit1.orNull(e.myResponse), "show_as": Kit1.orNull(e.showAs), "web_link": Kit1.orNull(e.webLink),
        "duration": Kit1.bits(e.duration), "is_candidate": e.isCandidate,
    ]
}

private func dumpMatch(_ m: MeetingMatch) -> [String: Any] {
    [
        "id": m.event.id, "overlap": Kit1.bits(m.overlap), "recording_coverage": Kit1.bits(m.recordingCoverage),
        "meeting_coverage": Kit1.bits(m.meetingCoverage), "fit": Kit1.bits(m.fit), "name_matches": m.nameMatches,
        "start_offset": Kit1.bits(m.startOffset), "score": Kit1.bits(m.score),
    ]
}

private func dumpResult(_ r: MeetingMatchResult) -> [String: Any] {
    [
        "matches": r.matches.map { dumpMatch($0) }, "covered": r.covered.map(\.event.id),
        "confidence": Kit1.orNull(r.confidence?.rawValue), "best": Kit1.orNull(r.best?.event.id),
        "spans_several_meetings": r.spansSeveralMeetings,
    ]
}

/// An event from `{id, subject, start, end, all_day, my_response}` (times in s since 1970).
private func event(_ any: Any) throws -> CalendarEvent {
    let o = try Kit1.object(any, "event")
    return CalendarEvent(
        id: try Kit1.string(o["id"], "event.id"), subject: try Kit1.string(o["subject"], "event.subject"),
        start: try Kit1.date(o["start"], "event.start"), end: try Kit1.date(o["end"], "event.end"),
        allDay: o["all_day"] as? Bool ?? false, myResponse: o["my_response"] as? String)
}

private func matchCase(start: Date, duration: Double, name: String?, ignoring: [String], events: [CalendarEvent]) -> [String: Any] {
    let r = MeetingMatcher.match(
        recordingStart: start, duration: duration, name: name, ignoring: Set(ignoring), events: events)
    return [
        "recording_start": Kit1.bits(start), "duration": Kit1.bits(duration), "name": Kit1.orNull(name),
        "ignoring": ignoring,
        "events": events.map { e -> [String: Any] in
            [
                "id": e.id, "subject": e.subject, "start": Kit1.bits(e.start), "end": Kit1.bits(e.end),
                "all_day": e.allDay, "my_response": Kit1.orNull(e.myResponse),
            ]
        },
        "out": dumpResult(r),
    ]
}

private func runKitCalendar(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["dir"])
    let dir = try Kit1.emptyDirectory(try args.required("dir"))
    let files = try args.positionals(2, "cases.json out.json")
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")
    var out: [String: Any] = ["time_zone": TimeZone.current.identifier]

    var contents: [(String, Data)] = Kit1.strings(cases["documents"]).map { ($0, Data($0.utf8)) }
    for b64 in Kit1.strings(cases["documents_base64"]) {
        guard let data = Data(base64Encoded: b64) else { throw UsageError("documents_base64: not base64") }
        contents.append(("base64:" + b64, data))
    }
    out["documents"] = contents.map { label, data -> [String: Any] in
        do {
            return ["in": label, "events": try CalendarDocument.events(from: data).map { dumpEvent($0) }]
        } catch {
            return ["in": label, "error": Kit1.describe(error)]
        }
    }

    out["matches"] = try Kit1.array(cases["matches"]).map { item -> [String: Any] in
        let o = try Kit1.object(item, "match")
        return matchCase(
            start: try Kit1.date(o["start"], "match.start"), duration: try Kit1.double(o["duration"], "match.duration"),
            name: o["name"] as? String, ignoring: Kit1.strings(o["ignoring"]),
            events: try Kit1.array(o["events"]).map(event))
    }

    // Generated cases: {"seed": n, "count": n}.
    if let gen = cases["generated"] as? [String: Any] {
        var g = Kit1.Generator(state: UInt64((gen["seed"] as? NSNumber)?.intValue ?? 1))
        let count = (gen["count"] as? NSNumber)?.intValue ?? 0
        let words = [
            "northwind", "strategy", "strategic", "budget", "review", "weekly", "call", "acme", "partner", "sync", "qbr",
            "Ops", "Έργο", "έργου", "συμφωνία", "planning", "plan", "planner", "meeting", "Catch-up", "steerco", "1:1",
        ]
        let responses: [String?] = [
            "accepted", "organizer", "tentativelyAccepted", "declined", "notResponded", nil, "Accepted", "DECLINED", "none",
        ]
        var generated: [[String: Any]] = []
        for _ in 0..<count {
            let base = 1_790_000_000.0 + Double(g.int(30)) * 86_400
            let start = Date(timeIntervalSince1970: base + Double(g.int(36_000)) + (g.int(3) == 0 ? Double(g.int(1000)) / 1000 : 0))
            let duration: Double = g.pick([0, 12, 45 * 60, 3600, Double(600 + g.int(10_200)), Double(g.int(7200)) + 0.5, -30])
            var events: [CalendarEvent] = []
            for i in 0..<g.int(9) {
                let eventStart = base + Double(g.int(160)) * 300
                let length: Double = g.pick([900, 1800, 2700, 3600, 5400, 0, 86_400, 1200])
                let subject = (0..<(1 + g.int(3))).map { _ in g.pick(words) }.joined(separator: g.pick([" ", " | ", " - ", "/"]))
                events.append(CalendarEvent(
                    id: "e\(i)", subject: subject, start: Date(timeIntervalSince1970: eventStart),
                    end: Date(timeIntervalSince1970: eventStart + length), allDay: g.int(10) == 0, myResponse: g.pick(responses)))
            }
            var name: String?
            if g.int(4) != 0 {
                name = (0..<(1 + g.int(2))).map { _ in g.pick(words) }.joined(separator: "-") + "-recording-2026-10-02-16-29"
            }
            let ignoring = g.int(3) == 0 ? [g.pick(words).lowercased()] : []
            generated.append(matchCase(start: start, duration: duration, name: name, ignoring: ignoring, events: events))
        }
        out["generated"] = generated
    }

    // MeetingLookup.match through a calendar command that notes the days
    // it was asked for and prints a fixed document.
    var lookups: [[String: Any]] = []
    for (i, item) in Kit1.array(cases["lookups"]).enumerated() {
        let o = try Kit1.object(item, "lookup")
        let folder = dir.appendingPathComponent("lookup-\(i)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let zoneID = try Kit1.string(o["zone"], "lookup.zone")
        let calendarID = try Kit1.string(o["calendar"], "lookup.calendar")
        guard let zone = TimeZone(identifier: zoneID), let identifier = kit1CalendarIdentifier(calendarID) else {
            throw UsageError("lookup: unknown zone or calendar")
        }
        var calendar = Calendar(identifier: identifier)
        calendar.timeZone = zone
        let document = try Kit1.string(o["document"], "lookup.document")
        try Data(document.utf8).write(to: folder.appendingPathComponent("events.json"))
        var recordings: [Recording] = []
        var echoed: [[String: Any]] = []
        for (n, recItem) in Kit1.array(o["recordings"]).enumerated() {
            let ro = try Kit1.object(recItem, "lookup.recording")
            let stem = "rec\(n)"
            let created = try Kit1.date(ro["created"], "lookup.recording.created")
            var tracks: [AudioTrack] = []
            var e: [String: Any] = ["stem": stem, "created": Kit1.bits(created)]
            // WAV files of the recording: [[frames, rate], …].
            var wavs: [[Any]] = []
            for (w, wavItem) in Kit1.array(ro["wavs"]).enumerated() {
                guard let pair = wavItem as? [NSNumber], pair.count == 2 else { throw UsageError("lookup.recording.wavs: [[frames, rate]]") }
                let url = folder.appendingPathComponent("\(stem).\(w == 0 ? "mic" : "system").wav")
                try Kit1.writeWAV(url, frames: pair[0].intValue, rate: pair[1].doubleValue)
                tracks.append(AudioTrack(url: url, role: w == 0 ? .microphone : .system))
                wavs.append([pair[0].intValue, Kit1.bits(pair[1].doubleValue)])
            }
            if ro["unreadable_track"] as? Bool == true {
                let url = folder.appendingPathComponent("\(stem).m4a")
                try Data("not audio".utf8).write(to: url)
                tracks.append(AudioTrack(url: url, role: .mixed))
                e["unreadable_track"] = true
            }
            e["wavs"] = wavs
            if let s = ro["audio_start"] as? NSNumber {
                let audioStart = Date(timeIntervalSince1970: s.doubleValue)
                try StudioMetadata(audioStart: audioStart).save(to: folder.appendingPathComponent("\(stem).studio.json"))
                e["audio_start"] = Kit1.bits(audioStart)
            }
            recordings.append(Recording(
                folder: folder, stem: stem, tracks: tracks, transcripts: [], attachments: [], createdAt: created, byteSize: 0))
            echoed.append(e)
        }
        let log = folder.appendingPathComponent("asked.log").path
        let template = "printf '%s %s\\n' {from} {to} >> '\(log)'; cat '\(folder.appendingPathComponent("events.json").path)'"
        let command = try CalendarCommand(template: template)
        let ignoring = Set(Kit1.strings(o["ignoring"]))
        var r: [String: Any] = [
            "zone": zoneID, "calendar": calendarID, "document": document, "recordings": echoed,
            "ignoring": ignoring.sorted(),
        ]
        do {
            let all = recordings
            let results = try Kit1.runAsyncRetrying(reset: { try? FileManager.default.removeItem(atPath: log) }) { try await MeetingLookup.match(all, command: command, ignoring: ignoring, calendar: calendar) }
            r["asked"] = (try? String(contentsOfFile: log, encoding: .utf8))?.split(separator: "\n").map(String.init) ?? []
            r["out"] = results.map { m -> [String: Any] in
                [
                    "stem": m.recording.stem, "start": Kit1.bits(m.start), "duration": Kit1.bits(m.duration),
                    "end": Kit1.bits(m.end), "result": dumpResult(m.result),
                ]
            }
        } catch {
            r["asked"] = (try? String(contentsOfFile: log, encoding: .utf8))?.split(separator: "\n").map(String.init) ?? []
            r["error"] = Kit1.describe(error).replacingOccurrences(of: folder.path, with: "{dir}")
        }
        lookups.append(r)
    }
    out["lookups"] = lookups

    // CalendarCommand.events: what a command's exit status, output and
    // error output become.
    var runs: [[String: Any]] = []
    for line in Kit1.strings(cases["runs"]) {
        var r: [String: Any] = ["template": line]
        do {
            let command = try CalendarCommand(template: line)
            let from = Date(timeIntervalSince1970: 1_790_000_000), to = Date(timeIntervalSince1970: 1_790_100_000)
            var calendar = Calendar(identifier: .gregorian)
            calendar.timeZone = TimeZone(identifier: "UTC")!
            let events = try Kit1.runAsyncRetrying { try await command.events(from: from, to: to, calendar: calendar) }
            r["events"] = events.map { dumpEvent($0) }
        } catch {
            r["error"] = Kit1.describe(error)
        }
        runs.append(r)
    }
    out["runs"] = runs
    try Kit1.writeJSON(out, files[1])
}
