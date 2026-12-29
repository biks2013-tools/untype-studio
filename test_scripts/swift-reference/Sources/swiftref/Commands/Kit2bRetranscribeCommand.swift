// swiftref kit2b-chunking / kit2b-make-provider — `Retranscriber`: where it
// cuts audio (`cutPoint`, `quietCut`, `rms`, `forEachChunk`), whole runs
// with a scripted provider, and `makeProvider`. See README.

import AVFoundation
import Foundation
import NtakkerCore
@testable import UntypeStudioKit

let kit2bChunkingSubcommand = Subcommand(
    name: "kit2b-chunking",
    summary: "Retranscriber: cut points of sample buffers, the chunks of audio files, and runs with a scripted provider",
    usage: "--dir <empty folder> <cases.json> <out.json>   (TZ chooses the time zone of the file names)",
    run: runKit2bChunking
)

let kit2bMakeProviderSubcommand = Subcommand(
    name: "kit2b-make-provider",
    summary: "Retranscriber.makeProvider for a JSON file of cases, with the settings file under CFFIXED_USER_HOME",
    usage: "<cases.json> <out.json>   (CFFIXED_USER_HOME must name a scratch home folder)",
    run: runKit2bMakeProvider
)

// MARK: - A scripted provider

/// Answers call `n` with `script[n % count]`, notes what it was given, and
/// at a chosen call fails or cancels the task it runs in.
private final class ScriptedProvider: TranscriptionProvider, @unchecked Sendable {
    struct Failure: Error, LocalizedError {
        var errorDescription: String? { "scripted failure" }
    }

    let id: String
    let displayName = "Scripted"
    let supportedModes: Set<TranscriptionMode> = [.batch]
    let chunkPolicy: ChunkPolicy
    private let script: [String]
    private let cancelAt: Int?
    private let failAt: Int?
    private let prepareFails: Bool
    private let lock = NSLock()
    private(set) var calls: [[String: Any]] = []
    private(set) var prepared = 0

    init(id: String, script: [String], policy: ChunkPolicy, cancelAt: Int?, failAt: Int?, prepareFails: Bool) {
        self.id = id
        self.script = script
        self.chunkPolicy = policy
        self.cancelAt = cancelAt
        self.failAt = failAt
        self.prepareFails = prepareFails
    }

    func prepare() async throws {
        lock.withLock { prepared += 1 }
        if prepareFails { throw Failure() }
    }

    func transcribe(samples: [Float], source: SourceTag, options: TranscriptionOptions) async throws -> String {
        let n: Int = lock.withLock {
            calls.append([
                "count": samples.count, "sum": Kit2b.checksum(samples), "source": source.rawValue,
                "provider_id": options.providerId,
            ])
            return calls.count - 1
        }
        if n == failAt { throw Failure() }
        // The task is cancelled while the provider works: the answer still
        // comes back, and the run stops before the next chunk.
        if n == cancelAt { withUnsafeCurrentTask { $0?.cancel() } }
        return script.isEmpty ? "" : script[n % script.count]
    }

    func openStreamingSession(source: SourceTag, options: TranscriptionOptions) async throws -> any StreamingTranscriptionSession {
        throw NtakkerError.transcriptionConfigConflict(reason: "scripted provider does not stream")
    }
}

private final class ProgressLog: @unchecked Sendable {
    private let lock = NSLock()
    private var items: [[String: Any]] = []
    func add(_ p: RetranscribeProgress) {
        lock.withLock {
            items.append([
                "fraction": Kit1.bits(p.fraction), "segments": p.segmentsSoFar, "last": Kit1.orNull(p.lastText),
            ])
        }
    }
    var all: [[String: Any]] { lock.withLock { items } }
}

private final class ChunkLog: @unchecked Sendable {
    var items: [[String: Any]] = []
}

// MARK: - kit2b-chunking

