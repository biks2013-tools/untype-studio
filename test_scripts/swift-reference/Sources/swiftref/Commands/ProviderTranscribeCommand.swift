// `swiftref provider-transcribe` — builds a provider through the real
// factory and calls `transcribe(samples:source:options:)` once, with
// URLSession.shared redirected to a local server.

import Foundation
import NtakkerCore

let providerTranscribeSubcommand = Subcommand(
    name: "provider-transcribe",
    summary: "build a provider with the real factory and call transcribe once (URLSession.shared redirected to a local server)",
    usage: "--case <case.json> --samples <samples.f32> --redirect <http://127.0.0.1:port>",
    run: runProviderTranscribe
)

private func runProviderTranscribe(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["case", "samples", "redirect"])
    guard let c = try ProviderRef.readJSON(try args.required("case")) as? [String: Any] else {
        throw UsageError("--case must hold a JSON object")
    }
    let samples = try RawAudio.read(try args.required("samples"))
    try ProviderRef.redirectSharedSession(to: try args.required("redirect"))
    _ = try args.positionals(0, "none")

    var object: [String: Any]
    do {
        let resolved: ProviderRef.Resolved
        do {
            resolved = try ProviderRef.resolve(c)
        } catch let error as ProviderRef.CaseError {
            throw UsageError(error.description)
        }
        let provider = try TranscriptionProviderFactory.build(resolved.input)
        var options = resolved.transcriptionOptions(provider.id)
        // "options" replaces what Retranscriber would pass, to reach the
        // branches it does not (a custom instruction, other hints).
        if let o = c["options"] as? [String: Any] {
            options = TranscriptionOptions(
                providerId: options.providerId,
                apiKey: options.apiKey,
                modelId: options.modelId,
                languageHints: (o["languageHints"] as? [String]) ?? options.languageHints,
                customSystemInstruction: o["customSystemInstruction"] as? String,
                keyExpiresAt: options.keyExpiresAt
            )
        }
        let finalOptions = options
        let text = try ProviderRef.runBlocking {
            try await provider.transcribe(samples: samples, source: .microphone, options: finalOptions)
        }
        object = ["result": "ok", "text": text]
    } catch let error as UsageError {
        throw error
    } catch {
        object = ProviderRef.describe(error)
    }
    ProviderRef.emit(object)
}
