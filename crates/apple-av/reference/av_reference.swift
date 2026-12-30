// crates/apple-av/reference/av_reference.swift
//
// The Swift side of apple-av's differential test. It does, with the
// same framework calls and in the same way as the Swift app
// (../untype-studio-s), the operations the Rust wrappers expose, and
// prints one `key=value` line per result: checksums (SHA-256) of the
// samples read, of the files written, bit patterns of vDSP results.
// `tests/differential.rs` does the same through `apple_av` and compares
// line by line.
//
//   swiftc -O av_reference.swift -o av_reference
//   av_reference <work-folder>          (creates <work-folder>/swift)
//
// Keys that start with `live.` depend on the machine (paths, language);
// they are compared in a live run only and are not in `expected.txt`.
// Keys that start with `nondet.` differ from run to run (the bytes of an
// .m4a file, which carries its creation time) and are never compared.
//
// Keys that start with `aac.` are checksums of samples decoded from AAC.
// The system's AAC decoder is not bit-reproducible: the same file read
// twice, even in one process, can come out in one of two variants that
// differ in the last bits (about 3e-7 at most; which one depends on
// where the decoder's buffers happen to be allocated). So for AAC input
// the samples are also written to <work-folder>/swift/dump/<key>.f32 and
// compared number by number, within a tolerance; only for PCM input are
// checksums compared.

import Accelerate
import AVFoundation
import CryptoKit
import Foundation

// MARK: - Output

var lines: [String: String] = [:]
func emit(_ key: String, _ value: String) { lines[key] = value }

func hex(_ digest: SHA256.Digest) -> String { digest.map { String(format: "%02x", $0) }.joined() }

/// The samples of one result: their SHA-256 and the samples themselves.
struct Hasher256 {
    var data = Data()
    mutating func add(_ p: UnsafePointer<Float>, _ n: Int) {
        data.append(UnsafeBufferPointer(start: p, count: n))
    }
    mutating func add(_ a: [Float]) {
        a.withUnsafeBufferPointer { data.append($0) }
    }
    mutating func add(buffer: AVAudioPCMBuffer) {
        let n = Int(buffer.frameLength)
        for c in 0..<Int(buffer.format.channelCount) { add(buffer.floatChannelData![c], n) }
    }
    func done() -> String { hex(SHA256.hash(data: data)) }
}

var dumpFolder = URL(fileURLWithPath: "/")

/// A result made of samples: `key=shape` and the checksum under
/// `key.sha` — or, for samples that went through the AAC decoder,
/// under `aac.key.sha` with the samples in `dump/key.f32`.
func emitSamples(_ key: String, _ shape: String, _ h: Hasher256, lossy: Bool) {
    emit(key, shape)
    if lossy {
        emit("aac.\(key).sha", h.done())
        try! h.data.write(to: dumpFolder.appendingPathComponent("\(key).f32"))
    } else {
        emit("\(key).sha", h.done())
    }
}

func fileSHA(_ url: URL) -> String {
    guard let d = try? Data(contentsOf: url) else { return "unreadable" }
    return hex(SHA256.hash(data: d))
}

func fileSize(_ url: URL) -> Int {
    ((try? FileManager.default.attributesOfItem(atPath: url.path))?[.size] as? Int) ?? -1
}

/// Paths in the output without the part that differs between the two sides.
var sideFolder = ""
func norm(_ s: String) -> String {
    s.replacingOccurrences(of: sideFolder, with: "<dir>").replacingOccurrences(of: "“swift”", with: "“<side>”")
}

func errText(_ error: Error) -> String {
    let e = error as NSError
    return "\(e.domain)|\(e.code)"
}

// MARK: - Deterministic signal (integer arithmetic, then exact Float steps)

func synth(start: Int, count: Int, channel: Int) -> [Float] {
    var out = [Float](repeating: 0, count: count)
    let period = 100 + 37 * channel
    let half = period / 2
    for k in 0..<count {
        let i = start + k
        // A hash of the sample index: no state to carry between chunks.
        var x = UInt32(truncatingIfNeeded: i) &* 2654435761 &+ UInt32(channel) &* 40503 &+ 12345
        x ^= x >> 15
        x = x &* 2246822519
        x ^= x >> 13
        let noise = Float(Int32(x % 2001) - 1000) / 8000
        let ph = i % period
        let tri = Float(ph < half ? ph : period - ph) / Float(half) - 0.5
        out[k] = tri * 0.8 + noise
    }
    return out
}