private func runKit2bChunking(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["dir"])
    let dir = try Kit1.emptyDirectory(try args.required("dir"))
    let files = try args.positionals(2, "cases.json out.json")
    let casesURL = URL(fileURLWithPath: files[0])
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")
    let fm = FileManager.default
    var out: [String: Any] = [
        "time_zone": TimeZone.current.identifier,
        "constants": [
            "sample_rate": Kit1.bits(Retranscriber.sampleRate),
            "frame_samples": Retranscriber.frameSamples,
            "batch_provider_ids": Retranscriber.batchProviderIds,
            "cloud_chunking": policyText(Retranscriber.cloudChunking),
            "silence_threshold": Kit1.bits(TranscriptSanitizer.silenceThreshold),
        ] as [String: Any],
    ]

    // Cut points of sample buffers.
    out["cuts"] = try Kit1.array(cases["cuts"]).map { item -> [String: Any] in
        let c = try Kit1.object(item, "cuts")
        let name = try Kit1.string(c["name"], "cuts.name")
        let samples = try Kit2b.samples(c["samples"], name)
        let targetN = Int(try Kit1.double(c["target_n"], "\(name).target_n"))
        let maxN = Int(try Kit1.double(c["max_n"], "\(name).max_n"))
        var result: [String: Any] = [
            "name": name, "samples": c["samples"] ?? NSNull(), "target_n": targetN, "max_n": maxN,
            "count": samples.count, "sum": Kit2b.checksum(samples),
            "cut": Retranscriber.cutPoint(in: samples, targetN: targetN, maxN: maxN),
        ]
        // The two calls of `forEachChunk` (line 227) and `cutPoint` (line 245).
        result["quiet_to_count"] = Retranscriber.quietCut(in: samples, from: targetN, to: samples.count)
            .map { $0 as Any } ?? NSNull()
        result["quiet_to_upper"] = Retranscriber.quietCut(in: samples, from: targetN, to: min(samples.count, maxN))
            .map { $0 as Any } ?? NSNull()
        // The level of every whole frame from `targetN` on (at most 64).
        var levels: [String] = []
        var i = targetN
        while i + Retranscriber.frameSamples <= samples.count, levels.count < 64 {
            levels.append(Kit1.bits(Retranscriber.rms(samples, i, Retranscriber.frameSamples)))
            i += Retranscriber.frameSamples
        }
        result["rms"] = levels
        return result
    }

    // The chunks of audio files.
    out["files"] = try Kit1.array(cases["files"]).map { item -> [String: Any] in
        let c = try Kit1.object(item, "files")
        let name = try Kit1.string(c["name"], "files.name")
        let folder = dir.appendingPathComponent("files-\(name)")
        try fm.createDirectory(at: folder, withIntermediateDirectories: true)
        var result: [String: Any] = ["name": name, "policy": c["policy"] ?? NSNull()]
        let url: URL
        if let fixture = c["fixture"] as? String {
            // A file kept next to the cases (compressed audio).
            url = casesURL.deletingLastPathComponent().appendingPathComponent(fixture)
            result["fixture"] = fixture
        } else if let missing = c["missing"] as? String {
            url = folder.appendingPathComponent(missing)
            result["missing"] = missing
        } else if let text = c["not_audio"] as? String {
            url = folder.appendingPathComponent("broken.wav")
            try Data(text.utf8).write(to: url)
            result["not_audio"] = text
        } else {
            url = try Kit2b.writeTrack(c["track"] as Any, into: folder, "\(name).track")
            result["track"] = c["track"] ?? NSNull()
            result["sha256"] = try Kit2b.sha256(url)
        }
        let policy = try Kit2b.policy(c["policy"], "\(name).policy")
        let log = ChunkLog()
        do {
            try Kit1.runAsync {
                try await Retranscriber.forEachChunk(of: url, policy: policy) { samples, start, fraction in
                    log.items.append([
                        "start": Kit1.bits(start), "count": samples.count, "sum": Kit2b.checksum(samples),
                        "fraction": Kit1.bits(fraction),
                        "peak": Kit1.bits(TranscriptSanitizer.peak(samples)),
                    ])
                }
            }
            result["error"] = NSNull()
        } catch {
            result["error"] = Kit2b.errorObject(error)
        }
        result["chunks"] = log.items
        return result
    }

    // Whole runs.
    out["runs"] = try Kit1.array(cases["runs"]).map { item -> [String: Any] in
        let c = try Kit1.object(item, "runs")
        let name = try Kit1.string(c["name"], "runs.name")
        let folder = dir.appendingPathComponent("run-\(name)")
        try fm.createDirectory(at: folder, withIntermediateDirectories: true)
        var hashes: [String: String] = [:]
        for (n, track) in Kit1.array(c["tracks"]).enumerated() {
            let url = try Kit2b.writeTrack(track, into: folder, "\(name).tracks[\(n)]")
            hashes[url.lastPathComponent] = try Kit2b.sha256(url)
        }
        // Other files of the recording, as texts (`studio.json`, a transcript).
        let extra = c["texts"] as? [String: String] ?? [:]
        for (file, text) in extra { try Data(text.utf8).write(to: folder.appendingPathComponent(file)) }
        let stem = try Kit1.string(c["stem"], "\(name).stem")
        guard let recording = RecordingLibraryScanner.scan(root: folder).first(where: { $0.stem == stem }) else {
            throw UsageError("\(name): the scan finds no recording '\(stem)'")
        }

        let p = try Kit1.object(c["provider"], "\(name).provider")
        let provider = ScriptedProvider(
            id: try Kit1.string(p["id"], "\(name).provider.id"),
            script: Kit1.strings(p["script"]),
            policy: try Kit2b.policy(p["policy"], "\(name).provider.policy"),
            cancelAt: (p["cancel_at"] as? NSNumber)?.intValue,
            failAt: (p["fail_at"] as? NSNumber)?.intValue,
            prepareFails: p["prepare_fails"] as? Bool ?? false)
        let o = try Kit1.object(c["options"], "\(name).options")
        let options = TranscriptionOptions(
            providerId: try Kit1.string(o["provider_id"], "\(name).options.provider_id"),
            apiKey: nil, modelId: nil, languageHints: Kit1.strings(o["language_hints"]),
            customSystemInstruction: nil, keyExpiresAt: nil)
        let audioStart = try Kit1.date(c["audio_start"], "\(name).audio_start")
        let now = try Kit1.date(c["now"], "\(name).now")
        let progress = ProgressLog()

        var result: [String: Any] = [
            "name": name, "stem": stem, "tracks": c["tracks"] ?? NSNull(), "texts": extra, "provider": p, "options": o,
            "audio_start": Kit1.bits(audioStart), "now": Kit1.bits(now), "track_hashes": hashes,
            "recording_tracks": recording.tracks.map { ["file": $0.url.lastPathComponent, "role": $0.role.rawValue] },
        ]
        do {
            let done = try Kit1.runAsync {
                try await Retranscriber.run(
                    recording: recording, provider: provider, options: options, audioStart: audioStart, now: now,
                    progress: { progress.add($0) })
            }
            result["result"] = [
                "files": done.files.map(\.lastPathComponent), "segment_count": done.segmentCount,
            ] as [String: Any]
            result["error"] = NSNull()
        } catch {
            result["result"] = NSNull()
            var e = Kit2b.errorObject(error)
            for key in ["localizedDescription", "shown"] {
                if let text = e[key] as? String { e[key] = text.replacingOccurrences(of: folder.path, with: "<folder>") }
            }
            result["error"] = e
        }
        result["calls"] = provider.calls
        result["prepared"] = provider.prepared
        result["progress"] = progress.all

        // What the folder holds now: every transcript's lines, and studio.json.
        let names = try fm.contentsOfDirectory(atPath: folder.path).sorted()
        result["names"] = names
        var transcripts: [String: Any] = [:]
        for file in names where file.hasSuffix(".transcript.jsonl") {
            transcripts[file] = JSONLTranscriptReader.read(from: folder.appendingPathComponent(file)).map { s -> [String: Any] in
                [
                    "ts": Kit1.bits(s.timestamp), "last_updated": Kit1.bits(s.lastUpdated), "text": s.text,
                    "source": s.source.rawValue, "model": Kit1.orNull(s.model),
                    "duration": s.durationSec.map { Kit1.bits($0) as Any } ?? NSNull(),
                    "language": Kit1.orNull(s.language), "speaker": Kit1.orNull(s.speaker),
                    "confidence": s.confidence.map { Kit1.bits($0) as Any } ?? NSNull(),
                ]
            }
        }
        result["transcripts"] = transcripts
        let metadataURL = recording.metadataURL
        result["studio_json"] = fm.contents(atPath: metadataURL.path).map { String(decoding: $0, as: UTF8.self) as Any } ?? NSNull()
        return result
    }

    try Kit1.writeJSON(out, files[1])
}

