// swiftref detail-format — what the open recording's left half computes
// (crates/untype-studio, views/recording_detail_view.rs and
// views/transcript_pane.rs). The app target is not part of this package, so
// the expressions below are copied verbatim from
// `untype-studio/Sources/untype-studio/Views/TranscriptPane.swift`
// (`SpeakerColor.color(for:)`, with the palette as indices) and
// `RecordingDetailView.swift` (`clampedInspectorWidth`, the player's clock,
// the speed picker's titles, `WaveformLane`'s `max(0, min(duration, x / w * duration))`). See README.

import Foundation
import UntypeStudioKit

let detailFormatSubcommand = Subcommand(
    name: "detail-format",
    summary: "The detail view's speaker colours, inspector widths, clock, speed titles and waveform times",
    usage: "<cases.json> <out.json>",
    run: runDetailFormat
)

/// `SpeakerColor.color(for:)`: the index into `palette`
/// (`[.blue, .orange, .green, .purple, .pink, .teal, .brown, .indigo, .mint, .red]`).
private func detailSpeakerColorIndex(_ key: String) -> Int {
    let paletteCount = 10
    if key == "source:microphone" { return 0 }
    if key == "source:system" { return 1 }
    let n = key.unicodeScalars.reduce(UInt32(0)) { ($0 &* 31) &+ $1.value }
    return Int(n % UInt32(paletteCount))
}

/// `RecordingDetailView.clampedInspectorWidth(_:available:)`.
private func detailClampedInspectorWidth(_ proposed: Double, available: Double) -> Double {
    let inspectorMinWidth: Double = 300
    let transcriptMinWidth: Double = 380
    let maxWidth = max(inspectorMinWidth, available - transcriptMinWidth - 1)
    return min(max(proposed, inspectorMinWidth), maxWidth)
}

/// `WaveformLane`'s gesture: `max(0, min(duration, x / w * duration))`.
private func detailTime(at x: Double, width w: Double, duration: Double) -> Double {
    max(0, min(duration, x / w * duration))
}

private func runDetailFormat(_ arguments: [String]) throws {
    guard arguments.count == 2 else { throw UsageError("expected <cases.json> <out.json>") }
    let data = try Data(contentsOf: URL(fileURLWithPath: arguments[0]))
    guard let cases = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
        throw UsageError("the cases file is not a JSON object")
    }
    let keys = cases["speakerKeys"] as? [String] ?? []
    let widths = cases["widths"] as? [[Double]] ?? []
    let clocks = cases["clocks"] as? [[Double]] ?? []
    let rates = cases["rates"] as? [Double] ?? []
    let times = cases["times"] as? [[Double]] ?? []
    let out: [String: Any] = [
        "speakerColors": keys.map { detailSpeakerColorIndex($0) },
        "widths": widths.map { detailClampedInspectorWidth($0[0], available: $0[1]) },
        "clocks": clocks.map {
            "\(StudioAsk.timecode($0[0], longForm: true)) / \(StudioAsk.timecode($0[1], longForm: true))"
        },
        "rates": rates.map { r -> String in let r = Float(r); return r == 1 ? "1×" : String(format: "%g×", r) },
        "times": times.map { detailTime(at: $0[0], width: $0[1], duration: $0[2]) },
    ]
    let json = try JSONSerialization.data(withJSONObject: out, options: [.prettyPrinted, .sortedKeys])
    try json.write(to: URL(fileURLWithPath: arguments[1]))
}
