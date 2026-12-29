// swiftref kit-library — RecordingLibraryScanner and RecordingFileOps on
// folder trees built from a description. See README.

import Foundation
import NtakkerCore
import UntypeStudioKit

let kitLibrarySubcommand = Subcommand(
    name: "kit-library",
    summary: "RecordingLibraryScanner / RecordingFileOps on folder trees described in a JSON file",
    usage: "--root <empty folder> <cases.json> <out.json>",
    run: runKitLibrary
)

/// Builds one case's tree under `dir`. Entries, in order:
///   {"path": "a/b.m4a", "kind": "file", "size": 12, "created": <s since 1970>, "modified": <s since 1970>}
///   {"path": "a", "kind": "dir", "created": …}
///   {"path": "Videos", "kind": "link", "target": "elsewhere"}        target relative to the case folder, made absolute
///   {"path": "v", "kind": "link", "target": "../x", "relative": true}  target written as given
/// Dates are set after everything is written, creation dates last.
func kit1BuildTree(_ entries: [Any], in dir: URL) throws {
    let fm = FileManager.default
    try fm.createDirectory(at: dir, withIntermediateDirectories: true)
    var dated: [(URL, [String: Any])] = []
    for item in entries {
        let e = try Kit1.object(item, "tree entry")
        let path = try Kit1.string(e["path"], "tree.path")
        let url = dir.appendingPathComponent(path)
        try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        switch try Kit1.string(e["kind"], "tree.kind") {
        case "file":
            let size = (e["size"] as? NSNumber)?.intValue ?? 0
            try Data(repeating: 0x61, count: size).write(to: url)
        case "dir":
            try fm.createDirectory(at: url, withIntermediateDirectories: true)
        case "link":
            let target = try Kit1.string(e["target"], "tree.target")
            if e["relative"] as? Bool == true {
                try fm.createSymbolicLink(atPath: url.path, withDestinationPath: target)
            } else {
                try fm.createSymbolicLink(atPath: url.path, withDestinationPath: dir.appendingPathComponent(target).path)
            }
        default:
            throw UsageError("tree.kind: file, dir or link")
        }
        dated.append((url, e))
    }
    for (url, e) in dated {
        if let m = e["modified"] as? NSNumber {
            try fm.setAttributes([.modificationDate: Date(timeIntervalSince1970: m.doubleValue)], ofItemAtPath: url.path)
        }
    }
    for (url, e) in dated {
        if let c = e["created"] as? NSNumber {
            try fm.setAttributes([.creationDate: Date(timeIntervalSince1970: c.doubleValue)], ofItemAtPath: url.path)
        }
    }
}

private struct LibraryCase {
    let dir: URL
    let scanRoot: URL
    let libraryRoot: URL

    func relative(_ path: String) -> String {
        let base = dir.path
        if path == base { return "" }
        if path.hasPrefix(base + "/") { return String(path.dropFirst(base.count + 1)) }
        return "ABS:" + path
    }

    func text(_ s: String) -> String { s.replacingOccurrences(of: dir.path, with: "{root}") }

    func dump(_ r: Recording) -> [String: Any] {
        var trackItems: [String: Any] = [:]
        for role in AudioTrackRole.allCases {
            trackItems[role.rawValue] = RecordingFileOps.trackItems(role, of: r).map { relative($0.path) }
        }
        let target: String
        switch RecordingFileOps.renameTarget(r, libraryRoot: libraryRoot) {
        case .folder(let url): target = "folder:" + relative(url.path)
        case .files: target = "files"
        }
        return [
            "id": relative(r.id),
            "folder": relative(r.folder.path),
            "stem": r.stem,
            "display_name": r.displayName,
            "part_number": r.partNumber.map { $0 as Any } ?? NSNull(),
            "tracks": r.tracks.map { ["path": relative($0.url.path), "role": $0.role.rawValue] },
            "transcripts": r.transcripts.map { ["path": relative($0.url.path), "label": $0.label, "display_name": $0.displayName] },
            "attachments": r.attachments.map { relative($0.path) },
            "created_at": Kit1.bits(r.createdAt),
            "byte_size": r.byteSize,
            "shares_folder": r.sharesFolder,
            "kind": r.kind.rawValue,
            "metadata_url": relative(r.metadataURL.path),
            "minutes_url": relative(r.minutesURL.path),
            "studio_qa_url": relative(r.studioQAURL.path),
            "transcript_url_empty": relative(r.transcriptURL(label: "").path),
            "transcript_url_label": relative(r.transcriptURL(label: "parakeet-1").path),
            "minutes_scope_urls": MinutesScope.allCases.map { relative($0.url(for: r).path) },
            "files": RecordingFileOps.files(of: r).map { relative($0.path) },
            "trash_items": RecordingFileOps.trashItems(r, libraryRoot: libraryRoot).map { relative($0.path) },
            "track_items": trackItems,
            "rename_target": target,
            "current_name": RecordingFileOps.currentName(r, libraryRoot: libraryRoot),
            "is_inside": RecordingFileOps.isInside(r.folder, libraryRoot),
        ]
    }

