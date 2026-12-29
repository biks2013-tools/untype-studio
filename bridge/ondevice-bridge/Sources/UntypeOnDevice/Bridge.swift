// UntypeOnDevice/Bridge.swift — the C ABI of libUntypeOnDevice.dylib.
//
// Every function here delegates to the ORIGINAL Swift code of untype
// studio (`NtakkerCore`): providers are built by
// `TranscriptionProviderFactory.build`, and `prepare`, `transcribe` and
// `openStreamingSession` are the provider's own methods. The bridge adds
// only: JSON in and out, async → sync, and cancellation of running calls.
//
// Declarations and the JSON shapes: `include/untype_ondevice.h`.

import Foundation
import Logging
import NtakkerCore

/// The bridge's own version; the Rust crate checks the major number.
private let bridgeVersion = "1.0.0"

// MARK: - Provider handle

/// What an opaque handle points to: the real provider plus the Swift
/// tasks currently running on its behalf.
final class ProviderBox: @unchecked Sendable {
    let kind: String
    let provider: any TranscriptionProvider

    private let lock = NSLock()
    private var running: [UInt64: Task<Void, Never>] = [:]
    private var nextId: UInt64 = 0

    init(kind: String, provider: any TranscriptionProvider) {
        self.kind = kind
        self.provider = provider
    }

    /// Run `operation` in a detached Swift task and block the calling
    /// thread until it finishes. The task is registered for
    /// `cancelAll()` before it can be missed by it.
    func runBlocking<T: Sendable>(
        _ operation: @escaping @Sendable () async throws -> T
    ) -> Outcome<T> {
        let done = DispatchSemaphore(value: 0)
        let slot = OutcomeSlot<T>()
        lock.lock()
        let id = nextId
        nextId += 1
        let task = Task.detached {
            let result: Result<T, Error>
            do {
                result = .success(try await operation())
            } catch {
                result = .failure(error)
            }
            slot.outcome = Outcome(result: result, cancelled: Task.isCancelled)
            done.signal()
        }
        running[id] = task
        lock.unlock()

        done.wait()

        lock.lock()
        running[id] = nil
        lock.unlock()
        return slot.outcome!
    }

    /// Cancel every Swift task currently running for this provider.
    func cancelAll() {
        lock.lock()
        let tasks = Array(running.values)
        lock.unlock()
        for task in tasks { task.cancel() }
    }
}

struct Outcome<T: Sendable>: Sendable {
    let result: Result<T, Error>
    /// `Task.isCancelled` of the Swift task when the call ended.
    let cancelled: Bool
}

private final class OutcomeSlot<T: Sendable>: @unchecked Sendable {
    var outcome: Outcome<T>?
}

/// Errors of the bridge itself (bad arguments, bad JSON) — never an
/// error of the Swift provider code.
struct BridgeError: Error, CustomStringConvertible {
    let code: String
    let description: String

    static func invalidArgument(_ why: String) -> BridgeError {
        BridgeError(code: "invalidArgument", description: why)
    }

    static func invalidJSON(_ why: String) -> BridgeError {
        BridgeError(code: "invalidJSON", description: why)
    }
}

// MARK: - Exported functions

@_cdecl("untype_ondevice_version")
public func untype_ondevice_version() -> UnsafeMutablePointer<CChar>? {
    cString(bridgeVersion)
}

@_cdecl("untype_ondevice_string_free")
public func untype_ondevice_string_free(_ string: UnsafeMutablePointer<CChar>?) {
    free(string)
}

/// Constants of the original Swift sources the Rust factory needs.
@_cdecl("untype_ondevice_defaults")
public func untype_ondevice_defaults() -> UnsafeMutablePointer<CChar>? {
    jsonString([
        "bridgeVersion": bridgeVersion,
        "whisperKitDefaultModelName": WhisperKitTranscriptionProvider.defaultModelName,
        "parakeetDefaultModelName": ParakeetTranscriptionProvider.defaultModelName,
        "onDeviceChunkPolicy": chunkPolicyJSON(ChunkPolicy.onDevice),
        "modelCacheIdleEvictionSeconds": seconds(OnDeviceModelCache.defaultIdleEviction),
    ])
}

