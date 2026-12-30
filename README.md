# untype studio

A macOS Dock app for studying finished recordings of meetings and calls: the transcript follows playback, a click on a line jumps the audio there, and the whole library is searchable.

- **Library:** every recording under your recordings folder, with full-text search across all transcripts; rename recordings or move them to the Trash from the sidebar. Recordings kept only in iCloud Drive are downloaded when opened.
- **Listen and read:** playback at 0.75–2×, mic and system channels as separate lanes, optional echo removal.
- **Edit copies:** cut ranges out, silence noise on one channel, join the parts of a paused session.
- **Understand:** ask questions over the whole transcript, write meeting minutes, rename speakers, fix transcript text, re-transcribe on your Mac with Cohere Transcribe 2 (14 languages, also mixed; its model is downloaded once, 2.4 GB) or Whisper Large v3 Turbo (100 languages, 1.6 GB) or with a cloud provider, match recordings to calendar meetings.

Written in Rust with [GPUI](https://www.gpui.rs). Up to 0.9.2 the app was written in Swift; that version is in [BikS2013-tools-history/untype-studio](https://github.com/BikS2013-tools-history/untype-studio). The files are the same.

## Install

Requires macOS 26 or later.

```sh
brew install --cask biks2013-tools/untype/untype-studio
```

or take the `.dmg` from the [latest release](https://github.com/biks2013-tools/untype-studio/releases/latest). Releases are signed and notarized, and the app updates itself (Settings ▸ General ▸ Updates).

The app keeps its settings in `~/.tool-agents/untype-studio/.env`: the AI provider and its key, the calendar command, the echo filter. No key is part of the app or of this repository.

## Command line

Everything but playback also works from a terminal, a script or an agent, with JSON results:

```sh
S=/Applications/untype-studio.app/Contents/MacOS/untype-studio
$S --help
$S settings list
$S list --name sync
$S minutes write "Weekly sync-recording-2026-12-21-10-00" --language Greek
```

See [`docs/tools/untype-studio-cli.md`](docs/tools/untype-studio-cli.md).

## Build

The source does not build from this repository alone. It needs `gpui-lib`, the author's library of controls, beside it at `../../../worktrail/gpui-lib`; that repository is not public yet; and CMake, for transcribe.cpp.

```sh
CARGO_TARGET_DIR=<folder> cargo test --workspace
CARGO_TARGET_DIR=<folder> bash scripts/package-app.sh
```

Documentation: [`docs/tools/untype-studio.md`](docs/tools/untype-studio.md), design: [`docs/design/project-design.md`](docs/design/project-design.md).

## Licence

MIT, see [LICENSE](LICENSE).
