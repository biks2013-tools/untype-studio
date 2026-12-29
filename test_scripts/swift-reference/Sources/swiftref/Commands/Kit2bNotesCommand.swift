// swiftref kit2b-notes — `StudioNotes`: the bytes of `<stem>.studio-qa.md`
// and `<stem>.minutes.md` after sequences of `appendExchange`,
// `writeMinutes` and `append`, on new and existing files. See README.

import Foundation
import NtakkerCore
@testable import UntypeStudioKit

let kit2bNotesSubcommand = Subcommand(
    name: "kit2b-notes",
    summary: "StudioNotes: the files appendExchange / writeMinutes / append leave, step by step",
    usage: "--dir <empty folder> <cases.json> <out.json>",
    run: runKit2bNotes
)

private func runKit2bNotes(_ raw: [String]) throws {
    let args = try Arguments(raw)
    try args.allow(["dir"])
    let dir = try Kit1.emptyDirectory(try args.required("dir"))
    let files = try args.positionals(2, "cases.json out.json")
    let fm = FileManager.default
    var results: [[String: Any]] = []

    for item in Kit1.array(try Kit1.readJSON(files[0])) {
        let c = try Kit1.object(item, "case")
        let name = try Kit1.string(c["name"], "case.name")
        let folder = dir.appendingPathComponent(name)
        try fm.createDirectory(at: folder, withIntermediateDirectories: true)
        // `file` is relative to the case's folder; `setup` prepares it:
        //   {"text": …, "mode": "600"}  an existing file
        //   {"directory": true}         a folder where the file should be
        //   {"link_to": "other.md", "text": …}  a link to a file with that text
        let relative = try Kit1.string(c["file"], "\(name).file")
        let url = folder.appendingPathComponent(relative)
        if let setup = c["setup"] as? [String: Any] {
            if setup["directory"] as? Bool == true {
                try fm.createDirectory(at: url, withIntermediateDirectories: true)
            } else if let target = setup["link_to"] as? String {
                let targetURL = folder.appendingPathComponent(target)
                // Without "text" the link's target does not exist.
                if let text = setup["text"] as? String { try Data(text.utf8).write(to: targetURL) }
                try fm.createSymbolicLink(atPath: url.path, withDestinationPath: target)
            } else {
                try Data(try Kit1.string(setup["text"], "\(name).setup.text").utf8).write(to: url)
                if let mode = setup["mode"] as? String, let bits = Int(mode, radix: 8) {
                    try fm.setAttributes([.posixPermissions: bits], ofItemAtPath: url.path)
                }
            }
        }

        var steps: [[String: Any]] = []
        for (n, stepAny) in Kit1.array(c["steps"]).enumerated() {
            let s = try Kit1.object(stepAny, "\(name).steps[\(n)]")
            let op = try Kit1.string(s["op"], "\(name).steps[\(n)].op")
            var step: [String: Any] = s
            do {
                switch op {
                case "exchange":
                    let at = try Kit1.date(s["at"], "\(name).at")
                    step["at"] = Kit1.bits(at)
                    try StudioNotes.appendExchange(
                        AskExchange(
                            question: try Kit1.string(s["question"], "\(name).question"),
                            answer: try Kit1.string(s["answer"], "\(name).answer"), askedAt: at),
                        provider: try Kit1.string(s["provider"], "\(name).provider"),
                        model: try Kit1.string(s["model"], "\(name).model"), to: url)
                case "minutes":
                    let at = try Kit1.date(s["at"], "\(name).at")
                    step["at"] = Kit1.bits(at)
                    try StudioNotes.writeMinutes(
                        try Kit1.string(s["markdown"], "\(name).markdown"),
                        provider: try Kit1.string(s["provider"], "\(name).provider"),
                        model: try Kit1.string(s["model"], "\(name).model"), generatedAt: at, to: url)
                case "append":
                    try StudioNotes.append(try Kit1.string(s["text"], "\(name).text"), to: url)
                default:
                    throw UsageError("\(name).steps[\(n)].op: '\(op)'")
                }
                step["error"] = NSNull()
            } catch let error as UsageError {
                throw error
            } catch {
                var e = Kit2b.errorObject(error)
                // The texts name the case's folder; the Rust test works in another one.
                for key in ["localizedDescription", "shown"] {
                    if let text = e[key] as? String { e[key] = text.replacingOccurrences(of: folder.path, with: "<folder>") }
                }
                step["error"] = e
            }
            // What is there now: the file's bytes (as text), its mode, whether
            // it is still a link, and the folder's names.
            var isDirectory: ObjCBool = false
            let exists = fm.fileExists(atPath: url.path, isDirectory: &isDirectory)
            if exists, !isDirectory.boolValue, let data = fm.contents(atPath: url.path) {
                step["content"] = String(decoding: data, as: UTF8.self)
            } else {
                step["content"] = NSNull()
            }
            step["mode"] = Kit2b.mode(url)
            step["is_link"] = (try? fm.destinationOfSymbolicLink(atPath: url.path)) != nil
            step["names"] = (try? fm.contentsOfDirectory(atPath: folder.path).sorted()) ?? []
            steps.append(step)
        }
        var result: [String: Any] = ["name": name, "file": relative, "steps": steps]
        if let setup = c["setup"] { result["setup"] = setup }
        results.append(result)
    }
    try Kit1.writeJSON(results, files[1])
}