@_cdecl("untype_ondevice_provider_create")
public func untype_ondevice_provider_create(
    _ kind: UnsafePointer<CChar>?,
    _ configJSON: UnsafePointer<CChar>?,
    _ errorOut: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>?
) -> UnsafeMutableRawPointer? {
    errorOut?.pointee = nil
    do {
        guard let kind, let configJSON else {
            throw BridgeError.invalidArgument("kind and config_json must not be NULL")
        }
        let kindString = String(cString: kind)
        guard kindString == "whisperkit" || kindString == "parakeet" else {
            throw BridgeError.invalidArgument(
                "kind '\(kindString)' is not an on-device provider (allowed: 'whisperkit', 'parakeet')")
        }
        let config = try ProviderConfig.decode(String(cString: configJSON))
        let provider = try TranscriptionProviderFactory.build(
            TranscriptionProviderFactoryInput(
                providerId: kindString,
                apiKey: nil,
                modelId: config.modelId,
                languageHints: config.languageHints,
                logger: Logger(label: config.loggerLabel),
                keyExpiresAt: nil,
                whisperKitModel: config.whisperKitModel,
                whisperKitLanguage: config.whisperKitLanguage,
                whisperKitTask: config.whisperKitTask,
                whisperKitTemperature: config.whisperKitTemperature,
                whisperKitWordTimestamps: config.whisperKitWordTimestamps,
                parakeetModel: config.parakeetModel,
                parakeetLanguage: config.parakeetLanguage
            )
        )
        let box = ProviderBox(kind: kindString, provider: provider)
        return Unmanaged.passRetained(box).toOpaque()
    } catch {
        errorOut?.pointee = jsonString(errorJSON(error))
        return nil
    }
}

@_cdecl("untype_ondevice_provider_properties")
public func untype_ondevice_provider_properties(
    _ handle: UnsafeMutableRawPointer?
) -> UnsafeMutablePointer<CChar>? {
    guard let box = box(handle) else { return nil }
    let provider = box.provider
    var modes: [String] = []
    if provider.supportedModes.contains(.batch) { modes.append("batch") }
    if provider.supportedModes.contains(.streaming) { modes.append("streaming") }
    return jsonString([
        "kind": box.kind,
        "id": provider.id,
        "displayName": provider.displayName,
        "supportedModes": modes,
        "chunkPolicy": chunkPolicyJSON(provider.chunkPolicy),
        "modelName": storedModelName(of: provider) as Any? ?? NSNull(),
        "minimumSamples": minimumSamples(kind: box.kind),
    ])
}

@_cdecl("untype_ondevice_provider_prepare")
public func untype_ondevice_provider_prepare(
    _ handle: UnsafeMutableRawPointer?
) -> UnsafeMutablePointer<CChar>? {
    guard let box = box(handle) else { return nil }
    let provider = box.provider
    let outcome = box.runBlocking { try await provider.prepare() }
    return envelope(outcome) { _ in NSNull() }
}

@_cdecl("untype_ondevice_provider_transcribe")
public func untype_ondevice_provider_transcribe(
    _ handle: UnsafeMutableRawPointer?,
    _ samples: UnsafePointer<Float>?,
    _ sampleCount: Int,
    _ requestJSON: UnsafePointer<CChar>?
) -> UnsafeMutablePointer<CChar>? {
    guard let box = box(handle) else { return nil }
    let request: CallRequest
    let audio: [Float]
    do {
        guard let requestJSON else { throw BridgeError.invalidArgument("request_json must not be NULL") }
        guard sampleCount >= 0 else { throw BridgeError.invalidArgument("sample_count is negative") }
        guard samples != nil || sampleCount == 0 else {
            throw BridgeError.invalidArgument("samples is NULL but sample_count is \(sampleCount)")
        }
        request = try CallRequest.decode(String(cString: requestJSON))
        audio = sampleCount == 0 ? [] : Array(UnsafeBufferPointer(start: samples, count: sampleCount))
    } catch {
        return failureEnvelope(error)
    }
    let provider = box.provider
    let outcome = box.runBlocking {
        try await provider.transcribe(samples: audio, source: request.source, options: request.options)
    }
    return envelope(outcome) { text in ["text": text] }
}

