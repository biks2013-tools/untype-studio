<untypeStudio>
    <objective>
        `untype-studio` is a macOS-only Dock application for exploring and
        studying finished recordings (audio and `.transcript.jsonl` files). This
        project is its port to Rust, with the user interface
        written in GPUI; the Swift / SwiftUI project `../untype-studio-s`
        (version 0.9.2) is the specification, and this app has the same
        functions, the same command line, the same files on disk and the same
        bundle id (`com.giorgosmarinos.untype-studio`). It scans a library
        folder, plays a recording (a split `.mic` + `.system` pair plays
        together), shows its transcripts beside a waveform, jumps the audio to
        the moment any transcript line was spoken, cuts parts out of a
        recording into a new copy while re-timing the transcripts, answers
        questions about the whole transcript, writes meeting minutes, renames
        speakers, edits transcript text, re-transcribes a recording with a
        batch provider, and searches the text of every recording in the
        library. It does not record. Rust rather
        than TypeScript: the port was requested as such (2026-12-26).
    </objective>
    <command>
        CARGO_TARGET_DIR=… bash scripts/package-app.sh
        open dist/untype-studio.app
    </command>
    <info>
        ## Overview

        `untype-studio` is a normal (Dock, Cmd-Tab) app that opens
        recordings made elsewhere.
        The workspace is described in `docs/design/project-design.md`: logic
        that can be tested without a window is in the crate
        `untype-studio-kit` (Swift: `UntypeStudioKit`) and the player in
        `untype-studio-player`; the crate `untype-studio` is the GPUI app and
        its command line; `ntakker-core`, `ntakker-aec`, `ntakker-asking`,
        `ntakker-providers` and `ntakker-settings-ui` are the ported parts of
        the Swift app's core and Settings panes; `apple-av` and `native-look` wrap
        AVFoundation / Accelerate and give GPUI the look of the SwiftUI
        controls. What differs from the Swift app is listed in
        `Issues - Pending Items.md`.

        Without arguments the executable opens the app on the library; the
        commands are `match-meetings`, `join`, `clean-echo` and `<folder>` /
        `open <folder>` (sections below), and those for scripts and agents,
        which cover the settings and all other functions
        (`docs/tools/untype-studio-cli.md`). The app quits when its last
        window is closed.

        ## System requirements

        - macOS 26 (Tahoe) or later (`LSMinimumSystemVersion` 26.0, as the
          Swift app).
        - To build: Rust 1.100.1 (`rust-toolchain.toml`), the
          shared library `gpui-lib` in `~/worktrail/gpui-lib`, CMake
          (for transcribe.cpp) and, for the reference harness only, Xcode's
          Swift toolchain.
        - No Screen Recording or Microphone permission is needed: the
          studio only plays and reads files. Audio playback and waveform
          decoding use `AVFoundation` on files the user already owns.
        - Cloud AI features (Ask, Minutes, cloud re-transcription) need
          the network and the provider keys described under
          "Configuration".

        ## Build, package, run

        The project folder is on a shared volume, so build products go to a
        local folder. The variable below is required by the packaging script;
        it has no default for it and stops with an error when it is missing.

        ```sh
        export CARGO_TARGET_DIR="$HOME/Library/Caches/untype-studio-2-target"

        cargo build -p untype-studio            # debug build: $CARGO_TARGET_DIR/debug/untype-studio
        cargo test --workspace                  # every crate's tests (see "Checking against the Swift app")
        bash scripts/package-app.sh             # -> dist/untype-studio.app (ad-hoc signed)
        open dist/untype-studio.app
        dist/untype-studio.app/Contents/MacOS/untype-studio match-meetings --dry-run
        ```

        - `scripts/package-app.sh` is the counterpart of the Swift project's
          `scripts/package-untype-studio-app.sh` and assembles the same
          bundle: `Contents/MacOS/untype-studio` (from `cargo build --release
          -p untype-studio`), `Contents/Info.plist` (copied verbatim from
          `crates/untype-studio/resources/UntypeStudio-Info.plist`, a copy of
          the Swift project's; the same file is
          embedded into the executable by `crates/untype-studio/build.rs`),
          `Contents/Resources/AppIcon.icns` (from
          `crates/untype-studio/resources/StudioAppIcon.icns`, a copy of the
          Swift project's `Resources/StudioAppIcon.icns`) and
          `Contents/PkgInfo`.
        - Source paths compiled into the executable are written
          relative to the repository and the home folder
          (`--remap-path-prefix`, `-file-prefix-map`), as the Swift script does.
        - Signing is the Swift script's: ad-hoc (`codesign --force --deep
          --sign -`) unless `CODESIGN_IDENTITY` names an identity, in which
          case the hardened runtime and a secure timestamp are added.
        - The script stops with an error when the Info.plist, the icon or
          the built executable is missing,
          when the Info.plist's version is not the workspace's, or when the
          executable links anything that is not a system library. The icon
          is not regenerated here (its source is the Swift project's
          `scripts/generate-studio-appicon.swift`).
        - `scripts/release.sh` is the counterpart of the Swift project's: it
          runs the tests, packages with Developer ID, notarizes, and writes
          `untype-studio-<version>.zip`, a `.dmg` and `SHA256SUMS` to
          `dist/release/` and the cask to `homebrew-tap/Casks/`. Required:
          `UNTYPE_STUDIO_SIGN_IDENTITY`, `NOTARY_PROFILE`,
          `CARGO_TARGET_DIR`. Publish on `biks2013-tools/untype-studio` with a version
          above the released one (set it in `Cargo.toml` and in the Info.plist)
          and the build number (`CFBundleVersion` in the Info.plist, a whole
          number) one higher than the last release's; the script checks both:
          installed copies, the Swift ones too, then update themselves. First
          run for 0.10.0 (2026-12-29).
        - Not ported: `redeploy-untype-studio.sh` (install to
          `/Applications`).
        - **untype's video digests** (2026-11-27): untype writes them in
          iCloud Drive/untype/Videos, in the recording layout. To see them
          in the library, link that folder into it once:
          `ln -s ~/Library/Mobile\ Documents/com~apple~CloudDocs/untype/Videos "$UNTYPE_STUDIO_RECORDINGS_DIR/Videos"`.
          The scanner follows a linked folder; the digest's HTML and Word
          files are listed with the recording's attachments.
        - Bundle id: `com.giorgosmarinos.untype-studio`, the Swift app's: the
          packaged port reads and writes the same preferences
          (`~/Library/Preferences/com.giorgosmarinos.untype-studio.plist`,
          window frame included) and the same settings file.

        ## Cohere Transcribe 2

        The default provider of the Re-transcribe tab (id `cohere`; not in the
        Swift app). It runs on this Mac through transcribe.cpp, compiled into the
        executable by cargo (the build needs CMake), and handles Greek with
        English terms or whole English sentences in between. The first use
        downloads 2.4 GB to `~/Library/Application Support/untype-studio/Models`
        (an interrupted download goes on; the files are checked by SHA-256);
        after that it needs no network. Languages: ar, de, el, en, es, fr, it,
        ja, ko, nl, pl, pt, vi, zh. Give those spoken, the main one first
        (`el, en`); left blank, `UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE` is used, else all
        14 are looked for. **Settings ▸ Cohere Transcribe 2** (from 0.12.0) shows
        whether the model is on the Mac, downloads it ahead of the first use
        (Cancel keeps what came), removes it, and has the same languages field
        as the Re-transcribe tab. The model itself has no options; nothing of it
        is in the settings file, and the live transcription settings do not offer it. How it works and what was
        measured: `docs/plans/plan-001-cohere-transcribe.md`. Checks with the
        real model: `UNTYPE_COHERE_RUN=1 cargo test -p ntakker-providers --test cohere`.

        ## Whisper Large v3 Turbo

        The second model on this Mac (id `whisper`; not in the Swift app), run
        by the same engine, with a pane of its own in Settings and the same
        languages field. It knows 100 languages; for Greek, Cohere makes far
        fewer mistakes. Its file (1.6 GB) is whisper.cpp's
        `ggml-large-v3-turbo.bin`: when it is in `~/whisper-models` it is copied
        from there, else downloaded. How it works and what was measured:
        `docs/plans/plan-002-whisper.md`.

        ## Checking against the Swift app

        - **Unit tests**: every Swift test of `Tests/UntypeStudioTests` is
          ported under the same name; `cargo test --workspace`.
        - **Differential tests**: `test_scripts/swift-reference` builds the
          original Swift sources into the command `swiftref` (README there).
          The crates' tests compare Rust results with fixtures written by
          `swiftref` (`crates/*/tests/fixtures/`), and run `swiftref` live when
          `SWIFTREF_BIN` is set:
          ```sh
          swift build -c release --package-path test_scripts/swift-reference \
            --scratch-path "$CARGO_TARGET_DIR/swiftref-build" --product swiftref
          SWIFTREF_BIN="$CARGO_TARGET_DIR/swiftref-build/release/swiftref" \
            cargo test --workspace
          ```
          The tests use temporary folders, in-memory preferences and fixed
          echo settings; none reads `~/.tool-agents/untype-studio/.env` or writes to
          `~/Library/Preferences`. Tests of operations that move files to the
          Trash put uniquely named synthetic files there and remove them again.
        - **Command line**: the same invocation is given to both packaged
          executables on two identical synthetic homes and standard output,
          standard error, the exit code and the folders written are compared
          (`crates/untype-studio/tests/cli.rs` for the debug binary against
          recorded Swift output).
        - **Side by side on screen**: throwaway copies of both `.app` bundles
          with their own bundle ids (so the real preferences are not touched)
          are started with a clean environment on a synthetic home
          (`env -i CFFIXED_USER_HOME=<home> …`), driven with the same mouse
          and key events, and each window is captured with `screencapture -l`.
          The synthetic libraries are built by the examples of
          `crates/untype-studio` (`synthetic_library`, `detail_library`,
          `inspector_harness build-home`); Ask and minutes go to a scripted
          server on 127.0.0.1 and the calendar to a scripted command. The
          pairs and the share of differing pixels per screen are in
          `crates/untype-studio/reference/shots/` (`final/`: the packaged
          apps, 2026-12-27).

        ## Library

        - **Recordings in iCloud only.** With the library in iCloud Drive, a
          recording whose files are not on this Mac is downloaded when it is
          opened: the panes say "Downloading from iCloud…", the transcript
          comes first, then the audio. Its transcript is searched once it
          has been downloaded, which the studio does by itself, one file at
          a time; the sidebar says how many are left ("· N in iCloud"). To
          keep everything on the Mac: Finder, right click on the library
          folder, *Keep Downloaded*.

        - **Library folder.** The studio keeps its own setting in
          `UserDefaults` (suite `com.giorgosmarinos.untype-studio`) under
          `studio.libraryFolder`. On the very first launch, if that key
          is unset, the studio adopts the output folder of an earlier recorder
          (`com.ntakker-cli.ui.outputFolder` in the `com.giorgosmarinos.ntakker`
          suite). If neither is set the user must choose a folder
          (File > Choose Library Folder..., Cmd-Shift-O, or Settings);
          there is no default folder. Cmd-R rescans.
        - **Scan depth.** The scanner walks up to 4 folder levels below
          the library folder.
        - **Grouping.** The sidebar groups recordings by month, newest
          first.
        - **Rename and Move to Trash (added 2026-10-27).** Right-click a
          recording in the sidebar for *Rename…*, *Show in Finder* and
          *Move to Trash* (also File > Rename Recording… and File > Move to
          Trash, Cmd-Delete, or the Delete key in the list; several
          selected recordings go to the Trash together).
        - **Rename options on the recording (added 2026-11-26).** The
          sidebar's right-click menu and the File menu have, under
          *Rename…*, *Rename After Minutes…* and *Rename After Linked
          Meeting…*; each is available when the recording has minutes
          with a title (of the whole recording, else of the mic side,
          else of the system side) or a linked calendar meeting, and
          opens the Rename sheet with that name filled in. The Rename
          sheet itself has a row *Name it after: Minutes | Linked
          Meeting* that fills the field with either name. The name is
          built as described above (the title in front of
          `recording-<date>-<time>`), and nothing is renamed until
          *Rename* is pressed. The buttons in the Minutes tab and in
          Info ▸ Meeting remain.
        - **Cut This Recording (added 2026-11-26).** Next to *Export Copy*
          in the Cut tab, *Cut This Recording…* removes the cuts from the
          recording itself: no new folder. After a confirmation the
          tracks are rewritten without the removed ranges (silenced
          ranges are written silent at the same time), every transcript
          is re-timed, and `studio.json` keeps the speaker names, the
          linked meeting and the echo delay. The audio, transcripts (with the
          `.orig` backups of edited ones) and `studio.json` as they were
          go to the Trash (Put Back restores
          them, once the new files are moved away). Everything is
          written to a hidden folder first, so a failure while cutting
          leaves the recording as it was. Minutes, saved answers and the
          text exports are not touched: their timecodes still refer to
          the recording before the cut, so rewrite the minutes
          afterwards. The echo is not removed by this action, and it is
          refused while the recording's minutes are being written.
        - **Minutes of one side; deleting minutes (added 2026-11-26).**
          When a recording's transcript has lines of both channels, the
          Minutes tab shows *Both | Mic | System* at the top. *Mic*
          writes minutes from the microphone's lines only (you and the
          room), *System* from the system audio's lines only (the other
          side of the call); the request tells the model which side it
          is reading. Each has its own file (`<stem>.minutes.md`,
          `<stem>.mic.minutes.md`, `<stem>.system.minutes.md`), its own
          job (the three can be written at the same time) and its own
          Copy / Open / Rename After Title…; ● next to a name marks
          minutes that exist, … ones being written. *Delete…* moves the
          shown minutes' file to the Trash after asking (Put Back
          restores it). Reading the two sides apart shows whether they
          were two different conversations.
        - **Split into Two Recordings (added 2026-11-26).** Cut ▸ Tracks ▸
          *Split into Two Recordings* writes two new recordings from a
          recording with separate tracks: `…-mic-<date>` with the
          microphone track and its transcript lines, and
          `…-system-<date>` with the system track and its lines (the
          same copies as *New recording with only Mic / System*, both at
          once). Each copy takes that side's minutes, when they were
          written, as its `minutes.md`. The recording itself is not
          changed. Each side can then be renamed, linked to its own
          meeting and given its own minutes.
        - **Settings button (added 2026-11-26).** The window's toolbar has
          a *Settings* button (gear, top right) that opens the Settings
          window, the same one as untype studio > Settings… (Cmd-,). It
          is there whatever is shown, also before a library folder is
          chosen and with the sidebar hidden.
        - **Minutes keep running; several at once (added 2026-11-26).**
          Writing the minutes of a recording is a job of the app, not of
          the open recording: opening another recording does not stop
          it, and *Write Minutes* / *Rewrite* can be pressed for other
          recordings meanwhile, each job with its own request and its own
          file. In the sidebar a recording whose minutes are being
          written shows a small spinner and "minutes…"; a red warning
          mark means the last attempt failed. Coming back to a recording
          shows its text so far and *Stop*; a failure is shown at the top
          of its Minutes tab until *Dismiss* or a new attempt. The file
          is written only when a job finishes, so *Stop* or a failure
          leaves earlier minutes as they were. While a job runs, its
          recording cannot be renamed or moved to the Trash, nor can the
          folder it lies in when the operation would move the whole
          folder (the sheet or an alert says why); other recordings of a
          shared folder are not held up, and quitting (also by closing
          the window) asks first, because quitting drops the jobs.
        - **Rename after the meeting or the minutes (added 2026-11-22).**
          Three buttons open the Rename sheet with a name already filled
          in, to confirm or edit: *Rename After Meeting…* on a linked
          meeting (Info ▸ Meeting), *Link & Rename…* next to *Link* on a
          meeting found in the calendar (links first, then proposes the
          name), and *Rename After Title…* under the minutes (Minutes
          tab; the title is the minutes' first `# heading`). The proposed
          name is the meeting's subject or the minutes' title in front of
          `recording-<date>-<time>` and whatever follows it
          (`x-recording-2026-11-13-17-02-clean-…` becomes
          `<title>-recording-2026-11-13-17-02-clean-…`). An older name
          with a date but no `recording-` keeps its date part; a name
          with no date gets `recording-<date>-<time>` from the
          recording's start. In the title, `/` becomes `-`, `:` becomes
          ` -`, and it is cut at 80 characters. Nothing is renamed until
          *Rename* is pressed; the rename itself is the one described
          below.
        - **Remove Echo into a Copy (added 2026-11-21).** Right-click a
          split recording (separate mic and system tracks) and choose
          *Remove Echo into a Copy* (also in the File menu): the studio
          writes a copy of the recording whose microphone track has the
          system audio removed, in a `…-clean-<date>` folder, and opens
          it. The sidebar footer shows the progress (about 20 s for 18
          minutes of audio). The original is not changed. It is the same
          cleaning as Export Copy with *Remove echo from the microphone*
          and no cuts, with the echo filter settings and the recording's
          echo delay override. The transcripts are copied as they are:
          the copy's microphone transcript still holds the other side's
          words until the copy is re-transcribed.
          - *Rename* renames what the sidebar shows: a recording with its
            session folder to itself renames the **folder** (for a paused /
            split session the folder holds every part, so all parts take the
            new name, and the sheet says so); a recording that shares its
            folder, or lies loose in the library folder, renames its
            **files** — every `<stem>.…` file (audio, transcripts and their
            `.orig` backups, `studio.json`, minutes, Q&A, the recorder's
            `.questions.jsonl`), never another recording's longer stem
            (`x.part01.…` is not `x`'s). Names with `/` or `:`, or starting
            with a dot, and names already taken are refused; a failed file
            rename is undone.
          - *Move to Trash* asks first (name, size), then moves the whole
            session folder to the Trash when no other recording lives in
            it, otherwise only the recording's files. Finder's Put Back
            restores it.
          - The library folder itself is never renamed or trashed, and a
            recording whose audio was written in the last 10 s (it is
            still being recorded) is refused. An open recording is closed
            first and, after a rename, reopened under its new name.

        ### What counts as a recording

        A recording is the set of audio files and transcript sidecars in
        one folder that share a stem:

        - Audio: `<stem>.m4a|wav|caf` (mixed or stereo-split layouts) or
          the pair `<stem>.mic.<ext>` + `<stem>.system.<ext>` (split
          layout) - the pair is one recording with two tracks.
        - **Parts.** Every `.partNN` segment (from pause or split, for
          example `recording-....part02.m4a`) is its own recording.
        - **Transcripts.** `<stem>.transcript.jsonl` and every
          `<stem>.<label>.transcript.jsonl` (per-source transcripts such
          as `.mic` / `.system`, and re-transcriptions) are attached to
          the recording.
        - `*.orig` backups are ignored.
        - Session notes `transcript.md` and `qa.md` found in the
          recording's session folder are attached to it.
        - JSONL is the source of truth. SRT, VTT and TXT sidecars are not
          read.

        ## Features

        ### Search across all recordings

        Full-text search over every transcript in the library. Matching
        is case- and diacritic-insensitive and all typed words must
        occur in the line. A result opens its recording at that moment.

        ### Player

        - Plays the mic and system tracks of a split recording mixed
          together, through `AVAudioEngine` (blocks of 8192 frames, about
          0.7 s scheduled ahead).
        - Speeds 0.75x to 2x.
        - **Remove echo** (split recordings only): subtracts the system
          audio that leaked into the microphone, while you listen. It is
          an NLMS echo canceller (`SoftwareAECProcessor.processAligned`,
          playback tuning) with the system track as the reference. When a
          recording opens, its echo delay is measured
          (`EchoDelayEstimator`, 1 ms envelopes over two minutes; 110–145 ms
          on the recordings tried) and the reference is delayed by that
          minus 20 ms, so the echo falls inside the filter's 85 ms window.
          The filter keeps learning while off, so switching it on is
          immediate; after a jump it settles again within a second or two.
          The choice is remembered. Files are never changed. Measured on
          three real recordings: the mic is 15–16 dB quieter while the
          system side talks on two of them, about 3 dB on the third, which
          is mostly speech in the room (kept, as it should be).
        - **Echo filter settings** (the sliders button next to Remove
          echo; they also apply to Export Copy with echo removal):
          - *Strength* 0–100 %: out = (1 − s)·mic + s·filtered.
          - *Extra suppression* off / low / high: a second stage
            (`ResidualEchoSuppressor`, 512-sample frames, 10.7 ms of
            delay) that turns each frequency down by how much of it is the
            echo the canceller estimated, catching what the canceller
            cannot model (reverb, speaker distortion). Measured on two
            echo-heavy recordings (two minutes, system side talking):
            off 16 dB, low 23 dB, high 28 dB. Local speech over the echo
            loses at most 1.5 dB (low) / 3 dB (high) in tests.
          - *Adaptation* stable / fast: the canceller's learning speed
            (fast = μ 0.3; stable = μ 0.05, smaller steps). Changing it
            restarts the learning.
          - *Echo delay by hand* 0–400 ms: replaces the measured delay for
            this recording; saved as `echoDelayMs` in `<stem>.studio.json`.
          Strength, suppression and adaptation are app-wide
          (`UNTYPE_STUDIO_ECHO_*` in the settings file); unset
          means full strength, high, fast. (Suppression was off when
          unset until 2026-11-21. Measured that day on four real
          recordings, whole file: canceller alone 14–17 dB, low 18–22 dB,
          high 21–25 dB quieter while the system side talks; the mic
          changes by at most 0.5 dB while the system side is silent.)
        - Space plays / pauses and Left / Right skip 5 s, but only while
          no text field has keyboard focus. The Playback menu offers the
          same actions as Option-Space, Option-Left, Option-Right, which
          work even while typing.

        ### Waveform

        Click to seek; drag to select a range (the selection feeds Cut).

        **The two channels apart (added 2026-10-21).** A split recording
        (separate mic and system files) shows two lanes, **System** above
        and **Mic** below, each with its own waveform on the same
        timeline:

        - The speaker button at a lane's left mutes that channel **while
          you listen** — mute one to hear the other alone. Listening only:
          the files and the export are not affected.
        - A range dragged on a lane is selected on that channel; in the
          Cut tab, **Silence on Mic / System** replaces it with silence on
          that channel only (to take out a cough, typing, a notification
          heard on one side). Silenced ranges show grey on their lane and
          are heard as silence at once.

        ### Transcript pane

        Shows every transcript of the recording with time, speaker and
        source. Follow mode highlights and scrolls to the line being
        played; a text filter and a speaker filter narrow the lines;
        clicking a line seeks the audio to where it was spoken;
        double-clicking a line edits its text. An edit rewrites the JSONL
        sidecar atomically (temp file, then replace); the first edit of a
        file keeps a one-time backup `<transcript>.orig`.

        ### Inspector tabs

        The inspector (right column) is resizable: drag the divider
        between the transcript and the inspector; double-click it to go
        back to the standard width (390 pt). The width is remembered, and
        the transcript always keeps at least 380 pt (added 2026-11-04).

        - **Ask** - questions about the recording. The whole transcript
          is sent to the model as `[mm:ss] Speaker: text` lines (the
          studio does not truncate to a context window). `[mm:ss]`
          citations in answers are clickable and seek the player. The
          last 6 exchanges are kept as conversation history. Saved to
          `<stem>.studio-qa.md`.
        - **Minutes** - generates meeting minutes in sections, with an
          optional output language. Saved to `<stem>.minutes.md`.
        - **Speakers** - rename speakers; names are saved per recording
          (in `<stem>.studio.json`) and used in the transcript view, Ask
          and Minutes.
        - **Cut** - mark ranges on the waveform; preview mode skips them
          during playback; on a split recording, silence ranges on one
          channel (the **Silenced** box: per-range play / remove, *Silence
          Whole Mic* / *Silence Whole System*, Clear); Export writes a
          copy with all of it (see "Cut export").
        - **Re-transcribe** - see below.
        - **Info** - the recording's files, the audio-start/sync
          information, and a sync offset stepper (+/- 30 s).

        ### Cut export

        A cut never modifies the original files. Every audio track is cut
        (same format), every transcript is re-timed (lines inside a cut
        are dropped, later lines shift earlier), and a `.studio.json` is
        written for the copy. The output goes to:

        - `<folder>-cut-<yyyy-MM-dd-HH-mm-ss>/`, a sibling of the
          original folder, when the recording lives in its own session
          folder; or
        - a `<stem>-cut-<yyyy-MM-dd-HH-mm-ss>/` subfolder when the folder
          is shared with other recordings.

        **Remove echo from the microphone** (split recordings): the same
        export can also clean the mic track of the system track's echo,
        with or without cuts. `EchoCleaner` runs the playback echo filter
        over the whole mic file at the measured echo delay, after a
        one-minute warm-up pass so the opening is clean too, writing the
        mic file's own format; the cut, if any, is applied afterwards. The
        folder is then named `…-clean-…` (echo only) or `…-cut-clean-…`
        (both). Re-transcribing the cleaned copy gives a mic transcript
        without the other side's words in it.

        **Silenced ranges** (split recordings, 2026-10-21): the same export
        writes each silenced range of a channel as silence in that
        channel's file (ranges on the original timeline, then the cut), with
        a 10 ms fade at each edge so there is no click; the other channel
        is untouched. The folder name gets `-silenced` (e.g.
        `…-silenced-…`, `…-cut-silenced-…`). Transcript lines are kept — a
        silenced range is not removed from the timeline. Silences, like
        cuts, live in the open recording until exported; they are not
        saved with it.

        ### Channels and ranges into new recordings (added 2026-11-22)

        In the Cut tab:

        - **New recording from** (Selection box) *Both* / *Mic* / *System*
          writes a new recording that holds only the selected range: of
          both tracks, or of the microphone or the system track alone. A
          recording that is not split has one button, *This Range*. The
          folder is `…-part-<date>`, `…-part-mic-<date>` or
          `…-part-system-<date>`. The new recording's start time is where
          the range begins, so its transcript lines keep their clock
          times; lines outside the range are left out.
        - **New recording with only** (Tracks box) *Mic* / *System* writes
          a new recording that holds the whole of one track (`…-mic-<date>`,
          `…-system-<date>`).
        - A recording with one channel only gets that channel's transcript
          lines: from every transcript the lines of the other source are
          left out, and the other channel's own transcript is not copied.
        - Cuts are not applied by these buttons (use Export Copy for
          cuts). Silenced ranges are written silent, and the folder name
          then also gets `-silenced`.
        - The original is not changed. The result appears under the
          buttons with *Open the Copy* and *Show in Finder*.

        ### Changing the recording itself (added 2026-11-22)

        Two actions change the open recording instead of writing a copy
        (decided with the user on 2026-11-22). Both ask first, and what
        they replace goes to the Trash, not away for good.

        A library kept in iCloud Drive (for example a recordings folder
        linked into it) is handled since 2026-12-15 (checked on 2026-12-16 in the
        app, on a copy of a recording): what is replaced
        goes to iCloud Drive's Trash. macOS refuses to trash there a file
        the app did not place itself, so such a file is first renamed away
        and back; if it is still refused it is moved into that Trash
        without Finder's Put Back. Each step is written to the log
        (subsystem `com.giorgosmarinos.untype-studio`, category `trash`).

        - **Remove from this recording** (Tracks box) *Mic…* / *System…*:
          the track's audio file and that channel's transcript
          (`<stem>.microphone.transcript.jsonl` or
          `<stem>.system.transcript.jsonl`, with its `.orig` backup) go
          to the Trash; the recording keeps the other track and stays in
          the library under the same name. Lines of the removed channel
          in the main transcript stay. The last track cannot be removed.
          Finder's Put Back restores the files.
        - **Write to This Recording…** (Silenced box): the silenced
          ranges are written into the track's own file (same format,
          same length, same creation date, 10 ms fades), and the file as
          it was goes to the Trash. To undo, move the rewritten file away
          and use Put Back. An AAC track is encoded again, once more than
          the original.
        - Before either, the recording's start time is stored in
          `<stem>.studio.json` if it was only known from the audio files'
          dates. The recording closes while its files change and opens
          again afterwards; cuts and silences not yet exported are
          dropped. A recording whose audio was written in the last 10
          seconds is refused (it may still be recording), so a second
          change right after writing silence has to wait that long.

        ### Re-transcribe

        Produces a new transcript from the audio with `cohere` (Cohere
        Transcribe 2) or `whisper` (Whisper Large v3 Turbo), both on this Mac
        (see their sections), or one of the
        cloud **batch** providers: `gemini`, `azure`, `elevenlabs`. The local
        `parakeet` and `whisperkit` were offered until 0.10. The settings
        of the cloud providers are resolved through
        `ConfigResolver` from the settings file, and the provider is built with
        `TranscriptionProviderFactory`. The audio is decoded to 16 kHz
        and chunked on silence: cloud providers get a 20 s target / 30 s
        maximum chunk, the models on this Mac 12 s / 28 s. Streaming-only providers (`apple`, `apple-cloud`,
        `soniox`, `azure-openai-realtime`, `gemini-live`) are refused.
        The result is written as
        `<stem>[.<track>].<provider>-<yyyyMMdd-HHmm>.transcript.jsonl`
        with exact timestamps and attached to the recording. The
        language list typed in the panel is passed to the provider as
        `UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE` (process environment).

        ## Timing model (`SegmentTiming`)

        Transcript segments carry wall-clock timestamps. To place a
        segment on the audio timeline:

        - **Audio start** = the creation date of the first audio file,
          unless `<stem>.studio.json` holds an `audioStart` override.
        - **Offset** = segment timestamp - audio start.
        - **Batch providers** stamp a segment when the result arrives, so
          the segment's `durationSec` is also subtracted.
        - **Streaming providers** (ids `soniox`, `apple`, `apple-cloud`,
          `azure-openai-realtime`, `gemini-live`) stamp the segment when
          it is spoken; no duration is subtracted.
        - **Per-recording sync nudge** (`syncOffsetSec`, Info tab,
          +/- 30 s) corrects whatever error remains.
        - Transcripts written by the studio itself (re-transcriptions,
          cuts) carry exact timing and are listed in
          `exactTimingTranscripts`, so no estimation or nudge applies.

        ## Files the studio writes

        Only next to the recording, never anywhere else:

        | File | Written when | Content |
        |---|---|---|
        | `<stem>.studio.json` | only when the user changes something | `audioStart`, `speakerNames`, `syncOffsetSec`, `exactTimingTranscripts`, `echoDelayMs`, `meeting` (the linked calendar meeting: `id`, `subject`, `start`, `end`, `organizer`, `attendees`, `location`, `webLink`) |
        | `<stem>.minutes.md` | Minutes generated | meeting minutes |
        | `<stem>.studio-qa.md` | Ask used | question and answer log |
        | `<transcript>.orig` | first text edit of a transcript | backup of the unedited JSONL |
        | `<stem>[.<track>].<provider>-<yyyyMMdd-HHmm>.transcript.jsonl` | Re-transcribe | new exact-timing transcript |
        | `<folder>-cut-<yyyy-MM-dd-HH-mm-ss>/` or `<stem>-cut-<yyyy-MM-dd-HH-mm-ss>/` (also `-clean`, `-silenced` and combinations) | Cut export | cut / cleaned / silenced audio, re-timed transcripts, studio metadata |

        Original audio files are never modified. Edited transcript text
        is the only in-place change to an original sidecar, and it keeps
        the `.orig` backup.

        ## Configuration

        The settings are in `~/.tool-agents/untype-studio/.env` (folder mode
        `0700`, file `0600`). Up to 0.12 the studio shared the file of a
        recorder, `~/.tool-agents/ntakker/.env`, whose names began with
        `NTAKKER_`. When the studio's own file has no setting yet, every start
        of the app or of a command copies that file, comments included, under
        the new names (`SharedSettings::adopt_recorders_file`); it is left as it
        is, and is not read again once the studio has settings. Variables of the
        shell need the new names.
        At launch (`applicationWillFinishLaunching`) the app loads
        the settings file `~/.tool-agents/untype-studio/.env` into its process
        (`EnvFileStore::load_into_process`); a load failure is logged and the app
        continues, with Ask and re-transcription then failing on their
        own missing-configuration errors. Edit those settings in the
        Settings window (which writes the file) or in the
        file itself (mode `0600`). Missing required
        configuration raises an error - there are no fallback values.

        Variable names consumed (values are never documented here):

        | Variable | Used for |
        |---|---|
        | `UNTYPE_STUDIO_ASK_PROVIDER` | Provider for Ask and Minutes, resolved by `AskConfigResolver` |
        | `UNTYPE_STUDIO_ASK_MODEL` | Model for Ask and Minutes |
        | `UNTYPE_STUDIO_ASK_CONTEXT_MINUTES` | One of the Ask settings, but **not used** by the studio: it sends the whole transcript |
        | Provider keys and endpoints (`OPENAI_*`, `ANTHROPIC_*`, `GOOGLE_API_KEY`, `AZURE_OPENAI_*`, `AZURE_AI_INFERENCE_*`, `OLLAMA_HOST`, `LITELLM_*`, `SONIOX_API_KEY`, `ELEVENLABS_*`, ... ) | Whatever the chosen Ask or re-transcription provider requires |
        | `UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE` | Set in the process from the Re-transcribe panel's languages field |
        | `UNTYPE_STUDIO_RECORDINGS_DIR` | The library folder |
        | `UNTYPE_STUDIO_ECHO_STRENGTH` / `_SUPPRESSION` / `_ADAPTATION` | The echo filter |
        | `UNTYPE_STUDIO_CALENDAR_COMMAND` | The calendar command for meeting matching (below); no default — unset means the feature reports "not configured" |
        | `UNTYPE_STUDIO_CALENDAR_IGNORED_WORDS` | Comma-separated words of recording names that do not identify a meeting (below); unset or empty means none of the user's own |

        The resolution chain for these values: shell
        environment, then `~/.tool-agents/untype-studio/.env`, then a local
        `.env`. The studio's only command-line options are those of
        `untype-studio match-meetings` and `untype-studio join` (below).

        UI state is stored in `UserDefaults` under `com.giorgosmarinos.untype-studio`
        (for example `studio.libraryFolder`). It is UI persistence, not
        runtime configuration.

        ## Logging

        Uses the `log` crate with a standard-error logger in the format of
        `swift-log`'s default handler; the app logs under the label
        `untype-studio.app`. It does not create a log file under
        `~/.tool-agents`.

        ## Known limitations

        - Streaming-only providers cannot be used to re-transcribe.
        - The audio start is estimated from the file creation date, which
          is accurate to about +/- 1 s plus the provider's batch latency
          for transcripts not written by the studio. Use the Info tab's
          sync offset stepper to correct it per recording.
        - SRT, VTT and TXT sidecars are not read; only JSONL.
        - Ad-hoc-signed builds may be treated as a new app by macOS after
          each rebuild.
        - No recording.
        - The look is close to SwiftUI's, not pixel-identical, and a few
          behaviours differ (AppKit-supplied menu items, sheets and popovers
          without animation, selectable text); every known difference is in
          `Issues - Pending Items.md`.
        - Cohere Transcribe 2: rarely, a sentence right after a change of language
          is lost or translated.

        ## File locations

        - **App:** `dist/untype-studio.app` (packaged).
        - **Preferences:** `~/Library/Preferences/com.giorgosmarinos.untype-studio.plist`.
        - **Configuration:** `~/.tool-agents/untype-studio/.env`.
        - **Sources:** `crates/untype-studio/` (app and command line), `crates/untype-studio-kit/` (kit), `crates/untype-studio-player/` (player), the other crates under `crates/`, `test_scripts/swift-reference/` (Swift reference harness).

        ## Settings file

        The Settings window (⌘,) starts with the studio's own **General**
        pane (version and build number, Appearance, Updates) and **Cohere
        Transcribe 2** (above), then the panes of the settings file: Recording, Transcription, Asking, each provider and Studio,
        all stored in `~/.tool-agents/untype-studio/.env`. The library is the
        recordings folder `UNTYPE_STUDIO_RECORDINGS_DIR` (a folder chosen in an earlier version is carried over once), and
        the echo filter's strength, suppression and adaptation are
        `UNTYPE_STUDIO_ECHO_*` there; the per-recording echo delay stays in
        `<stem>.studio.json`. Changes made in the file show up at
        once.

        WhisperKit and Parakeet have no panes from 0.12.0, and are not offered
        as live provider: the studio does not use them. Their `UNTYPE_STUDIO_WHISPERKIT_*` and `UNTYPE_STUDIO_PARAKEET_*` settings are left
        as they are, and one that the file names as the live provider is
        shown as "not used by untype studio".

        ## Appearance

        System, Light or Dark for every studio window (main window, Settings,
        popovers, sheets, open/save panels). Choose it in **Settings ▸ General ▸
        Theme** or **View ▸ Appearance**; it applies at once and is restored
        before the first window opens on the next launch. *System* follows the
        macOS appearance. Stored per app in the studio's preferences
        (`studio.appearance` = `system` / `light` / `dark`; missing means
        `system`), not in the shared file. Implemented with `NSApp.appearance`
        (`crates/untype-studio/src/model/studio_appearance.rs`).

        ## Meetings from the calendar

        The studio can tell which calendar meeting a recording is. It runs
        a configured command that prints the calendar as JSON and matches
        each recording's time span against the meetings in it.

        **Configure** `UNTYPE_STUDIO_CALENDAR_COMMAND` in
        `~/.tool-agents/untype-studio/.env` (or Settings ▸ Studio ▸ Calendar):
        a shell command line with `{from}` and `{to}`, which are replaced by
        the first and last day (`YYYY-MM-DD`, local time, both included).
        It runs through `/bin/sh -c` with the app's environment; apps
        started from the Dock have a short PATH, so give the program's full
        path. It may take up to 120 s. With M365Mail
        (`fixer calendar export`, Microsoft 365 via Graph):

        ```sh
        UNTYPE_STUDIO_CALENDAR_COMMAND="/Users/<you>/.local/bin/fixer calendar export --from {from} --to {to} --no-description"
        ```

        `--no-description` keeps meeting bodies out (only a short preview
        is printed); the studio does not need them.

        **Calendar JSON accepted** (`CalendarDocument`): `{"events": [ … ]}`
        (fixer's document) or a bare `[ … ]`. Each event needs
        `subject`, `start`, `end` — ISO 8601 with an offset, or a bare day
        for all-day events. Optional and used: `id`, `allDay`,
        `myResponse`, `organizer {name, address}`, `attendees [{name,
        address}]`, `location`, `webLink` / `onlineMeeting.joinUrl`. Any
        other tool printing this shape works.

        **Matching** (`MeetingMatcher`). A recording spans its start
        (`studio.json` `audioStart`, else the audio file's creation date)
        plus the length of its longest track. All-day and declined events
        are ignored. Every overlapping meeting is a candidate, ranked by
        *fit* — overlap ÷ the span both cover together — plus a bonus when
        a word of the recording's name is in the subject
        (`northwind-recording-…` → "ACME | NORTHWIND"; words of 3+
        letters, stems by the first five letters; the words untype puts
        in file names — recording, record, meeting, call, part, copy,
        clean, studio, video — and with/and/the are ignored, and so are
        the user's own in `UNTYPE_STUDIO_CALENDAR_IGNORED_WORDS`, Settings ▸
        Studio ▸ Calendar ▸ *Words to ignore*, e.g. `acme, bank, prep`:
        a company's name that is in every subject would otherwise pull a
        recording to the wrong meeting); ties go to accepted or
        organised meetings. Confidence: **strong** (fit ≥ 0.5, or a name
        match with fit ≥ 0.25, and no close runner-up), **likely** (fit ≥
        0.2 or a name match), **weak** (only touches it — in practice
        clips of a few minutes). A recording left running across
        back-to-back meetings is reported as **spanning several meetings**
        (each ≥ 80 % recorded; clashing meetings counted once), listed in
        order.

        **In the app:** Info ▸ Meeting ▸ *Find in Calendar* lists the
        best match and up to four alternatives with their confidence and
        coverage; *Link* saves one in `<stem>.studio.json` (`meeting`),
        after which its subject shows under the recording's title and
        *Open in Calendar* / *Unlink* are offered.

        **From the command line:**

        ```sh
        /Applications/untype-studio.app/Contents/MacOS/untype-studio match-meetings \
            [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--name TEXT] [--library DIR]
        ```

        prints one JSON document: `library`, `recordings`, `matched`
        (counts per confidence, and `spansSeveralMeetings`), and `results`
        — per recording `recording`, `stem`, `folder`, `start`, `end`,
        `durationMinutes`, `confidence`, `meeting` (subject, times,
        organizer, attendees, `overlapMinutes`, `fitPercent`,
        `recordingCoveragePercent`, `meetingCoveragePercent`,
        `nameMatches`, `webLink`), `alternatives`, and `meetingsCovered`
        when it spans several. The calendar is fetched once per range of
        at most 31 days. Exit codes: 0, 64 usage, 78 missing
        configuration (no command / no library), 1 when the command or its
        JSON fails. Without a command word the binary opens the app.

        **Validated 2026-10-18** on a real library: most recordings named
        after their meeting matched it; "none" and "weak" were test clips
        and recordings outside meetings.

        ## Joining recordings (added 2026-10-19)

        A session that was paused and resumed (or split) is saved as
        several `.partNN` recordings. Joining makes **one new recording**
        from them; the originals are not changed.

        **In the app:** select two or more recordings in the library
        (⌘-click / ⇧-click). The detail area shows the join: the parts
        in the order they were recorded, the pause before each (left
        out of the joined audio), where each part begins in the result,
        its length and lines, and the joined length. A part of a session
        also shows **Join the N Parts…** next to its title, which selects
        all the parts of that session. *Join* writes the recording,
        rescans the library and opens it.

        **What is written:**
        - audio: per track (mixed, or mic + system), the parts end to
          end in the first part's file format; a track shorter than its
          part is padded with silence so mic and system stay aligned; a
          part in another sample rate or channel count is converted;
        - a transcript for every label any part has (main, microphone,
          system, re-transcriptions), each part's lines placed as the
          studio shows them (sync nudge applied) and shifted to where the
          part begins, written with exact timing;
        - `<stem>.studio.json`: start = the first part's start, speaker
          names merged (an id named in an earlier part keeps that name),
          the first linked meeting. Minutes and Q&A notes are not carried
          over.
        - where: a sibling folder `<folder>-joined-<yyyy-MM-dd-HH-mm-ss>`
          when the first part's folder holds only the joined parts,
          otherwise a subfolder `<stem>-joined-<…>` of that folder. Files
          are named after the parts' stem without `.partNN`.

        Recordings with different tracks (e.g. one part without its mic
        file) are refused with a message naming both. Speaker ids are
        per part in live transcripts (Soniox's "1" in one part need not be
        the same person in the next); rename speakers in the joined
        recording when they differ.

        **From the command line:**

        ```sh
        untype-studio join --name TEXT [--library DIR] [--dry-run]
        ```

        joins every recording whose name contains TEXT (at least two) and
        prints JSON: `plan` (stem, start, `durationSeconds`, tracks,
        transcripts, and per part `recording`, `start`, `durationSeconds`,
        `offsetSeconds`, `pauseBeforeSeconds`, `lines`) and, unless
        `--dry-run`, `joined` (folder, stem, parts, duration, lines).
        Exit codes as for `match-meetings`.

        ### Open the app on one recording's folder (added 2026-11-22)

        ```sh
        untype-studio FOLDER          # same as: untype-studio open FOLDER
        /Applications/untype-studio.app/Contents/MacOS/untype-studio FOLDER
        ```

        opens the app on the recording in FOLDER alone, without the
        library: the folder is scanned directly (it does not have to be
        inside the recordings folder of the settings, which is neither
        read nor changed), its newest recording opens at once, and the
        sidebar lists only the folder's recordings and the copies written
        next to it (folders named `<folder's name>-…`, such as
        `…-clean-…` and `…-cut-…`). Everything the app does works as
        usual: cleaning up the audio (Remove Echo into a Copy, the Cut
        tab), writing the minutes, linking the meeting, renaming (a
        renamed folder is followed). File > Choose Library Folder… leaves
        this mode. The app runs until its window is closed; the terminal
        waits for it. A path that is not a folder exits with 64, a folder
        with no recording in it with 1.

        ### Remove echo from the command line (added 2026-11-21)

        ```sh
        untype-studio clean-echo --name TEXT [--library DIR] [--all]
                                 [--suppression off|low|high] [--dry-run]
        ```

        writes the same copy as *Remove Echo into a Copy* for the split
        recording whose name contains TEXT. When several split recordings
        match (a cleaned copy also matches its original's name) the
        command lists them and stops with exit code 64, unless `--all`
        is given. The echo filter settings come from the shared settings
        file; `--suppression` replaces the suppression level for this
        run. `--dry-run` prints what would be cleaned and writes nothing.
        It prints JSON: `library`, `dryRun`, `settings` (strength,
        suppression, adaptation), `skippedNotSplit` (matching recordings
        without separate tracks) and, per recording, `recording`,
        `folder`, `stem`, `copy` (the new folder) and `echoDelayMs`, or
        `error`. Exit codes: 0 success, 64 usage, 78 the settings file
        cannot be read or there is no library folder, 1 nothing to clean
        or a recording failed.

        **Validated 2026-11-21** on a copy of an 18-minute recording
        whose microphone was mostly the other side's voice: the copy was
        written in about 20 s, echo delay 73 ms, the microphone 25 dB
        quieter (typical 50 ms frame) while the system side talks.

        **Validated 2026-10-19** on a copy of a six-part session: length
        and number of lines are the sums of the parts', in order, and the
        audio of the later parts sits where the plan says, with zero shift.

        ## Updates

        From 0.9.1 the studio updates itself (FR-STU-32). It reads `https://api.github.com/repos/biks2013-tools/untype-studio/releases/latest` 30 s after it starts and every 6 hours, and offers a newer version in a small window (once per version and start; never while minutes are written or a copy, cut or join is made). **Install and Restart** downloads `untype-studio-<version>.zip` from the release, checks its SHA-256 against the release's `SHA256SUMS` and its signature against the running app's designated requirement (same Developer ID team and bundle id), swaps it in place of the app and reopens it; the log is `~/.tool-agents/untype-studio/update.log`. Settings ▸ General ▸ Updates turns the automatic look off and has **Check Now**; the app menu has **Check for Updates…**.

        Only a Developer ID signed copy can update itself: a copy packaged by `scripts/package-app.sh` without `CODESIGN_IDENTITY` (or installed by the Swift project's `scripts/redeploy-untype-studio.sh`) is ad-hoc signed, so no release satisfies its requirement, and Settings says so. A release therefore needs, on GitHub, the stapled zip under exactly the name `untype-studio-<version>.zip` and `SHA256SUMS` (what the Swift project's `scripts/release.sh` writes), and the tag `v<version>` marked latest.

        The port carries the same updater (`untype-studio-kit`, `update/`; HTTP through `ureq`). The first release of the port is 0.10.0, which installed Swift copies (0.9.1, 0.9.2) take as an update.

        ## Cross-references

        - [docs/design/project-design.md](../design/project-design.md) - the workspace, the porting rules and how the app is put together.
        - [docs/design/porting-brief.md](../design/porting-brief.md) - the rules every crate was written under.
        - [Issues - Pending Items.md](../../Issues%20-%20Pending%20Items.md) - state and every known difference from the Swift app.
        - `../untype-studio-s/docs/tools/untype-studio.md` - the Swift app's own documentation (plans and refined requests are in that project).
    </info>
</untypeStudio>
