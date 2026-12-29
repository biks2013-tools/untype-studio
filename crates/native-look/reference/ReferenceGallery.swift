// The native reference for crates/native-look: the same controls the Rust
// gallery (`cargo run -p native-look --example gallery`) shows, drawn by
// SwiftUI. Build and run:
//
//   swiftc -parse-as-library -O ReferenceGallery.swift -o /tmp/reference-gallery
//   /tmp/reference-gallery [--light|--dark]
//
// Screenshots of both windows are under reference/shots/.
import SwiftUI
import AppKit

@main
struct ReferenceGalleryApp: App {
    init() {
        let arguments = CommandLine.arguments
        if arguments.contains("--dark") { NSApplication.shared.appearance = NSAppearance(named: .darkAqua) }
        if arguments.contains("--light") { NSApplication.shared.appearance = NSAppearance(named: .aqua) }
        NSApplication.shared.setActivationPolicy(.regular)
    }
    var body: some Scene {
        WindowGroup("native-look reference", id: "main") {
            RootView().frame(minWidth: 1584, minHeight: 900)
                .onAppear { NSApplication.shared.activate(ignoringOtherApps: true) }
        }
        Settings { Text("Settings").frame(width: 400, height: 200) }
    }
}

struct RootView: View {
    @State private var selection: Set<String> = ["b"]
    @State private var search = ""
    @State private var tab = 0
    var body: some View {
        NavigationSplitView {
            VStack(spacing: 0) {
                Picker("", selection: $tab) {
                    Text("Meetings (3)").tag(0)
                    Text("Videos (0)").tag(1)
                }
                .pickerStyle(.segmented).labelsHidden()
                .padding(.horizontal, 12).padding(.vertical, 6)
                List(selection: $selection) {
                    Section("December 2026") {
                        row("a", "Weekly sync", "Dec 21 · 42:10")
                        row("b", "Design review with a long name that truncates", "Dec 19 · 1:02:33")
                        row("c", "Standup", "Dec 18 · 12:01")
                    }
                    Section("November 2026") {
                        row("d", "Planning", "Nov 30 · 55:40")
                        row("e", "Retro", "Nov 12 · 31:09")
                    }
                }
                .listStyle(.sidebar)
                Divider()
                HStack {
                    Text("5 recordings · 1,204 lines indexed").font(.caption).foregroundStyle(.secondary)
                    Spacer()
                    Button { } label: { Image(systemName: "arrow.clockwise") }.buttonStyle(.borderless)
                    Button { } label: { Image(systemName: "folder") }.buttonStyle(.borderless)
                }
                .padding(.horizontal, 12).padding(.vertical, 6)
            }
            .navigationSplitViewColumnWidth(min: 240, ideal: 300, max: 420)
        } detail: {
            ControlsPage()
        }
        .searchable(text: $search, placement: .sidebar, prompt: "Search recordings and transcripts")
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                SettingsLink { Label("Settings", systemImage: "gearshape") }
                    .labelStyle(.titleAndIcon)
                    .help("Open Settings")
            }
        }
    }
    func row(_ id: String, _ name: String, _ detail: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(name).lineLimit(1)
            HStack(spacing: 4) {
                Text(detail)
                Image(systemName: "text.quote")
                Image(systemName: "list.bullet.clipboard")
            }
            .font(.caption).foregroundStyle(.secondary)
        }
        .padding(.vertical, 2)
        .tag(id)
        .contextMenu {
            Button("Rename…") {}
            Button("Show in Finder") {}
            Divider()
            Button("Move to Trash", role: .destructive) {}
        }
    }
}