/// The protocol's streaming entry point. Both on-device providers throw
/// `transcriptionConfigConflict` from it; the bridge returns that error.
@_cdecl("untype_ondevice_provider_open_streaming_session")
public func untype_ondevice_provider_open_streaming_session(
    _ handle: UnsafeMutableRawPointer?,
    _ requestJSON: UnsafePointer<CChar>?
) -> UnsafeMutablePointer<CChar>? {
    guard let box = box(handle) else { return nil }
    let request: CallRequest
    do {
        guard let requestJSON else { throw BridgeError.invalidArgument("request_json must not be NULL") }
        request = try CallRequest.decode(String(cString: requestJSON))
    } catch {
        return failureEnvelope(error)
    }
    let provider = box.provider
    let outcome: Outcome<Bool> = box.runBlocking {
        _ = try await provider.openStreamingSession(source: request.source, options: request.options)
        // Not reachable with the on-device providers; a session cannot
        // cross the C ABI.
        throw BridgeError(
            code: "unsupported",
            description: "the provider opened a streaming session; the bridge has no streaming surface")
    }
    return envelope(outcome) { _ in NSNull() }
}

@_cdecl("untype_ondevice_provider_cancel")
public func untype_ondevice_provider_cancel(_ handle: UnsafeMutableRawPointer?) {
    box(handle)?.cancelAll()
}

@_cdecl("untype_ondevice_provider_release")
public func untype_ondevice_provider_release(_ handle: UnsafeMutableRawPointer?) {
    guard let handle else { return }
    Unmanaged<ProviderBox>.fromOpaque(handle).release()
}

// MARK: - Provider properties

private func box(_ handle: UnsafeMutableRawPointer?) -> ProviderBox? {
    guard let handle else { return nil }
    return Unmanaged<ProviderBox>.fromOpaque(handle).takeUnretainedValue()
}

/// The provider's own `modelName` (a private stored property of both
/// provider actors), read by reflection so the value is the one the
/// factory resolved, not a second resolution in the bridge.
private func storedModelName(of provider: any TranscriptionProvider) -> String? {
    for child in Mirror(reflecting: provider).children where child.label == "modelName" {
        return child.value as? String
    }
    return nil
}

/// The sample count below which the provider's `transcribe` returns ""
/// without running the model. The protocol does not expose it; the
/// numbers are the `guard samples.count >= …` literals of
/// `WhisperKitTranscriptionProvider.transcribe` (6_400) and
/// `ParakeetTranscriptionProvider.transcribe` (16_000). Informational:
/// the guard itself runs in the provider.
private func minimumSamples(kind: String) -> Int {
    kind == "parakeet" ? 16_000 : 6_400
}

private func chunkPolicyJSON(_ policy: ChunkPolicy) -> [String: Any] {
    switch policy {
    case .drainAll:
        return ["kind": "drainAll"]
    case .silenceCut(let targetSeconds, let maxSeconds):
        return ["kind": "silenceCut", "targetSeconds": targetSeconds, "maxSeconds": maxSeconds]
    }
}

private func seconds(_ duration: Duration) -> Double {
    let parts = duration.components
    return Double(parts.seconds) + Double(parts.attoseconds) / 1e18
}

// MARK: - Requests

/// The factory inputs the two on-device arms of
/// `TranscriptionProviderFactory.build` read, plus the logger's label.
struct ProviderConfig: Decodable {
    let loggerLabel: String
    let modelId: String?
    let languageHints: [String]
    let whisperKitModel: String?
    let whisperKitLanguage: String?
    let whisperKitTask: String?
    let whisperKitTemperature: Float?
    let whisperKitWordTimestamps: Bool?
    let parakeetModel: String?
    let parakeetLanguage: String?

    static let keys: Set<String> = [
        "loggerLabel", "modelId", "languageHints",
        "whisperKitModel", "whisperKitLanguage", "whisperKitTask",
        "whisperKitTemperature", "whisperKitWordTimestamps",
        "parakeetModel", "parakeetLanguage",
    ]

    static func decode(_ json: String) throws -> ProviderConfig {
        try decodeStrict(ProviderConfig.self, json, allowed: keys, what: "config_json")
    }
}

/// `source` and `options` of `transcribe(samples:source:options:)`.
struct CallRequest {
    let source: SourceTag
    let options: TranscriptionOptions

    private struct Wire: Decodable {
        let source: String
        let options: Options

        struct Options: Decodable {
            let providerId: String
            let apiKey: String?
            let modelId: String?
            let languageHints: [String]
            let customSystemInstruction: String?
            /// Seconds since 1970-01-01T00:00:00Z.
            let keyExpiresAt: Double?
        }
    }

