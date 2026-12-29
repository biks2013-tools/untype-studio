// `swiftref azure-language-hints` — `AzureLanguageHints.resolve` on a list
// of cases.

import Foundation
import NtakkerCore

let azureLanguageHintsSubcommand = Subcommand(
    name: "azure-language-hints",
    summary: "AzureLanguageHints.resolve(hints:customInstruction:) on JSON cases",
    usage: "<cases.json>",
    run: runAzureLanguageHints
)

private func runAzureLanguageHints(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow([])
    let files = try args.positionals(1, "cases.json")
    guard let cases = try ProviderRef.readJSON(files[0]) as? [[String: Any]] else {
        throw UsageError("\(files[0]) must hold a JSON array of {\"hints\": […], \"instruction\": string or null}")
    }
    for c in cases {
        guard let hints = c["hints"] as? [String] else { throw UsageError("every case needs \"hints\"") }
        let resolved = AzureLanguageHints.resolve(hints: hints, customInstruction: c["instruction"] as? String)
        ProviderRef.emit([
            "language": resolved.language as Any? ?? NSNull(),
            "prompt": resolved.prompt as Any? ?? NSNull(),
        ])
    }
}
