// swiftref echo-processor — UntypeStudioKit's EchoProcessor
// (NLMS canceller → ResidualEchoSuppressor → strength mix).
//
// Reads a mono microphone file and a mono reference file (raw little-endian
// Float32), runs them block by block through `EchoProcessor.process`, and
// writes what it returned, block after block, to the output file. Blocks
// are cut as in `swiftref aec` (the reference slice is clipped to the
// reference file's length).
//
// Events, each taking place before the block that starts at its frame (a
// block never spans one). Several events at one frame run in this order:
// updates, then resets, each kind in command-line order.
//   --update-at <frame>:<strength>:<off|low|high>:<stable|fast>
//                               `update(_:)` with these settings
//   --reset-at <frame>          `resetTimeline()` (after a seek)
//   --reset-at <frame>:clear    `resetEchoPath()` (the delay changed)
//   --no-output <from>:<to>     blocks starting in from..<to are processed
//                               with `produceOutput: false`
//
// Standard output: one line with the processor's latency afterwards.

import Foundation
import NtakkerCore
import UntypeStudioKit

let echoProcessorSubcommand = Subcommand(
    name: "echo-processor",
    summary: "EchoProcessor.process (canceller, residual suppressor, strength mix) over raw Float32 files",
    usage: "--rate <hz> --strength <0…1> --suppression <off|low|high> --adaptation <stable|fast> "
        + "--block <frames> <mic.f32> <ref.f32> <out.f32> [--reset-at <frame>[:clear]]… "
        + "[--update-at <frame>:<strength>:<suppression>:<adaptation>]… [--no-output <from>:<to>]…",
    run: runEchoProcessor
)

private func echoSettings(strength: String, suppression: String, adaptation: String,
                          option: String) throws -> EchoFilterSettings {
    guard let s = Double(strength) else { throw UsageError("\(option): '\(strength)' is not a number") }
    guard let sup = EchoFilterSettings.Suppression(rawValue: suppression) else {
        throw UsageError("\(option): '\(suppression)' is not one of off, low, high")
    }
    guard let ada = EchoFilterSettings.Adaptation(rawValue: adaptation) else {
        throw UsageError("\(option): '\(adaptation)' is not one of stable, fast")
    }
    return EchoFilterSettings(strength: s, suppression: sup, adaptation: ada)
}

private func runEchoProcessor(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["rate", "strength", "suppression", "adaptation", "block", "reset-at", "update-at", "no-output"])
    let rate = try args.requiredDouble("rate")
    let block = try args.requiredInt("block")
    guard block > 0 else { throw UsageError("--block must be > 0") }
    let files = try args.positionals(3, "mic.f32 ref.f32 out.f32")
    let settings = try echoSettings(
        strength: try args.required("strength"),
        suppression: try args.required("suppression"),
        adaptation: try args.required("adaptation"),
        option: "settings"
    )

    let mic = try RawAudio.read(files[0])
    let reference = try RawAudio.read(files[1])
    let resets = try args.all("reset-at").map { try parseReset($0, total: mic.count) }
    let updates: [(frame: Int, settings: EchoFilterSettings)] = try args.all("update-at").map { raw in
        let parts = raw.split(separator: ":", omittingEmptySubsequences: false).map(String.init)
        guard parts.count == 4, let frame = Int(parts[0]), frame >= 0, frame < mic.count else {
            throw UsageError("--update-at: '\(raw)' is not <frame>:<strength>:<suppression>:<adaptation> inside the microphone file")
        }
        return (frame, try echoSettings(strength: parts[1], suppression: parts[2], adaptation: parts[3],
                                        option: "--update-at"))
    }
    let silent: [Range<Int>] = try args.all("no-output").map { raw in
        let parts = raw.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count == 2, let from = Int(parts[0]), let to = Int(parts[1]), from >= 0, to >= from else {
            throw UsageError("--no-output: '\(raw)' is not <from>:<to>")
        }
        return from..<to
    }

    let processor = EchoProcessor(sampleRate: rate, settings: settings)
    var out: [Float] = []
    out.reserveCapacity(mic.count)
    let cuts = resets.map(\.frame) + updates.map(\.frame) + silent.flatMap { [$0.lowerBound, $0.upperBound] }
    let plan = BlockPlan(total: mic.count, block: block, cuts: cuts)
    plan.forEachBlock { start, end in
        for update in updates where update.frame == start {
            processor.update(update.settings)
        }
        for reset in resets where reset.frame == start {
            if reset.clear { processor.resetEchoPath() } else { processor.resetTimeline() }
        }
        let produce = !silent.contains { $0.contains(start) }
        out += processor.process(mic: slice(mic, start, end), reference: slice(reference, start, end),
                                 produceOutput: produce)
    }
    try RawAudio.write(out, to: files[2])
    print("latency=\(processor.latency)")
}