    static func decode(_ json: String) throws -> CallRequest {
        let wire = try decodeStrict(Wire.self, json, allowed: ["source", "options"], what: "request_json")
        guard let source = SourceTag(rawValue: wire.source) else {
            throw BridgeError.invalidArgument(
                "source '\(wire.source)' invalid (allowed: 'system', 'microphone')")
        }
        let o = wire.options
        return CallRequest(
            source: source,
            options: TranscriptionOptions(
                providerId: o.providerId,
                apiKey: o.apiKey,
                modelId: o.modelId,
                languageHints: o.languageHints,
                customSystemInstruction: o.customSystemInstruction,
                keyExpiresAt: o.keyExpiresAt.map { Date(timeIntervalSince1970: $0) }
            )
        )
    }
}

/// Decode `json` as `T`, refusing top-level keys outside `allowed`
/// (a misspelled key must not silently become `nil`).
private func decodeStrict<T: Decodable>(
    _ type: T.Type, _ json: String, allowed: Set<String>, what: String
) throws -> T {
    let data = Data(json.utf8)
    let top: Any
    do {
        top = try JSONSerialization.jsonObject(with: data)
    } catch {
        throw BridgeError.invalidJSON("\(what) is not JSON: \(error.localizedDescription)")
    }
    guard let object = top as? [String: Any] else {
        throw BridgeError.invalidJSON("\(what) must be a JSON object")
    }
    let unknown = Set(object.keys).subtracting(allowed).sorted()
    guard unknown.isEmpty else {
        throw BridgeError.invalidJSON("\(what) has unknown keys: \(unknown.joined(separator: ", "))")
    }
    do {
        return try JSONDecoder().decode(type, from: data)
    } catch {
        throw BridgeError.invalidJSON("\(what) could not be decoded: \(error)")
    }
}

// MARK: - Results

private func envelope<T>(
    _ outcome: Outcome<T>, value: (T) -> Any
) -> UnsafeMutablePointer<CChar>? {
    switch outcome.result {
    case .success(let v):
        return jsonString(["ok": true, "cancelled": outcome.cancelled, "value": value(v)])
    case .failure(let error):
        return jsonString(["ok": false, "cancelled": outcome.cancelled, "error": errorJSON(error)])
    }
}

private func failureEnvelope(_ error: Error) -> UnsafeMutablePointer<CChar>? {
    jsonString(["ok": false, "cancelled": false, "error": errorJSON(error)])
}

func errorJSON(_ error: Error) -> [String: Any] {
    if let e = error as? NtakkerError {
        return [
            "type": "NtakkerError",
            "case": ntakkerErrorCase(e).name,
            "values": ntakkerErrorCase(e).values,
            "description": e.description,
            "localizedDescription": e.localizedDescription,
            "remediation": e.remediation,
            "exitCode": Int(e.exitCode),
        ]
    }
    if error is CancellationError {
        return [
            "type": "CancellationError",
            "description": String(describing: error),
            "localizedDescription": error.localizedDescription,
        ]
    }
    if let e = error as? BridgeError {
        return [
            "type": "BridgeError",
            "code": e.code,
            "description": e.description,
            "localizedDescription": e.description,
        ]
    }
    var other = underlyingJSON(error)
    other["type"] = "Other"
    return other
}

private func underlyingJSON(_ error: Error) -> [String: Any] {
    [
        "swiftType": String(reflecting: type(of: error)),
        "description": String(describing: error),
        "localizedDescription": error.localizedDescription,
    ]
}

private func urlJSON(_ url: URL) -> [String: Any] {
    ["absoluteString": url.absoluteString, "path": url.path]
}

private func dateJSON(_ date: Date) -> [String: Any] {
    [
        "unixSeconds": date.timeIntervalSince1970,
        "iso8601": ISO8601DateFormatter().string(from: date),
    ]
}

