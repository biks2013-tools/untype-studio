// swiftref kit-naming — RecordingNaming with dates and time zones, and
// CalendarCommand's day substitution with calendars. See README.

import Foundation
import NtakkerCore
import UntypeStudioKit

let kitNamingSubcommand = Subcommand(
    name: "kit-naming",
    summary: "RecordingNaming.timestampTail(for:timeZone:) / name(...) and CalendarCommand.commandLine over zones and dates",
    usage: "<cases.json> <out.json>",
    run: runKitNaming
)

private func runKitNaming(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow([])
    let files = try args.positionals(2, "cases.json out.json")
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")
    let zones = Kit1.strings(cases["zones"])
    let dates = try Kit1.array(cases["dates"]).map { try Kit1.date($0, "dates") }
    let calendars = Kit1.strings(cases["calendars"])
    var tails: [[String: Any]] = []
    var lines: [[String: Any]] = []
    for zoneID in zones {
        guard let zone = TimeZone(identifier: zoneID) else { throw UsageError("unknown time zone \(zoneID)") }
        for d in dates {
            tails.append(["zone": zoneID, "date": Kit1.bits(d), "out": RecordingNaming.timestampTail(for: d, timeZone: zone)])
        }
        for calendarID in calendars {
            guard let identifier = kit1CalendarIdentifier(calendarID) else { throw UsageError("unknown calendar \(calendarID)") }
            var calendar = Calendar(identifier: identifier)
            calendar.timeZone = zone
            let command = try CalendarCommand(template: "{from}|{to}")
            for (i, d) in dates.enumerated() {
                let other = dates[(i + 1) % dates.count]
                lines.append([
                    "zone": zoneID, "calendar": calendarID, "from": Kit1.bits(d), "to": Kit1.bits(other),
                    "out": command.commandLine(from: d, to: other, calendar: calendar),
                ])
            }
        }
    }
    var names: [[String: Any]] = []
    for item in Kit1.array(cases["names"]) {
        let o = try Kit1.object(item, "names")
        let title = try Kit1.string(o["title"], "names.title"), current = try Kit1.string(o["current"], "names.current")
        let zoneID = try Kit1.string(o["zone"], "names.zone")
        guard let zone = TimeZone(identifier: zoneID) else { throw UsageError("unknown time zone \(zoneID)") }
        let start = try Kit1.date(o["start"], "names.start")
        names.append([
            "title": title, "current": current, "zone": zoneID, "start": Kit1.bits(start),
            "out": Kit1.orNull(RecordingNaming.name(title: title, currentName: current, start: start, timeZone: zone)),
        ])
    }
    var templates: [[String: Any]] = []
    for t in Kit1.strings(cases["templates"]) {
        do {
            let c = try CalendarCommand(template: t)
            templates.append(["in": t, "template": c.template])
        } catch {
            templates.append(["in": t, "error": Kit1.describe(error)])
        }
    }
    var configured: [[String: Any]] = []
    for item in Kit1.array(cases["configured"]) {
        guard let values = item as? [String: String] else { continue }
        do {
            let c = try CalendarCommand.configured(in: values)
            configured.append(["in": values, "template": c.template])
        } catch {
            configured.append(["in": values, "error": Kit1.describe(error)])
        }
    }
    try Kit1.writeJSON(
        ["tails": tails, "command_lines": lines, "names": names, "templates": templates, "configured": configured],
        files[1])
}

func kit1CalendarIdentifier(_ name: String) -> Calendar.Identifier? {
    switch name {
    case "gregorian": return .gregorian
    case "buddhist": return .buddhist
    case "japanese": return .japanese
    case "hebrew": return .hebrew
    case "islamicUmmAlQura": return .islamicUmmAlQura
    case "iso8601": return .iso8601
    case "persian": return .persian
    default: return nil
    }
}
