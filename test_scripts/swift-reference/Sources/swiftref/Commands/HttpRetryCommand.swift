// `swiftref http-retry` — `HTTPRetryPolicy.send` against a URL: how many
// waits it asked for, and the response or error it ended with.

import Foundation
import Logging
import NtakkerCore

let httpRetrySubcommand = Subcommand(
    name: "http-retry",
    summary: "HTTPRetryPolicy.send against a URL; prints the waits it asked for and the outcome",
    usage: "--url <url> --timeout <seconds> --max-attempts <n> --statuses <a,b,…> --base-delay <seconds> "
        + "--honours-retry-after <true|false> --body <text> [--cancel-after <seconds>]",
    run: runHttpRetry
)

private final class Delays: @unchecked Sendable {
    private let lock = NSLock()
    private var values: [Double] = []
    func append(_ v: Double) { lock.lock(); values.append(v); lock.unlock() }
    var all: [Double] { lock.lock(); defer { lock.unlock() }; return values }
}

private func runHttpRetry(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["url", "timeout", "max-attempts", "statuses", "base-delay", "honours-retry-after", "body", "cancel-after"])
    _ = try args.positionals(0, "none")
    guard let url = URL(string: try args.required("url")) else { throw UsageError("--url is not a URL") }
    let statuses = try args.required("statuses").split(separator: ",").map { part -> Int in
        guard let v = Int(part) else { throw UsageError("--statuses: '\(part)' is not a whole number") }
        return v
    }
    let honours: Bool
    switch try args.required("honours-retry-after") {
    case "true": honours = true
    case "false": honours = false
    default: throw UsageError("--honours-retry-after must be true or false")
    }
    let cancelAfter: Double?
    if let rawCancel = try args.optional("cancel-after") {
        guard let v = Double(rawCancel) else { throw UsageError("--cancel-after is not a number") }
        cancelAfter = v
    } else {
        cancelAfter = nil
    }
    let policy = HTTPRetryPolicy(
        label: "swiftref",
        maxAttempts: try args.requiredInt("max-attempts"),
        retryableStatuses: Set(statuses),
        baseDelay: try args.requiredDouble("base-delay"),
        honoursRetryAfter: honours
    )
    var request = URLRequest(url: url)
    request.httpMethod = "POST"
    request.timeoutInterval = try args.requiredDouble("timeout")
    request.httpBody = Data(try args.required("body").utf8)
    let finalRequest = request
    let logger = Logger(label: "swiftref.http-retry")
    let delays = Delays()

    var object: [String: Any]
    do {
        // The waits are recorded, not slept, so the run is quick and the
        // jittered values can be checked against their band.
        let (data, http) = try ProviderRef.runBlocking(cancelAfter: cancelAfter) {
            try await policy.send(finalRequest, session: .shared, logger: logger, sleep: { delays.append($0) })
        }
        object = [
            "result": "response",
            "status": http.statusCode,
            "body": String(decoding: data, as: UTF8.self),
        ]
    } catch is HTTPRetryPolicy.NonHTTPResponse {
        object = ["result": "nonHTTP"]
    } catch {
        object = ProviderRef.describe(error)
    }
    object["delays"] = delays.all
    ProviderRef.emit(object)
}
