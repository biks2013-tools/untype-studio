// Shared helpers of the `kit-*` subcommands (UntypeStudioKit, part 1).
//
// Every `kit-*` subcommand reads a JSON file of cases and writes a JSON
// file of results (pretty-printed, keys sorted, so it can be committed as a
// golden fixture). Each result repeats its inputs, with every Double and
// Float as the hexadecimal bit pattern, so the Rust tests read both the
// inputs and the expected results from the one file.

import Foundation
import NtakkerCore
import UntypeStudioKit

enum Kit1 {
    /// The cases. Every string in them is made a native Swift string:
    /// `JSONSerialization` hands out `NSString`s, and a `String` that wraps
    /// one is searched by `NSString` (ICU regular expressions, for one),
    /// where a native `String` — what the app has from URLs, file names and
    /// its own text — is searched by Swift itself. The two differ.
    static func readJSON(_ path: String) throws -> Any {
        native(try JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: path)), options: [.fragmentsAllowed]))
    }

    private static func native(_ any: Any) -> Any {
        if let s = any as? String { return String(decoding: Array(s.utf8), as: UTF8.self) }
        if let a = any as? [Any] { return a.map(native) }
        if let o = any as? [String: Any] {
            var out: [String: Any] = [:]
            for (k, v) in o { out[String(decoding: Array(k.utf8), as: UTF8.self)] = native(v) }
            return out
        }
        return any
    }

    /// `text` as the app gets a string from `JSONSerialization`, a property
    /// list or `Bundle`: an `NSString` bridged to `String`.
    static func bridged(_ text: String) -> String {
        NSString(data: Data(text.utf8), encoding: String.Encoding.utf8.rawValue)! as String
    }

    static func writeJSON(_ object: Any, _ path: String) throws {
        let data = try JSONSerialization.data(
            withJSONObject: object, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
        try (data + Data("\n".utf8)).write(to: URL(fileURLWithPath: path))
    }

    static func bits(_ d: Double) -> String { String(d.bitPattern, radix: 16) }
    static func bits(_ f: Float) -> String { String(f.bitPattern, radix: 16) }
    /// A date as the bits of `timeIntervalSinceReferenceDate`.
    static func bits(_ d: Date) -> String { bits(d.timeIntervalSinceReferenceDate) }

    static func object(_ any: Any?, _ what: String) throws -> [String: Any] {
        guard let o = any as? [String: Any] else { throw UsageError("\(what): expected an object") }
        return o
    }

    static func array(_ any: Any?) -> [Any] { any as? [Any] ?? [] }
    static func strings(_ any: Any?) -> [String] { (any as? [Any] ?? []).compactMap { $0 as? String } }

    static func double(_ any: Any?, _ what: String) throws -> Double {
        if let n = any as? NSNumber { return n.doubleValue }
        throw UsageError("\(what): expected a number")
    }

    static func string(_ any: Any?, _ what: String) throws -> String {
        guard let s = any as? String else { throw UsageError("\(what): expected a string") }
        return s
    }

    static func date(_ any: Any?, _ what: String) throws -> Date {
        Date(timeIntervalSince1970: try double(any, what))
    }

    static func orNull(_ s: String?) -> Any { s ?? NSNull() }

    /// What the app shows for an error: `errorDescription` of the kit's own
    /// errors, `localizedDescription` otherwise.
    static func describe(_ error: Error) -> String {
        (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
    }

    /// An empty directory to work in. It must not exist or must be empty.
    static func emptyDirectory(_ path: String) throws -> URL {
        let fm = FileManager.default
        let url = URL(fileURLWithPath: path)
        if fm.fileExists(atPath: path) {
            guard try fm.contentsOfDirectory(atPath: path).isEmpty else {
                throw UsageError("\(path) is not empty")
            }
        } else {
            try fm.createDirectory(at: url, withIntermediateDirectories: true)
        }
        return url
    }

    /// Runs an async body to its end from synchronous code.
    static func runAsync<T>(_ body: @escaping () async throws -> T) throws -> T {
        let box = Box<T>()
        let done = DispatchSemaphore(value: 0)
        Task.detached {
            do { box.result = .success(try await body()) } catch { box.result = .failure(error) }
            done.signal()
        }
        done.wait()
        return try box.result!.get()
    }

    /// `runAsync` for a body that starts a `Process` and waits for it with
    /// `waitUntilExit()` on whatever thread the async function happens to be
    /// resumed on (`CalendarCommand.run`). Now and then that wait never
    /// returns although the process has ended (seen with this tool: the
    /// thread sits in `-[NSConcreteTask waitUntilExit]` with no child left).
    /// So the body gets `seconds` to finish; when it does not, `reset` undoes
    /// what it left behind and the body is started again. The stuck attempt
    /// is abandoned.
    static func runAsyncRetrying<T>(
        seconds: Int = 10, attempts: Int = 40, reset: () -> Void = {}, _ body: @escaping @Sendable () async throws -> T
    ) throws -> T {
        for _ in 0..<attempts {
            let box = Box<T>()
            let done = DispatchSemaphore(value: 0)
            Task.detached {
                do { box.result = .success(try await body()) } catch { box.result = .failure(error) }
                done.signal()
            }
            if done.wait(timeout: .now() + .seconds(seconds)) == .success { return try box.result!.get() }
            FileHandle.standardError.write(Data("swiftref: a process wait did not return; running the case again\n".utf8))
            reset()
        }
        throw UsageError("a process wait did not return in \(attempts) attempts")
    }

    final class Box<T>: @unchecked Sendable { var result: Result<T, Error>? }

    /// A transcript segment from `{id, ts, text, source, model, duration, speaker, language}`
    /// (`ts` in seconds since 1970; missing optional members are nil; `source`
    /// is `microphone` unless given).
    static func segment(_ any: Any, _ what: String) throws -> TranscriptSegment {
        let o = try object(any, what)
        guard let id = UUID(uuidString: try string(o["id"], "\(what).id")) else { throw UsageError("\(what).id: not a UUID") }
        guard let source = SourceTag(rawValue: o["source"] as? String ?? "microphone") else {
            throw UsageError("\(what).source: unknown")
        }
        return TranscriptSegment(
            id: id, timestamp: try date(o["ts"], "\(what).ts"), text: try string(o["text"], "\(what).text"),
            source: source, model: o["model"] as? String,
            durationSec: (o["duration"] as? NSNumber)?.doubleValue,
            language: o["language"] as? String, speaker: o["speaker"] as? String)
    }

    /// The inputs of a segment, repeated in a result.
    static func echo(_ s: TranscriptSegment) -> [String: Any] {
        [
            "id": s.id.uuidString, "ts": bits(s.timestamp), "text": s.text, "source": s.source.rawValue,
            "model": orNull(s.model), "duration": s.durationSec.map { bits($0) as Any } ?? NSNull(),
            "language": orNull(s.language), "speaker": orNull(s.speaker),
        ]
    }

    static func ranges(_ any: Any?, _ what: String) throws -> [CutRange] {
        try array(any).map { item in
            guard let pair = item as? [Any], pair.count == 2 else { throw UsageError("\(what): expected [start, end]") }
            return CutRange(start: try double(pair[0], what), end: try double(pair[1], what))
        }
    }

    static func dump(_ ranges: [CutRange]) -> [Any] { ranges.map { [bits($0.start), bits($0.end)] } }

    /// A 16-bit WAV of `frames` frames of a quiet tone at `rate`
    /// (as `StudioFixtures.writeWAV` of the Swift tests writes it).
    static func writeWAV(_ url: URL, frames: Int, rate: Double) throws {
        try Kit1WAV.write(url, frames: frames, rate: rate)
    }

    /// Small deterministic generator for generated cases.
    struct Generator {
        var state: UInt64
        mutating func next() -> UInt64 {
            state = state &* 6364136223846793005 &+ 1442695040888963407
            return state >> 33
        }
        mutating func int(_ n: Int) -> Int { Int(next() % UInt64(n)) }
        mutating func pick<T>(_ items: [T]) -> T { items[int(items.count)] }
    }
}
