// swiftref kit2b-prompts — the texts `StudioAsk` sends to the model:
// timecodes, the transcript as prompt text, the header with its date, the
// user turn of a question (with history) and of a minutes request, and the
// two system prompts. See README.
//
// `StudioAsk.ask` and `.minutes` are called as the app calls them; their
// request to `URLSession.shared` is caught in the process
// (`Kit2bCaptureProtocol`) and the `system` and `user` messages are read
// from its body, so the results are the strings that would be sent.

import Foundation
import NtakkerCore
@testable import UntypeStudioKit

let kit2bPromptsSubcommand = Subcommand(
    name: "kit2b-prompts",
    summary: "StudioAsk: timecodes, transcript text, headers, and the system and user texts of questions and minutes",
    usage: "--locale <identifier> <cases.json> <out.json> -AppleLocale <identifier>   (TZ chooses the time zone)",
    run: runKit2bPrompts
)

private final class Drained: @unchecked Sendable {
    var tokens: [String] = []
    var error: Error?
}

private func drain(_ stream: AsyncThrowingStream<String, Error>) -> Drained {
    let result = Drained()
    let done = DispatchSemaphore(value: 0)
    Task.detached {
        do { for try await token in stream { result.tokens.append(token) } } catch { result.error = error }
        done.signal()
    }
    done.wait()
    return result
}

/// The `system` and `user` messages of the request caught last.
private func sentMessages() throws -> (system: String, user: String) {
    guard let body = Kit2bCaptureProtocol.body,
          let object = try JSONSerialization.jsonObject(with: body) as? [String: Any],
          let messages = object["messages"] as? [[String: Any]], messages.count == 2,
          messages[0]["role"] as? String == "system", messages[1]["role"] as? String == "user",
          let system = messages[0]["content"] as? String, let user = messages[1]["content"] as? String
    else { throw UsageError("no chat request was caught") }
    return (system, user)
}

