import AVFoundation
import Foundation

enum Kit1WAV {
    static func write(_ url: URL, frames: Int, rate: Double) throws {
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: rate,
            AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 16,
            AVLinearPCMIsFloatKey: false,
            AVLinearPCMIsBigEndianKey: false,
        ]
        let file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
        let block = 65_536
        var written = 0
        while written < frames {
            let n = min(block, frames - written)
            guard let buf = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(n)) else {
                throw UsageError("cannot make a buffer")
            }
            buf.frameLength = AVAudioFrameCount(n)
            for i in 0..<n { buf.floatChannelData![0][i] = 0.25 }
            try file.write(from: buf)
            written += n
        }
    }
}
