// swiftref aec — NtakkerCore's SoftwareAECProcessor, sample-aligned path.
//
// Reads a mono microphone file and a mono reference file (raw little-endian
// Float32), runs them block by block through `processAligned`, and writes
// what it returned, block after block, to the output file.
//
// Block `start..<end` passes `mic[start..<end]` and `reference[start..<end]`;
// where the reference file is shorter than the microphone file the
// reference slice is shorter (or empty), exactly as given to the processor.
//
// `--reset-at <frame>` calls `resetAlignedTimeline()` before the block that
// starts at <frame>; `--reset-at <frame>:clear` calls
// `resetAlignedTimeline(clearingEchoPath: true)`. A block never spans a
// reset: it is cut short at the reset's frame.
//
// Standard output: one line with the processor's statistics afterwards.

import Foundation
import NtakkerCore

let aecSubcommand = Subcommand(
    name: "aec",
    summary: "SoftwareAECProcessor.processAligned over raw Float32 files",
    usage: "--rate <hz> --config <standard|playback|fast|stable> --block <frames> "
        + "<mic.f32> <ref.f32> <out.f32> [--reset-at <frame>[:clear]]…",
    run: runAec
)

/// The configurations the studio builds, by name.
///
/// * `standard` — `Configuration()`, the live-capture defaults, at the
///   given rate.
/// * `playback` — `SoftwareAECProcessor.playbackConfiguration(sampleRate:)`.
/// * `fast` — what `EchoProcessor.makeCanceller(adaptation: .fast)` builds
///   (the same call as `playback`).
/// * `stable` — what `EchoProcessor.makeCanceller(adaptation: .stable)`
///   builds. `makeCanceller` is internal to UntypeStudioKit, so its
///   arguments are repeated here (EchoProcessor.swift lines 67–70); the
///   `echo-processor` subcommand goes through the real one.
func aecConfiguration(named name: String, sampleRate: Double) throws -> SoftwareAECProcessor.Configuration {
    switch name {
    case "standard":
        return SoftwareAECProcessor.Configuration(sampleRate: sampleRate)
    case "playback", "fast":
        return SoftwareAECProcessor.playbackConfiguration(sampleRate: sampleRate)
    case "stable":
        return SoftwareAECProcessor.Configuration(
            filterLength: 4096, stepSize: 0.05, channels: 1, sampleRate: sampleRate,
            stepMax: 0.05, leakage: 1e-6
        )
    default:
        throw UsageError("--config: '\(name)' is not one of standard, playback, fast, stable")
    }
}

/// `<frame>` or `<frame>:clear`.
func parseReset(_ raw: String, total: Int) throws -> (frame: Int, clear: Bool) {
    let parts = raw.split(separator: ":", omittingEmptySubsequences: false)
    guard parts.count == 1 || (parts.count == 2 && parts[1] == "clear"), let frame = Int(parts[0]) else {
        throw UsageError("--reset-at: '\(raw)' is not <frame> or <frame>:clear")
    }
    guard frame >= 0 && frame < total else {
        throw UsageError("--reset-at: frame \(frame) is outside the microphone file (0..<\(total))")
    }
    return (frame, parts.count == 2)
}

private func runAec(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["rate", "config", "block", "reset-at"])
    let rate = try args.requiredDouble("rate")
    let block = try args.requiredInt("block")
    guard block > 0 else { throw UsageError("--block must be > 0") }
    let files = try args.positionals(3, "mic.f32 ref.f32 out.f32")
    let config = try aecConfiguration(named: try args.required("config"), sampleRate: rate)

    let mic = try RawAudio.read(files[0])
    let reference = try RawAudio.read(files[1])
    let resets = try args.all("reset-at").map { try parseReset($0, total: mic.count) }

    let aec = SoftwareAECProcessor(config: config)
    var out: [Float] = []
    out.reserveCapacity(mic.count)
    let plan = BlockPlan(total: mic.count, block: block, cuts: resets.map(\.frame))
    plan.forEachBlock { start, end in
        // Resets given for this frame, in the order of the command line.
        for reset in resets where reset.frame == start {
            aec.resetAlignedTimeline(clearingEchoPath: reset.clear)
        }
        out += aec.processAligned(mic: slice(mic, start, end), reference: slice(reference, start, end))
    }
    try RawAudio.write(out, to: files[2])

    let stats = aec.snapshotStatistics()
    print("samplesProcessed=\(stats.samplesProcessed) updatesSkippedRefSilence=\(stats.updatesSkippedRefSilence) "
        + "updatesSkippedDoubleTalk=\(stats.updatesSkippedDoubleTalk) divergenceResets=\(stats.divergenceResets)")
}
