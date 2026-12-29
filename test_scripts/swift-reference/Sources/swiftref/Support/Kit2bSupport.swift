// Shared helpers of the `kit2b-*` subcommands (UntypeStudioKit, part 2b:
// Ask prompts, notes, re-transcription).
//
// Sample buffers are described, not listed: `{"frames": n, "parts": [{"from",
// "to", "kind": "zero"|"const"|"noise"|"tone", "amp", "seed"}]}`. Both sides
// (this file and `crates/untype-studio-kit/src/tests/differential/kit2b.rs`)
// build the same Float32 values from a description, and every result carries
// the buffer's checksum so that is checked too.

import AVFoundation
import CryptoKit
import Foundation
import NtakkerCore

enum Kit2b {

    /// The samples of a description. Parts are applied in order over a
    /// buffer of zeros; `to` is exclusive.
    ///   const: `amp`
    ///   noise: `(Float(state >> 40) / Float(1 << 24) * 2 - 1) * amp`, the
    ///          state stepping from `seed` once per sample of the part
    ///   tone:  `sinf(Float(i) * 0.05) * amp`, `i` the index in the buffer
    static func samples(_ any: Any?, _ what: String) throws -> [Float] {
        let o = try Kit1.object(any, what)
        let frames = Int(try Kit1.double(o["frames"], "\(what).frames"))
        var out = [Float](repeating: 0, count: frames)
        for (n, item) in Kit1.array(o["parts"]).enumerated() {
            let p = try Kit1.object(item, "\(what).parts[\(n)]")
            let from = Int(try Kit1.double(p["from"], "\(what).parts[\(n)].from"))
            let to = Int(try Kit1.double(p["to"], "\(what).parts[\(n)].to"))
            guard from >= 0, to <= frames, from <= to else { throw UsageError("\(what).parts[\(n)]: out of range") }
            let kind = try Kit1.string(p["kind"], "\(what).parts[\(n)].kind")
            let amp = Float(try Kit1.double(p["amp"], "\(what).parts[\(n)].amp"))
            switch kind {
            case "zero":
                for i in from..<to { out[i] = 0 }
            case "const":
                for i in from..<to { out[i] = amp }
            case "noise":
                var state = UInt64(try Kit1.double(p["seed"], "\(what).parts[\(n)].seed"))
                for i in from..<to {
                    state = state &* 6364136223846793005 &+ 1442695040888963407
                    out[i] = (Float(state >> 40) / Float(1 << 24) * 2 - 1) * amp
                }
            case "tone":
                for i in from..<to { out[i] = sinf(Float(i) * 0.05) * amp }
            default:
                throw UsageError("\(what).parts[\(n)].kind: '\(kind)'")
            }
        }
        return out
    }

    /// FNV-1a (64 bit) over the samples' bit patterns, little-endian.
    static func checksum(_ samples: [Float]) -> String {
        var h: UInt64 = 0xcbf2_9ce4_8422_2325
        for s in samples {
            var bits = s.bitPattern
            for _ in 0..<4 {
                h ^= UInt64(bits & 0xff)
                h = h &* 0x0000_0100_0000_01b3
                bits >>= 8
            }
        }
        return String(h, radix: 16)
    }

    static func sha256(_ url: URL) throws -> String {
        SHA256.hash(data: try Data(contentsOf: url)).map { String(format: "%02x", $0) }.joined()
    }

