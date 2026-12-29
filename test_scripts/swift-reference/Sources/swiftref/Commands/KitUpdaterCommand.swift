// swiftref kit-updater — StudioRelease, StudioUpdatePolicy and
// StudioUpdateInstaller (the parts that need no network). See README.

import Foundation
import NtakkerCore
import Security
import UntypeStudioKit

let kitUpdaterSubcommand = Subcommand(
    name: "kit-updater",
    summary: "release parsing, update policy, swap script, SHA-256 and signature checks on a JSON file of cases",
    usage: "--dir <empty folder> <cases.json> <out.json>",
    run: runKitUpdater
)

private func dump(_ r: StudioRelease?) -> Any {
    guard let r else { return NSNull() }
    return [
        "tag": r.tag, "version": r.version.description, "notes": r.notes, "page": r.page.absoluteString,
        "archive": r.archive.absoluteString, "archive_name": r.archiveName, "checksums": r.checksums.absoluteString,
        "changes": r.changes, "archive_last_path_component": r.archive.lastPathComponent,
    ] as [String: Any]
}

private func runKitUpdater(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["dir"])
    let dir = try Kit1.emptyDirectory(try args.required("dir"))
    let files = try args.positionals(2, "cases.json out.json")
    let cases = try Kit1.object(try Kit1.readJSON(files[0]), "cases")
    var out: [String: Any] = [:]

    let documents = Kit1.strings(cases["releases"])
    let releases = documents.map { StudioRelease.parse(latestRelease: Data($0.utf8)) }
    out["releases"] = zip(documents, releases).map { ["in": $0, "out": dump($1)] }

    // What changed, for notes of every shape (a release built from each).
    out["changes"] = Kit1.strings(cases["notes"]).map { notes -> [String: Any] in
        let object: [String: Any] = [
            "tag_name": "v1.0", "html_url": "https://example.com/r", "body": notes,
            "assets": [
                ["name": "untype-studio-1.0.zip", "browser_download_url": "https://example.com/a.zip"],
                ["name": "SHA256SUMS", "browser_download_url": "https://example.com/SHA256SUMS"],
            ],
        ]
        let data = (try? JSONSerialization.data(withJSONObject: object)) ?? Data()
        return ["notes": notes, "out": Kit1.orNull(StudioRelease.parse(latestRelease: data)?.changes)]
    }

    out["policy"] = try Kit1.array(cases["policy"]).map { item -> [String: Any] in
        let o = try Kit1.object(item, "policy")
        let lastCheck = (o["last_check"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue) }
        let now = try Kit1.date(o["now"], "policy.now")
        let policy = StudioUpdatePolicy(lastCheck: lastCheck, skipped: o["skipped"] as? String, offered: o["offered"] as? String)
        let current = (o["current"] as? String).flatMap(StudioVersion.init)
        let busy = o["busy"] as? Bool ?? false
        let index = (o["release"] as? NSNumber)?.intValue ?? 0
        guard index < releases.count, let release = releases[index] else { throw UsageError("policy.release: not a release") }
        return [
            "last_check": lastCheck.map { Kit1.bits($0) as Any } ?? NSNull(), "now": Kit1.bits(now),
            "skipped": Kit1.orNull(o["skipped"] as? String), "offered": Kit1.orNull(o["offered"] as? String),
            "current": Kit1.orNull(o["current"] as? String), "busy": busy, "release": index,
            "is_check_due": policy.isCheckDue(now: now),
            "is_newer": StudioUpdatePolicy.isNewer(release, than: current),
            "should_offer": policy.shouldOffer(release, current: current, busy: busy),
        ]
    }

    out["swap_scripts"] = try Kit1.array(cases["swap_scripts"]).map { item -> [String: Any] in
        let o = try Kit1.object(item, "swap")
        let pid = Int32((o["pid"] as? NSNumber)?.intValue ?? 0)
        func path(_ k: String) throws -> String { try Kit1.string(o[k], "swap.\(k)") }
        let script = StudioUpdateInstaller.swapScript(
            pid: pid, new: URL(fileURLWithPath: try path("new")), installed: URL(fileURLWithPath: try path("installed")),
            backup: URL(fileURLWithPath: try path("backup")), log: URL(fileURLWithPath: try path("log")))
        return [
            "pid": Int(pid), "new": try path("new"), "installed": try path("installed"), "backup": try path("backup"),
            "log": try path("log"), "out": script,
        ]
    }

    out["sha256"] = try Kit1.array(cases["sha256"]).enumerated().map { i, item -> [String: Any] in
        // {"text": "...", "repeat": n}: the text n times.
        let o = try Kit1.object(item, "sha256")
        let text = try Kit1.string(o["text"], "sha256.text")
        let count = (o["repeat"] as? NSNumber)?.intValue ?? 1
        let url = dir.appendingPathComponent("sha-\(i).bin")
        var data = Data()
        for _ in 0..<count { data.append(Data(text.utf8)) }
        try data.write(to: url)
        return ["text": text, "repeat": count, "out": try StudioUpdateInstaller.sha256(of: url)]
    }
    do {
        _ = try StudioUpdateInstaller.sha256(of: dir.appendingPathComponent("no-such-file"))
        out["sha256_missing"] = "no error"
    } catch {
        out["sha256_missing"] = Kit1.describe(error).replacingOccurrences(of: dir.path, with: "{dir}")
    }

    out["verify"] = try Kit1.array(cases["verify"]).map { item -> [String: Any] in
        let o = try Kit1.object(item, "verify")
        let app = try Kit1.string(o["app"], "verify.app")
        let text = try Kit1.string(o["requirement"], "verify.requirement")
        var requirement: SecRequirement?
        guard SecRequirementCreateWithString(text as CFString, [], &requirement) == errSecSuccess, let requirement else {
            throw UsageError("verify.requirement: \(text) is not a requirement")
        }
        do {
            try StudioUpdateInstaller.verify(URL(fileURLWithPath: app), satisfies: requirement)
            return ["app": app, "requirement": text, "out": "ok"]
        } catch {
            return ["app": app, "requirement": text, "error": Kit1.describe(error)]
        }
    }
    try Kit1.writeJSON(out, files[1])
}
