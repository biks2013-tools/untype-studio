<structure-and-conventions>
## Structure & Conventions — Documentation Map

<!-- Maintained automatically. The master copy is block/structure-and-conventions.md in
     the structure-and-conventions Claude Code plugin (repository
     BikS2013-coding-agents/structure-and-conventions-repo), which checks this copy at
     every session start and brings it up to date — edit the master, never this block. The block is committed with the repository on
     purpose: it tells anyone (human or agent) working with this repo where the
     project's documentation lives and how to read and maintain it. -->

### Where the documentation lives

- `docs/plans/` — every plan, one file per plan, named `plan-NNN-<indicative-description>.md`.
- `docs/design/` — all other planning and design documents:
  - `project-design.md` — the complete, always-current project design; update it with every new design or design change.
  - `project-functions.md` — the registry of all functional requirements and feature descriptions.
  - `configuration-guide.md` — the project's configuration guide, when one exists (structure below).
- `docs/reference/` — all reference material collected for the project.
- `docs/refined_requests/` — every refined request specification (create the folder if missing), one file per request named `refined-request-NNN-<slug>.md`. `NNN` is a zero-padded three-digit sequential number: the next number is the highest `NNN` already present in the folder plus one, starting at `001` — and when the category has an archive history branch, the archive's numbering counts too (see "Archiving historical documents" below). `<slug>` is the request slug reused by all downstream artifacts of the same request.
- `docs/prompts/` — every prompt created while working on the project (create the folder if missing), one file per prompt named `NNN-<indicative-description>.md`. `NNN` is a zero-padded three-digit sequential number: the next number is the highest `NNN` already present in the folder plus one, starting at `001` — and when the category has an archive history branch, the archive's numbering counts too (see "Archiving historical documents" below). The description states the prompt's use and purpose.
- `docs/tools/<tool-name>.md` — one dedicated documentation file per project tool.
- `test_scripts/` — every test script goes here; create the folder if it doesn't exist.
- `Issues - Pending Items.md` (project root) — the register of every issue, pending item, inconsistency, or discrepancy detected while working on the project. Pending items come first (most critical and important on top), completed items after. Whenever a defect or issue is fixed, check this file for an item to remove.

### How to use the documentation

- Every time an issue is solved, it must be resolved AND both the issue and the solution must be thoroughly documented.
- This file's "Tools" section (when present) lists each project tool with a one-or-two-sentence description of what it is capable of and the relative path to its dedicated documentation file under `docs/tools/` — retrieve the full documentation from there whenever it is needed. Full tool documentation must never be inlined into this file.
- Before writing any code script, consult the "Tools" section and the documentation under `docs/tools/` to check whether the planned code fits the scope of an existing tool. If so, implement it as an extension of that tool; otherwise build a generic, abstract version of the code as a new tool in the project's toolset, document it under `docs/tools/`, and reference it in the "Tools" section. The goal is to progressively grow the tools needed to test, evaluate, generate data, collect information, etc., and reuse them consistently.

### Archiving historical documents (history branches)

