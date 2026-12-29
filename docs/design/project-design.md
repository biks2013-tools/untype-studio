# Project Design — untype studio 2 (Rust + GPUI)

untype studio 2 is a port of **untype studio** (Swift / SwiftUI, `../untype-studio`, version 0.9.2 plus the uncommitted Trash work of 2026-12-16) to Rust, with the user interface written in GPUI. The Swift project is the specification: where this document and the Swift code disagree, the Swift code is right.

Started 2026-12-26 (user request: a full and exact copy, checked against the existing implementation, with no deviation).

## 1. Workspace

| Crate | Swift origin | Role |
|---|---|---|
| `ntakker-core` | `Sources/NtakkerCore` (Errors, Config, Bootstrap, Logging, Devices, transcript types and persistence, sanitizer, PCM/WAV helpers, the provider protocol) | Settings file, errors, transcript formats, shared types. |
| `ntakker-aec` | `Sources/NtakkerCore/Capture/SoftwareAECProcessor.swift` (sample-aligned path) | The NLMS echo canceller. |
| `ntakker-asking` | `Sources/NtakkerCore/Asking` | Ask configuration and the streaming chat clients. |
| `ntakker-providers` | `Sources/NtakkerCore/Transcription/Providers`, `Net` | Batch transcription providers and their factory. |
| `ntakker-settings-ui` | `Sources/NtakkerSettingsUI` | Settings store and panes (GPUI). |
| `untype-studio-kit` | `Sources/UntypeStudioKit` | All testable studio logic. |
| `untype-studio-player` | `Sources/untype-studio/Model/PlayerController.swift` | Playback engine (`PlayerController`, `BlockReader`), without GPUI so it is testable with offline rendering. The echo settings are given to its constructor; it reads no settings file. |
| `untype-studio` | `Sources/untype-studio` | The app (GPUI) and its command line: `model/` (the `@Observable` classes as GPUI entities), `views/` (one module per SwiftUI view file), `widgets/` (controls the views share that are not general enough for `native-look`), the three command modules. |
| `apple-av` | — | Wrappers over the AVFoundation / Accelerate / FileManager calls the Swift code makes. |
| `native-look` | — | SwiftUI's names and layout rules over `gpui-lib`: builders (`Button`, `Picker`, …), text styles, forms, theme (AppKit's colours), window shell, menu bar. |
| `gpui-lib` (`~/worktrail/gpui-lib`, another repository) | — | The user's shared library: every control, the menus, SF Symbols, alerts, open panel, toolbar, long lists, sidebar list, scroll areas. |
| `ondevice-bridge` (+ `bridge/ondevice-bridge`, Swift) | `ParakeetTranscriptionProvider`, `WhisperKitTranscriptionProvider` | Runs the original Swift on-device providers through `libUntypeOnDevice.dylib`, loaded at run time. |

Only the parts of `NtakkerCore` the studio reaches are ported (54 of 123 files). Not ported, because the studio never runs them: the recorder (`RecordingSession`, `Capture` sources, `Encoding`, `Mixing`, `Aligning`, `Daemon`, recorder permissions), the streaming providers (Apple Speech, Soniox, Azure realtime), the SRT/VTT/TXT writers, `AskService`/`AskPromptBuilder`, `PredefinedQuestionsStore`, `SessionState`. `FakeTranscriptionProvider` is ported for the tests.

### What is drawn where (2026-12-29)

| Piece | Where |
|---|---|
| Push, toggle and pull-down buttons, check box, switch, pickers, slider, stepper, progress, text fields, search field, popover, sheet, SF Symbols, hints | `gpui-lib` `controls`, `symbols`, `hint`; named by `native-look` |
| Borderless buttons of any content, the borderless pop-up | `gpui-lib` `borderless` |
| Sidebar list (library, Settings), long list (transcript), scroll areas and scrollers | `gpui-lib` `source_list`, `long_list`, `scroll_area`, `legacy_scroller` |
| Menus, alerts, open panel, Finder, pasteboard, toolbar | `gpui-lib` `kept::menu`, `panels`, `toolbar` |
| `Button` with the styles borderless, plain and link (words and a symbol in a colour) | `native-look`: text only, in the theme's colours |
| `Form`, `Section`, `FormRow`, `GroupBox`, `ContentUnavailable`, dividers | `native-look` `layout`: SwiftUI's layout rules, measured; only the box's fill is the library's. Candidates for the library |
| Sidebar toggle, window title, sidebar tint and its three states | `native-look` `toolbar`, app `widgets/sidebar_look`: measured on this app's window |
| Waveform lanes, transcript rows, library rows, markdown text, TextKit line breaks | the app: its own content |

## 2. Porting rules (every crate)