// MARK: - Writing the input files

func pcmSettings(rate: Double, channels: Int, bits: Int, float: Bool) -> [String: Any] {
    [AVFormatIDKey: Int(kAudioFormatLinearPCM), AVSampleRateKey: rate, AVNumberOfChannelsKey: channels,
     AVLinearPCMBitDepthKey: bits, AVLinearPCMIsFloatKey: float, AVLinearPCMIsBigEndianKey: false,
     AVLinearPCMIsNonInterleaved: false]
}

func aacSettings(rate: Double, channels: Int) -> [String: Any] {
    [AVFormatIDKey: Int(kAudioFormatMPEG4AAC), AVSampleRateKey: rate, AVNumberOfChannelsKey: channels,
     AVEncoderBitRateKey: 64000 * channels]
}

func writeSynth(_ url: URL, settings: [String: Any], rate: Double, channels: Int, frames: Int) throws {
    let file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
    let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 65_536)!
    var at = 0
    while at < frames {
        let n = min(65_536, frames - at)
        buffer.frameLength = AVAudioFrameCount(n)
        for c in 0..<channels {
            let s = synth(start: at, count: n, channel: c)
            s.withUnsafeBufferPointer { src in
                _ = memcpy(buffer.floatChannelData![c], src.baseAddress!, n * MemoryLayout<Float>.size)
            }
        }
        try file.write(from: buffer)
        at += n
    }
}

// MARK: - The operations

func common(_ f: AVAudioFormat) -> String {
    switch f.commonFormat {
    case .pcmFormatFloat32: return "f32"
    case .pcmFormatFloat64: return "f64"
    case .pcmFormatInt16: return "i16"
    case .pcmFormatInt32: return "i32"
    default: return "other"
    }
}

func describe(_ f: AVAudioFormat) -> String {
    "\(Int(f.sampleRate))|\(f.channelCount)|\(common(f))|\(f.isInterleaved)"
}

func info(_ name: String, _ url: URL) throws {
    let file = try AVAudioFile(forReading: url)
    emit("\(name).info", "\(describe(file.fileFormat))|\(describe(file.processingFormat))|\(file.length)")
    let s = file.fileFormat.settings
    emit("\(name).settings", s.keys.sorted().map { k in
        if let n = s[k] as? NSNumber { return "\(k)=\(n.int64Value)" }
        return "\(k)=?"
    }.joined(separator: ";"))
}

/// The whole file in 262144-frame blocks with `read(into:)`, as WaveformPeaks does.
func readAll(_ name: String, _ url: URL, lossy: Bool) throws {
    let file = try AVAudioFile(forReading: url)
    let buf = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 262_144)!
    var h = Hasher256()
    var position: AVAudioFramePosition = 0
    var blocks = 0
    while position < file.length {
        try file.read(into: buf)
        let n = Int(buf.frameLength)
        if n == 0 { break }
        h.add(buffer: buf)
        position += AVAudioFramePosition(n)
        blocks += 1
    }
    emitSamples("\(name).read_all", "\(position)|\(blocks)|\(file.framePosition)", h, lossy: lossy)
}

/// `framePosition = p; read(into:frameCount:)`, as EchoCleaner / the player do.
func readAt(_ key: String, _ url: URL, position: AVAudioFramePosition, frames: AVAudioFrameCount, lossy: Bool) throws {
    let file = try AVAudioFile(forReading: url)
    let buf = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames)!
    let from = position < 0 ? file.length + position : position
    file.framePosition = from
    var error = "ok"
    do { try file.read(into: buf, frameCount: frames) } catch let e { error = errText(e) }
    var h = Hasher256()
    h.add(buffer: buf)
    emitSamples(key, "\(buf.frameLength)|\(file.framePosition - from)|\(error)", h, lossy: lossy)
}

