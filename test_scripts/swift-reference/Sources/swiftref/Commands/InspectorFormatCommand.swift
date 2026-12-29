// swiftref inspector-format — the dates and numbers the inspector and the
// join view show (crates/untype-studio, views/inspector_pane.rs and
// views/join_view.rs). The app target is not part of this package, so the
// expressions below are copied verbatim from
// `untype-studio/Sources/untype-studio/Views/InspectorPane.swift`
// (`timeRange`, the "Audio started" format, the `String(format:)` calls,
// `Int(…)` conversions, `exportSummary`) and `JoinView.swift` (the two
// `formatted(date:time:)` calls, `pauseRow`'s text). See README.

import Foundation
import UntypeStudioKit

let inspectorFormatSubcommand = Subcommand(
    name: "inspector-format",
    summary: "The inspector's and the join view's dates, numbers, pause rows and export summaries",
    usage: "<cases.json> <out.json>",
    run: runInspectorFormat
)

/// `exportSummary(_:)`, verbatim over the fields it reads.
private func inspectorExportSummary(onlyRole: AudioTrackRole?, isExtract: Bool, removedSeconds: Double, droppedLines: Int,
                                    echoDelay: Double?, silencedSeconds: [AudioTrackRole: Double]) -> String {
    var parts: [String] = []
    if let role = onlyRole {
        parts.append("Holds the \(role == .microphone ? "microphone" : "system") track only.")
    }
    if isExtract {
        parts.append("A new recording from the selected range; \(droppedLines) transcript lines outside it left out.")
    } else if removedSeconds > 0 {
        parts.append("Removed \(StudioAsk.timecode(removedSeconds, longForm: true)) and \(droppedLines) transcript lines.")
    }
    if let d = echoDelay {
        parts.append("Echo removed from the microphone (echo delay \(Int(d * 1000)) ms).")
    }
    for (role, name) in [(AudioTrackRole.microphone, "microphone"), (.system, "system audio")] {
        if let secs = silencedSeconds[role] {
            parts.append("Silenced \(StudioAsk.timecode(secs, longForm: true)) of the \(name).")
        }
    }
    return parts.joined(separator: " ")
}

/// `pauseRow(_:)`'s text.
private func inspectorPauseText(_ pause: Double) -> String {
    if pause < -1 {
        return "starts \(StudioAsk.timecode(-pause, longForm: false)) before the previous part ends — are these parts of the same session?"
    }
    return pause < 1 ? "no pause" : "paused \(StudioAsk.timecode(pause, longForm: pause >= 3600)) (left out)"
}

private func runInspectorFormat(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow([])
    let files = try args.positionals(2, "cases.json out.json")
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")

    var dates: [[String: Any]] = []
    for item in Kit1.array(cases["dates"]) {
        let t = try Kit1.double(item, "dates")
        let start = Date(timeIntervalSinceReferenceDate: t), end = start.addingTimeInterval(1800)
        dates.append([
            "t": t,
            // MeetingSection.timeRange
            "timeRange": start.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated).hour().minute())
                + "–" + end.formatted(.dateTime.hour().minute()),
            // InfoPanel: Text(workspace.audioStart, format: …)
            "audioStarted": start.formatted(.dateTime.day().month().year().hour().minute().second()),
            // JoinView.summary
            "joinStart": start.formatted(date: .abbreviated, time: .shortened),
            // PlanTable
            "partStart": start.formatted(date: .omitted, time: .standard),
        ])
    }
    var numbers: [[String: Any]] = []
    for item in Kit1.array(cases["numbers"]) {
        let x = try Kit1.double(item, "numbers")
        numbers.append([
            "x": x,
            "seconds": String(format: "(%.1f s)", x),
            "offset": String(format: "%+.2f s", x),
            "percent": "\(Int((x * 100).rounded())) %",
            "progress": "\(Int(x * 100))%",
            "pause": inspectorPauseText(x),
        ])
    }
    var exports: [[String: Any]] = []
    for item in Kit1.array(cases["exports"]) {
        let o = try Kit1.object(item, "exports")
        func role(_ key: String) -> AudioTrackRole? { (o[key] as? String).flatMap(AudioTrackRole.init(rawValue:)) }
        var silenced: [AudioTrackRole: Double] = [:]
        if let s = o["silencedMicrophone"] as? NSNumber { silenced[.microphone] = s.doubleValue }
        if let s = o["silencedSystem"] as? NSNumber { silenced[.system] = s.doubleValue }
        exports.append([
            "in": o,
            "out": inspectorExportSummary(
                onlyRole: role("onlyRole"), isExtract: (o["isExtract"] as? Bool) ?? false,
                removedSeconds: (o["removedSeconds"] as? NSNumber)?.doubleValue ?? 0,
                droppedLines: (o["droppedLines"] as? NSNumber)?.intValue ?? 0,
                echoDelay: (o["echoDelay"] as? NSNumber)?.doubleValue, silencedSeconds: silenced),
        ])
    }
    try Kit1.writeJSON(
        ["locale": Locale.current.identifier, "zone": TimeZone.current.identifier, "dates": dates, "numbers": numbers, "exports": exports],
        files[1])
}
