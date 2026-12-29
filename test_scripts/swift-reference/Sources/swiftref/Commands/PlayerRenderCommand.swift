// swiftref player-render — the app's `BlockReader`
// (`Sources/untype-studio/Model/PlayerController.swift`, compiled into this
// target through the link `Sources/swiftref/App/PlayerController.swift`).
//
// Runs a script against the ORIGINAL `BlockReader` and writes, for every
// block it hands to `onBlock` (what the player would schedule on its
// `AVAudioPlayerNode`), one line with a checksum of the samples. This
// command stands where the player node stands: it keeps the blocks it was
// given as "outstanding" and reports them back with
// `blockConsumed(generation:)` when the script says so.
//
// Script: one command per line; empty lines and lines starting with `#`
// are skipped.
//   track <microphone|system|mixed> <path>   a track for `open` (the path is the rest of the line)
//   open                                     `BlockReader(tracks:)`
//   filter <on|off>                          `setEchoFilter`
//   settings <strength> <off|low|high> <stable|fast>   `setSettings`
//   mute [role]…                             `setMuted` with exactly these roles
//   silence-clear                            `ChannelSilence.clear()` then `setSilence`
//   silence-add <role> <start> <end> <duration>   `ChannelSilence.add(_:to:duration:)` then `setSilence`
//   delay <seconds>                          `setReferenceDelay(seconds:)`
//   start <frame>                            `start(at:)`
//   consume <count>                          the oldest <count> outstanding blocks finished playing
//   drain                                    `consume` until nothing is outstanding
//   stale <generation>                       `blockConsumed(generation:)` with that generation, no block
//   cancel                                   `cancel()`
//   drop                                     what `node.stop()` does: every outstanding block is reported back
//   running                                  `isRunning`
//
// After every call of `blockConsumed` the reader's queue is flushed with a
// read of `isRunning` (a `queue.sync`), so the block it produces in answer
// is in the output before the next command runs.
//
// Output lines:
//   open rate=<hz> channels=<n> length=<frames> echo=<true|false>
//   open-error <error.localizedDescription>
//   block <index> gen=<generation> frames=<n> channels=<n> last=<true|false> sha256=<hex>
//   start <frame> | cancel | running <bool>
//   consumed block=<index> gen=<g> -> <bool>   (or `consumed none`)
//   dropped block=<index> gen=<g> -> <bool>
//   stale gen=<g> -> <bool>
// The checksum is SHA-256 over the block's samples as little-endian
// Float32, channel 0 first, then channel 1. `--dump <file>` also writes
// those bytes, block after block.

import AVFoundation
import CryptoKit
import Foundation
import NtakkerCore
import UntypeStudioKit

let playerRenderSubcommand = Subcommand(
    name: "player-render",
    summary: "the app's BlockReader (player) run by a script; a checksum per block it would schedule",
    usage: "--script <file> --out <file> [--dump <file>]",
    run: runPlayerRender
)

private final class PlayerRenderState: @unchecked Sendable {
    private let lock = NSLock()
    private var lines: [String] = []
    private var outstanding: [(index: Int, generation: Int)] = []
    private var nextIndex = 0
    private var dump = Data()
    let wantsDump: Bool

    init(wantsDump: Bool) { self.wantsDump = wantsDump }

    func line(_ text: String) {
        lock.lock(); defer { lock.unlock() }
        lines.append(text)
    }

    /// Called on the reader queue with each block.
    func block(_ buffer: AVAudioPCMBuffer, last: Bool, generation: Int) {
        let n = Int(buffer.frameLength)
        let channels = Int(buffer.format.channelCount)
        var bytes = Data(capacity: n * channels * 4)
        for c in 0..<channels {
            let p = buffer.floatChannelData![c]
            for i in 0..<n {
                withUnsafeBytes(of: p[i].bitPattern.littleEndian) { bytes.append(contentsOf: $0) }
            }
        }
        let digest = SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
        lock.lock(); defer { lock.unlock() }
        lines.append("block \(nextIndex) gen=\(generation) frames=\(n) channels=\(channels) last=\(last) sha256=\(digest)")
        outstanding.append((nextIndex, generation))
        nextIndex += 1
        if wantsDump { dump.append(bytes) }
    }

    func popOutstanding() -> (index: Int, generation: Int)? {
        lock.lock(); defer { lock.unlock() }
        return outstanding.isEmpty ? nil : outstanding.removeFirst()
    }

    func text() -> String {
        lock.lock(); defer { lock.unlock() }
        return lines.joined(separator: "\n") + "\n"
    }

    func dumpData() -> Data {
        lock.lock(); defer { lock.unlock() }
        return dump
    }
}

private func playerRenderRole(_ raw: String) throws -> AudioTrackRole {
    guard let role = AudioTrackRole(rawValue: raw) else {
        throw UsageError("'\(raw)' is not one of microphone, system, mixed")
    }
    return role
}

private func playerRenderDouble(_ raw: String) throws -> Double {
    guard let value = Double(raw) else { throw UsageError("'\(raw)' is not a number") }
    return value
}

private func playerRenderInt(_ raw: String) throws -> Int {
    guard let value = Int(raw) else { throw UsageError("'\(raw)' is not a whole number") }
    return value
}