1. **Same behaviour, same bytes.** Every file the Swift app writes (JSONL transcripts, `studio.json`, minutes, Q&A notes, `.env`, audio files, update log) must come out byte-identical for the same input: key order, indentation, escaping, number formatting, date formatting, line endings, file modes, creation dates. Every user-visible string (labels, errors, prompts sent to models, CLI output, exit codes) is copied verbatim, including punctuation and typographic characters.
2. **Same structure.** One Rust module per Swift file, same type and function names in Rust case (`RecordingCutExporter` stays; `exportCut` becomes `export_cut`). Keep the Swift doc comments that explain *why*; start each module with `//! Port of <Swift path>`.
3. **Same numbers.** Constants, thresholds, defaults, timeouts, buffer sizes and iteration order are copied. Floating-point work uses the same precision (`Float` → `f32`, `Double` → `f64`) and the same order of operations. Where Swift calls Accelerate (`vDSP_*`), Rust calls the same Accelerate function through FFI, so results are bit-identical. Where Swift calls AVFoundation (`AVAudioFile`, `AVAudioConverter`, `AVAudioEngine`), Rust calls the same class through the `objc2` crates.
4. **Same defaults, no new ones.** A default exists in Rust only where it exists in Swift. A missing required setting is an error with the Swift message; nothing else is substituted.
5. **Same tests.** Every Swift test is ported under the same name (snake case) with the same inputs and expectations. Tests that Swift gates behind an environment variable keep the same gate.
6. **Controls are the library's.** Since 2026-12-29 (Exception 002 in `CLAUDE.md`) a control is drawn by `gpui-lib` in its macOS 26 look, not compared with the Swift app pixel by pixel. What is missing is added to the library.
7. **Deviations are recorded.** Anything that cannot be made identical is written in `Issues - Pending Items.md` with the reason; nothing is left out silently.

## 3. Conventions

- **Edition 2024**, Rust 1.100.1 (`rust-toolchain.toml`; GPUI 0.3.0 needs it). Dependencies come from `[workspace.dependencies]` only.
- **Errors:** `ntakker_core::NtakkerError` mirrors the Swift enum; `Display` gives exactly Swift's `description`. Kit errors mirror their Swift enums the same way.
- **Concurrency:** library crates are runtime-free. A Swift `async` function becomes a blocking function; a Swift `AsyncThrowingStream<T, Error>` becomes `Box<dyn Iterator<Item = Result<T, E>> + Send>`; Swift task cancellation becomes `ntakker_core::CancelFlag` (a cloneable `Arc<AtomicBool>`) checked at the same points where Swift checks `Task.isCancelled` / `Task.checkCancellation()`. A Swift `actor` becomes a struct behind a `Mutex`. The app runs blocking work on GPUI's background executor or a thread and returns to the main thread for state.
- **Time:** a Swift `Date` is `jiff::Timestamp`; a `TimeInterval` is `f64` seconds.
- **JSON:** `serde_json` with `preserve_order`; writers reproduce `JSONEncoder`'s output format exactly (including `sortedKeys` / `prettyPrinted` where Swift sets them, and `\/` escaping, which `JSONEncoder` applies unless `.withoutEscapingSlashes` is set).
- **HTTP:** `ureq` 3 (blocking, rustls). Same URLs, headers, bodies, timeouts and retry policy as Swift.
- **Apple frameworks:** `objc2`, `objc2-foundation`, `objc2-avf-audio`, `objc2-app-kit`, `block2`; Accelerate through `extern "C"` declarations with `#[link(name = "Accelerate", kind = "framework")]`.
- **Logging:** the `log` crate; the app installs a standard-error logger.
- **Builds:** the folder is on a shared (VirtioFS) volume; build with `CARGO_TARGET_DIR="$HOME/Library/Caches/untype-studio-2-target"`.

## 4. How the app is put together

**Start.** `main.rs` gives the arguments to `StudioCommandLine::run` (`studio_command_line.rs`), which either runs a command and returns its exit code (`match-meetings`, `join`, `clean-echo`, usage errors) or asks for the app, optionally on one recording's folder. `UntypeStudioApp` (`untype_studio_app.rs`) then starts GPUI through `native_look::shell`: the AppKit menu bar, the key bindings, the main window (1180 × 732 pt, which is also its minimum; frame saved by AppKit under `main-AppWindow-1`, the name SwiftUI gives it), the Settings window, the update window, the Dock-reopen handler and the terminate hook (minutes still being written, a copy still being made).

**Models are entities.** Each Swift `@Observable` class is a GPUI entity with the same properties and methods; a setter ends in `cx.notify()`, and views observe the entities they read.

| Entity | Swift class | Owns |
|---|---|---|
| `LibraryStore` (`model/library_store.rs`) | `LibraryStore` | The library folder, the scan, the search index, selection, rename and Trash, joining, echo-removed copies, meeting matching. |
| `RecordingWorkspace` (`model/recording_workspace.rs`) | `RecordingWorkspace` | The open recording: documents, metadata, cuts and selection, Ask, minutes, speakers, re-transcription, exports. Created when a recording is selected, closed when another is. |
| `PlayerController` (`model/player_controller.rs`) | `PlayerController` (the `@MainActor` side) | Wraps `untype_studio_player::PlayerController`; the workspace owns it. |
| `MinutesJobsModel` (`model/minutes_jobs_model.rs`) | `MinutesJobs` as seen by the views | The minutes jobs running in the background, across recordings. |
| `StudioUpdateModel` (`model/studio_update_model.rs`) | `StudioUpdateModel` | The updater's phases and its window. |
| `StudioAppearance` (`model/studio_appearance.rs`) | `StudioAppearance` | Light / dark / system. |

