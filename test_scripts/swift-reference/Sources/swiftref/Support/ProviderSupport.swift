// Shared by the transcription-provider subcommands (`provider-factory`,
// `provider-transcribe`, `http-retry`, `azure-language-hints`): building the
// factory input from a JSON case, describing providers and errors as JSON,
// running an `async` call to its end, and redirecting URLSession.shared to a
// local server.

import Foundation
import Logging
import NtakkerCore

enum ProviderRef {

    struct CaseError: Error, CustomStringConvertible {
        let description: String
    }

    // MARK: - JSON in and out

    static func readJSON(_ path: String) throws -> Any {
        try JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: path)), options: [.fragmentsAllowed])
    }

    /// One line of JSON with sorted keys and plain slashes.
    static func line(_ object: [String: Any]) -> String {
        let data = try! JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes])
        return String(decoding: data, as: UTF8.self)
    }

    static func emit(_ object: [String: Any]) {
        FileHandle.standardOutput.write(Data((line(object) + "\n").utf8))
    }

    // MARK: - Building a provider from a case

    /// The outcome of resolving a case into a factory input.
    struct Resolved {
        let input: TranscriptionProviderFactoryInput
        /// What `Retranscriber.makeProvider` passes to `transcribe` (built
        /// after the provider, from its id).
        let transcriptionOptions: (String) -> TranscriptionOptions
    }

    /// A case is either
    ///   `{"env": {NAME: value…}, "overrides": {NAME: value…}}` — the path
    ///   `Retranscriber.makeProvider` takes: `ConfigResolver` (the env as the
    ///   shell environment, no `.env` files, the overrides as CLI overrides,
    ///   `OUTPUT_PATH` added when absent) then
    ///   `TranscriptionProviderFactoryInput(options:logger:)`; or
    ///   `{"input": {field: value…}}` — the fields of
    ///   `TranscriptionProviderFactoryInput` by their Swift names (dates as
    ///   ISO-8601 strings, the endpoint as a URL string).
    static func resolve(_ c: [String: Any]) throws -> Resolved {
        let logger = Logger(label: "untype-studio.retranscribe.provider")
        if let env = c["env"] as? [String: String] {
            var overrides = (c["overrides"] as? [String: String]) ?? [:]
            if overrides[ConfigResolver.Keys.output] == nil {
                overrides[ConfigResolver.Keys.output] = NSTemporaryDirectory() + "untype-studio-retranscribe.m4a"
            }
            let options = try ConfigResolver(toolName: "ntakker", shellEnv: env, userEnv: [:], localEnv: [:])
                .resolve(cliOverrides: overrides)
            return Resolved(
                input: TranscriptionProviderFactoryInput(options: options, logger: logger),
                transcriptionOptions: { id in
                    TranscriptionOptions(
                        providerId: id,
                        apiKey: options.transcriptionApiKey,
                        modelId: options.transcriptionModelId,
                        languageHints: options.transcriptionLanguageHints,
                        customSystemInstruction: nil,
                        keyExpiresAt: options.transcriptionKeyExpiresAt
                    )
                }
            )
        }
        guard let i = c["input"] as? [String: Any] else {
            throw CaseError(description: "a case needs \"env\" or \"input\"")
        }
        func string(_ key: String) -> String? { i[key] as? String }
        func bool(_ key: String) -> Bool? { (i[key] as? NSNumber)?.boolValue }
        func int(_ key: String) -> Int? { (i[key] as? NSNumber)?.intValue }
        func float(_ key: String) -> Float? { (i[key] as? NSNumber)?.floatValue }
        func date(_ key: String) throws -> Date? {
            guard let raw = string(key) else { return nil }
            guard let d = ISO8601DateFormatter().date(from: raw) else {
                throw CaseError(description: "\(key): '\(raw)' is not an ISO-8601 date")
            }
            return d
        }
        func url(_ key: String) throws -> URL? {
            guard let raw = string(key) else { return nil }
            guard let u = URL(string: raw) else { throw CaseError(description: "\(key): URL(string:) refused '\(raw)'") }
            return u
        }
        guard let providerId = string("providerId") else { throw CaseError(description: "input.providerId is required") }
        let input = TranscriptionProviderFactoryInput(
            providerId: providerId,
            apiKey: string("apiKey"),
            modelId: string("modelId"),
            languageHints: (i["languageHints"] as? [String]) ?? [],
            logger: logger,
            keyExpiresAt: try date("keyExpiresAt"),
            azureOpenAIEndpoint: try url("azureOpenAIEndpoint"),
            azureOpenAIDeployment: string("azureOpenAIDeployment"),
            azureOpenAIApiVersion: string("azureOpenAIApiVersion"),
            azureOpenAIApiKeyExpiresAt: try date("azureOpenAIApiKeyExpiresAt"),
            azureOpenAIRealtimeVADThreshold: float("azureOpenAIRealtimeVADThreshold"),
            azureOpenAIRealtimeVADPrefixPaddingMS: int("azureOpenAIRealtimeVADPrefixPaddingMS"),
            azureOpenAIRealtimeVADSilenceMS: int("azureOpenAIRealtimeVADSilenceMS"),
            azureOpenAIRealtimeNoiseReduction: string("azureOpenAIRealtimeNoiseReduction"),
            azureOpenAIRealtimeIncludeLogprobs: bool("azureOpenAIRealtimeIncludeLogprobs"),
            azureOpenAIRealtimeDeploymentInUrl: bool("azureOpenAIRealtimeDeploymentInUrl"),
            elevenLabsModelId: string("elevenLabsModelId"),
            elevenLabsLanguageCode: string("elevenLabsLanguageCode"),
            elevenLabsDiarize: bool("elevenLabsDiarize"),
            elevenLabsTagAudioEvents: bool("elevenLabsTagAudioEvents"),
            elevenLabsNumSpeakers: int("elevenLabsNumSpeakers"),
            elevenLabsFileFormat: string("elevenLabsFileFormat"),
            elevenLabsEntityDetection: string("elevenLabsEntityDetection"),
            elevenLabsKeyterms: i["elevenLabsKeyterms"] as? [String],
            elevenLabsApiKeyExpiresAt: try date("elevenLabsApiKeyExpiresAt"),
            sonioxDiarize: bool("sonioxDiarize"),
            whisperKitModel: string("whisperKitModel"),
            whisperKitLanguage: string("whisperKitLanguage"),
            whisperKitTask: string("whisperKitTask"),
            whisperKitTemperature: float("whisperKitTemperature"),
            whisperKitWordTimestamps: bool("whisperKitWordTimestamps"),
            parakeetModel: string("parakeetModel"),
            parakeetLanguage: string("parakeetLanguage")
        )
        return Resolved(
            input: input,
            transcriptionOptions: { id in
                TranscriptionOptions(
                    providerId: id,
                    apiKey: input.apiKey,
                    modelId: input.modelId,
                    languageHints: input.languageHints,
                    customSystemInstruction: nil,
                    keyExpiresAt: input.keyExpiresAt
                )
            }
        )
    }

    // MARK: - Describing results

    static func describe(_ provider: any TranscriptionProvider) -> [String: Any] {
        let policy: String
        switch provider.chunkPolicy {
        case .drainAll: policy = "drainAll"
        case .silenceCut(let target, let max): policy = "silenceCut:\(target):\(max)"
        }
        var modes: [String] = []
        if provider.supportedModes.contains(.batch) { modes.append("batch") }
        if provider.supportedModes.contains(.streaming) { modes.append("streaming") }
        return [
            "result": "ok",
            "swiftType": String(describing: type(of: provider)),
            "id": provider.id,
            "displayName": provider.displayName,
            "modes": modes,
            "chunkPolicy": policy,
        ]
    }

    static func describe(_ error: Error) -> [String: Any] {
        var object: [String: Any] = [
            "result": "error",
            "errorType": String(reflecting: type(of: error)),
            "localizedDescription": error.localizedDescription,
        ]
        if let ntakker = error as? NtakkerError {
            object["case"] = Mirror(reflecting: ntakker).children.first?.label ?? String(describing: ntakker)
            object["description"] = ntakker.description
        }
        if let urlError = error as? URLError {
            object["code"] = urlError.code.rawValue
        }
        return object
    }

    // MARK: - async to sync

    private final class Box<T>: @unchecked Sendable {
        var value: Result<T, Error>?
    }

    /// Runs `body` in a task and waits for it. `cancelAfter` cancels the
    /// task after that many seconds.
    static func runBlocking<T: Sendable>(
        cancelAfter: Double? = nil,
        _ body: @escaping @Sendable () async throws -> T
    ) throws -> T {
        let box = Box<T>()
        let done = DispatchSemaphore(value: 0)
        let task = Task.detached {
            do { box.value = .success(try await body()) } catch { box.value = .failure(error) }
            done.signal()
        }
        if let cancelAfter {
            DispatchQueue.global().asyncAfter(deadline: .now() + cancelAfter) { task.cancel() }
        }
        done.wait()
        return try box.value!.get()
    }

    // MARK: - Redirecting URLSession.shared

    /// Sends every request of `URLSession.shared` to `origin` instead
    /// (`http://127.0.0.1:<port>`), keeping its method, path, query, header
    /// fields, body and timeout, and adding `X-Original-URL` with the URL the
    /// Swift code asked for. The providers are built by the real factory,
    /// which hands them `URLSession.shared`; nothing in them is changed.
    static func redirectSharedSession(to origin: String) throws {
        guard let url = URL(string: origin), url.host != nil, url.port != nil else {
            throw CaseError(description: "--redirect: '\(origin)' is not http://host:port")
        }
        RedirectProtocol.origin = url
        URLProtocol.registerClass(RedirectProtocol.self)
    }

    final class RedirectProtocol: URLProtocol {
        nonisolated(unsafe) static var origin: URL?
        private static let forwarding = URLSession(configuration: .ephemeral)
        private var forwardTask: URLSessionDataTask?

        override class func canInit(with request: URLRequest) -> Bool {
            guard let origin, let url = request.url else { return false }
            return !(url.host == origin.host && url.port == origin.port)
        }

        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            guard let origin = Self.origin, let original = request.url,
                  var components = URLComponents(url: original, resolvingAgainstBaseURL: false)
            else {
                client?.urlProtocol(self, didFailWithError: URLError(.badURL))
                return
            }
            components.scheme = origin.scheme
            components.host = origin.host
            components.port = origin.port
            components.user = nil
            components.password = nil
            var forwarded = request
            forwarded.url = components.url
            forwarded.setValue(original.absoluteString, forHTTPHeaderField: "X-Original-URL")
            if forwarded.httpBody == nil, let stream = request.httpBodyStream {
                var body = Data()
                stream.open()
                var buffer = [UInt8](repeating: 0, count: 65_536)
                while true {
                    let n = stream.read(&buffer, maxLength: buffer.count)
                    if n <= 0 { break }
                    body.append(buffer, count: n)
                }
                stream.close()
                forwarded.httpBodyStream = nil
                forwarded.httpBody = body
            }
            let task = Self.forwarding.dataTask(with: forwarded) { [self] data, response, error in
                if let error {
                    client?.urlProtocol(self, didFailWithError: error)
                    return
                }
                if let response {
                    client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
                }
                if let data { client?.urlProtocol(self, didLoad: data) }
                client?.urlProtocolDidFinishLoading(self)
            }
            forwardTask = task
            task.resume()
        }

        override func stopLoading() {
            forwardTask?.cancel()
        }
    }
}
