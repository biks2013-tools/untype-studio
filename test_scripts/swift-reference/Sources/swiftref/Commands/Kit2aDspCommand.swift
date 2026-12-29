// swiftref kit2a-dsp — the echo filter's signal processing on signals a
// JSON file describes: `EchoProcessor`, `ResidualEchoSuppressor`,
// `EchoDelayEstimator.estimate(mic:system:)`, `WaveformPeaks.combined`.
// No files are read but the cases. See README.

import Foundation
import NtakkerCore
import UntypeStudioKit

let kit2aDspSubcommand = Subcommand(
    name: "kit2a-dsp",
    summary: "EchoProcessor, ResidualEchoSuppressor, EchoDelayEstimator.estimate and WaveformPeaks.combined on described signals",
    usage: "[--raw <folder>] <cases.json> <out.json>",
    run: runKit2aDsp
)

private func runKit2aDsp(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["raw"])
    let rawDir = try args.optional("raw")
    let files = try args.positionals(2, "cases.json out.json")
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")
    if let rawDir {
        try FileManager.default.createDirectory(atPath: rawDir, withIntermediateDirectories: true)
    }
    func keep(_ name: String, _ samples: [Float]) throws {
        if let rawDir { try RawAudio.write(samples, to: rawDir + "/" + name + ".f32") }
    }

    var out: [String: Any] = [:]

    // EchoProcessor.
    var processors: [[String: Any]] = []
    for item in Kit1.array(cases["processor"]) {
        let o = try Kit1.object(item, "processor")
        let name = try Kit1.string(o["name"], "processor.name")
        let rate = try Kit1.double(o["rate"], "\(name).rate")
        let block = try Kit2a.int(o["block"], "\(name).block")
        let settings = try Kit2a.echoSettings(o["settings"], "\(name).settings")
        let mic = try Kit2a.signal(o["mic"], "\(name).mic")
        let reference = try Kit2a.signal(o["ref"], "\(name).ref")
        // Events, each before the block that starts at its frame; several
        // at one frame run in the order they are listed.
        var events: [(at: Int, run: (EchoProcessor) -> Void)] = []
        for eItem in Kit1.array(o["events"]) {
            let e = try Kit1.object(eItem, "\(name).event")
            let at = try Kit2a.int(e["at"], "\(name).event.at")
            switch try Kit1.string(e["do"], "\(name).event.do") {
            case "update":
                let new = try Kit2a.echoSettings(e["settings"], "\(name).event.settings")
                events.append((at, { $0.update(new) }))
            case "reset": events.append((at, { $0.resetTimeline() }))
            case "clear": events.append((at, { $0.resetEchoPath() }))
            default: throw UsageError("\(name).event.do: not one of update, reset, clear")
            }
        }
        var silent: [Range<Int>] = []
        for pair in Kit1.array(o["no_output"]) {
            guard let p = pair as? [Any], p.count == 2 else { throw UsageError("\(name).no_output: expected [from, to]") }
            let from = try Kit2a.int(p[0], "\(name).no_output")
            let to = try Kit2a.int(p[1], "\(name).no_output")
            silent.append(from..<to)
        }
        let processor = EchoProcessor(sampleRate: rate, settings: settings)
        var result: [Float] = []
        result.reserveCapacity(mic.count)
        let cuts = events.map(\.at) + silent.flatMap { [$0.lowerBound, $0.upperBound] }
        BlockPlan(total: mic.count, block: block, cuts: cuts).forEachBlock { start, end in
            for event in events where event.at == start { event.run(processor) }
            let produce = !silent.contains { $0.contains(start) }
            result += processor.process(mic: slice(mic, start, end), reference: slice(reference, start, end),
                                        produceOutput: produce)
        }
        try keep(name, result)
        processors.append(["name": name, "latency": processor.latency, "out": Kit2a.summary(result)])
    }
    out["processor"] = processors

    // ResidualEchoSuppressor.
    var suppressors: [[String: Any]] = []
    for item in Kit1.array(cases["suppressor"]) {
        let o = try Kit1.object(item, "suppressor")
        let name = try Kit1.string(o["name"], "suppressor.name")
        let block = try Kit2a.int(o["block"], "\(name).block")
        let output = try Kit2a.signal(o["output"], "\(name).output")
        let echo = try Kit2a.signal(o["echo"], "\(name).echo")
        let resets = try Kit1.array(o["reset_at"]).map { try Kit2a.int($0, "\(name).reset_at") }
        let over = try Kit2a.float(o["over"], "\(name).over")
        let floor = try Kit2a.float(o["floor"], "\(name).floor")
        let suppressor = ResidualEchoSuppressor(overSubtraction: over, floor: floor)
        var result: [Float] = []
        BlockPlan(total: output.count, block: block, cuts: resets).forEachBlock { start, end in
            if resets.contains(start) { suppressor.reset() }
            result += suppressor.process(output: slice(output, start, end), echo: slice(echo, start, end))
        }
        try keep(name, result)
        suppressors.append(["name": name, "latency": suppressor.latency, "out": Kit2a.summary(result)])
    }
    out["suppressor"] = suppressors

    // EchoDelayEstimator.estimate(mic:system:).
    var delays: [[String: Any]] = []
    for item in Kit1.array(cases["delay"]) {
        let o = try Kit1.object(item, "delay")
        let name = try Kit1.string(o["name"], "delay.name")
        let mic = try Kit2a.signal(o["mic"], "\(name).mic")
        let system = try Kit2a.signal(o["system"], "\(name).system")
        let lag = EchoDelayEstimator.estimate(mic: mic, system: system)
        delays.append(["name": name, "lag": lag.map { Kit1.bits($0) as Any } ?? NSNull()])
    }
    out["delay"] = delays
    out["constants"] = [
        "maxLagMs": EchoDelayEstimator.maxLagMs,
        "referenceMargin": Kit1.bits(EchoDelayEstimator.referenceMargin),
        "warmUpSeconds": Kit1.bits(EchoCleaner.warmUpSeconds),
        "frameSize": ResidualEchoSuppressor.frameSize,
        "hop": ResidualEchoSuppressor.hop,
    ] as [String: Any]

    // WaveformPeaks.combined.
    var combined: [[String: Any]] = []
    for item in Kit1.array(cases["combined"]) {
        let o = try Kit1.object(item, "combined")
        let parts = try Kit1.array(o["parts"]).map { pItem -> WaveformPeaks in
            let p = try Kit1.object(pItem, "combined.part")
            return WaveformPeaks(
                peaks: try Kit1.array(p["peaks"]).map { try Kit2a.float($0, "combined.peaks") },
                duration: try Kit1.double(p["duration"], "combined.duration"))
        }
        let c = WaveformPeaks.combined(parts)
        combined.append([
            "name": try Kit1.string(o["name"], "combined.name"),
            "peaks": c.peaks.map { Kit1.bits($0) }, "duration": Kit1.bits(c.duration),
        ])
    }
    out["combined"] = combined

    try Kit1.writeJSON(out, files[1])
}