- A project MAY move accumulated historical, write-once process artifacts — deployment reports, codebase scans, refined requests, plans, session handoffs, and similar — off the default branch to keep its documentation lean. Living, authoritative documents (`project-design.md`, `project-functions.md`, the guides, tool docs, the issue register) are never archived.
- Each archived category gets a dedicated **orphan, docs-only branch** named `<category>-history`, whose tree contains ONLY that category's files at their original repository paths — so retrieval paths never change: `git show <category>-history:<original-path>`, no branch switching required. A pointer note/README stays in the category's folder on the default branch stating the branch name, the retrieval command, and (for numbered categories) the next number. Archive branches are append-only: never rebase, rewrite, delete, or merge them.
- **Numbering across the archive**: for every `NNN`-numbered folder, the next number is `max(highest NNN in the folder, highest NNN on the category's archive branch) + 1`. Before creating the FIRST document of a numbered category, check whether an archive branch exists for it (the folder's README/pointer note, or `git branch --list --all '*-history'`) and continue from the archive's highest number — never restart at `001`, never reuse an archived number. The archive branch is authoritative over the pointer note's recorded "next number" if they disagree.
- **Migration** runs in a temporary linked worktree so the main checkout — and any uncommitted changes in it — is never disturbed: `git worktree add <tmp> <category>-history` (first-time archiving: `git worktree add --detach <tmp> <default-branch>`, then inside it `git switch --orphan <category>-history` and `git checkout <default-branch> -- <category-paths>`); bring the new artifacts over at their original paths and commit ONLY the category's files; then on the default branch `git rm` the migrated files, update the pointer note, and commit referencing the archive commit. Verify with `git ls-tree -r <category>-history --name-only` and a `git show` spot-check.
- The project's concrete category → branch registry (which categories are archived, under which branch names) is project-specific and lives OUTSIDE this synced block — typically a "Document Archiving Strategy" section in the project's CLAUDE.md.

<configuration-guide>
- A configuration guide, when requested, is created at `docs/design/configuration-guide.md` and explains:
  - When multiple configuration options exist (config file, env variables, CLI params, etc.), what the options are and the priority of each one.
  - The purpose and use of each configuration variable.
  - How the user can obtain such a configuration variable.
  - The recommended approach for storing or managing the variable.
  - Which options exist for the variable and what each option means for the project.
  - Any default value the parameter has.
  - For configuration parameters that expire (e.g., PAT keys, tokens), propose adding a parameter that captures the expiration date, so the app or service can proactively warn users to renew.
</configuration-guide>

</structure-and-conventions>

## Project Memory / Approved Exceptions

### Exception 001 — Implementation language: Rust, user interface in GPUI

- **Rule overridden**: "Tools created in the context of a project are always written in TypeScript."
- **Approved**: 2026-12-26 (user request: "a full and exact copy of the application in Rust; the UI implemented with the GPUI framework").
- **Scope**: this project (`untype-studio`; until 2026-12-30 its folder was `untype-studio-2`).

### Exception 002 — Controls are drawn by the shared `gpui-lib`, not copied from the Swift app's pixels

- **Rule overridden**: "a full and exact copy" (Exception 001), for the look of controls only.
- **Approved**: 2026-12-29 (user request: "στο UI να χρησιμοποιηθεί το GPUI-lib"; a control the library lacks is added to the library, so that other applications can use it too).
- **Scope**: buttons, fields, switches, pickers, sliders, progress, lists, popover, sheet. They are drawn with GPUI in the library's macOS 26 look. Texts, files, behaviour and the command line stay identical to the Swift app.
- **How to apply**: the library is `~/worktrail/gpui-lib` (its own repository, shared with Trail, Fixer, Untype-2 and untype-w2; read its `CLAUDE.md` first). Never draw a control or write a control's colour or size here: add it to the library's `controls`, with a test and a place in its example window. `crates/native-look` gives the library's controls SwiftUI's names and still composes a few pieces itself; which ones and why is in `docs/design/project-design.md`, "What is drawn where".

### Exception 003 — A transcription provider that the Swift app does not have

- **Rule overridden**: "a full and exact copy" (Exception 001), for re-transcription only.
- **Approved**: 2026-12-30 (user request: a current local model that understands Greek and English together, in place of the old Whisper and Parakeet).
- **Scope**: the providers `cohere` (Cohere Transcribe 2; first in the Re-transcribe tab and its default) and `whisper` (Whisper Large v3 Turbo, whisper.cpp's file), both through transcribe.cpp, each with a pane of the app's own in Settings. The settings file and the meaning of its keys are not touched; neither may be written to `UNTYPE_STUDIO_TRANSCRIBE` (that key is for live transcription, which does not have it).
- **How to apply**: `docs/plans/plan-001-cohere-transcribe.md`, `docs/plans/plan-002-whisper.md`. WhisperKit, Parakeet and the Swift bridge were removed on 2026-12-30, after the user's trial. Their panes in Settings went too, at the user's request of the same day (0.12.0). The core still reads their keys and ids, because the settings file may hold them.

### Exception 004 — The settings file and its names are the studio's own

- **Rule overridden**: "a full and exact copy" (Exception 001), for the settings file only.
- **Approved**: 2026-12-30 (user request: the path and the names of the settings without ntakker, the retired recorder).
- **Scope**: `~/.tool-agents/untype-studio/.env` and `UNTYPE_STUDIO_*` in place of `~/.tool-agents/ntakker/.env` and `NTAKKER_*` (`NTAKKER_STUDIO_*` became `UNTYPE_STUDIO_*` too). Provider keys keep their vendors' names.
- **How to apply**: the old file is copied once (`SharedSettings::adopt_recorders_file`), never changed and never a fallback for a missing value. The Swift fixtures were given the new names, so `SWIFTREF_BIN` and the comparison with the Swift app no longer agree where settings are named.

### Exception 005 — Commands that the Swift app does not have

- **Rule overridden**: "a full and exact copy" (Exception 001), for the command line only.
- **Approved**: 2026-12-30 (user request: an outside agent must be able to set the studio up and use all its functions).
- **Scope**: the commands of `crates/untype-studio/src/cli`, and `--help`, `-h`, `--version`, which print instead of opening the app. `match-meetings`, `join` and `clean-echo` stay as in Swift.
- **How to apply**: a function or setting added to the window gets its command too, over the same code (`docs/tools/untype-studio-cli.md`, "What does what").

### What this project is

untype studio in Rust, a port of the Swift app (now in `BikS2013-tools-history/untype-studio`; `../untype-studio-s` in the documents is a checkout of it, which is needed only for the comparisons with it). Repository: `biks2013-tools/untype-studio` (`origin`, branch `main`), public: everything pushed is published at once, so look at new files and pictures for keys and private data before a commit. Commits carry the GitHub noreply address (set in this checkout's git configuration). The development history up to 0.12.0 is in the private `BikS2013-tools-history/untype-studio-private`, which is no longer used; never merge it here. The Swift project is the specification; the porting rules are in `docs/design/project-design.md` §2. It reads and edits its settings file `~/.tool-agents/untype-studio/.env` (`UNTYPE_STUDIO_*`). A missing required setting is reported as an error; nothing is defaulted beyond what the Swift app defaults.

### Building

The folder is on a shared (VirtioFS) volume. Build with the target directory on the local disk:

```
CARGO_TARGET_DIR="$HOME/Library/Caches/untype-studio-2-target" cargo build
```

The app bundle is made by `scripts/package-app.sh`, which requires `CARGO_TARGET_DIR` (no default) and CMake and writes `dist/untype-studio.app`, ad-hoc signed unless `CODESIGN_IDENTITY` is set. A public release is made by `scripts/release.sh` (Developer ID, notarization, cask); raise the version (`Cargo.toml`, Info.plist) and the build number (`CFBundleVersion`, a whole number) first.

Rust is pinned to 1.100.1 (`rust-toolchain.toml`): GPUI 0.3.0 does not compile with 1.98.1. The build needs `gpui-lib` at `../../../worktrail/gpui-lib` (relative to this folder).

## Tools

### untype-studio (Rust)

The Rust + GPUI port of untype studio (bundle id `com.giorgosmarinos.untype-studio`, as the Swift app), the macOS Dock app for exploring finished recordings: library and full-text search, playback with the transcript followed line by line, cutting, joining, echo removal, Ask and meeting minutes, speaker renaming, transcript edits, re-transcription with batch providers (by default Cohere Transcribe 2, on this Mac) and mapping recordings to calendar meetings. Same functions, files and command line as the Swift app (`untype-studio match-meetings`, `join`, `clean-echo`, `<folder>`). The document also covers how the port is checked against the Swift app.

Documentation: [docs/tools/untype-studio.md](docs/tools/untype-studio.md); the command line for scripts and agents, which covers the settings and every function that needs no window: [docs/tools/untype-studio-cli.md](docs/tools/untype-studio-cli.md)

### cohere-benchmark (test tool)

Makes clips of Greek, English and mixed speech and counts the word errors of a speech model on them.

Documentation: [test_scripts/cohere-benchmark/README.md](test_scripts/cohere-benchmark/README.md)

### swiftref (test tool, Swift)

Command-line harness that compiles the original Swift sources and prints their results as JSON, so the Rust crates' tests can compare against them (fixtures, and live when `SWIFTREF_BIN` is set). Not part of the app.

Documentation: [test_scripts/swift-reference/README.md](test_scripts/swift-reference/README.md)