struct ControlsPage: View {
    @State private var on = true
    @State private var off = false
    @State private var speed = 1.0
    @State private var scope = 0
    @State private var tabIcon = 1
    @State private var slider = 0.35
    @State private var stepper = 0.25
    @State private var name = "Weekly sync"
    @State private var empty = ""
    @State private var secret = "abcdef"
    @State private var multi = "A question that is long enough to wrap onto a second line in this field"
    @State private var theme = 0
    @State private var provider = "OpenAI"
    var body: some View {
        ScrollView {
            HStack(alignment: .top, spacing: 24) {
                column1.frame(width: 250, alignment: .leading)
                column2.frame(width: 280, alignment: .leading)
                column3.frame(width: 300, alignment: .leading)
                column4.frame(width: 300, alignment: .leading)
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    var column1: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Body text 13").font(.body)
            Text("Callout text 12").font(.callout)
            Text("Caption text 10").font(.caption)
            Text("Caption2 text 10").font(.caption2)
            Text("Headline 13").font(.headline)
            Text("Subheadline 11").font(.subheadline)
            Text("Title2 bold").font(.title2).bold()
            Text("Title3 15").font(.title3)
            Text("Body bold").font(.body.bold())
            Text("Caption bold").font(.caption.bold())
            Text("00:12:34").font(.callout.monospacedDigit())
            Text("sk-monospaced 11.5").font(.system(size: 11.5, design: .monospaced))
            Text("API KEY").font(.system(size: 11, weight: .semibold)).tracking(0.66)
            Divider()
            Text("Primary").foregroundStyle(.primary)
            Text("Secondary").foregroundStyle(.secondary)
            Text("Tertiary").foregroundStyle(.tertiary)
            Text("Accent").foregroundStyle(Color.accentColor)
            HStack { Text("Red").foregroundStyle(.red); Text("Orange").foregroundStyle(.orange); Text("Green").foregroundStyle(.green); Text("Yellow").foregroundStyle(.yellow) }
            Divider()
            Text("A long line of body text that wraps over several lines inside a narrow column, to compare line height and wrapping.")
                .fixedSize(horizontal: false, vertical: true)
            Text("A long caption that wraps over several lines inside a narrow column, to compare line height.").font(.caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Text("Truncated at the tail because it is far too long").lineLimit(1)
            Text("Truncated-in-the-middle-because-it-is-long.wav").lineLimit(1).truncationMode(.middle)
            Divider()
            HStack(spacing: 8) {
                Image(systemName: "gobackward.10"); Image(systemName: "play.fill"); Image(systemName: "goforward.10"); Image(systemName: "slider.horizontal.3")
            }.font(.title3)
            HStack(spacing: 8) {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                Image(systemName: "xmark.octagon.fill").foregroundStyle(.red)
                Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
                Image(systemName: "circle").foregroundStyle(.secondary)
                Image(systemName: "person.2.wave.2"); Image(systemName: "waveform"); Image(systemName: "sparkles")
            }
            HStack(spacing: 6) {
                Image(systemName: "text.quote"); Image(systemName: "list.bullet.clipboard"); Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red)
            }.font(.caption).foregroundStyle(.secondary)
            Image(systemName: "folder.badge.questionmark").font(.system(size: 40)).foregroundStyle(.secondary)
        }
    }

    var column2: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack { Button("Stop") {}; Button("Disabled") {}.disabled(true); Button("Delete…", role: .destructive) {} }
            HStack { Button("Small") {}.controlSize(.small); Button("Mini") {}.controlSize(.mini); Button("Large") {}.controlSize(.large) }
            HStack { Button("Join") {}.buttonStyle(.borderedProminent); Button("Off") {}.buttonStyle(.borderedProminent).disabled(true); Button("Small") {}.buttonStyle(.borderedProminent).controlSize(.small) }
            HStack { Button { } label: { Label("Join the 3 Parts…", systemImage: "rectangle.stack.badge.plus") }; Button { } label: { Image(systemName: "folder") } }
            HStack { Button("Rename") {}.keyboardShortcut(.defaultAction); Button("Cancel") {}.keyboardShortcut(.cancelAction) }
            HStack(spacing: 10) {
                Button { } label: { Image(systemName: "arrow.clockwise") }.buttonStyle(.borderless)
                Button { } label: { Image(systemName: "trash") }.buttonStyle(.borderless)
                Button { } label: { Image(systemName: "xmark") }.buttonStyle(.borderless).disabled(true)
                Button("00:12") {}.buttonStyle(.borderless).font(.callout.monospacedDigit())
                Button { } label: { Label("Mute", systemImage: "speaker.wave.2.fill") }.buttonStyle(.borderless)
            }
            HStack { Button("What was decided?") {}.buttonStyle(.link); Button("Plain") {}.buttonStyle(.plain) }
            Toggle(isOn: $on) { Label("Follow", systemImage: "scope") }.toggleStyle(.button)
            Divider()
            Toggle("Skip cuts", isOn: $on).toggleStyle(.checkbox)
            Toggle("Unchecked", isOn: $off).toggleStyle(.checkbox)
            Toggle("Disabled", isOn: $on).toggleStyle(.checkbox).disabled(true)
            HStack { Toggle("", isOn: $on).toggleStyle(.switch).labelsHidden(); Toggle("", isOn: $off).toggleStyle(.switch).labelsHidden(); Toggle("", isOn: $on).toggleStyle(.switch).labelsHidden().disabled(true) }
            Divider()
            HStack {
                Picker("", selection: $speed) { Text("0.75×").tag(0.75); Text("1×").tag(1.0); Text("1.25×").tag(1.25); Text("2×").tag(2.0) }.labelsHidden().frame(width: 70)
                Picker("Provider", selection: $provider) { Text("OpenAI").tag("OpenAI"); Text("Anthropic").tag("Anthropic") }
            }
            Picker("", selection: $scope) { Text("Everyone").tag(0); Text("Mic").tag(1); Text("System").tag(2) }.pickerStyle(.segmented).labelsHidden().frame(maxWidth: 280)
            Picker("", selection: $tabIcon) {
                Image(systemName: "bubble.left.and.text.bubble.right").tag(0)
                Image(systemName: "list.bullet.clipboard").tag(1)
                Image(systemName: "person.2").tag(2)
                Image(systemName: "scissors").tag(3)
                Image(systemName: "info.circle").tag(4)
            }.pickerStyle(.segmented).labelsHidden()
            Menu { Button("Show everyone") {}; Divider(); Toggle("Speaker 1", isOn: $on) } label: { Label("Speakers", systemImage: "person.2") }.fixedSize()
            Slider(value: $slider, in: 0...1, step: 0.05)
            HStack { Stepper("", value: $stepper, in: -30...30, step: 0.25).labelsHidden(); Text("0.25 s").monospacedDigit() }
            Divider()
            TextField("Name", text: $name).textFieldStyle(.roundedBorder)
            TextField("Filter lines", text: $empty).textFieldStyle(.roundedBorder).frame(maxWidth: 260)
            TextField("Ask about this recording", text: $multi, axis: .vertical).textFieldStyle(.roundedBorder).lineLimit(1...4)
            SecureField("API key", text: $secret).textFieldStyle(.roundedBorder)
        }
    }

    var column4: some View {
        VStack(alignment: .leading, spacing: 8) {
            ContentUnavailableView("No transcript", systemImage: "text.quote",
                                   description: Text("This recording was made without transcription. Use Re-transcribe on the right to create one."))
                .frame(width: 300, height: 200)
            ContentUnavailableView.search(text: "budget").frame(width: 300, height: 190)
            ContentUnavailableView {
                Label("Choose your recordings folder", systemImage: "folder.badge.questionmark")
            } description: {
                Text("untype studio reads the recordings ntakker saved. Pick the folder that holds them.")
            } actions: {
                Button("Choose Folder…") {}.buttonStyle(.borderedProminent)
            }
            .frame(width: 300, height: 260)
        }
    }

    var column3: some View {
        VStack(alignment: .leading, spacing: 8) {
            ProgressView(value: 0.4).frame(maxWidth: 180)
            ProgressView().progressViewStyle(.linear).frame(maxWidth: 180)
            HStack(spacing: 12) {
                ProgressView().controlSize(.small)
                ProgressView().controlSize(.mini)
                ProgressView()
                ProgressView(value: 0.6).progressViewStyle(.circular).controlSize(.small)
            }
            ProgressView("Loading transcript…")
            GroupBox("Selection") {
                VStack(alignment: .leading) { Text("00:10 – 00:42").monospacedDigit(); Button("Add as Cut") {}.buttonStyle(.borderedProminent) }
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            GroupBox { Text("An untitled group box").frame(maxWidth: .infinity, alignment: .leading) }
            LabeledContent("Updates") { Button("Check Now") {} }
            RoundedRectangle(cornerRadius: 8).fill(.quaternary.opacity(0.35)).frame(height: 30).overlay(Text("quaternary 0.35").font(.caption))
            RoundedRectangle(cornerRadius: 8).fill(.orange.opacity(0.12)).frame(height: 30).overlay(Text("orange 0.12").font(.caption))
            Form {
                Section("Appearance") {
                    Picker("Theme", selection: $theme) { Text("System").tag(0); Text("Light").tag(1); Text("Dark").tag(2) }.pickerStyle(.segmented)
                    Toggle("Install updates automatically", isOn: $on)
                    LabeledContent("Updates") { Button("Check Now") {} }
                }
                Section("Transcription") {
                    Picker("Provider", selection: $provider) { Text("OpenAI").tag("OpenAI"); Text("Anthropic").tag("Anthropic") }
                    TextField("Languages", text: $name)
                    Slider(value: $slider, in: 0...1, step: 0.05) { Text("Echo") }
                    Text("A note under the controls, as caption text.").font(.caption).foregroundStyle(.secondary)
                }
            }
            .formStyle(.grouped)
            .frame(height: 420)
        }
    }
}
