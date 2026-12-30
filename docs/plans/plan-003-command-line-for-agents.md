# Plan 003 — A command line that covers the whole studio

2026-12-30. Status: done, in 0.14.0.

## Why

Request: an outside agent must be able to set the studio up, and to use every function it has.

## Decisions

- **The same code as the window.** The commands (`crates/untype-studio/src/cli`) call `untype-studio-kit`; nothing about recordings is written twice. A recording is read with `JoinPart::load`, which places lines as the window does. Splitting the channels moved from the workspace to the kit (`RecordingCutExporter::split_channels`) so that both use it.
- **The settings are read from the panes.** `ntakker_settings_ui::catalogue` walks the rows of the provider panes, so a setting added to a pane is in the command line too; a test compares the names in the panes' sources with it. The Recording, Transcription and Studio panes are not made of rows; their settings are listed from the constants the panes use.
- **Two stores.** Settings of the file and choices kept in the app's preferences are one list; each says where it is stored. State of the window (sizes, chosen tab) is not a setting.
- **No value is made up.** A setting without a value is shown as not set, its default apart. Where the window itself uses a default (the provider of re-transcription), the command does the same.
- **`--help`, `-h`, `--version` print.** The Swift app opened its window on them.
- **Swift's three commands keep their output.** Only the usage text is longer; `tests/cli.rs` checks that it still begins with Swift's.

## Found on the way

- Started through a symbolic link, the executable is not the app for macOS: its preferences would be read and written in another place, without an error. `StudioMain::leave_the_symbolic_link` starts the file itself.
- Preferences go by the account, not by `CFFIXED_USER_HOME`, and the bare executable carries the app's Info.plist: a test that runs the binary would change the user's preferences. These are tested in memory.
- The window wrote `studio.json` from what it had read when the recording was opened, so a change from outside was lost at the next edit. It now starts from the file as it is.
- A running studio took over a setting that was changed outside, but kept one that was removed until its next start. It now lets go of it (`SharedSettingsStore::reload`).

## Checked

Unit tests, `tests/cli_commands.rs` (the binary, on synthetic recordings, with a scripted Ask server), the comparison with Swift. By hand: re-transcription with both models on this Mac (Greek and English, exit code 0), cut and silence in place, remove track, delete minutes, trash (synthetic copies), a preference written through a link and put back.

Not checked: cloud providers, iCloud Drive, the user's library.