/// AudioCutter.cut without silence: kept ranges into a new file in the source's own settings.
func cut(_ source: URL, to destination: URL, kept ranges: [(Double, Double)]) throws {
    let input = try AVAudioFile(forReading: source)
    let rate = input.fileFormat.sampleRate
    let processing = input.processingFormat
    let output = try AVAudioFile(
        forWriting: destination,
        settings: input.fileFormat.settings,
        commonFormat: processing.commonFormat,
        interleaved: processing.isInterleaved
    )
    let chunkFrames: AVAudioFrameCount = 65_536
    let buffer = AVAudioPCMBuffer(pcmFormat: processing, frameCapacity: chunkFrames)!
    let kept = ranges.map { r -> (AVAudioFramePosition, AVAudioFramePosition) in
        (AVAudioFramePosition((r.0 * rate).rounded()), min(input.length, AVAudioFramePosition((r.1 * rate).rounded())))
    }
    for (from, to) in kept where to > from {
        input.framePosition = from
        var remaining = to - from
        while remaining > 0 {
            let want = AVAudioFrameCount(min(AVAudioFramePosition(chunkFrames), remaining))
            try input.read(into: buffer, frameCount: want)
            if buffer.frameLength == 0 { break }
            try output.write(from: buffer)
            remaining -= AVAudioFramePosition(buffer.frameLength)
        }
    }
}

/// Retranscriber.forEachChunk's decoding: 16 kHz mono through AVAudioConverter with downmix.
func to16k(_ name: String, _ url: URL, lossy: Bool) throws {
    let file = try AVAudioFile(forReading: url)
    let target = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false)!
    let converter = AVAudioConverter(from: file.processingFormat, to: target)!
    let inBuf = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 32_768)!
    let outBuf = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: 16_384)!
    converter.downmix = true
    var h = Hasher256()
    var total = 0
    var calls = 0
    var statuses = ""
    var finished = false
    while !finished {
        outBuf.frameLength = 0
        var readError: Error?
        let status = converter.convert(to: outBuf, error: nil) { _, inputStatus in
            guard file.framePosition < file.length else {
                inputStatus.pointee = .endOfStream
                return nil
            }
            do { try file.read(into: inBuf) } catch {
                readError = error
                inputStatus.pointee = .endOfStream
                return nil
            }
            if inBuf.frameLength == 0 {
                inputStatus.pointee = .endOfStream
                return nil
            }
            inputStatus.pointee = .haveData
            return inBuf
        }
        if let readError { throw readError }
        if status == .error { throw NSError(domain: "reference", code: 1) }
        if outBuf.frameLength > 0 {
            h.add(outBuf.floatChannelData![0], Int(outBuf.frameLength))
            total += Int(outBuf.frameLength)
        }
        calls += 1
        statuses += "\(status.rawValue)"
        if status == .endOfStream || (status == .inputRanDry && outBuf.frameLength == 0) { finished = true }
    }
    emitSamples("\(name).to16k", "\(total)|\(calls)|\(statuses)", h, lossy: lossy)
}

/// AudioJoiner.convert: into another sample rate / channel count, up to `limit` frames.
func joinConvert(_ name: String, _ url: URL, rate: Double, channels: AVAudioChannelCount, lossy: Bool) throws {
    let input = try AVAudioFile(forReading: url)
    let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: channels)!
    let source = input.processingFormat
    let chunkFrames: AVAudioFrameCount = 65_536
    let converter = AVAudioConverter(from: source, to: format)!
    let inBuffer = AVAudioPCMBuffer(pcmFormat: source, frameCapacity: chunkFrames)!
    let outBuffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: chunkFrames)!
    let limit = AVAudioFramePosition((Double(input.length) / source.sampleRate * rate).rounded())
    var h = Hasher256()
    var written: AVAudioFramePosition = 0
    var finished = false
    var statuses = ""
    while written < limit {
        var convError: NSError?
        let status = converter.convert(to: outBuffer, error: &convError) { _, outStatus in
            let left = input.length - input.framePosition
            if finished || left <= 0 {
                finished = true
                outStatus.pointee = .endOfStream
                return nil
            }
            do {
                try input.read(into: inBuffer, frameCount: AVAudioFrameCount(min(AVAudioFramePosition(chunkFrames), left)))
            } catch {
                finished = true
                outStatus.pointee = .endOfStream
                return nil
            }
            if inBuffer.frameLength == 0 {
                finished = true
                outStatus.pointee = .endOfStream
                return nil
            }
            outStatus.pointee = .haveData
            return inBuffer
        }
        if status == .error { throw convError ?? NSError(domain: "reference", code: 2) }
        statuses += "\(status.rawValue)"
        if outBuffer.frameLength > 0 {
            let keep = min(AVAudioFramePosition(outBuffer.frameLength), limit - written)
            outBuffer.frameLength = AVAudioFrameCount(keep)
            h.add(buffer: outBuffer)
            written += keep
        }
        if status == .endOfStream || (finished && outBuffer.frameLength == 0) { break }
    }
    emitSamples("\(name).join_\(Int(rate))_\(channels)", "\(written)|\(limit)|\(statuses)", h, lossy: lossy)
}

