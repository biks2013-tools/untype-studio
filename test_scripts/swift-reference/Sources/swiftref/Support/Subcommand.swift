// What a subcommand is, and the small argument parser they share.

import Foundation

/// One `swiftref` subcommand. `run` receives the arguments after the
/// subcommand's name; it throws `UsageError` for bad arguments (exit code
/// 64) and anything else for a failure (exit code 1).
struct Subcommand {
    let name: String
    let summary: String
    /// The argument synopsis printed after `usage: swiftref <name> `.
    let usage: String
    let run: ([String]) throws -> Void
}

struct UsageError: Error {
    let message: String
    init(_ message: String) { self.message = message }
}

/// Splits arguments into `--option value` pairs (an option may repeat) and
/// positional arguments. Every option takes exactly one value, except those
/// named in `flags`, which take none. Nothing has a default here: a
/// subcommand asks with `required` for what it needs.
struct Arguments {
    private(set) var options: [String: [String]] = [:]
    private(set) var positional: [String] = []

    init(_ raw: [String], flags: Set<String> = []) throws {
        var i = 0
        while i < raw.count {
            let arg = raw[i]
            if arg.hasPrefix("--") {
                let key = String(arg.dropFirst(2))
                if flags.contains(key) {
                    options[key, default: []].append("")
                } else {
                    guard i + 1 < raw.count else { throw UsageError("--\(key) needs a value") }
                    i += 1
                    options[key, default: []].append(raw[i])
                }
            } else {
                positional.append(arg)
            }
            i += 1
        }
    }

    /// Fails when an option outside `known` was given.
    func allow(_ known: Set<String>) throws {
        for key in options.keys.sorted() where !known.contains(key) {
            throw UsageError("unknown option --\(key)")
        }
    }

    func has(_ key: String) -> Bool { options[key] != nil }

    func all(_ key: String) -> [String] { options[key] ?? [] }

    func optional(_ key: String) throws -> String? {
        guard let values = options[key] else { return nil }
        guard values.count == 1 else { throw UsageError("--\(key) given more than once") }
        return values[0]
    }

    func required(_ key: String) throws -> String {
        guard let value = try optional(key) else { throw UsageError("--\(key) is required") }
        return value
    }

    func requiredInt(_ key: String) throws -> Int {
        let raw = try required(key)
        guard let value = Int(raw) else { throw UsageError("--\(key): '\(raw)' is not a whole number") }
        return value
    }

    func requiredDouble(_ key: String) throws -> Double {
        let raw = try required(key)
        guard let value = Double(raw) else { throw UsageError("--\(key): '\(raw)' is not a number") }
        return value
    }

    func positionals(_ count: Int, _ what: String) throws -> [String] {
        guard positional.count == count else {
            throw UsageError("expected \(count) file arguments (\(what)), got \(positional.count)")
        }
        return positional
    }
}
