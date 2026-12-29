// Raw audio files: little-endian Float32, mono, no header.

import Foundation

enum RawAudio {
    struct FileError: Error, CustomStringConvertible {
        let description: String
    }

    static func read(_ path: String) throws -> [Float] {
        let data = try Data(contentsOf: URL(fileURLWithPath: path))
        guard data.count % 4 == 0 else {
            throw FileError(description: "\(path): \(data.count) bytes is not a whole number of Float32 samples")
        }
        var samples = [Float](repeating: 0, count: data.count / 4)
        data.withUnsafeBytes { raw in
            for i in 0..<samples.count {
                let bits = UInt32(littleEndian: raw.loadUnaligned(fromByteOffset: i * 4, as: UInt32.self))
                samples[i] = Float(bitPattern: bits)
            }
        }
        return samples
    }

    static func write(_ samples: [Float], to path: String) throws {
        var data = Data(capacity: samples.count * 4)
        for sample in samples {
            withUnsafeBytes(of: sample.bitPattern.littleEndian) { data.append(contentsOf: $0) }
        }
        try data.write(to: URL(fileURLWithPath: path))
    }
}

/// Positions (in frames of the input) at which something happens between
/// two blocks. A block never spans an event: it is cut short so that the
/// event falls exactly on a block boundary. The next block then starts at
/// the event's frame and is again up to `block` frames long.
struct BlockPlan {
    let total: Int
    let block: Int
    /// Sorted, unique frames in `0..<total`.
    let cuts: [Int]

    init(total: Int, block: Int, cuts: [Int]) {
        self.total = total
        self.block = block
        self.cuts = Array(Set(cuts.filter { $0 >= 0 && $0 < total })).sorted()
    }

    /// Calls `body(start, end)` for every block, in order.
    func forEachBlock(_ body: (Int, Int) throws -> Void) rethrows {
        var position = 0
        var nextCut = 0
        while position < total {
            while nextCut < cuts.count && cuts[nextCut] <= position { nextCut += 1 }
            var end = min(position + block, total)
            if nextCut < cuts.count { end = min(end, cuts[nextCut]) }
            try body(position, end)
            position = end
        }
    }
}

/// The part of `samples` in `start..<end`, clipped to what exists.
func slice(_ samples: [Float], _ start: Int, _ end: Int) -> [Float] {
    let lo = min(start, samples.count)
    let hi = min(end, samples.count)
    return Array(samples[lo..<hi])
}
