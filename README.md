# untype studio

A macOS Dock app for studying finished recordings made with ntakker: the transcript follows playback, a click on a line jumps the audio there, and the whole library is searchable.

- **Library:** every recording under your recordings folder, with full-text search across all transcripts; rename recordings or move them to the Trash from the sidebar. Recordings kept only in iCloud Drive are downloaded when opened.
- **Listen and read:** playback at 0.75–2×, mic and system channels as separate lanes, optional echo removal.
- **Edit copies:** cut ranges out, silence noise on one channel, join the parts of a paused session.
- **Understand:** ask questions over the whole transcript, write meeting minutes, rename speakers, fix transcript text, re-transcribe with a batch provider, match recordings to calendar meetings.

Written in Rust with [GPUI](https://www.gpui.rs). Up to 0.9.2 the app was written in Swift; that version is in [BikS2013-tools-history/untype-studio](https://github.com/BikS2013-tools-history/untype-studio). The files, settings and command line are the same.

## Install

Requires macOS 26 or later.

```sh
brew install --cask biks2013-tools/untype/untype-studio
```

or take the `.dmg` from the [latest release](https://github.com/biks2013-tools/untype-studio/releases/latest). Releases are signed and notarized, and the app updates itself (Settings ▸ General ▸ Updates).

The app reads ntakker's settings file, `~/.tool-agents/ntakker/.env`: the AI provider and its key, the calendar command, the echo filter. No key is part of the app or of this repository.

## Build

The source does not build from this repository alone. It needs, beside it:

- `gpui-lib`, the author's library of controls, at `../../../worktrail/gpui-lib`; that repository is not public yet;
- the Swift version at `../untype-studio`, whose provider classes run the two on-device transcription engines.

```sh
CARGO_TARGET_DIR=<folder> cargo test --workspace
CARGO_TARGET_DIR=<folder> ONDEVICE_BRIDGE_BUILD_DIR=<folder> bash scripts/package-app.sh
```

Documentation: [`docs/tools/untype-studio.md`](docs/tools/untype-studio.md), design: [`docs/design/project-design.md`](docs/design/project-design.md).

## Licence

MIT, see [LICENSE](LICENSE).