    func scan() -> [String: Any] {
        let recs = RecordingLibraryScanner.scan(root: scanRoot)
        return [
            "order": recs.map { relative($0.id) },
            "recordings": recs.sorted { $0.id < $1.id }.map(dump),
        ]
    }

    func listing() throws -> [String] {
        try FileManager.default.subpathsOfDirectory(atPath: dir.path).sorted()
    }
}

private func runKitLibrary(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["root"])
    let root = try Kit1.emptyDirectory(try args.required("root"))
    let files = try args.positionals(2, "cases.json out.json")
    var out: [[String: Any]] = []
    for item in Kit1.array(try Kit1.readJSON(files[0])) {
        let c = try Kit1.object(item, "case")
        let name = try Kit1.string(c["name"], "case.name")
        let dir = root.appendingPathComponent(name)
        try kit1BuildTree(Kit1.array(c["tree"]), in: dir)
        func sub(_ key: String) -> URL {
            guard let rel = c[key] as? String, !rel.isEmpty else { return dir }
            return dir.appendingPathComponent(rel)
        }
        let lc = LibraryCase(dir: dir, scanRoot: sub("scan_root"), libraryRoot: sub("library_root"))
        var result: [String: Any] = ["name": name, "tree": Kit1.array(c["tree"])]
        // A link with an absolute target is as many bytes as its target's path:
        // the sizes below hold for a case folder with a path of this length.
        result["dir_length"] = dir.path.utf8.count
        result["scan_root"] = c["scan_root"] as? String ?? ""
        result["library_root"] = c["library_root"] as? String ?? ""
        result["ordered"] = c["ordered"] as? Bool ?? false
        result["scan"] = lc.scan()
        result["folders"] = Kit1.strings(c["folders"]).map { rel -> [String: Any] in
            let folder = rel.isEmpty ? dir : dir.appendingPathComponent(rel)
            return [
                "folder": rel,
                "recordings": RecordingLibraryScanner.recordings(inFolder: folder).sorted { $0.id < $1.id }.map(lc.dump),
            ]
        }
        result["inside"] = Kit1.array(c["inside"]).compactMap { item -> [String: Any]? in
            guard let p = item as? [String], p.count == 2 else { return nil }
            return [
                "path": p[0], "root": p[1],
                "out": RecordingFileOps.isInside(dir.appendingPathComponent(p[0]), dir.appendingPathComponent(p[1])),
            ]
        }
        var ops: [[String: Any]] = []
        for opItem in Kit1.array(c["ops"]) {
            let op = try Kit1.object(opItem, "op")
            var r: [String: Any] = ["op": op]
            // "later": well after the files were written; "now": the time of the call.
            let now = (op["now"] as? String) == "now" ? Date() : Date().addingTimeInterval(3_600)
            func recording() throws -> Recording {
                let id = try Kit1.string(op["id"], "op.id")
                guard let rec = RecordingLibraryScanner.scan(root: lc.scanRoot).first(where: { lc.relative($0.id) == id }) else {
                    throw UsageError("no recording \(id) in case \(name)")
                }
                return rec
            }
            let opName = try Kit1.string(op["op"], "op.op")
            if opName != "scan", (try? recording()) == nil {
                // The recording is not there (an earlier step went another way): say so and go on.
                r["missing"] = true
                r["listing"] = try lc.listing()
                r["scan"] = lc.scan()
                ops.append(r)
                continue
            }
            switch opName {
            case "rename":
                let rec = try recording()
                do {
                    let (folder, stem) = try RecordingFileOps.rename(
                        rec, to: try Kit1.string(op["to"], "op.to"), libraryRoot: lc.libraryRoot, now: now)
                    r["folder"] = lc.relative(folder.path)
                    r["stem"] = stem
                } catch {
                    r["error"] = lc.text(Kit1.describe(error))
                }
            case "ensure":
                let rec = try recording()
                do {
                    try RecordingFileOps.ensureNotRecording(rec, now: now)
                    r["ok"] = true
                } catch {
                    r["error"] = lc.text(Kit1.describe(error))
                }
            case "trash-refused":
                // The refusals of moveToTrash / removeTrack that move nothing.
                let rec = try recording()
                do {
                    if let role = (op["role"] as? String).flatMap(AudioTrackRole.init(rawValue:)) {
                        _ = try RecordingFileOps.removeTrack(role, from: rec, libraryRoot: lc.libraryRoot, now: now)
                    } else {
                        _ = try RecordingFileOps.moveToTrash(rec, libraryRoot: lc.libraryRoot, now: now)
                    }
                    throw UsageError("trash-refused: the call moved something (case \(name))")
                } catch let error as UsageError {
                    throw error
                } catch {
                    r["error"] = lc.text(Kit1.describe(error))
                }
            case "scan":
                break
            default:
                throw UsageError("op: rename, ensure, trash-refused or scan")
            }
            r["listing"] = try lc.listing()
            r["scan"] = lc.scan()
            ops.append(r)
        }
        result["ops"] = ops
        out.append(result)
    }
    try Kit1.writeJSON(out, files[1])
}
