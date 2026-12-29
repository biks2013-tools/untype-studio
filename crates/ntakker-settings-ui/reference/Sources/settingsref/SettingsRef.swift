// settingsref — shows the ORIGINAL SwiftUI Settings panes of untype studio
// on a settings folder that is NOT the user's.
//
//   CFFIXED_USER_HOME=<temp folder> settingsref [--look light|dark] [--pane <id>] [--bare yes]
//
// Every option takes a value: AppKit reads the command line as `-key value`
// pairs, and a word left over is taken for a document to open, which keeps
// SwiftUI from opening the first window.
//
// `SharedSettings.fileURL` is `FileManager.default.homeDirectoryForCurrentUser`
// + `.tool-agents/ntakker/.env`; that home follows `CFFIXED_USER_HOME` (not
// `HOME`). The program refuses to start when the settings file would be the
// account's real one.
//
//   --pane <id>   the pane selected at launch (the ids of
//                 `SharedSettingsView.sharedPanes`, or `general`)
//   --bare yes    the chosen pane alone in a 760 x 560 window, without the
//                 split view (to watch what one pane writes)
//
// Prints `window=<CGWindowID>` once the window is on screen, for
// `screencapture -l`.
import AppKit
import NtakkerCore
import NtakkerSettingsUI
import SwiftUI

let selectionKey = "settingsref.selectedPane"

func argument(_ name: String) -> String? {
    let arguments = CommandLine.arguments
    guard let i = arguments.firstIndex(of: name), i + 1 < arguments.count else { return nil }
    return arguments[i + 1]
}

func refuseTheRealSettingsFile() {
    guard let entry = getpwuid(getuid()), let dir = entry.pointee.pw_dir else {
        FileHandle.standardError.write(Data("settingsref: cannot read the account's home\n".utf8))
        exit(2)
    }
    let realHome = URL(fileURLWithPath: String(cString: dir)).resolvingSymlinksInPath().path
    let file = SharedSettings.fileURL.resolvingSymlinksInPath().path
    if file.hasPrefix(realHome + "/.tool-agents") || NSHomeDirectory() == String(cString: dir) {
        FileHandle.standardError.write(Data("settingsref: refusing to run on the real settings file (\(file)); set CFFIXED_USER_HOME to a temporary folder\n".utf8))
        exit(2)
    }
}

/// Stands in for the studio's own General pane (`StudioGeneralSettingsPane`
/// lives in the app target), so the sidebar has its "This app" section.
struct GeneralStandIn: View {
    var body: some View {
        Form { Section("Appearance") { Text("The studio's General pane.") } }.formStyle(.grouped)
    }
}

struct Host: View {
    var body: some View {
        Group {
            if argument("--bare") == "yes" {
                let id = argument("--pane") ?? "recording"
                (SharedSettingsView.sharedPanes.first { $0.id == id }?.content() ?? AnyView(Text("no pane \(id)")))
                    .frame(width: 760, height: 560, alignment: .topLeading)
            } else {
                SharedSettingsView(
                    leading: [SettingsPane(id: "general", title: "General", systemImage: "gearshape") { GeneralStandIn() }],
                    selectionKey: selectionKey
                )
            }
        }
        .background(WindowReporter())
    }
}

/// Prints the window number once the view is in a window.
struct WindowReporter: NSViewRepresentable {
    final class Probe: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
                NSApplication.shared.activate(ignoringOtherApps: true)
                window.makeKeyAndOrderFront(nil)
                print("window=\(window.windowNumber) frame=\(Int(window.frame.width))x\(Int(window.frame.height)) content=\(Int(window.contentLayoutRect.width))x\(Int(window.contentLayoutRect.height)) resizable=\(window.styleMask.contains(.resizable)) miniaturizable=\(window.styleMask.contains(.miniaturizable)) zoom=\(window.standardWindowButton(.zoomButton)?.isEnabled ?? false) min=\(Int(window.contentMinSize.width))x\(Int(window.contentMinSize.height)) max=\(Int(min(window.contentMaxSize.width, 99999)))x\(Int(min(window.contentMaxSize.height, 99999))) title=\(window.title)")
                fflush(stdout)
            }
        }
    }
    func makeNSView(context: Context) -> Probe { Probe() }
    func updateNSView(_ nsView: Probe, context: Context) {}
}

struct Launcher: View {
    @Environment(\.openSettings) private var openSettings
    var body: some View {
        Text("settingsref").frame(width: 200, height: 60)
            .onAppear {
                openSettings()
                NSApplication.shared.activate(ignoringOtherApps: true)
            }
    }
}

@main
struct SettingsRefApp: App {
    init() {
        refuseTheRealSettingsFile()
        if argument("--look") == "dark" { NSApplication.shared.appearance = NSAppearance(named: .darkAqua) }
        if argument("--look") == "light" { NSApplication.shared.appearance = NSAppearance(named: .aqua) }
        if let pane = argument("--pane") { UserDefaults.standard.set(pane, forKey: selectionKey) }
        NSApplication.shared.setActivationPolicy(.regular)
    }
    var body: some Scene {
        Window("settingsref", id: "launcher") { Launcher() }
        // As in UntypeStudioApp.swift:63.
        Settings { Host() }
    }
}