private func runPlayerRender(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["script", "out", "dump"])
    let script = try String(contentsOf: URL(fileURLWithPath: try args.required("script")), encoding: .utf8)
    let outPath = try args.required("out")
    let dumpPath = try args.optional("dump")
    _ = try args.positionals(0, "none")

    let state = PlayerRenderState(wantsDump: dumpPath != nil)
    var tracks: [AudioTrack] = []
    var reader: BlockReader?
    var silence = ChannelSilence()

    func opened() throws -> BlockReader {
        guard let reader else { throw UsageError("the script uses the reader before a successful `open`") }
        return reader
    }
    /// `blockConsumed`, then wait for the reader queue to have answered.
    func consumed(_ reader: BlockReader, _ generation: Int) -> Bool {
        let current = reader.blockConsumed(generation: generation)
        _ = reader.isRunning
        return current
    }

    scriptLoop: for rawLine in script.split(separator: "\n", omittingEmptySubsequences: false) {
        let line = rawLine.trimmingCharacters(in: .whitespaces)
        if line.isEmpty || line.hasPrefix("#") { continue }
        let words = line.split(separator: " ", omittingEmptySubsequences: true).map(String.init)
        let command = words[0]
        let rest = Array(words.dropFirst())
        func need(_ count: Int) throws {
            guard rest.count == count else { throw UsageError("`\(line)`: \(command) takes \(count) arguments") }
        }
        switch command {
        case "track":
            guard rest.count >= 2 else { throw UsageError("`\(line)`: track takes a role and a path") }
            let role = try playerRenderRole(rest[0])
            // The path is the rest of the line after the role.
            let afterCommand = line.dropFirst("track".count).drop(while: { $0 == " " })
            let path = afterCommand.dropFirst(rest[0].count).drop(while: { $0 == " " })
            tracks.append(AudioTrack(url: URL(fileURLWithPath: String(path)), role: role))
        case "open":
            try need(0)
            do {
                let r = try BlockReader(tracks: tracks)
                r.onBlock = { buffer, last, generation in state.block(buffer, last: last, generation: generation) }
                reader = r
                state.line("open rate=\(Int(r.format.sampleRate)) channels=\(r.format.channelCount) length=\(r.length) echo=\(r.hasEchoReference)")
            } catch {
                state.line("open-error \(error.localizedDescription)")
                break scriptLoop
            }
        case "filter":
            try need(1)
            guard rest[0] == "on" || rest[0] == "off" else { throw UsageError("`\(line)`: on or off") }
            try opened().setEchoFilter(rest[0] == "on")
        case "settings":
            try need(3)
            guard let suppression = EchoFilterSettings.Suppression(rawValue: rest[1]) else {
                throw UsageError("`\(line)`: suppression is one of off, low, high")
            }
            guard let adaptation = EchoFilterSettings.Adaptation(rawValue: rest[2]) else {
                throw UsageError("`\(line)`: adaptation is one of stable, fast")
            }
            try opened().setSettings(EchoFilterSettings(
                strength: try playerRenderDouble(rest[0]), suppression: suppression, adaptation: adaptation))
        case "mute":
            try opened().setMuted(Set(try rest.map(playerRenderRole)))
        case "silence-clear":
            try need(0)
            silence.clear()
            try opened().setSilence(silence)
        case "silence-add":
            try need(4)
            silence.add(
                CutRange(start: try playerRenderDouble(rest[1]), end: try playerRenderDouble(rest[2])),
                to: try playerRenderRole(rest[0]), duration: try playerRenderDouble(rest[3]))
            try opened().setSilence(silence)
        case "delay":
            try need(1)
            try opened().setReferenceDelay(seconds: try playerRenderDouble(rest[0]))
        case "start":
            try need(1)
            let frame = try playerRenderInt(rest[0])
            state.line("start \(frame)")
            try opened().start(at: AVAudioFramePosition(frame))
        case "consume":
            try need(1)
            let r = try opened()
            for _ in 0..<(try playerRenderInt(rest[0])) {
                guard let block = state.popOutstanding() else {
                    state.line("consumed none")
                    continue
                }
                let current = consumed(r, block.generation)
                state.line("consumed block=\(block.index) gen=\(block.generation) -> \(current)")
            }
        case "drain":
            try need(0)
            let r = try opened()
            while let block = state.popOutstanding() {
                let current = consumed(r, block.generation)
                state.line("consumed block=\(block.index) gen=\(block.generation) -> \(current)")
            }
        case "stale":
            try need(1)
            let generation = try playerRenderInt(rest[0])
            let current = consumed(try opened(), generation)
            state.line("stale gen=\(generation) -> \(current)")
        case "cancel":
            try need(0)
            try opened().cancel()
            state.line("cancel")
        case "drop":
            try need(0)
            let r = try opened()
            while let block = state.popOutstanding() {
                let current = consumed(r, block.generation)
                state.line("dropped block=\(block.index) gen=\(block.generation) -> \(current)")
            }
        case "running":
            try need(0)
            state.line("running \(try opened().isRunning)")
        default:
            throw UsageError("`\(line)`: unknown script command")
        }
    }
    if let reader { _ = reader.isRunning }

    try Data(state.text().utf8).write(to: URL(fileURLWithPath: outPath))
    if let dumpPath { try state.dumpData().write(to: URL(fileURLWithPath: dumpPath)) }
}
