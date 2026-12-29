// swiftref ask-provider / ask-config / ask-request / ask-stream —
// NtakkerCore/Asking: `AskProvider`, `AskConfigResolver`, and the three
// streaming chat clients behind `AskClientFactory.make`.
//
// All four print JSON lines (sorted keys, slashes not escaped) to standard
// output, so the Rust port (`crates/ntakker-asking`) can compare them with
// what it produces. See ../../README.md for the formats.

import Foundation
import NtakkerCore

let askProviderSubcommand = Subcommand(
    name: "ask-provider",
    summary: "AskProvider(envValue:) and allCases for a JSON array of strings",
    usage: "<values.json>",
    run: runAskProvider
)

let askConfigSubcommand = Subcommand(
    name: "ask-config",
    summary: "AskConfigResolver.resolve(env:) for a JSON array of cases",
    usage: "<cases.json>",
    run: runAskConfig
)

let askRequestSubcommand = Subcommand(
    name: "ask-request",
    summary: "the URLRequest a streamChat makes (captured, nothing is sent) for a JSON array of cases",
    usage: "<cases.json>",
    run: runAskRequest
)

let askStreamSubcommand = Subcommand(
    name: "ask-stream",
    summary: "streamChat against a real HTTP endpoint; prints tokens and the final error",
    usage: "--timeout <shared|seconds> --cancel-after <never|tokens> --cancel-settle-ms <ms> <case.json>",
    run: runAskStream
)

// MARK: - JSON in and out

private func readJSON(_ path: String) throws -> Any {
    let data = try Data(contentsOf: URL(fileURLWithPath: path))
    return try JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed])
}

private let stdoutLock = NSLock()

private func emit(_ object: [String: Any]) {
    let data = (try? JSONSerialization.data(
        withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes])) ?? Data("{}".utf8)
    stdoutLock.lock()
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write(Data("\n".utf8))
    stdoutLock.unlock()
}

private func errorObject(_ error: Error) -> [String: Any] {
    if let e = error as? NtakkerError {
        return [
            "type": "NtakkerError",
            "case": Mirror(reflecting: e).children.first?.label ?? String(describing: e),
            "description": e.description,
            "exitCode": Int(e.exitCode),
            "localizedDescription": e.localizedDescription,
        ]
    }
    let ns = error as NSError
    return [
        "type": String(reflecting: type(of: error)),
        "domain": ns.domain,
        "code": ns.code,
        "localizedDescription": error.localizedDescription,
    ]
}

private func configObject(_ c: AskConfig) -> [String: Any] {
    [
        "provider": c.provider.rawValue,
        "displayName": c.provider.displayName,
        "isCloud": c.provider.isCloud,
        "model": c.model,
        "endpoint": c.endpoint.absoluteString,
        "apiKey": c.apiKey.map { $0 as Any } ?? NSNull(),
        "azureAPIVersion": c.azureAPIVersion.map { $0 as Any } ?? NSNull(),
        "contextMinutes": c.contextMinutes,
    ]
}

/// A case gives either `env` (resolved with `AskConfigResolver.resolve`)
/// or `config` (an `AskConfig` built member by member, for states the
/// resolver never produces).
private func config(of c: [String: Any]) throws -> AskConfig {
    if let env = c["env"] as? [String: String] {
        return try AskConfigResolver.resolve(env: env)
    }
    guard let k = c["config"] as? [String: Any] else {
        throw UsageError("a case needs \"env\" or \"config\"")
    }
    guard let providerRaw = k["provider"] as? String, let provider = AskProvider(rawValue: providerRaw),
          let model = k["model"] as? String,
          let endpointRaw = k["endpoint"] as? String, let endpoint = URL(string: endpointRaw),
          let contextMinutes = k["contextMinutes"] as? Int
    else {
        throw UsageError("\"config\" needs provider, model, endpoint and contextMinutes")
    }
    return AskConfig(
        provider: provider, model: model, endpoint: endpoint,
        apiKey: k["apiKey"] as? String, azureAPIVersion: k["azureAPIVersion"] as? String,
        contextMinutes: contextMinutes
    )
}

/// `ANTHROPIC_VERSION` is read by `AnthropicAskClient.init` from the
/// process environment; a case sets it with "anthropicVersion" and it is
/// unset otherwise.
private func applyAnthropicVersion(_ c: [String: Any]) {
    if let v = c["anthropicVersion"] as? String {
        setenv("ANTHROPIC_VERSION", v, 1)
    } else {
        unsetenv("ANTHROPIC_VERSION")
    }
}

private func cases(_ raw: [String]) throws -> [[String: Any]] {
    let args = try Arguments(raw)
    try args.allow([])
    let files = try args.positionals(1, "cases.json")
    guard let list = try readJSON(files[0]) as? [[String: Any]] else {
        throw UsageError("the file must hold a JSON array of objects")
    }
    return list
}

// MARK: - ask-provider

private func runAskProvider(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow([])
    let files = try args.positionals(1, "values.json")
    guard let values = try readJSON(files[0]) as? [String] else {
        throw UsageError("the file must hold a JSON array of strings")
    }
    emit(["allCases": AskProvider.allCases.map { p in
        ["rawValue": p.rawValue, "id": p.id, "displayName": p.displayName, "isCloud": p.isCloud] as [String: Any]
    }])
    emit(["canonicalSources": AskConfigResolver.canonicalSources])
    for value in values {
        if let p = AskProvider(envValue: value) {
            emit(["value": value, "provider": p.rawValue])
        } else {
            emit(["value": value, "provider": NSNull()])
        }
    }
}