private func runKit2bPrompts(_ raw: [String]) throws {
    let args = try Arguments(Kit2b.withoutFoundationArguments(raw))
    try args.allow(["locale"])
    let locale = try args.required("locale")
    guard Locale.current.identifier == locale else {
        throw UsageError("Locale.current is \(Locale.current.identifier), not \(locale): add `-AppleLocale \(locale)` after the file arguments")
    }
    let files = try args.positionals(2, "cases.json out.json")
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")
    var out: [String: Any] = ["locale": Locale.current.identifier, "time_zone": TimeZone.current.identifier]

    out["constants"] = [
        "merge_gap_seconds": Kit1.bits(StudioAsk.mergeGapSeconds),
        "history_limit": StudioAsk.historyLimit,
        "qa_system_prompt": StudioAsk.qaSystemPrompt,
        "minutes_system_prompt": StudioAsk.minutesSystemPrompt,
    ] as [String: Any]

    out["timecodes"] = try Kit1.array(cases["timecodes"]).map { item -> [String: Any] in
        let s = try Kit1.double(item, "timecodes")
        return ["in": Kit1.bits(s), "long": StudioAsk.timecode(s, longForm: true), "short": StudioAsk.timecode(s, longForm: false)]
    }

    let languages: [String?] = Kit1.array(cases["languages"]).map { $0 as? String }
    out["instructions"] = languages.map { ["language": Kit1.orNull($0), "out": StudioAsk.minutesInstruction(language: $0)] }

    // Transcripts as prompt text.
    let t0 = Date(timeIntervalSince1970: 1_800_000_000)
    let url = URL(fileURLWithPath: "/tmp/t.transcript.jsonl")
    var texts: [String: String] = [:]
    out["transcripts"] = try Kit1.array(cases["transcripts"]).map { item -> [String: Any] in
        let c = try Kit1.object(item, "transcripts")
        let name = try Kit1.string(c["name"], "transcripts.name")
        let duration = try Kit1.double(c["duration"], "\(name).duration")
        let names = c["speaker_names"] as? [String: String] ?? [:]
        var echo: [[String: Any]] = []
        let entries = try Kit1.array(c["entries"]).map { e -> TranscriptEntry in
            let o = try Kit1.object(e, "\(name).entries")
            let start = try Kit1.double(o["start"], "\(name).start"), end = try Kit1.double(o["end"], "\(name).end")
            let text = try Kit1.string(o["text"], "\(name).text")
            guard let source = SourceTag(rawValue: try Kit1.string(o["source"], "\(name).source")) else {
                throw UsageError("\(name).source: unknown")
            }
            let speaker = o["speaker"] as? String
            echo.append([
                "start": Kit1.bits(start), "end": Kit1.bits(end), "text": text, "source": source.rawValue,
                "speaker": Kit1.orNull(speaker),
            ])
            return TranscriptEntry(
                segment: TranscriptSegment(timestamp: t0, text: text, source: source, speaker: speaker),
                start: start, end: end, transcriptURL: url)
        }
        let text = StudioAsk.transcriptText(
            entries: entries, metadata: StudioMetadata(speakerNames: names), duration: duration)
        texts[name] = text
        return ["name": name, "duration": Kit1.bits(duration), "speaker_names": names, "entries": echo, "out": text]
    }

    // Headers: the formatter of `StudioAsk.header` (line 119) is a new
    // `DateFormatter` with the full date style and the short time style, in
    // the current locale and time zone. `explicit` is the same with the
    // locale and the zone set by their identifiers: where the two differ,
    // the user's own date settings were in effect.
    out["headers"] = try Kit1.array(cases["headers"]).map { item -> [String: Any] in
        let c = try Kit1.object(item, "headers")
        let name = try Kit1.string(c["name"], "headers.name")
        let at = try Kit1.date(c["at"], "headers.at")
        let duration = try Kit1.double(c["duration"], "headers.duration")
        let f = DateFormatter()
        f.locale = Locale(identifier: Locale.current.identifier)
        f.timeZone = TimeZone(identifier: TimeZone.current.identifier)
        f.dateStyle = .full
        f.timeStyle = .short
        return [
            "name": name, "at": Kit1.bits(at), "duration": Kit1.bits(duration),
            "out": StudioAsk.header(recordingName: name, recordedAt: at, duration: duration),
            "explicit_date": f.string(from: at),
        ]
    }

    // Questions and minutes, sent for real into the capture.
    Kit2bCaptureProtocol.install()
    let env = cases["env"] as? [String: String] ?? [:]
    let history: [AskExchange] = try Kit1.array(cases["history"]).map { item in
        let c = try Kit1.object(item, "history")
        return AskExchange(
            question: try Kit1.string(c["question"], "history.question"),
            answer: try Kit1.string(c["answer"], "history.answer"), askedAt: t0)
    }
    func transcript(_ c: [String: Any], _ what: String) throws -> (String, String) {
        let name = try Kit1.string(c["transcript"], "\(what).transcript")
        guard let text = texts[name] else { throw UsageError("\(what).transcript: no transcript '\(name)'") }
        return (name, text)
    }

    var asks: [[String: Any]] = []
    for item in Kit1.array(cases["asks"]) {
        let c = try Kit1.object(item, "asks")
        let (tName, tText) = try transcript(c, "asks")
        let question = try Kit1.string(c["question"], "asks.question")
        let name = try Kit1.string(c["recording_name"], "asks.recording_name")
        let at = try Kit1.date(c["at"], "asks.at")
        let duration = try Kit1.double(c["duration"], "asks.duration")
        for n in Kit1.array(c["histories"]) {
            let count = Int(try Kit1.double(n, "asks.histories"))
            guard count <= history.count else { throw UsageError("asks.histories: only \(history.count) exchanges given") }
            Kit2bCaptureProtocol.body = nil
            let stream = try StudioAsk.ask(
                question: question, transcript: tText, recordingName: name, recordedAt: at, duration: duration,
                history: Array(history.prefix(count)), env: env)
            let drained = drain(stream.tokens)
            if let error = drained.error { throw error }
            let sent = try sentMessages()
            asks.append([
                "transcript": tName, "question": question, "recording_name": name, "at": Kit1.bits(at),
                "duration": Kit1.bits(duration), "history": count,
                "system": sent.system, "user": sent.user,
                "provider": stream.provider.rawValue, "provider_display_name": stream.provider.displayName,
                "model": stream.model, "url": Kit1.orNull(Kit2bCaptureProtocol.url),
            ])
        }
    }
    out["asks"] = asks
    out["history"] = history.map { ["question": $0.question, "answer": $0.answer] }
    out["env"] = env

    var minutes: [[String: Any]] = []
    for item in Kit1.array(cases["minutes"]) {
        let c = try Kit1.object(item, "minutes")
        let (tName, tText) = try transcript(c, "minutes")
        let name = try Kit1.string(c["recording_name"], "minutes.recording_name")
        let at = try Kit1.date(c["at"], "minutes.at")
        let duration = try Kit1.double(c["duration"], "minutes.duration")
        for language in languages {
            for scope in MinutesScope.allCases {
                Kit2bCaptureProtocol.body = nil
                let stream = try StudioAsk.minutes(
                    transcript: tText, recordingName: name, recordedAt: at, duration: duration,
                    language: language, scope: scope, env: env)
                let drained = drain(stream.tokens)
                if let error = drained.error { throw error }
                let sent = try sentMessages()
                minutes.append([
                    "transcript": tName, "recording_name": name, "at": Kit1.bits(at), "duration": Kit1.bits(duration),
                    "language": Kit1.orNull(language), "scope": scope.rawValue,
                    "system": sent.system, "user": sent.user,
                    "user_text": StudioAsk.minutesUserText(
                        transcript: tText, recordingName: name, recordedAt: at, duration: duration,
                        language: language, scope: scope),
                    "provider": stream.provider.rawValue, "model": stream.model,
                ])
            }
        }
    }
    out["minutes"] = minutes

    // Without a configured provider (StudioAskTests.missingConfig).
    do {
        _ = try StudioAsk.ask(
            question: "q", transcript: "", recordingName: "r", recordedAt: t0, duration: 1, history: [], env: [:])
        out["missing_config"] = NSNull()
    } catch {
        out["missing_config"] = Kit2b.errorObject(error)
    }

    try Kit1.writeJSON(out, files[1])
}
