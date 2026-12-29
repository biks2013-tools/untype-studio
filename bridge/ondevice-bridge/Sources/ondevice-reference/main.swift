// ondevice-reference — the original providers, called directly.
//
//   ondevice-reference <whisperkit|parakeet> <samples.f32> <system|microphone> [languageHint…]
//
// Builds the provider the way `Retranscriber.makeProvider` does with no
// provider settings in ntakker's `.env` (the factory input carries the
// provider id and the language hints only), calls `prepare()` and
// `transcribe(samples:source:options:)`, and writes the returned text to
// standard output, with nothing after it. `<samples.f32>` is raw
// little-endian Float32, 16 kHz mono. swift-log lines go to standard error.
//
// Used by crates/ondevice-bridge/tests to compare the bridge's result
// with the result of the Swift code it wraps.

import Foundation
import Logging
import NtakkerCore

func fail(_ message: String, code: Int32) -> Never {
    FileHandle.standardError.write(Data("ondevice-reference: \(message)\n".utf8))
    exit(code)
}

let arguments = Array(CommandLine.arguments.dropFirst())
guard arguments.count >= 3 else {
    fail("usage: ondevice-reference <whisperkit|parakeet> <samples.f32> <system|microphone> [languageHint…]", code: 64)
}
let kind = arguments[0]
guard kind == "whisperkit" || kind == "parakeet" else {
    fail("provider '\(kind)' invalid (allowed: 'whisperkit', 'parakeet')", code: 64)
}
guard let source = SourceTag(rawValue: arguments[2]) else {
    fail("source '\(arguments[2])' invalid (allowed: 'system', 'microphone')", code: 64)
}
let languageHints = Array(arguments.dropFirst(3))

let samples: [Float]
do {
    let data = try Data(contentsOf: URL(fileURLWithPath: arguments[1]))
    guard data.count % 4 == 0 else { fail("\(arguments[1]): size is not a multiple of 4 bytes", code: 1) }
    samples = data.withUnsafeBytes { raw in
        (0..<(data.count / 4)).map { raw.loadUnaligned(fromByteOffset: $0 * 4, as: Float.self) }
    }
} catch {
    fail("\(arguments[1]): \(error.localizedDescription)", code: 1)
}

do {
    let provider = try TranscriptionProviderFactory.build(
        TranscriptionProviderFactoryInput(
            providerId: kind,
            apiKey: nil,
            modelId: nil,
            languageHints: languageHints,
            logger: Logger(label: "untype-studio.retranscribe.provider"),
            keyExpiresAt: nil
        )
    )
    let options = TranscriptionOptions(
        providerId: provider.id,
        apiKey: nil,
        modelId: nil,
        languageHints: languageHints,
        customSystemInstruction: nil,
        keyExpiresAt: nil
    )
    try await provider.prepare()
    let text = try await provider.transcribe(samples: samples, source: source, options: options)
    FileHandle.standardOutput.write(Data(text.utf8))
} catch {
    fail("\(error)", code: 1)
}