// MARK: - ask-config

private func runAskConfig(_ raw: [String]) throws {
    for c in try cases(raw) {
        let name = c["name"] as? String ?? ""
        guard let env = c["env"] as? [String: String] else { throw UsageError("case '\(name)' has no \"env\"") }
        do {
            let resolved = try AskConfigResolver.resolve(env: env)
            emit(["name": name, "config": configObject(resolved)])
        } catch {
            emit(["name": name, "error": errorObject(error)])
        }
    }
}

// MARK: - ask-request

/// Answers every request with an empty 200 and keeps the request.
private final class CaptureProtocol: URLProtocol {
    nonisolated(unsafe) static var captured: [String: Any]?

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        var body = request.httpBody
        if body == nil, let stream = request.httpBodyStream {
            var data = Data()
            stream.open()
            var buffer = [UInt8](repeating: 0, count: 65536)
            while true {
                let n = stream.read(&buffer, maxLength: buffer.count)
                if n <= 0 { break }
                data.append(buffer, count: n)
            }
            stream.close()
            body = data
        }
        var object: [String: Any] = [
            "url": request.url?.absoluteString ?? "",
            "method": request.httpMethod ?? "",
            "headers": request.allHTTPHeaderFields ?? [:],
            "timeoutInterval": request.timeoutInterval,
        ]
        if let body {
            object["body"] = String(decoding: body, as: UTF8.self)
            object["bodyLength"] = body.count
        }
        Self.captured = object
        if let url = request.url,
           let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: [:]) {
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        }
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

private final class StreamResult: @unchecked Sendable {
    var tokens: [String] = []
    var error: Error?
}

private func drain(_ stream: AsyncThrowingStream<String, Error>) -> StreamResult {
    let result = StreamResult()
    let done = DispatchSemaphore(value: 0)
    Task.detached {
        do {
            for try await token in stream { result.tokens.append(token) }
        } catch {
            result.error = error
        }
        done.signal()
    }
    done.wait()
    return result
}

private func runAskRequest(_ raw: [String]) throws {
    let configuration = URLSessionConfiguration.ephemeral
    configuration.protocolClasses = [CaptureProtocol.self]
    let session = URLSession(configuration: configuration)
    for c in try cases(raw) {
        let name = c["name"] as? String ?? ""
        guard let system = c["system"] as? String, let user = c["user"] as? String else {
            throw UsageError("case '\(name)' needs \"system\" and \"user\"")
        }
        applyAnthropicVersion(c)
        CaptureProtocol.captured = nil
        var line: [String: Any] = ["name": name]
        do {
            let resolved = try config(of: c)
            let client = AskClientFactory.make(config: resolved, urlSession: session)
            let result = drain(client.streamChat(system: system, user: user))
            if let request = CaptureProtocol.captured { line["request"] = request }
            if let error = result.error { line["error"] = errorObject(error) }
        } catch let error as UsageError {
            throw error
        } catch {
            line["configError"] = errorObject(error)
        }
        emit(line)
    }
}

// MARK: - ask-stream

private func runAskStream(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["timeout", "cancel-after", "cancel-settle-ms"])
    let timeout = try args.required("timeout")
    let cancelAfterRaw = try args.required("cancel-after")
    let settleMs = try args.requiredInt("cancel-settle-ms")
    let files = try args.positionals(1, "case.json")
    guard let c = try readJSON(files[0]) as? [String: Any] else {
        throw UsageError("the file must hold a JSON object")
    }
    guard let system = c["system"] as? String, let user = c["user"] as? String else {
        throw UsageError("the case needs \"system\" and \"user\"")
    }
    let cancelAfter: Int?
    if cancelAfterRaw == "never" {
        cancelAfter = nil
    } else {
        guard let n = Int(cancelAfterRaw), n > 0 else { throw UsageError("--cancel-after: 'never' or a count above 0") }
        cancelAfter = n
    }
    let session: URLSession
    if timeout == "shared" {
        session = .shared
    } else {
        guard let seconds = Double(timeout) else { throw UsageError("--timeout: 'shared' or seconds") }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = seconds
        session = URLSession(configuration: configuration)
    }

    applyAnthropicVersion(c)
    let resolved: AskConfig
    do {
        resolved = try config(of: c)
    } catch let error as UsageError {
        throw error
    } catch {
        emit(["configError": errorObject(error)])
        return
    }
    let client = AskClientFactory.make(config: resolved, urlSession: session)
    let stream = client.streamChat(system: system, user: user)

    let reached = DispatchSemaphore(value: 0)
    let done = DispatchSemaphore(value: 0)
    let task = Task.detached {
        var count = 0
        do {
            for try await token in stream {
                emit(["token": token])
                count += 1
                if count == cancelAfter {
                    // Let what the server already sent reach the stream's
                    // buffer, then have the task cancelled from outside
                    // (what `askTask?.cancel()` does in the app) and go on
                    // iterating as a cancelled task.
                    try? await Task.sleep(nanoseconds: UInt64(settleMs) * 1_000_000)
                    reached.signal()
                    while !Task.isCancelled { usleep(1000) }
                    emit(["cancelled": true])
                }
            }
            emit(["end": true])
        } catch {
            emit(["error": errorObject(error)])
        }
        done.signal()
    }
    if cancelAfter != nil {
        // Either the count is reached or the stream ends before it.
        while reached.wait(timeout: .now() + .milliseconds(20)) == .timedOut {
            if done.wait(timeout: .now()) == .success { return }
        }
        task.cancel()
    }
    done.wait()
}