private func policyText(_ policy: ChunkPolicy) -> String {
    switch policy {
    case .drainAll: return "drainAll"
    case .silenceCut(let target, let max): return "silenceCut:\(target):\(max)"
    }
}

// MARK: - kit2b-make-provider

private func runKit2bMakeProvider(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow([])
    let files = try args.positionals(2, "cases.json out.json")
    let fm = FileManager.default
    // Never the user's own settings: the home folder must be a scratch one.
    guard let fixed = ProcessInfo.processInfo.environment["CFFIXED_USER_HOME"], !fixed.isEmpty,
          fm.homeDirectoryForCurrentUser.standardizedFileURL.path == URL(fileURLWithPath: fixed).standardizedFileURL.path
    else {
        throw UsageError("CFFIXED_USER_HOME must name the scratch home folder to use (it is \(fm.homeDirectoryForCurrentUser.path))")
    }
    let home = fm.homeDirectoryForCurrentUser
    let userFile = home.appendingPathComponent(".tool-agents/ntakker/.env")
    let localFile = URL(fileURLWithPath: fm.currentDirectoryPath).appendingPathComponent(".env")
    // `./.env` is written and removed per case: never over a file that is there.
    guard !fm.fileExists(atPath: localFile.path) else {
        throw UsageError("run this from an empty scratch folder (\(localFile.path) exists)")
    }
    try fm.createDirectory(at: userFile.deletingLastPathComponent(), withIntermediateDirectories: true)

    var set: [String] = []
    var results: [[String: Any]] = []
    for item in Kit1.array(try Kit1.readJSON(files[0])) {
        let c = try Kit1.object(item, "case")
        let name = try Kit1.string(c["name"], "case.name")
        // The three sources `ConfigResolver(toolName: "ntakker")` reads: the
        // process environment, `~/.tool-agents/ntakker/.env`, `./.env`.
        for key in set { unsetenv(key) }
        set = []
        let env = c["env"] as? [String: String] ?? [:]
        for (key, value) in env { setenv(key, value, 1); set.append(key) }
        try? fm.removeItem(at: userFile)
        try? fm.removeItem(at: localFile)
        if let text = c["user_file"] as? String { try Data(text.utf8).write(to: userFile) }
        if let text = c["local_file"] as? String { try Data(text.utf8).write(to: localFile) }
        let providerId = try Kit1.string(c["provider_id"], "\(name).provider_id")
        let languages = Kit1.strings(c["languages"])

        var result: [String: Any] = [
            "name": name, "env": env, "user_file": Kit1.orNull(c["user_file"] as? String),
            "local_file": Kit1.orNull(c["local_file"] as? String), "provider_id": providerId, "languages": languages,
        ]
        do {
            let (provider, options) = try Retranscriber.makeProvider(providerId: providerId, languages: languages)
            var modes: [String] = []
            if provider.supportedModes.contains(.batch) { modes.append("batch") }
            if provider.supportedModes.contains(.streaming) { modes.append("streaming") }
            result["provider"] = [
                "id": provider.id, "display_name": provider.displayName, "modes": modes,
                "chunk_policy": policyText(provider.chunkPolicy),
                "swift_type": String(describing: type(of: provider)),
            ] as [String: Any]
            result["options"] = [
                "provider_id": options.providerId, "api_key": Kit1.orNull(options.apiKey),
                "model_id": Kit1.orNull(options.modelId), "language_hints": options.languageHints,
                "custom_system_instruction": Kit1.orNull(options.customSystemInstruction),
                "key_expires_at": options.keyExpiresAt.map { Kit1.bits($0) as Any } ?? NSNull(),
            ] as [String: Any]
            result["error"] = NSNull()
        } catch {
            result["provider"] = NSNull()
            result["options"] = NSNull()
            var e = Kit2b.errorObject(error)
            // `LocalizedError` of the kit's own error.
            if let text = (error as? LocalizedError)?.errorDescription { e["errorDescription"] = text }
            for key in ["localizedDescription", "shown", "description", "errorDescription"] {
                if let text = e[key] as? String {
                    e[key] = text.replacingOccurrences(of: home.path, with: "<home>")
                        .replacingOccurrences(of: fm.currentDirectoryPath, with: "<cwd>")
                }
            }
            result["error"] = e
        }
        results.append(result)
    }
    for key in set { unsetenv(key) }
    try? fm.removeItem(at: userFile)
    try? fm.removeItem(at: localFile)
    try Kit1.writeJSON(results, files[1])
}
