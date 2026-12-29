// `swiftref provider-factory` — `TranscriptionProviderFactory.build` on a
// list of cases: which provider comes out (id, display name, modes, chunk
// policy) or which error.

import Foundation
import NtakkerCore

let providerFactorySubcommand = Subcommand(
    name: "provider-factory",
    summary: "TranscriptionProviderFactory.build on JSON cases (ConfigResolver env or direct factory input)",
    usage: "<cases.json>",
    run: runProviderFactory
)

private func runProviderFactory(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow([])
    let files = try args.positionals(1, "cases.json")
    guard let cases = try ProviderRef.readJSON(files[0]) as? [[String: Any]] else {
        throw UsageError("\(files[0]) must hold a JSON array of cases")
    }
    for c in cases {
        guard let name = c["name"] as? String else { throw UsageError("every case needs a name") }
        var object: [String: Any]
        do {
            let resolved: ProviderRef.Resolved
            do {
                resolved = try ProviderRef.resolve(c)
            } catch let error as ProviderRef.CaseError {
                throw UsageError("case \(name): \(error.description)")
            } catch {
                object = ProviderRef.describe(error)
                object["stage"] = "resolve"
                object["name"] = name
                ProviderRef.emit(object)
                continue
            }
            let provider = try TranscriptionProviderFactory.build(resolved.input)
            object = ProviderRef.describe(provider)
        } catch let error as UsageError {
            throw error
        } catch {
            object = ProviderRef.describe(error)
            object["stage"] = "build"
        }
        object["name"] = name
        ProviderRef.emit(object)
    }
}
