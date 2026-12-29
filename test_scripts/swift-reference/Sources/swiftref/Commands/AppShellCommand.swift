// swiftref app-shell — the text the app's shell and library sidebar show
// (crates/untype-studio, phase A). The app target is not part of this
// package, so the functions below are copied verbatim from
// `untype-studio/Sources/untype-studio/Views/MarkdownText.swift` (`blocks`,
// `inline`) and `LibrarySidebar.swift` (`months`' key, `RecordingRow`'s date,
// `trashMessage`'s size); `StudioAsk.timecode` is the kit's. See README.

import Foundation
import UntypeStudioKit

let appShellSubcommand = Subcommand(
    name: "app-shell",
    summary: "MarkdownText blocks and inline runs, the sidebar's month titles, row dates, sizes and timecodes",
    usage: "<cases.json> <out.json>",
    run: runAppShell
)

private enum AppShellBlock {
    case heading(Int, String)
    case bullet(Int, String, checked: Bool?)
    case rule
    case paragraph(String)
}

/// `MarkdownText.blocks`, verbatim.
private func appShellBlocks(_ markdown: String) -> [AppShellBlock] {
    var out: [AppShellBlock] = []
    var paragraph: [String] = []
    func flush() {
        if !paragraph.isEmpty { out.append(.paragraph(paragraph.joined(separator: " "))) }
        paragraph = []
    }
    for raw in markdown.components(separatedBy: "\n") {
        let indent = raw.prefix(while: { $0 == " " }).count / 2
        let line = raw.trimmingCharacters(in: .whitespaces)
        if line.isEmpty { flush(); continue }
        if line == "---" || line == "***" { flush(); out.append(.rule); continue }
        if line.hasPrefix("#") {
            let level = line.prefix(while: { $0 == "#" }).count
            flush()
            out.append(.heading(level, line.dropFirst(level).trimmingCharacters(in: .whitespaces)))
            continue
        }
        if line.hasPrefix("- ") || line.hasPrefix("* ") || line.hasPrefix("+ ") {
            flush()
            var item = String(line.dropFirst(2))
            var checked: Bool?
            if item.hasPrefix("[ ] ") { checked = false; item = String(item.dropFirst(4)) }
            else if item.lowercased().hasPrefix("[x] ") { checked = true; item = String(item.dropFirst(4)) }
            out.append(.bullet(indent, item, checked: checked))
            continue
        }
        if let dot = line.firstIndex(of: "."), line[..<dot].allSatisfy(\.isNumber), !line[..<dot].isEmpty,
           line[line.index(after: dot)...].hasPrefix(" ") {
            // A numbered item keeps its number as written.
            flush()
            out.append(.paragraph(line))
            continue
        }
        paragraph.append(line)
    }
    flush()
    return out
}

/// `MarkdownText.inline`, as the runs of the attributed string it shows
/// (neighbouring runs with the same intent and link are one run).
private func appShellInline(_ text: String) -> [[String: Any]] {
    let linked = TimecodeLinks.linkify(text)
    guard let attributed = try? AttributedString(
        markdown: linked,
        options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)
    ) else {
        return [["text": text, "intent": 0, "link": NSNull()]]
    }
    var out: [(String, UInt, String?)] = []
    for run in attributed.runs {
        let piece = String(attributed[run.range].characters)
        let intent = run.inlinePresentationIntent?.rawValue ?? 0
        let link = run.link?.absoluteString
        if let last = out.last, last.1 == intent, last.2 == link {
            out[out.count - 1].0 += piece
        } else {
            out.append((piece, intent, link))
        }
    }
    return out.map { ["text": $0.0, "intent": Int($0.1), "link": Kit1.orNull($0.2)] }
}

private func runAppShell(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow([])
    let files = try args.positionals(2, "cases.json out.json")
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")

    var markdown: [[String: Any]] = []
    for text in Kit1.strings(cases["markdown"]) {
        var blocks: [[String: Any]] = []
        for block in appShellBlocks(text) {
            switch block {
            case .heading(let level, let t):
                blocks.append(["kind": "heading", "level": level, "text": t, "inline": appShellInline(t)])
            case .bullet(let indent, let t, let checked):
                blocks.append([
                    "kind": "bullet", "indent": indent, "text": t,
                    "checked": checked.map { $0 as Any } ?? NSNull(), "inline": appShellInline(t),
                ])
            case .rule:
                blocks.append(["kind": "rule"])
            case .paragraph(let t):
                blocks.append(["kind": "paragraph", "text": t, "inline": appShellInline(t)])
            }
        }
        markdown.append(["in": text, "blocks": blocks])
    }

    // LibrarySidebar.months: the group's title.
    let f = DateFormatter()
    f.dateFormat = "LLLL yyyy"
    var dates: [[String: Any]] = []
    for item in Kit1.array(cases["dates"]) {
        let t = try Kit1.double(item, "dates")
        let d = Date(timeIntervalSinceReferenceDate: t)
        dates.append([
            "t": t,
            "month": d == .distantPast ? "Undated" : f.string(from: d),
            // RecordingRow: Text(recording.createdAt, format: …)
            "row": d.formatted(.dateTime.day().month(.abbreviated).hour().minute()),
        ])
    }
    var bytes: [[String: Any]] = []
    for item in Kit1.array(cases["bytes"]) {
        guard let n = item as? NSNumber else { throw UsageError("bytes: not a number") }
        bytes.append(["bytes": n, "out": ByteCountFormatter.string(fromByteCount: n.int64Value, countStyle: .file)])
    }
    var timecodes: [[String: Any]] = []
    for item in Kit1.array(cases["timecodes"]) {
        let t = try Kit1.double(item, "timecodes")
        // SearchHitRow: StudioAsk.timecode(hit.start, longForm: hit.start >= 3600)
        timecodes.append(["t": t, "out": StudioAsk.timecode(t, longForm: t >= 3600)])
    }
    try Kit1.writeJSON(
        [
            "locale": Locale.current.identifier, "zone": TimeZone.current.identifier,
            "markdown": markdown, "dates": dates, "bytes": bytes, "timecodes": timecodes,
        ],
        files[1])
}
