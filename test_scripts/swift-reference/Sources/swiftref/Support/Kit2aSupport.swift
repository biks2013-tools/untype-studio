// Shared helpers of the `kit2a-*` subcommands (UntypeStudioKit, part 2,
// the audio half): reading values of a JSON case, the signals a case
// describes, and the summary of a block of samples.

import CryptoKit
import Foundation
import NtakkerCore
import UntypeStudioKit

enum Kit2a {
    static func int(_ any: Any?, _ what: String) throws -> Int {
        guard let n = any as? NSNumber else { throw UsageError("\(what): expected a whole number") }
        return n.intValue
    }

    static func bool(_ any: Any?, _ what: String) throws -> Bool {
        guard let n = any as? NSNumber else { throw UsageError("\(what): expected true or false") }
        return n.boolValue
    }

    static func float(_ any: Any?, _ what: String) throws -> Float {
        Float(try Kit1.double(any, what))
    }

    static func isNull(_ any: Any?) -> Bool { any == nil || any is NSNull }

    /// The samples a signal description stands for. Every kind is computed
    /// with single-precision operations in a fixed order, so the Rust test
    /// builds the same bits:
    ///   {"kind":"noise","n":N,"seed":S,"amp":A}    the tests' generator: s = s·6364136223846793005 + 1442695040888963407;
    ///                                              (Float(s >> 40) / Float(1 << 24) · 2 − 1) · A
    ///   {"kind":"zeros","n":N}
    ///   {"kind":"tone","n":N,"step":W,"amp":A}     sinf(Float(i) · W) · A
    ///   {"kind":"delayed","of":X,"delay":D,"gain":G}   i ≥ D ? G · X[i − D] : 0
    ///   {"kind":"sum","a":X,"b":Y}                 X[i] + Y[i], as long as the shorter
    ///   {"kind":"gated","of":X,"period":P,"on":K}  i mod P < K ? X[i] : 0
    ///   {"kind":"tanh","of":X,"drive":D,"gain":G}  G · tanhf(D · X[i])
    static func signal(_ any: Any?, _ what: String) throws -> [Float] {
        let o = try Kit1.object(any, what)
        let kind = try Kit1.string(o["kind"], "\(what).kind")
        switch kind {
        case "noise":
            let n = try int(o["n"], "\(what).n")
            var s = UInt64(try int(o["seed"], "\(what).seed"))
            let amp = try float(o["amp"], "\(what).amp")
            var out = [Float](repeating: 0, count: n)
            for i in 0..<n {
                s = s &* 6364136223846793005 &+ 1442695040888963407
                let unit: Float = Float(s >> 40) / Float(1 << 24)
                out[i] = (unit * 2 - 1) * amp
            }
            return out
        case "zeros":
            return [Float](repeating: 0, count: try int(o["n"], "\(what).n"))
        case "tone":
            let n = try int(o["n"], "\(what).n")
            let step = try float(o["step"], "\(what).step")
            let amp = try float(o["amp"], "\(what).amp")
            var out = [Float](repeating: 0, count: n)
            for i in 0..<n { out[i] = sinf(Float(i) * step) * amp }
            return out
        case "delayed":
            let x = try signal(o["of"], "\(what).of")
            let delay = try int(o["delay"], "\(what).delay")
            let gain = try float(o["gain"], "\(what).gain")
            var out = [Float](repeating: 0, count: x.count)
            for i in 0..<x.count where i >= delay { out[i] = gain * x[i - delay] }
            return out
        case "sum":
            let a = try signal(o["a"], "\(what).a")
            let b = try signal(o["b"], "\(what).b")
            let n = min(a.count, b.count)
            var out = [Float](repeating: 0, count: n)
            for i in 0..<n { out[i] = a[i] + b[i] }
            return out
        case "gated":
            let x = try signal(o["of"], "\(what).of")
            let period = try int(o["period"], "\(what).period")
            let on = try int(o["on"], "\(what).on")
            var out = [Float](repeating: 0, count: x.count)
            for i in 0..<x.count where i % period < on { out[i] = x[i] }
            return out
        case "tanh":
            let x = try signal(o["of"], "\(what).of")
            let drive = try float(o["drive"], "\(what).drive")
            let gain = try float(o["gain"], "\(what).gain")
            var out = [Float](repeating: 0, count: x.count)
            for i in 0..<x.count { out[i] = gain * tanhf(drive * x[i]) }
            return out
        default:
            throw UsageError("\(what).kind: unknown kind '\(kind)'")
        }
    }

    static func bytes(_ x: [Float]) -> Data {
        var data = Data(capacity: x.count * 4)
        for v in x {
            withUnsafeBytes(of: v.bitPattern.littleEndian) { data.append(contentsOf: $0) }
        }
        return data
    }

    /// How many samples, the SHA-256 of their bits (little-endian Float32),
    /// and the bits of about 64 of them, evenly spaced.
    static func summary(_ x: [Float]) -> [String: Any] {
        let digest = SHA256.hash(data: bytes(x)).map { String(format: "%02x", $0) }.joined()
        let step = max(1, x.count / 64)
        var probe: [String] = []
        var i = 0
        while i < x.count {
            probe.append(Kit1.bits(x[i]))
            i += step
        }
        return ["count": x.count, "sha256": digest, "probe": probe]
    }

    /// `{"strength": n, "suppression": "off|low|high", "adaptation": "stable|fast"}`.
    static func echoSettings(_ any: Any?, _ what: String) throws -> EchoFilterSettings {
        let o = try Kit1.object(any, what)
        guard let suppression = EchoFilterSettings.Suppression(rawValue: try Kit1.string(o["suppression"], "\(what).suppression")) else {
            throw UsageError("\(what).suppression: not one of off, low, high")
        }
        guard let adaptation = EchoFilterSettings.Adaptation(rawValue: try Kit1.string(o["adaptation"], "\(what).adaptation")) else {
            throw UsageError("\(what).adaptation: not one of stable, fast")
        }
        return EchoFilterSettings(
            strength: try Kit1.double(o["strength"], "\(what).strength"), suppression: suppression, adaptation: adaptation)
    }

    static func role(_ any: Any?, _ what: String) throws -> AudioTrackRole {
        guard let r = AudioTrackRole(rawValue: try Kit1.string(any, what)) else {
            throw UsageError("\(what): not one of mixed, microphone, system")
        }
        return r
    }

    /// `{"microphone": [[start, end]…], "system": […], "mixed": […]}`, each
    /// range added with `ChannelSilence.add(_:to:duration:)`: the roles in
    /// the order microphone, system, mixed, a role's ranges in their order.
    static func silence(_ any: Any?, duration: Double, _ what: String) throws -> ChannelSilence {
        var out = ChannelSilence()
        if isNull(any) { return out }
        let o = try Kit1.object(any, what)
        for role in [AudioTrackRole.microphone, .system, .mixed] {
            for range in try Kit1.ranges(o[role.rawValue], "\(what).\(role.rawValue)") {
                out.add(range, to: role, duration: duration)
            }
        }
        return out
    }

    static func failure(_ error: Error) -> [String: Any] {
        ["error": Kit1.describe(error), "type": String(reflecting: type(of: error))]
    }

    /// The values a progress callback was given, in order.
    final class Progress: @unchecked Sendable {
        var values: [String] = []
        func note(_ p: Double) { values.append(Kit1.bits(p)) }
    }
}