func bits(_ f: Float) -> String { String(format: "%08x", f.bitPattern) }

func vdsp() {
    let x = synth(start: 0, count: 4096, channel: 0)
    let y = synth(start: 0, count: 4096, channel: 1)
    var m: Float = 0
    vDSP_maxmgv(x, 1, &m, vDSP_Length(x.count))
    emit("vdsp.maxmgv", bits(m))
    x.withUnsafeBufferPointer { p in
        var m2: Float = 0
        vDSP_maxmgv(p.baseAddress! + 1000, 1, &m2, 1024)
        emit("vdsp.maxmgv_1024", bits(m2))
    }
    var r: Float = 0
    vDSP_rmsqv(x, 1, &r, vDSP_Length(x.count))
    emit("vdsp.rmsqv", bits(r))
    // EchoDelayEstimator: dot product at a lag.
    let lag = 17, n = 4096
    var d: Float = 0
    x.withUnsafeBufferPointer { sp in
        y.withUnsafeBufferPointer { mp in
            vDSP_dotpr(sp.baseAddress!, 1, mp.baseAddress! + lag, 1, &d, vDSP_Length(n - lag))
        }
    }
    emit("vdsp.dotpr", bits(d))

    var h = Hasher256()
    var out = [Float](repeating: 0, count: 4096)
    vDSP_vmul(x, 1, y, 1, &out, 1, 4096)
    h.add(out)
    var scale: Float = 1 / 512
    vDSP_vsmul(x, 1, &scale, &out, 1, 4096)
    h.add(out)
    vDSP_vadd(x, 1, y, 1, &out, 1, 4096)
    h.add(out)
    // In place, as ResidualEchoSuppressor does.
    var t = x
    vDSP_vsmul(t, 1, &scale, &t, 1, 4096)
    vDSP_vmul(t, 1, y, 1, &t, 1, 4096)
    var acc = y
    vDSP_vadd(acc, 1, t, 1, &acc, 1, 4096)
    h.add(t)
    h.add(acc)
    emit("vdsp.vector", h.done())

    // ResidualEchoSuppressor.runFrame's transforms.
    let size = 512
    let forward = vDSP_DFT_zop_CreateSetup(nil, vDSP_Length(size), .FORWARD)!
    let inverse = vDSP_DFT_zop_CreateSetup(nil, vDSP_Length(size), .INVERSE)!
    let frame = Array(x[0..<size])
    let zero = [Float](repeating: 0, count: size)
    var re = zero, im = zero, tr = zero, ti = zero
    vDSP_DFT_Execute(forward, frame, zero, &re, &im)
    vDSP_DFT_Execute(inverse, re, im, &tr, &ti)
    vDSP_DFT_DestroySetup(forward)
    vDSP_DFT_DestroySetup(inverse)
    var hd = Hasher256()
    hd.add(re); hd.add(im); hd.add(tr); hd.add(ti)
    emit("vdsp.dft", hd.done())
    emit("vdsp.dft_bad_length", vDSP_DFT_zop_CreateSetup(nil, 500, .FORWARD) == nil ? "nil" : "setup")
}