    /// A WAV (16-bit integer, or 32-bit float) with the given channels,
    /// written in one `write(from:)` — as `StudioFixtures.writeWAV` of the
    /// Swift tests does.
    static func writeWAV(_ url: URL, rate: Double, channels: [[Float]], float32: Bool) throws {
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: rate,
            AVNumberOfChannelsKey: channels.count,
            AVLinearPCMBitDepthKey: float32 ? 32 : 16,
            AVLinearPCMIsFloatKey: float32,
            AVLinearPCMIsBigEndianKey: false,
        ]
        let file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
        let total = channels[0].count
        guard let buf = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(total)) else {
            throw UsageError("cannot make a buffer")
        }
        buf.frameLength = AVAudioFrameCount(total)
        for (c, samples) in channels.enumerated() {
            guard samples.count == total else { throw UsageError("channels of different lengths") }
            for i in 0..<total { buf.floatChannelData![c][i] = samples[i] }
        }
        try file.write(from: buf)
    }

    /// The audio file a case describes: `{"file", "rate", "channels": [samples…], "format": "int16"|"float32"}`
    /// written into `folder`. Returns its URL.
    static func writeTrack(_ any: Any, into folder: URL, _ what: String) throws -> URL {
        let o = try Kit1.object(any, what)
        let url = folder.appendingPathComponent(try Kit1.string(o["file"], "\(what).file"))
        let channels = try Kit1.array(o["channels"]).enumerated().map { try samples($0.element, "\(what).channels[\($0.offset)]") }
        guard !channels.isEmpty else { throw UsageError("\(what).channels: empty") }
        let format = try Kit1.string(o["format"], "\(what).format")
        guard format == "int16" || format == "float32" else { throw UsageError("\(what).format: '\(format)'") }
        try writeWAV(url, rate: try Kit1.double(o["rate"], "\(what).rate"), channels: channels, float32: format == "float32")
        return url
    }

    /// `"drainAll"` or `[target, max]`.
    static func policy(_ any: Any?, _ what: String) throws -> ChunkPolicy {
        if let s = any as? String, s == "drainAll" { return .drainAll }
        if let pair = any as? [Any], pair.count == 2 {
            return .silenceCut(targetSeconds: try Kit1.double(pair[0], what), maxSeconds: try Kit1.double(pair[1], what))
        }
        throw UsageError("\(what): expected \"drainAll\" or [target, max]")
    }

    /// An error as a result: its Swift type, what the app shows for it
    /// (`RecordingWorkspace.describe`: the description of a `NtakkerError`,
    /// else `localizedDescription`), and for a `NtakkerError` its case.
    static func errorObject(_ error: Error) -> [String: Any] {
        var object: [String: Any] = [
            "type": String(reflecting: type(of: error)),
            "localizedDescription": error.localizedDescription,
        ]
        if let e = error as? NtakkerError {
            object["case"] = Mirror(reflecting: e).children.first?.label ?? String(describing: e)
            object["description"] = e.description
            object["shown"] = e.description
        } else {
            object["shown"] = error.localizedDescription
        }
        let ns = error as NSError
        object["domain"] = ns.domain
        object["code"] = ns.code
        return object
    }

    /// The arguments without `-AppleLocale <id>` / `-AppleLanguages <list>`
    /// (Foundation's own launch arguments, which choose `Locale.current`).
    static func withoutFoundationArguments(_ raw: [String]) -> [String] {
        var out: [String] = []
        var i = 0
        while i < raw.count {
            if raw[i] == "-AppleLocale" || raw[i] == "-AppleLanguages" { i += 2; continue }
            out.append(raw[i])
            i += 1
        }
        return out
    }

    /// The mode bits of the file at `url` (no link followed), as octal text.
    static func mode(_ url: URL) -> Any {
        var st = stat()
        guard lstat(url.path, &st) == 0 else { return NSNull() }
        return String(st.st_mode & 0o7777, radix: 8)
    }
}

/// Answers every request of `URLSession.shared` with an empty 200 and keeps
/// the body: what `StudioAsk.ask` / `.minutes` send, without sending it.
final class Kit2bCaptureProtocol: URLProtocol {
    nonisolated(unsafe) static var body: Data?
    nonisolated(unsafe) static var url: String?

    static func install() { URLProtocol.registerClass(Kit2bCaptureProtocol.self) }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        var body = request.httpBody
        if body == nil, let stream = request.httpBodyStream {
            var data = Data()
            stream.open()
            var buffer = [UInt8](repeating: 0, count: 65_536)
            while true {
                let n = stream.read(&buffer, maxLength: buffer.count)
                if n <= 0 { break }
                data.append(buffer, count: n)
            }
            stream.close()
            body = data
        }
        Self.body = body
        Self.url = request.url?.absoluteString
        if let url = request.url,
           let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: [:]) {
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        }
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