`StudioEnvironment` (`model/studio_environment.rs`) gathers what the models take from the process — the environment variables, the provider factory, the echo settings, the player's engine — so that tests give their own; `StudioEnvironment::app()` is exactly what Swift uses. Preferences go through `ntakker_settings_ui::UserDefaults`, which is `NSUserDefaults` in the app and an in-memory store with the same conversions in tests.

**From worker threads to the main thread** (`model/main_signal.rs`). Blocking kit calls run on GPUI's background executor or on a thread. Their results come back in two ways: a `Mailbox<T>` is an ordered queue from one worker to one reader task on the main thread (progress fractions, the tokens of an answer); a `MainSignal` says "something is waiting for `pump`" from any thread and is answered on the main thread (the player's reader and measurement threads, the minutes jobs). Swift starts one `Task { @MainActor }` per value instead; the queue keeps the values in order.

**Files in iCloud** (not in Swift). A library in iCloud Drive holds files whose content is not on this Mac; the first read of one waits for its download. `untype_studio_kit::library::cloud::Cloud` (in `StudioEnvironment`, so tests give their own) tells them by their attributes. Rule: the main thread never reads a file of the library that may be missing. It asks `is_missing` and goes without, or a background task calls `bring` first.

**The player wrapper.** `untype-studio-player` holds the engine (`AVAudioEngine` through `apple-av`), the block reader and the echo filter, and knows nothing of GPUI: it calls a `notify` closure from its threads. The entity turns that into `pump()` + `cx.notify()` on the main thread, runs the 20 Hz clock timer from `load` to `teardown`, applies `studio.echoFilter` and follows the shared settings file for the echo settings. In tests the engine renders offline (`PlayerEngine::Offline`), without a device.

**Views.** `ContentView` is the window's root: sidebar (`LibrarySidebar` over `widgets/library_list.rs`), and as detail `RecordingDetailView` (header, player bar, waveform lanes) with `TranscriptPane` and `InspectorPane` (six tabs), or `JoinView` when several recordings are selected, or the choose-library view. Text that SwiftUI wraps is broken into lines with TextKit (`widgets/swiftui_text.rs`) so line breaks match; legacy scrollers are drawn by the app (`widgets/legacy_scroller.rs`, `widgets/scroll_area.rs`, and the sidebar list's own) from sizes and colours measured on the Swift app. A click on something that takes no focus leaves the focus where it is, as in AppKit.

**Settings.** The app has no configuration folder of its own. `ntakker-settings-ui` reads and edits `~/.tool-agents/ntakker/.env`; a missing required setting is an error, nothing is defaulted beyond what the Swift app defaults.

**Packaging** (`scripts/package-app.sh`; both `CARGO_TARGET_DIR` and `ONDEVICE_BRIDGE_BUILD_DIR` are required). The bundle is the Swift app's — same `Info.plist` (also embedded in the executable by `build.rs`), icon and `PkgInfo` — plus what the on-device bridge needs: `Contents/Frameworks/libUntypeOnDevice.dylib` (where `crates/ondevice-bridge` looks for it) and the two SwiftPM resource bundles in `Contents/Resources`. Source paths are remapped out of the binaries. Signing is ad-hoc unless `CODESIGN_IDENTITY` is set. `scripts/release.sh` (Developer ID, notarization, zip, DMG, `SHA256SUMS`, cask) is the Swift script's counterpart and publishes under the same repository and names, so that an installed Swift copy can update itself to the Rust one.

## 5. Checking against the Swift implementation

- Ported unit tests (rule 5): `cargo test --workspace`. They use temporary folders, in-memory preferences and fixed echo settings.
- **Differential tests**: `test_scripts/swift-reference` compiles the original Swift sources into the command `swiftref`; the crates' tests compare with fixtures it wrote (`crates/*/tests/fixtures/`) and run it live when `SWIFTREF_BIN` is set. The on-device bridge is tested when `UNTYPE_ONDEVICE_DYLIB` points to the built library.
- **Command line**: the same invocations given to both executables on identical synthetic homes; output, exit code and written folders compared.
- **Side-by-side UI checks:** throwaway copies of both app bundles (own bundle ids) on the same synthetic library, driven with the same events, each window captured and compared; pairs and shares of differing pixels in `crates/untype-studio/reference/shots/` (taken before the controls moved to `gpui-lib`: they still show positions, texts and behaviour, not the controls' look).
- **Real input events:** `inspector_harness run … --do click=x:y,double=…,right=…,drag=x:y:x2:y2,key=…` (examples of `crates/untype-studio`) sends presses and keys through the window's own event path, without taking the keyboard from the user.

Commands: `docs/tools/untype-studio.md`, "Checking against the Swift app".

## 6. Status

See `Issues - Pending Items.md`.