func fileOps(_ dir: URL, root: URL) throws {
    let fm = FileManager.default

    // Creation date: set (as the cutter and joiner do), read back (as the scanner does).
    let dated = dir.appendingPathComponent("dated.tmp")
    try Data("x".utf8).write(to: dated)
    for (i, t) in [700_000_000.123456, 812_345_678.987654321, 0.5].enumerated() {
        let date = Date(timeIntervalSinceReferenceDate: t)
        try fm.setAttributes([.creationDate: date], ofItemAtPath: dated.path)
        let back = try URL(fileURLWithPath: dated.path).resourceValues(forKeys: [.creationDateKey]).creationDate
        emit("date.\(i)", back.map { String(format: "%016llx", $0.timeIntervalSinceReferenceDate.bitPattern) } ?? "nil")
    }
    let modified = (try? fm.attributesOfItem(atPath: dated.path))?[.modificationDate] as? Date
    emit("date.modified_is_date", "\(modified != nil)")
    emit("date.missing", "\((try? dir.appendingPathComponent("nope").resourceValues(forKeys: [.creationDateKey]).creationDate) == nil)")
    do {
        try fm.setAttributes([.creationDate: Date()], ofItemAtPath: dir.appendingPathComponent("nope").path)
        emit("date.set_missing", "ok")
    } catch { emit("date.set_missing", errText(error)) }

    // replaceItemAt, as TranscriptDocument.write does.
    let original = dir.appendingPathComponent("doc.jsonl")
    let temp = dir.appendingPathComponent(".doc.jsonl.tmp")
    try Data("old".utf8).write(to: original)
    try Data("new".utf8).write(to: temp)
    let result = try fm.replaceItemAt(original, withItemAt: temp)
    emit("replace.existing", "\(result?.lastPathComponent ?? "nil")|\((try? String(contentsOf: original, encoding: .utf8)) ?? "?")|\(fm.fileExists(atPath: temp.path))")
    // The same call when there is nothing to replace.
    let absent = dir.appendingPathComponent("absent.jsonl")
    let temp2 = dir.appendingPathComponent(".absent.jsonl.tmp")
    try Data("new".utf8).write(to: temp2)
    do {
        let r = try fm.replaceItemAt(absent, withItemAt: temp2)
        emit("replace.missing_original", "ok|\(r?.lastPathComponent ?? "nil")|\(fm.fileExists(atPath: absent.path))|\(fm.fileExists(atPath: temp2.path))")
    } catch { emit("replace.missing_original", "\(errText(error))|\(fm.fileExists(atPath: absent.path))|\(fm.fileExists(atPath: temp2.path))") }
    // …and when the new item is missing.
    do {
        let r = try fm.replaceItemAt(original, withItemAt: dir.appendingPathComponent("no-such.tmp"))
        emit("replace.missing_new", "ok|\(r?.lastPathComponent ?? "nil")|\(fm.fileExists(atPath: original.path))")
    } catch { emit("replace.missing_new", "\(errText(error))|\(fm.fileExists(atPath: original.path))") }

    // moveItem onto an existing file: the error the app shows.
    let a = dir.appendingPathComponent("move-a.tmp"), b = dir.appendingPathComponent("move-b.tmp")
    try Data("a".utf8).write(to: a)
    try Data("b".utf8).write(to: b)
    do { try fm.moveItem(at: a, to: b); emit("move.onto_existing", "ok") } catch {
        emit("move.onto_existing", errText(error))
        emit("live.move.onto_existing_text", norm(error.localizedDescription))
    }
    do { try fm.copyItem(at: a, to: b); emit("copy.onto_existing", "ok") } catch { emit("copy.onto_existing", errText(error)) }
    do { try fm.removeItem(at: dir.appendingPathComponent("nope")); emit("remove.missing", "ok") } catch { emit("remove.missing", errText(error)) }
    do { try fm.trashItem(at: dir.appendingPathComponent("nope"), resultingItemURL: nil); emit("trash.missing", "ok") } catch { emit("trash.missing", errText(error)) }

    // Listing, as the scanner does: hidden files (dot, and the hidden flag) are skipped.
    let listing = dir.appendingPathComponent("listing")
    try fm.createDirectory(at: listing.appendingPathComponent("sub/deeper"), withIntermediateDirectories: true)
    for name in ["b.m4a", "a.wav", ".hidden", "flagged.txt"] { try Data(name.utf8).write(to: listing.appendingPathComponent(name)) }
    var flagged = listing.appendingPathComponent("flagged.txt")
    var values = URLResourceValues()
    values.isHidden = true
    try flagged.setResourceValues(values)
    let listed = try fm.contentsOfDirectory(at: listing, includingPropertiesForKeys: [.isDirectoryKey, .creationDateKey, .fileSizeKey], options: [.skipsHiddenFiles])
    emit("list.visible_sorted", listed.map(\.lastPathComponent).sorted().joined(separator: ","))
    emit("list.names_sorted", try fm.contentsOfDirectory(atPath: listing.path).sorted().joined(separator: ","))

    // Folders the system picks.
    emit("live.trashdir", (try? fm.url(for: .trashDirectory, in: .userDomainMask, appropriateFor: root, create: false).path) ?? "error")
    let work = try fm.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: root, create: true)
    var isDir: ObjCBool = false
    emit("replacementdir.exists_empty", "\(fm.fileExists(atPath: work.path, isDirectory: &isDir) && isDir.boolValue)|\(((try? fm.contentsOfDirectory(atPath: work.path)) ?? ["?"]).count)")
    try? fm.removeItem(at: work)
    // An item-replacement folder for a location in a folder that does not exist.
    do {
        let w = try fm.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: URL(fileURLWithPath: "/nonexistent-apple-av/x"), create: true)
        emit("replacementdir.bad_location", "ok")
        try? fm.removeItem(at: w)
    } catch { emit("replacementdir.bad_location", errText(error)) }

    // Paths, as RecordingFileOps.isInside compares them.
    let link = dir.appendingPathComponent("link")
    try fm.createSymbolicLink(at: link, withDestinationURL: listing)
    let paths = ["/tmp/apple-av-x/../y", "/private/tmp/apple-av-zz", "/var/folders", "/private/var/tmp/zz", "/etc/hosts",
                 root.path + "/./a/../b", link.path + "/sub/../a.wav", link.path, listing.path + "/sub/", "/"]
    for (i, p) in paths.enumerated() {
        let u = URL(fileURLWithPath: p)
        let key = p.hasPrefix(root.path) ? "live.path" : "path"
        emit("\(key).resolved.\(i)", norm(u.resolvingSymlinksInPath().path))
        emit("\(key).standardized.\(i)", norm(u.standardizedFileURL.path))
        emit("\(key).both.\(i)", norm(u.standardizedFileURL.resolvingSymlinksInPath().path))
    }
}