/// Case name and associated values of a `NtakkerError`. Labelled values
/// keep their Swift label; unlabelled ones are `_0`. The switch has no
/// `default`, so a case added to the Swift enum fails this build.
private func ntakkerErrorCase(_ error: NtakkerError) -> (name: String, values: [String: Any]) {
    switch error {
    case let .missingRequiredConfig(key, sourcesChecked):
        return ("missingRequiredConfig", ["key": key, "sourcesChecked": sourcesChecked])
    case let .invalidConfigValue(key, value, expected):
        return ("invalidConfigValue", ["key": key, "value": value, "expected": expected])
    case let .dotEnvParseError(path, line, reason):
        return ("dotEnvParseError", ["path": path, "line": line, "reason": reason])
    case let .outputParentMissing(url):
        return ("outputParentMissing", ["_0": urlJSON(url)])
    case let .outputAlreadyExists(url):
        return ("outputAlreadyExists", ["_0": urlJSON(url)])
    case .screenRecordingPermissionDenied:
        return ("screenRecordingPermissionDenied", [:])
    case .screenRecordingPermissionNotDetermined:
        return ("screenRecordingPermissionNotDetermined", [:])
    case .microphonePermissionDenied:
        return ("microphonePermissionDenied", [:])
    case .microphonePermissionNotDetermined:
        return ("microphonePermissionNotDetermined", [:])
    case .microphonePermissionRestricted:
        return ("microphonePermissionRestricted", [:])
    case .noInputDevicesAvailable:
        return ("noInputDevicesAvailable", [:])
    case let .micDeviceNotFound(identifier):
        return ("micDeviceNotFound", ["_0": identifier])
    case let .scStreamFailedToStart(underlying):
        return ("scStreamFailedToStart", ["underlying": underlyingJSON(underlying)])
    case let .scStreamSilentStopExceeded(restartCount):
        return ("scStreamSilentStopExceeded", ["restartCount": restartCount])
    case let .avCaptureFailedToStart(underlying):
        return ("avCaptureFailedToStart", ["underlying": underlyingJSON(underlying)])
    case let .micAECUnavailable(underlying):
        return ("micAECUnavailable", ["underlying": underlyingJSON(underlying)])
    case let .writerFailedToStart(underlying):
        return ("writerFailedToStart", ["underlying": underlyingJSON(underlying)])
    case let .writerFinalizationTimeout(url):
        return ("writerFinalizationTimeout", ["_0": urlJSON(url)])
    case let .finishWritingFailed(underlying):
        return ("finishWritingFailed", ["underlying": underlyingJSON(underlying)])
    case let .noActiveRecording(pidFilePath):
        return ("noActiveRecording", ["pidFilePath": pidFilePath])
    case let .staleRecording(pid, pidFilePath):
        return ("staleRecording", ["pid": Int(pid), "pidFilePath": pidFilePath])
    case let .stopTimeout(pid, seconds):
        return ("stopTimeout", ["pid": Int(pid), "seconds": seconds])
    case let .alreadyRecording(pid, pidFilePath):
        return ("alreadyRecording", ["pid": Int(pid), "pidFilePath": pidFilePath])
    case let .pidFileWriteFailed(path, reason):
        return ("pidFileWriteFailed", ["path": path, "reason": reason])
    case let .transcriptionApiKeyMissing(provider):
        return ("transcriptionApiKeyMissing", ["provider": provider])
    case let .transcriptionPermissionDenied(provider):
        return ("transcriptionPermissionDenied", ["provider": provider])
    case let .transcriptionProviderUnavailable(reason):
        return ("transcriptionProviderUnavailable", ["reason": reason])
    case let .transcriptionConfigConflict(reason):
        return ("transcriptionConfigConflict", ["reason": reason])
    case let .transcriptionKeyExpired(provider, expiredAt):
        return ("transcriptionKeyExpired", ["provider": provider, "expiredAt": dateJSON(expiredAt)])
    case let .ioError(message):
        return ("ioError", ["_0": message])
    case let .unknown(message):
        return ("unknown", ["_0": message])
    }
}

// MARK: - C strings

private func jsonString(_ object: [String: Any]) -> UnsafeMutablePointer<CChar>? {
    do {
        let data = try JSONSerialization.data(
            withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes])
        return cString(String(decoding: data, as: UTF8.self))
    } catch {
        return cString(#"{"ok":false,"cancelled":false,"error":{"type":"BridgeError","code":"encoding","description":"result could not be encoded as JSON","localizedDescription":"result could not be encoded as JSON"}}"#)
    }
}

/// A malloc'ed, NUL-terminated copy; the caller frees it with
/// `untype_ondevice_string_free`.
private func cString(_ string: String) -> UnsafeMutablePointer<CChar>? {
    strdup(string)
}
