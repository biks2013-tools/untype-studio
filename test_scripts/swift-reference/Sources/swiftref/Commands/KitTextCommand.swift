// swiftref kit-text — the string rules of UntypeStudioKit (part 1):
// search folding, recording names, timecode links, versions, checksums,
// error texts, minutes scopes, echo-filter settings. See README.

import Foundation
import NtakkerCore
import UntypeStudioKit

let kitTextSubcommand = Subcommand(
    name: "kit-text",
    summary: "UntypeStudioKit string rules (folding, names, links, versions, error texts) on a JSON file of cases",
    usage: "<cases.json> <out.json>",
    run: runKitText
)

private func runKitText(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow([])
    let files = try args.positionals(2, "cases.json out.json")
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")
    var out: [String: Any] = [:]

    out["fold"] = Kit1.strings(cases["fold"]).map { ["in": $0, "out": TranscriptSearchIndex.fold($0)] }

    // The words of a search query (TranscriptSearchIndex.search, line 82).
    out["query_words"] = Kit1.strings(cases["query_words"]).map { q -> [String: Any] in
        ["in": q, "out": TranscriptSearchIndex.fold(q).split(whereSeparator: \.isWhitespace).map(String.init)]
    }

    // `line.folded.contains(word)` (TranscriptSearchIndex.search, line 91).
    out["contains"] = Kit1.array(cases["contains"]).compactMap { item -> [String: Any]? in
        guard let p = item as? [String], p.count == 2 else { return nil }
        return ["hay": p[0], "needle": p[1], "out": p[0].contains(p[1])]
    }

    out["compare"] = Kit1.array(cases["compare"]).compactMap { item -> [String: Any]? in
        guard let p = item as? [String], p.count == 2 else { return nil }
        return [
            "a": p[0], "b": p[1], "has_prefix": p[0].hasPrefix(p[1]), "has_suffix": p[0].hasSuffix(p[1]),
            "equal": p[0] == p[1], "less": p[0] < p[1],
        ]
    }

    out["sort"] = Kit1.array(cases["sort"]).map { item -> [String: Any] in
        let list = Kit1.strings(item)
        return ["in": list, "out": list.sorted()]
    }

    out["paths"] = Kit1.strings(cases["paths"]).map { name -> [String: Any] in
        let url = URL(fileURLWithPath: "/d").appendingPathComponent(name)
        return [
            "in": name, "ext": url.pathExtension, "base": url.deletingPathExtension().lastPathComponent,
            "last": url.lastPathComponent,
        ]
    }

    out["lower"] = Kit1.strings(cases["lower"]).map { ["in": $0, "out": $0.lowercased(), "count": $0.count] }
    out["sanitized"] = Kit1.strings(cases["sanitized"]).map { ["in": $0, "out": RecordingNaming.sanitized($0)] }
    out["minutes_title"] = Kit1.strings(cases["minutes_title"]).map {
        ["in": $0, "out": Kit1.orNull(RecordingNaming.minutesTitle($0))]
    }
    out["tail_of"] = Kit1.strings(cases["tail_of"]).map {
        ["in": $0, "out": Kit1.orNull(RecordingNaming.timestampTail(of: $0))]
    }
    out["ignored_words"] = Kit1.strings(cases["ignored_words"]).map {
        ["in": $0, "out": MeetingMatcher.ignoredWords(setting: $0).sorted()]
    }

    out["linkify"] = Kit1.strings(cases["linkify"]).map { ["in": $0, "out": TimecodeLinks.linkify($0)] }
    out["timecode_seconds"] = Kit1.strings(cases["timecode_seconds"]).map { code -> [String: Any] in
        ["in": code, "out": TimecodeLinks.seconds(from: code).map { Kit1.bits($0) as Any } ?? NSNull()]
    }
    out["seek_urls"] = Kit1.strings(cases["seek_urls"]).map { text -> [String: Any] in
        guard let url = URL(string: text) else { return ["in": text, "url": NSNull(), "out": NSNull()] }
        return [
            "in": text, "url": url.absoluteString,
            "out": TimecodeLinks.seconds(from: url).map { Kit1.bits($0) as Any } ?? NSNull(),
        ]
    }
    out["url_for_seconds"] = try Kit1.array(cases["url_for_seconds"]).map { item -> [String: Any] in
        let s = try Kit1.double(item, "url_for_seconds")
        return ["in": Kit1.bits(s), "out": TimecodeLinks.url(seconds: s).absoluteString]
    }

    let versionTexts = Kit1.strings(cases["versions"])
    let versions = versionTexts.map { StudioVersion($0) }
    out["versions"] = zip(versionTexts, versions).map { text, v -> [String: Any] in
        ["in": text, "parts": v.map { $0.parts as Any } ?? NSNull(), "description": Kit1.orNull(v?.description)]
    }
    // The same texts as `NSString`s bridged to `String` (how the bundle's and
    // a property list's version reach `StudioVersion`).
    out["versions_bridged"] = versionTexts.map { text -> [String: Any] in
        let v = StudioVersion(Kit1.bridged(text))
        return ["in": text, "parts": v.map { $0.parts as Any } ?? NSNull(), "description": Kit1.orNull(v?.description)]
    }
    // One row per version that parsed: its relation to every other one
    // that parsed, as a string of `<`, `=`, `>`.
    let parsed = versions.compactMap { $0 }
    out["version_order"] = parsed.map { a in
        parsed.map { b in a < b ? "<" : (a == b ? "=" : ">") }.joined()
    }

    out["checksums"] = Kit1.array(cases["checksums"]).compactMap { item -> [String: Any]? in
        guard let p = item as? [String], p.count == 2 else { return nil }
        return ["name": p[0], "sums": p[1], "out": Kit1.orNull(StudioRelease.checksum(of: p[0], in: p[1]))]
    }

    out["echo_from"] = Kit1.array(cases["echo_from"]).compactMap { item -> [String: Any]? in
        guard let values = item as? [String: String] else { return nil }
        let s = EchoFilterSettings.from(values)
        return [
            "in": values, "strength": Kit1.bits(s.strength), "suppression": s.suppression.rawValue,
            "adaptation": s.adaptation.rawValue, "file_values": s.fileValues,
        ]
    }
    out["echo_init"] = try Kit1.array(cases["echo_init"]).map { item -> [String: Any] in
        let strength = try Kit1.double(item, "echo_init")
        let s = EchoFilterSettings(strength: strength, suppression: .low, adaptation: .stable)
        return ["in": Kit1.bits(strength), "strength": Kit1.bits(s.strength), "file_values": s.fileValues]
    }
    let std = EchoFilterSettings.standard
    out["echo_standard"] = [
        "strength": Kit1.bits(std.strength), "suppression": std.suppression.rawValue, "adaptation": std.adaptation.rawValue,
    ]

    out["speaker_names"] = Kit1.array(cases["speaker_names"]).compactMap { item -> [String: Any]? in
        guard let o = item as? [String: Any], let names = o["names"] as? [String: String] else { return nil }
        let meta = StudioMetadata(speakerNames: names)
        let raws = Kit1.array(o["raw"])
        return [
            "names": names,
            "raw": raws,
            "out": raws.map { Kit1.orNull(meta.speakerName(for: $0 as? String)) },
        ]
    }

    // Texts the user sees.
    let n = "NAME"
    let fileOps: [(String, RecordingFileOpsError)] = [
        ("emptyName", .emptyName), ("invalidName", .invalidName(n)), ("alreadyExists", .alreadyExists(n)),
        ("stillRecording", .stillRecording(n)), ("outsideLibrary", .outsideLibrary(n)), ("noTrack", .noTrack(n)),
        ("onlyTrack", .onlyTrack(n)), ("nothingSilenced", .nothingSilenced),
    ]
    let calendarCommand: [(String, CalendarCommandError)] = [
        ("notConfigured", .notConfigured), ("missingPlaceholders", .missingPlaceholders),
        ("failed-empty", .failed(status: 3, stderr: " \n")), ("failed", .failed(status: 3, stderr: "Not signed in\n")),
        ("failed-long", .failed(status: -1, stderr: String(repeating: "αβγδε ", count: 100))),
        ("timedOut", .timedOut(seconds: 120)), ("launch", .launch(n)),
    ]
    let calendarDocument: [(String, CalendarDocumentError)] = [
        ("notJSON", .notJSON(n)), ("noEventList", .noEventList), ("badEvent", .badEvent(index: 4, reason: n)),
    ]
    let update: [(String, StudioUpdateError)] = [
        ("notAnApp", .notAnApp), ("notWritable", .notWritable(n)), ("network", .network(n)), ("checksum", .checksum),
        ("unpack", .unpack(n)), ("signature", .signature(n)), ("notNewer", .notNewer), ("busy", .busy(n)),
    ]
    var errors: [String: Any] = [:]
    for (k, e) in fileOps { errors["RecordingFileOpsError.\(k)"] = ["description": Kit1.orNull(e.errorDescription), "localized": e.localizedDescription] }
    for (k, e) in calendarCommand { errors["CalendarCommandError.\(k)"] = ["description": Kit1.orNull(e.errorDescription), "localized": e.localizedDescription] }
    for (k, e) in calendarDocument { errors["CalendarDocumentError.\(k)"] = ["description": Kit1.orNull(e.errorDescription), "localized": e.localizedDescription] }
    for (k, e) in update { errors["StudioUpdateError.\(k)"] = ["description": Kit1.orNull(e.errorDescription), "localized": e.localizedDescription] }
    out["errors"] = errors

    out["minutes_scope"] = MinutesScope.allCases.map { scope -> [String: Any] in
        [
            "raw": scope.rawValue, "id": scope.id, "label": scope.label, "source": Kit1.orNull(scope.source?.rawValue),
            "file_suffix": scope.fileSuffix, "job_id": scope.jobID(recordingID: "/lib/rec"),
            "prompt_note": Kit1.orNull(scope.promptNote),
        ]
    }
    out["roles"] = AudioTrackRole.allCases.map { role -> [String: Any] in
        ["raw": role.rawValue, "file_token": role.fileToken, "source_tag": role.sourceTag.rawValue]
    }
    out["transcript_display_names"] = ["", "microphone", "system", "parakeet-1"].map { label -> [String: Any] in
        ["label": label, "out": TranscriptFile(url: URL(fileURLWithPath: "/x"), label: label).displayName]
    }
    out["constants"] = [
        "audio_extensions": RecordingLibraryScanner.audioExtensions.sorted(),
        "max_depth": RecordingLibraryScanner.maxDepth,
        "max_title_length": RecordingNaming.maxTitleLength,
        "active_write_window": Kit1.bits(RecordingFileOps.activeWriteWindow),
        "streaming_provider_ids": SegmentTiming.streamingProviderIds.sorted(),
        "minimum_kept_fraction": Kit1.bits(TranscriptRetimer.minimumKeptFraction),
        "fade_seconds": Kit1.bits(SilenceGain.fadeSeconds),
        "calendar_timeout": CalendarCommand.timeoutSeconds,
        "max_range_days": MeetingLookup.maxRangeDays,
        "built_in_ignored_words": MeetingMatcher.builtInIgnoredWords.sorted(),
        "timecode_scheme": TimecodeLinks.scheme,
        "latest_release_url": StudioUpdateInstaller.latestReleaseURL.absoluteString,
        "check_interval": Kit1.bits(StudioUpdatePolicy.checkInterval),
        "metadata_version": StudioMetadata.currentVersion,
    ] as [String: Any]

    try Kit1.writeJSON(out, files[1])
}