// MARK: - Main

guard CommandLine.arguments.count == 2 else {
    FileHandle.standardError.write(Data("usage: av_reference <work-folder>\n".utf8))
    exit(2)
}
let root = URL(fileURLWithPath: CommandLine.arguments[1])
let dir = root.appendingPathComponent("swift")
sideFolder = root.lastPathComponent + "/swift"
dumpFolder = dir.appendingPathComponent("dump")
try? FileManager.default.removeItem(at: dir)
try FileManager.default.createDirectory(at: dir.appendingPathComponent("dump"), withIntermediateDirectories: true)

struct Input { let name: String; let settings: [String: Any]; let rate: Double; let channels: Int; let frames: Int }
let inputs = [
    Input(name: "a_f32_mono_44k.wav", settings: pcmSettings(rate: 44_100, channels: 1, bits: 32, float: true), rate: 44_100, channels: 1, frames: 110_250),
    Input(name: "b_i16_stereo_48k.wav", settings: pcmSettings(rate: 48_000, channels: 2, bits: 16, float: false), rate: 48_000, channels: 2, frames: 144_000),
    Input(name: "c_aac_mono_44k.m4a", settings: aacSettings(rate: 44_100, channels: 1), rate: 44_100, channels: 1, frames: 110_250),
    Input(name: "d_aac_stereo_48k.m4a", settings: aacSettings(rate: 48_000, channels: 2), rate: 48_000, channels: 2, frames: 144_000),
    Input(name: "e_aac_stereo_48k.caf", settings: aacSettings(rate: 48_000, channels: 2), rate: 48_000, channels: 2, frames: 144_000),
    Input(name: "f_i16_mono_16k.caf", settings: pcmSettings(rate: 16_000, channels: 1, bits: 16, float: false), rate: 16_000, channels: 1, frames: 40_000),
]

do {
    for input in inputs {
        let url = dir.appendingPathComponent(input.name)
        try writeSynth(url, settings: input.settings, rate: input.rate, channels: input.channels, frames: input.frames)
        let name = input.name
        // An .m4a file carries its creation time: its bytes differ from run to run.
        let nondet = url.pathExtension == "m4a" ? "nondet." : ""
        emit("\(nondet)\(name).sha256", fileSHA(url))
        emit("\(name).size", "\(fileSize(url))")
        try info(name, url)
        let lossy = (input.settings[AVFormatIDKey] as? Int) == Int(kAudioFormatMPEG4AAC)
        try readAll(name, url, lossy: lossy)
        try readAt("\(name).read_at", url, position: 12_345, frames: 20_000, lossy: lossy)
        try readAt("\(name).read_tail", url, position: -1_000, frames: 4_096, lossy: lossy)
        // Reading exactly at the end: an error, not an empty buffer.
        do {
            let file = try AVAudioFile(forReading: url)
            file.framePosition = file.length
            let buf = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 4_096)!
            do {
                try file.read(into: buf, frameCount: 4_096)
                emit("\(name).read_eof", "ok|\(buf.frameLength)")
            } catch {
                emit("\(name).read_eof", "\(errText(error))|\(buf.frameLength)")
                emit("live.\(name).read_eof_text", error.localizedDescription)
            }
            // …and past it.
            file.framePosition = file.length + 500
            do {
                try file.read(into: buf)
                emit("\(name).read_past", "ok|\(buf.frameLength)")
            } catch { emit("\(name).read_past", "\(errText(error))|\(buf.frameLength)") }
        }
        let ext = url.pathExtension
        let cutURL = dir.appendingPathComponent("cut-\(name)").deletingPathExtension().appendingPathExtension(ext)
        try cut(url, to: cutURL, kept: [(0.5, 1.0), (1.5, 2.0)])
        // A cut of AAC is decoded and encoded again: what goes into the
        // encoder differs in the last bits from run to run, so the bytes
        // that come out (and possibly their number) do too.
        let cutPrefix = lossy ? "aac." : ""
        emit("\(cutPrefix)\(name).cut.sha256", fileSHA(cutURL))
        emit("\(cutPrefix)\(name).cut.size", "\(fileSize(cutURL))")
        try info("\(name).cut", cutURL)
        try readAll("\(name).cut", cutURL, lossy: lossy)
        try to16k(name, url, lossy: lossy)
        try joinConvert(name, url, rate: 48_000, channels: 2, lossy: lossy)
        try joinConvert(name, url, rate: 44_100, channels: 1, lossy: lossy)
    }

    // Errors on opening.
    do { _ = try AVAudioFile(forReading: dir.appendingPathComponent("missing.wav")); emit("open.missing", "ok") } catch {
        emit("open.missing", errText(error))
        emit("live.open.missing_text", error.localizedDescription)
    }
    let text = dir.appendingPathComponent("not-audio.wav")
    try Data("this is not audio".utf8).write(to: text)
    do { _ = try AVAudioFile(forReading: text); emit("open.not_audio", "ok") } catch { emit("open.not_audio", errText(error)) }
    do {
        _ = try AVAudioFile(forWriting: dir.appendingPathComponent("no-such-folder/x.wav"),
                            settings: pcmSettings(rate: 48_000, channels: 1, bits: 16, float: false),
                            commonFormat: .pcmFormatFloat32, interleaved: false)
        emit("open.write_no_folder", "ok")
    } catch { emit("open.write_no_folder", errText(error)) }
    emit("format.equal", "\(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 2)! == AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48_000, channels: 2, interleaved: false)!)|\(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 2)! == AVAudioFormat(standardFormatWithSampleRate: 44_100, channels: 2)!)")

    vdsp()
    try fileOps(dir, root: root)
} catch {
    FileHandle.standardError.write(Data("av_reference failed: \(error)\n".utf8))
    exit(1)
}

for key in lines.keys.sorted() { print("\(key)=\(lines[key]!)") }
